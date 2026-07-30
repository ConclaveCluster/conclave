//! L5.1 **AC2 — THE FOLLOWER'S HEARTBEAT-ACK ARM** (SPEC §10 L5.1-AC2;
//! `deploy/l5/L5.1-LAYER-DESIGN.md` §1.1).
//!
//! Aeron's on-advance-OR-heartbeat shape: with no advance for interval `I` the follower RE-SENDS its latest
//! boundary; with an advance it sends on advance. **This is what gives the follower its first clock** — L4
//! shipped it deliberately clock-free (`replication.rs`: *"no heartbeat ack at L4 — a dead follower is TCP
//! EOF"*), so every assertion here is also the first statement of what that clock may and may not be used
//! for.
//!
//! ★ COMPILE-RED at HEAD — `FollowerNode::with_clock` and `HEARTBEAT_INTERVAL` do not exist. ★ The
//! authoritative statement of the required surface is the header of `l51_arrival_observation.rs`. Only
//! `with_clock` is required; whether `FollowerNode::new` keeps its current shape, gains a `SystemClock`
//! default, or disappears is the implementer's call and no test here depends on it.
//!
//! # The peer is played BY HAND, as raw bytes
//!
//! [`RawPeer`] is the LEADER end: it writes raw log bytes (the D20 leader->follower direction carries only
//! that) and reads the follower's control frames, decoding them with the PRODUCTION
//! [`decode_repl_ack`]/[`decode_repl_join`] — rule 3, the REAL producer's bytes reaching the REAL consumer.
//! So the tests can see exactly WHICH boundary the follower acked and, decisively, WHEN — including the
//! acks it must NOT send.
//!
//! # Every wait is a bounded CONDITION WAIT, never a fixed cycle count
//!
//! Loopback delivery is not instant, and *"the peer wrote, drive 4 cycles, assert"* is a measured flake
//! generator. Every arm below waits on the OBSERVABLE the frame is supposed to produce — a new control
//! frame at the leader — bounded by an iteration count, so a follower that never heartbeats is a LOUD
//! failure rather than a hang.
//!
//! ★ The MEASURED mutation matrix for the whole L5.1 suite lives in ONE place: the header of
//! `l51_arrival_observation.rs`. It is deliberately not restated here so the two cannot drift.

mod l51_support;

use std::time::Duration;

use conclave_core::liveness::HEARTBEAT_INTERVAL;
use conclave_core::log::Log;
use conclave_core::repl_node::LeaderNode;
use conclave_core::replication::{FollowerNode, decode_repl_ack, decode_repl_join};
use conclave_core::session::ConstantToken;

use l51_support::base::{
    COMMAND_FRAME_BYTES, ClientWire, FIRST_SESSION_ID, LOG_CAPACITY, MAX_DRIVE_ITERS, NODE_TOKEN, SETTLE_ITERS,
    encode_command, expected_values, loopback_pair, workload,
};
use l51_support::{ManualClock, RawPeer, SESSION_TIMEOUT};

/// Cycles driven by the clock-read oracle: 8 full `CLOCK_REFRESH_CYCLES` windows, so a cadence-sampling
/// follower reads its clock ~8 times and a per-cycle sampler reads it 8192 times — three orders of
/// magnitude apart, which is what makes the ceiling a hard, non-flaky structural bound.
const PROBE_CYCLES: usize = 8192;
/// Frames the clock-read oracle streams, one per ~16 duty cycles, so "per received frame" has a real
/// denominator.
const PROBE_FRAMES: usize = 500;

/// The follower runtime under test, its injected clock, and the raw leader peer feeding it.
struct FollowerRig {
    /// The production follower runtime, with L5.1's injected clock.
    follower: FollowerNode<ManualClock>,
    /// The leader end, played by hand: writes raw log bytes, reads control frames.
    leader: RawPeer,
    /// The clock the test owns; no wall-clock enters any assertion.
    clock: ManualClock,
    /// A leader log holding the frames this rig may stream.
    log: Log,
    /// How many bytes of `log` have been streamed so far.
    streamed: u64,
}

impl FollowerRig {
    /// A joined rig whose leader log holds `frames` command frames, with the `REPL_JOIN` handshake already
    /// consumed and validated by the test.
    fn joined(frames: usize) -> FollowerRig {
        let (follower_end, leader_end) = loopback_pair();
        let clock = ManualClock::new();
        let follower = FollowerNode::with_clock(follower_end, LOG_CAPACITY, clock.clone())
            .expect("the follower must connect and send its REPL_JOIN handshake");
        let mut log = Log::with_capacity(LOG_CAPACITY);
        for record in &workload(frames) {
            log.append(record).expect("the leader log must hold the workload");
        }
        let mut rig = FollowerRig {
            follower,
            leader: RawPeer::attach(leader_end),
            clock,
            log,
            streamed: 0,
        };
        let joined = rig.drive_until(MAX_DRIVE_ITERS, |rig| !rig.leader.frames().is_empty());
        assert!(
            joined,
            "the follower must send its REPL_JOIN handshake — nothing below is a test of the heartbeat arm \
             without it"
        );
        let (term, position) = decode_repl_join(&rig.leader.frames()[0])
            .expect("the follower's first control frame must be a well-formed REPL_JOIN");
        assert_eq!(
            (term, position),
            (0, 0),
            "a fresh follower joins at {{term: 0, position: 0}} (the L4 contract, unchanged by L5.1)"
        );
        rig
    }

    /// One follower duty cycle plus the leader's control-frame drain.
    fn cycle(&mut self) {
        self.follower.service_cycle();
        self.leader.poll_control();
    }

    /// Drive at most `max_iters` cycles until `done` holds. The bounded CONDITION WAIT this file uses
    /// everywhere instead of a fixed cycle count.
    fn drive_until(&mut self, max_iters: usize, done: impl Fn(&FollowerRig) -> bool) -> bool {
        for _ in 0..max_iters {
            self.cycle();
            if done(self) {
                return true;
            }
        }
        false
    }

    /// Drive exactly `iters` cycles (the "and it STAYS that way" settle).
    fn settle(&mut self, iters: usize) {
        for _ in 0..iters {
            self.cycle();
        }
    }

    /// Stream the next `frames` command frames of the leader log to the follower.
    fn stream(&mut self, frames: usize) {
        let end = self.streamed + frames as u64 * COMMAND_FRAME_BYTES;
        let bytes = self.log.committed_bytes()[self.streamed as usize..end as usize].to_vec();
        self.leader.send(&bytes);
        self.streamed = end;
    }

    /// Every ACK position the leader has read so far, in wire order (the JOIN is frame 0 and is skipped).
    /// Decoded with the PRODUCTION decoder, so a malformed or mistyped frame is a failure here rather than
    /// a silently ignored one.
    fn acks(&self) -> Vec<u64> {
        self.leader.frames()[1..]
            .iter()
            .map(|frame| {
                let (term, position) =
                    decode_repl_ack(frame).expect("every follower control frame after the JOIN is a REPL_ACK");
                assert_eq!(term, 0, "L5.1 builds no term logic — every ack carries term 0");
                position
            })
            .collect()
    }
}

/// PROVES (**AC2**, the heartbeat arm — the whole point of the rung's follower half): a follower whose
/// received frontier has NOT advanced re-sends its latest boundary once the heartbeat interval elapses,
/// and — decisively — NOT before.
///
/// ANTI-FAKE, and it is the pair of arms that matters rather than either alone:
///
///  * **The BEFORE arm bounds the cadence from below.** After the clock advances by only `I/2`, a further
///    {SETTLE_ITERS} duty cycles must produce NO new frame. Without it, the cheapest passing implementation
///    is *"ack every cycle"* — which is the peer-controlled cycle-rate flood L5.0's security fix exists to
///    prevent, pointed the other way: a follower acking per cycle holds its LEADER off the D13 idle
///    strategy and burns the leader's stalled-abort budget on the follower's schedule.
///  * **The AFTER arm bounds it from above** at `1.5 x I`, which is why the clock is advanced past the
///    interval rather than exactly onto it: a correct implementation may use `>` or `>=` and neither is a
///    defect, but heartbeating at `2 x I` or never is.
///  * **The position is asserted, not just the arrival.** The re-sent frame must carry the LATEST boundary.
///    A heartbeat at a position the follower has not actually recorded is a forged durable frontier — it
///    lands in the leader's quorum bag and commits, and answers a client for, a command no majority holds.
///
/// Against the shipped tree the follower acks strictly on advance (`replication.rs`: `if acked <=
/// last_acked_sent { return 0 }`), so the AFTER arm exhausts its bound and reports it.
#[test]
fn a_follower_with_no_advance_resends_its_latest_boundary_after_the_heartbeat_interval() {
    const FRAMES: usize = 5;
    let mut rig = FollowerRig::joined(FRAMES);
    let frontier = FRAMES as u64 * COMMAND_FRAME_BYTES;

    rig.stream(FRAMES);
    let acked = rig.drive_until(MAX_DRIVE_ITERS, |rig| rig.acks().last() == Some(&frontier));
    assert!(
        acked,
        "the follower must apply and ack the streamed frontier {frontier} on advance; the leader saw {:?}",
        rig.acks()
    );
    assert_eq!(
        rig.follower.acked_position(),
        frontier,
        "and its own complete-frame frontier agrees with what it acked"
    );
    let before = rig.acks().len();

    // ── BEFORE: half an interval elapses. Nothing new may be sent. ──
    rig.clock.advance(HEARTBEAT_INTERVAL / 2);
    rig.settle(SETTLE_ITERS);
    assert_eq!(
        rig.acks().len(),
        before,
        "★ THE HEARTBEAT IS A CADENCE, NOT A FLOOD. ★ Only {:?} elapsed — half the {HEARTBEAT_INTERVAL:?} \
         interval — and the follower sent {} more control frames across {SETTLE_ITERS} duty cycles. A \
         follower acking faster than its interval holds its LEADER off the D13 idle strategy at a rate of \
         the FOLLOWER's choosing, which is the peer-controlled cycle-rate channel L5.0 closed, pointed the \
         other way",
        HEARTBEAT_INTERVAL / 2,
        rig.acks().len() - before
    );

    // ── AFTER: a further whole interval (1.5 x I in total). The latest boundary must be re-sent. ──
    rig.clock.advance(HEARTBEAT_INTERVAL);
    let beat = rig.drive_until(MAX_DRIVE_ITERS, |rig| rig.acks().len() > before);
    assert!(
        beat,
        "★ THE HEARTBEAT ARM (AC2). ★ {:?} of logical time elapsed with NO advance — 1.5x the \
         {HEARTBEAT_INTERVAL:?} interval — and the follower sent nothing across {MAX_DRIVE_ITERS} duty \
         cycles. The shipped follower acks strictly ON ADVANCE (`if acked <= last_acked_sent {{ return 0 \
         }}`), so a stalled-but-alive member goes SILENT, and a leader whose only evidence of life is an \
         advancing frontier cannot tell it from a dead one",
        HEARTBEAT_INTERVAL + HEARTBEAT_INTERVAL / 2
    );
    assert_eq!(
        rig.acks().last(),
        Some(&frontier),
        "and the heartbeat must carry the follower's LATEST recorded boundary {frontier}, unchanged. A \
         heartbeat at any other position is a forged durable frontier: it enters the leader's quorum bag, \
         and the client is answered for a command no majority holds"
    );
    assert!(
        !rig.follower.is_closed(),
        "and the follower stays open — a heartbeat is an ordinary ack on the ordinary path"
    );
}

/// PROVES (**AC2**, the other half of *"on-advance OR heartbeat"*): a follower that DOES advance acks
/// immediately, without waiting for the interval.
///
/// ANTI-FAKE: this is the arm that stops the heartbeat arm from being implemented by replacing the ack
/// cadence rather than extending it. The clock does NOT move at all here, so an implementation that acks
/// only when the interval elapses sends nothing and reds — and it would have put a whole heartbeat
/// interval inside every client round trip, since the leader's commit waits on exactly this frame. The
/// L4.1b `repl-ack-rt` and `session-tcp-repl-rt` baselines were recorded against on-advance acking and are
/// REUSED by this slice, so an interval-delayed ack is a drift defect as well as a behavioural one.
#[test]
fn a_follower_that_advances_acks_on_advance_without_waiting_for_the_heartbeat_interval() {
    const FIRST: usize = 5;
    const SECOND: usize = 3;
    let mut rig = FollowerRig::joined(FIRST + SECOND);

    rig.stream(FIRST);
    let first_frontier = FIRST as u64 * COMMAND_FRAME_BYTES;
    let acked = rig.drive_until(MAX_DRIVE_ITERS, |rig| rig.acks().last() == Some(&first_frontier));
    assert!(
        acked,
        "the follower must ack the first batch's frontier {first_frontier}"
    );

    // The clock is NOT advanced. A further advance must be acked on its own merits.
    let second_frontier = (FIRST + SECOND) as u64 * COMMAND_FRAME_BYTES;
    rig.stream(SECOND);
    let advanced = rig.drive_until(MAX_DRIVE_ITERS, |rig| rig.acks().last() == Some(&second_frontier));
    assert!(
        advanced,
        "★ ON-ADVANCE ACKING MUST SURVIVE THE HEARTBEAT ARM. ★ The follower received and applied {SECOND} \
         further frames (frontier {second_frontier}) with the clock held at {:?}, and acked {:?}. An \
         implementation that acks only when HEARTBEAT_INTERVAL elapses puts a whole interval inside every \
         client round trip — the leader's commit waits on exactly this frame — and would invalidate the \
         `repl-ack-rt` / `session-tcp-repl-rt` baselines this slice REUSES rather than re-records",
        Duration::from_nanos(rig.clock.nanos()),
        rig.acks()
    );
    assert_eq!(
        rig.follower.acked_position(),
        second_frontier,
        "and the follower's own frontier agrees — the ack is a report of applied state, never a promise"
    );
}

/// PROVES (**AC2**, the corner that decides whether an IDLE CLUSTER survives): a follower that has joined
/// and received NOTHING still heartbeats, at position 0.
///
/// ANTI-FAKE: this is the arm aimed at the most natural wrong implementation — gating the heartbeat on
/// *"there is a boundary to re-send"*, i.e. on `acked_position > 0` or on *"an ack has been sent before"*.
/// Such a follower passes both arms above and leaves a QUIET cluster — one with no client traffic, which is
/// most clusters most of the time — sending nothing at all. The leader's per-link progress timeout then
/// fires on every follower simultaneously, and a cluster that has done nothing wrong evicts its entire
/// membership for being idle. Position 0 is a legitimate frame boundary and the leader accepts it (it
/// satisfies `position <= follower_sent`, `position >= follower_durable`, and the boundary walk trivially),
/// so there is nothing to special-case: the heartbeat must simply not be conditional on progress.
#[test]
fn an_idle_follower_that_has_received_nothing_still_heartbeats_so_an_idle_cluster_evicts_nobody() {
    let mut rig = FollowerRig::joined(4);
    assert_eq!(
        rig.follower.acked_position(),
        0,
        "the rig streams nothing here — the follower's frontier starts at 0 and stays there"
    );

    rig.clock.advance(HEARTBEAT_INTERVAL + HEARTBEAT_INTERVAL / 2);
    let beat = rig.drive_until(MAX_DRIVE_ITERS, |rig| !rig.acks().is_empty());
    assert!(
        beat,
        "★ AN IDLE CLUSTER MUST NOT EVICT ITSELF. ★ {:?} of logical time elapsed on a joined follower that \
         has received nothing, and it sent no heartbeat across {MAX_DRIVE_ITERS} duty cycles. A heartbeat \
         gated on `acked_position > 0` (or on a previous ack having been sent) passes every other arm of \
         this file and leaves a QUIET cluster — no client traffic, which is most clusters most of the time \
         — completely silent, so the leader's progress timeout fires on every member at once",
        HEARTBEAT_INTERVAL + HEARTBEAT_INTERVAL / 2
    );
    assert_eq!(
        rig.acks().first(),
        Some(&0),
        "and it heartbeats at position 0 — its actual frontier. Position 0 is a legitimate frame boundary \
         the leader accepts, so nothing needs special-casing; what must not exist is the progress \
         condition"
    );
}

/// PROVES (**AC2 x AC3 COMPOSED — the two halves of the rung meeting for the first time**): a REAL
/// `FollowerNode`'s heartbeats, over a real socket, keep a REAL `LeaderNode`'s progress timeout satisfied
/// across a long idle stretch, so an idle cluster still serves its client when traffic resumes.
///
/// ANTI-FAKE: every other arm in this suite scripts one end by hand — the heartbeat is proven against a
/// scripted LEADER and the timeout against a scripted FOLLOWER — so a unit mismatch, an inverted
/// comparison, or an `I`/`T` pairing that only fails in composition would pass all of them. This is the one
/// arm where the two production runtimes face each other, and the observable is the one that matters to a
/// user: the client's `SESSION_RESPONSE` frames for a SECOND batch submitted AFTER the idle stretch,
/// checked against an independent reference `State`. If the leader evicted its only follower, `k = 2` over
/// a single remaining position gives an estimate of 0 and that batch is appended, never answered.
///
/// The stall is driven as {STALL_INTERVALS} whole [`HEARTBEAT_INTERVAL`]s rather than as one leap, which is
/// what makes it independent of the value `T` is ratified at: SPEC §10 binds `T` above the measured
/// retransmit floor and this file's sibling binds it above `I + that floor`, so a peer heartbeating once
/// per `I` always has a gap strictly smaller than any admissible `T`. Both nodes share ONE logical clock —
/// they are separate runtimes but time is not.
#[test]
fn a_real_follower_heartbeating_into_a_real_leader_keeps_an_idle_clusters_link_alive() {
    /// Commands submitted BEFORE the idle stretch.
    const FIRST_BATCH: usize = 10;
    /// Commands submitted AFTER it — the ones a cluster that evicted its follower can never answer.
    const SECOND_BATCH: usize = 10;
    /// Whole heartbeat intervals the cluster sits idle for.
    const STALL_INTERVALS: usize = 40;
    /// Duty cycles driven per interval: two full `CLOCK_REFRESH_CYCLES` windows, so BOTH runtimes are
    /// certain to sample their clocks and act within every interval.
    const CYCLES_PER_INTERVAL: usize = 2048;

    let commands = workload(FIRST_BATCH + SECOND_BATCH);
    let expected = expected_values(&commands);

    let (client_end, node_client) = loopback_pair();
    let (node_follower, follower_end) = loopback_pair();
    let clock = ManualClock::new();
    let mut follower = FollowerNode::with_clock(follower_end, LOG_CAPACITY, clock.clone())
        .expect("the follower must connect and hand shake");
    let mut leader = LeaderNode::new(
        node_client,
        node_follower,
        Log::with_capacity(LOG_CAPACITY),
        ConstantToken::new(NODE_TOKEN.to_vec()),
        clock.clone(),
    )
    .with_timeout(SESSION_TIMEOUT);
    let mut client = ClientWire::attach(client_end);
    client.preload_session(NODE_TOKEN, &commands[..FIRST_BATCH]);
    client.start();

    // Takes every participant as an argument and captures NOTHING, so it needs no `mut` — and, more
    // usefully, it cannot smuggle state between the phases of this arm.
    let drive = |leader: &mut LeaderNode<ConstantToken, ManualClock>,
                 follower: &mut FollowerNode<ManualClock>,
                 client: &mut ClientWire,
                 iters: usize,
                 target: usize|
     -> bool {
        for _ in 0..iters {
            leader.service_cycle();
            follower.service_cycle();
            client.drain();
            if client.responses.len() >= target {
                return true;
            }
        }
        false
    };

    assert!(
        drive(&mut leader, &mut follower, &mut client, MAX_DRIVE_ITERS, FIRST_BATCH),
        "the composed cluster must serve the first {FIRST_BATCH} commands before the idle stretch; the \
         client received {} — a cluster that never worked cannot demonstrate a liveness property",
        client.responses.len()
    );

    // ── THE IDLE STRETCH: no client traffic, no advance, nothing but heartbeats. ──
    for _ in 0..STALL_INTERVALS {
        clock.advance(HEARTBEAT_INTERVAL);
        drive(&mut leader, &mut follower, &mut client, CYCLES_PER_INTERVAL, usize::MAX);
    }
    assert_eq!(
        leader.quorum_backtracks(),
        0,
        "★ AN IDLE CLUSTER MUST SURVIVE ITSELF (AC2 x AC3). ★ A real follower heartbeated once per \
         {HEARTBEAT_INTERVAL:?} for {STALL_INTERVALS} intervals into a real leader, and the leader dropped \
         it out of the quorum bag ({} backtracks). The two halves of this rung are the follower's heartbeat \
         arm and the leader's progress timeout, and they are only correct TOGETHER: an `I` the leader's `T` \
         does not tolerate, or a unit mismatch between them, turns every quiet period into a membership \
         collapse",
        leader.quorum_backtracks()
    );
    assert!(
        !follower.is_closed() && !leader.is_closed(),
        "neither runtime may have closed across a purely idle stretch"
    );

    // ── Traffic resumes. A cluster that ate its own follower cannot answer this batch. ──
    for (offset, record) in commands[FIRST_BATCH..].iter().enumerate() {
        let seq = (FIRST_BATCH + offset + 1) as u64;
        let frame = encode_command(FIRST_SESSION_ID, seq, record);
        assert_eq!(
            client.try_write_all(&frame),
            frame.len(),
            "the client's socket must accept the resumed command seq={seq} (it is far below the in-flight \
             cap, so back-pressure here would be a different defect)"
        );
    }
    assert!(
        drive(
            &mut leader,
            &mut follower,
            &mut client,
            MAX_DRIVE_ITERS,
            FIRST_BATCH + SECOND_BATCH
        ),
        "the cluster must answer the {SECOND_BATCH} commands submitted after the idle stretch; the client \
         received {} of {}. With `k = 2` and the only follower excluded, the quorum bag holds one position, \
         the estimate is 0, and these commands are appended and never answered — the client's view of a \
         cluster that timed out its own healthy member",
        client.responses.len(),
        FIRST_BATCH + SECOND_BATCH
    );
    assert_eq!(
        client.values(),
        expected,
        "and every response, in order, exactly once, spanning the idle stretch — the order-sensitive \
         register trajectory from an independent reference `State`"
    );
}

/// PROVES (**AC2**/**AC4**, the follower's new clock stays OFF its measured path): giving the follower a
/// clock must not put a clock read on its receive/apply duty cycle.
///
/// ANTI-FAKE — ★ WRITE THE RATIO (rule 1). ★
///
/// | implementation | reads over {PROBE_CYCLES} cycles | vs `reads * 4 < cycles` |
/// |---|---|---|
/// | cadence-sampled (the L3.1b discipline) | ~8 | 32 < 8192 — PASSES, 256x margin |
/// | one real read per duty cycle | 8192 | FAILS |
/// | one real read per received frame | ~{PROBE_FRAMES} | `2000 < 8192` passes the cycle bound, and FAILS the frame bound below |
///
/// The two ceilings are BOTH needed and neither subsumes the other: the cycle bound catches a per-cycle
/// sampler, and the frame bound catches a per-frame one, which is the shape that would actually show up in
/// `repl-ack-rt` — the baseline this slice REUSES rather than re-records, recorded against a follower that
/// read no clock at all. A positive control (`reads >= 1`) keeps a follower whose clock was never wired
/// from passing vacuously (RC8), and the applied frontier is asserted so the ceilings are not measured over
/// a run that did no work.
///
/// The clock is deliberately NEVER advanced here, so the heartbeat arm cannot fire and the reads counted
/// are purely the follower's own sampling discipline.
#[test]
fn the_followers_new_clock_costs_its_receive_path_no_per_frame_clock_read() {
    let mut rig = FollowerRig::joined(PROBE_FRAMES);
    let every = PROBE_CYCLES / PROBE_FRAMES;

    for cycle in 0..PROBE_CYCLES {
        if cycle % every == 0 && (cycle / every) < PROBE_FRAMES {
            rig.stream(1);
        }
        rig.cycle();
    }

    let frontier = PROBE_FRAMES as u64 * COMMAND_FRAME_BYTES;
    assert_eq!(
        rig.follower.acked_position(),
        frontier,
        "the follower must have applied all {PROBE_FRAMES} streamed frames across {PROBE_CYCLES} duty \
         cycles — the clock-read ceilings below mean nothing over a run that did not do the work"
    );

    let reads = rig.clock.reads();
    assert!(
        reads >= 1,
        "POSITIVE CONTROL FAILED: the follower read its injected clock ZERO times across {PROBE_CYCLES} \
         duty cycles. An unwired clock is a phantom heartbeat duty, and the ceilings below would be \
         measuring nothing (RC8)"
    );
    assert!(
        reads * 4 < PROBE_CYCLES as u64,
        "★ THE FOLLOWER'S FIRST CLOCK MUST STAY OFF ITS DUTY CYCLE. ★ It read the real clock {reads} times \
         across {PROBE_CYCLES} duty cycles — at or above one read per four cycles, i.e. at least 256x the \
         shipped CLOCK_REFRESH_CYCLES cadence. That is a `clock_gettime` on the replication duty cycle, and \
         `repl-ack-rt` — the committed baseline this slice REUSES rather than re-records — was recorded \
         against a follower that read no clock at all"
    );
    assert!(
        reads * 4 < PROBE_FRAMES as u64,
        "and the same bound per FRAME: {reads} real clock reads for {PROBE_FRAMES} received frames is on \
         the order of a per-frame clock read, which is the shape that would actually move the reused \
         `repl-ack-rt` curve"
    );
}
