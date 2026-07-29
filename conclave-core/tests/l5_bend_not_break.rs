//! L5.0 **AC8** (D17 bend-not-break under a stalled majority) + **AC9** (conservation at drain) —
//! `deploy/l5/L5-LAYER-DESIGN.md` §5, §2.2 "Conservation (exactly-once)".
//!
//! Gating the client's response on a majority ack puts a whole replication leg inside the client
//! round-trip, so a majority that stops acking is now able to stall the client path in a way L4 could
//! not. D17 says the answer is to **BEND**: back-pressure propagates, memory stays bounded, no ACCEPTED
//! command is lost, and when the majority returns the backlog drains to full conservation. **A break is
//! a BLOCKER, not a NOTE.**
//!
//! This file compiles against the L4.1b tip — no new symbol — so its failures are assertion failures.
//! The first two tests are RED against L4.1b for the same root reason: shipped commit is leader-local, so
//! a follower that never acks changes nothing at all. The third
//! (`a_stalled_majority_never_evicts_the_client_it_is_back_pressuring`) is the FIX-ROUND arm: it is RED
//! against the FIRST L5.0 implementation, which stalled commit correctly and then evicted the very client
//! it was back-pressuring (see its own docstring).
//!
//! | test | failing tree | failure |
//! |---|---|---|
//! | `a_stalled_majority_retains_a_bounded_backlog_then_drains_to_full_conservation` | L4.1b tip | the stalled-phase assertion: **400** responses observed while the follower had acked nothing |
//! | `a_stalled_majority_back_pressures_the_client_socket` | L4.1b tip | the in-flight-ceiling assertion: the client's write DID block, but only after the leader appended **1 048 560** bytes — a FULL 1 MiB log, not a majority stall (the ceiling is 6 144) |
//! | `a_stalled_majority_never_evicts_the_client_it_is_back_pressuring` | L5.0 round 1 | the leader CLOSED its live client's session mid-stall (`is_closed()` was true after 20 000 cycles), because a back-pressure ABORT reported `IngressActivity::None` and the liveness deadline was never re-anchored |
//!
//! # Why the first two arms freeze the clock and the third must not
//!
//! The first two inject [`FixedClock`] (reads 0 forever), which pins determinism and keeps every wall
//! clock out of the assertions — but it also makes the L3.1b session-liveness duty structurally unable to
//! fire, so those two arms are BLIND to anything the timeout does under a stall. The third arm injects an
//! ADVANCING logical clock and a short timeout for exactly that reason. It is still wall-clock-free: the
//! clock advances only when the node READS it, so the logical span is a deterministic function of the
//! duty cycles driven, never of how fast the box runs them.
//!
//! # The bound that makes "bounded memory" an OBSERVABLE rather than a claim
//!
//! With commit stalled the apply cursor cannot move, so the pending-seq FIFO never drains and ingress
//! ABORT/redelivers once it is full. The FIFO cap (`connection.rs::MAX_IN_FLIGHT` = 256) is therefore
//! the exact ceiling on how many commands a stalled majority can make the leader append — and
//! `LeaderNode::append_position()` is a public getter, so the ceiling is checkable from outside as
//! `256 * 24` bytes. That is the difference between asserting "memory stays bounded" and merely saying
//! it: a leader that kept appending would show a larger append frontier, and one that stopped consuming
//! ingress entirely would show a smaller one. Both are refused.
//!
//! ★ The MEASURED mutation matrix for the whole L5.0 suite lives in ONE place: the header of
//! `l5_three_node_quorum.rs`. ★ Nothing about it is restated here — not the rows, not which arms of this
//! file they touch, and above all not a count. A restatement is what drifted four times; a pointer cannot.

mod l5_support;

use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use conclave_core::clock::Clock;
use conclave_core::log::Log;
use conclave_core::repl_node::LeaderNode;
use conclave_core::session::ConstantToken;

use l5_support::{
    COMMAND_FRAME_BYTES, ClientWire, FIRST_SESSION_ID, FixedClock, LOG_CAPACITY, MAX_DRIVE_ITERS, MAX_IN_FLIGHT,
    NODE_TOKEN, SETTLE_ITERS, ScriptedFollower, encode_command, encode_keepalive, expected_values, loopback_pair,
    workload,
};

/// The stalled-backlog workload: comfortably more than [`MAX_IN_FLIGHT`], so the in-flight ceiling is
/// genuinely reached and the ABORT/redeliver cycle is genuinely exercised, while the whole batch still
/// pre-loads into the loopback socket buffers in one blocking write (400 × 40 bytes ≈ 16 KiB).
const BACKLOG_COMMANDS: usize = 400;

/// The hard cap on bytes the back-pressure probe will write before declaring the socket un-blockable.
/// DERIVATION (why 32 MiB and not a round guess): the buffering between the test's `write` and the
/// leader's bounded 264-byte receive buffer is the client's send buffer plus the node's receive buffer.
/// Linux loopback autotunes those to at most `tcp_wmem`/`tcp_rmem` maxima — 4 MiB and 6 MiB on a stock
/// kernel; macOS caps both far lower. 32 MiB is >3x the worst stock total, so failing to block within it
/// is a LOUD finding about the environment (or about a leader that never stops consuming), never a
/// silent pass.
const BACKPRESSURE_BYTE_CAP: usize = 32 * 1024 * 1024;

/// Commands written per outer iteration of the back-pressure probe (a batch, so the probe is not one
/// syscall per 40 bytes when it has to run all the way to the cap).
const BACKPRESSURE_BATCH: usize = 64;

/// The session idle timeout the eviction arm injects. SHORT so that "far past the timeout" is a handful
/// of clock-cadence windows rather than ten seconds of logical time; the property under test — whether a
/// commit stall can make the node evict its own live client — is scale-free in the timeout, and the D14
/// zero-config default (`liveness.rs::DEFAULT_SESSION_TIMEOUT` = 10 s) governs production unchanged.
const STALL_TIMEOUT: Duration = Duration::from_millis(50);

/// The same span in nanoseconds, for reasoning about the logical clock below.
const STALL_TIMEOUT_NANOS: u64 = 50_000_000;
const _: () = assert!(STALL_TIMEOUT_NANOS == STALL_TIMEOUT.as_nanos() as u64);

/// How far the TEST advances the logical clock per driven duty cycle during the stalled phase. Across
/// [`SETTLE_ITERS`] cycles that is `20x` the timeout, and the node's clock cadence (`CLOCK_REFRESH_CYCLES`
/// = 1024 duty cycles) closes ~19 windows in that span, each of them ~one whole timeout wide — so a
/// deadline that is not re-anchored expires within the FIRST quiet window, with 19 more to spare.
const STALL_ADVANCE_PER_CYCLE_NANOS: u64 = STALL_TIMEOUT_NANOS / 1_000;
const _: () = assert!(STALL_ADVANCE_PER_CYCLE_NANOS > 0);

/// The anti-vacuity floor on the stalled phase, in multiples of [`STALL_TIMEOUT`]: the logical clock must
/// provably have advanced at least this far before "the session stayed open" is allowed to mean anything.
/// A clock that never reached the deadline would make the eviction assertion hold on a node that evicts
/// eagerly — which is exactly how the frozen-clock arms above are blind to this defect.
const MIN_STALL_TIMEOUT_MULTIPLE: u64 = 3;

/// The anti-vacuity floor on how many times the node must have SAMPLED its real clock during the stalled
/// phase. Advancing logical time proves nothing on its own: the liveness duty compares a CACHED reading,
/// so the deadline is only ever evaluated against the advanced clock at a sample. Three is the smallest
/// count that covers a re-anchoring sample plus the two quiet windows a timeout needs.
const MIN_STALL_SAMPLES: u64 = 3;

/// The bound on the "and now it must CLOSE" drive. A correct duty detects an idle timeout within one
/// clock-cadence window; this is ~100 of them, so the test asserts on the OUTCOME and never couples to
/// the private cadence constant. A duty that never closes is a LOUD failure, never a hang.
const MAX_EVICTION_CYCLES: usize = 200_000;

/// A logical monotonic [`Clock`] the TEST advances, which also COUNTS the node's reads.
///
/// Logical time is driven by the test and NEVER by the node's own behaviour — that is what makes this arm
/// deterministic. An earlier revision advanced the clock ON EACH READ, which silently coupled logical
/// time to the node's DUTY-CYCLE COUNT, and the drain phase's cycle count depends on loopback delivery
/// timing: measured, that arm passed at a 510-cycle drain tail and evicted at a longer one. A clock the
/// test alone moves has no such coupling.
///
/// The read COUNT is the second observable, and it is exact: the liveness duty samples strictly on its
/// cycle cadence, and every phase here drives an exact number of cycles, so the count does not vary with
/// the box. It is what proves the advanced clock was actually LOOKED AT (the anti-vacuity half), and a
/// zero count would mean the clock is not wired at all.
#[derive(Clone)]
struct StallClock {
    /// The reading this clock reports, in logical nanoseconds. Only [`advance`](StallClock::advance)
    /// moves it.
    nanos: Arc<AtomicU64>,
    /// Every completed `now_nanos()` the node performed — the sample count.
    reads: Arc<AtomicU64>,
}

impl StallClock {
    /// A clock based at 0 with a zero read count.
    fn new() -> StallClock {
        StallClock {
            nanos: Arc::new(AtomicU64::new(0)),
            reads: Arc::new(AtomicU64::new(0)),
        }
    }

    /// Advance logical time by `nanos` (monotonic non-decreasing — the [`Clock`] contract).
    fn advance(&self, nanos: u64) {
        self.nanos.fetch_add(nanos, Ordering::Relaxed);
    }

    /// The current reading, without perturbing anything (the test's audit handle).
    fn peek(&self) -> u64 {
        self.nanos.load(Ordering::Relaxed)
    }

    /// How many times the node has sampled this clock.
    fn reads(&self) -> u64 {
        self.reads.load(Ordering::Relaxed)
    }
}

impl Clock for StallClock {
    fn now_nanos(&self) -> u64 {
        self.reads.fetch_add(1, Ordering::Relaxed);
        self.nanos.load(Ordering::Relaxed)
    }
}

/// PROVES (**AC8** + **AC9**): under a stalled majority the leader retains a BOUNDED backlog, answers
/// nothing, keeps the client session open, and loses no ACCEPTED command — and when the majority
/// returns, every command drains, exactly once, in order, with its own `seq`.
///
/// ANTI-FAKE. The stalled phase pins THREE different quantities that a broken leader cannot satisfy
/// simultaneously:
///
///  * **zero responses** — a leader that commits leader-locally answers all 400 and reds here;
///  * **`append_position == MAX_IN_FLIGHT * 24` exactly** — a leader that stopped reading its client
///    shows LESS (and would otherwise satisfy "zero responses" for the wrong reason); a leader that kept
///    appending an unbounded backlog shows MORE, which is the D17 memory-bound failure;
///  * **the session is still open** — closing the client because a follower went quiet is a BREAK, and
///    a break is a BLOCKER.
///
/// The drain phase is the conservation oracle: the response VALUES are checked against an independent
/// reference `State` applying the same order-sensitive workload (so a duplicate, a reorder, or a drop
/// changes them), the `seq`s are checked to be exactly `1..=400` in order (so nothing was answered
/// twice or skipped), and the final append frontier is checked to be the whole workload (so the
/// ABORT/redeliver cycle redelivered every command it deferred rather than dropping it).
#[test]
fn a_stalled_majority_retains_a_bounded_backlog_then_drains_to_full_conservation() {
    let commands = workload(BACKLOG_COMMANDS);
    let expected = expected_values(&commands);

    let (client_end, node_client) = loopback_pair();
    let (node_follower, follower_end) = loopback_pair();

    let mut client = ClientWire::attach(client_end);
    client.preload_session(NODE_TOKEN, &commands);
    client.start();

    let mut leader = LeaderNode::new(
        node_client,
        node_follower,
        Log::with_capacity(LOG_CAPACITY),
        ConstantToken::new(NODE_TOKEN.to_vec()),
        FixedClock,
    );
    let mut follower = ScriptedFollower::join(follower_end);

    // ── Phase 1: the majority is stalled (the follower consumes the stream but never acks). ──
    for _ in 0..SETTLE_ITERS {
        leader.service_cycle();
        follower.pump();
        client.drain();
    }

    assert!(client.opened, "the session must open even though commit is stalled");
    assert!(
        client.responses.is_empty(),
        "★ AC8. ★ No command is held by a majority, so NO response may be emitted — the client received \
         {} of them. Shipped L4 commit is leader-local, which is exactly this failure",
        client.responses.len()
    );
    assert_eq!(
        leader.append_position(),
        MAX_IN_FLIGHT * COMMAND_FRAME_BYTES,
        "★ AC8, bounded memory. ★ With apply blocked the pending-seq FIFO never drains, so ingress must \
         ABORT/redeliver at the in-flight ceiling (`connection.rs::MAX_IN_FLIGHT` = {MAX_IN_FLIGHT}) and \
         the append frontier must sit at exactly {MAX_IN_FLIGHT} frames. MORE means the leader retains an \
         unbounded backlog under a stalled majority (the D17 memory-bound break); LESS means it stopped \
         consuming its client altogether, which would make the zero-response assertion above pass for \
         entirely the wrong reason"
    );
    assert!(
        !leader.is_closed(),
        "the client session must stay OPEN under a stalled majority — BEND, not break (D17). A break is \
         a BLOCKER"
    );
    assert!(
        !leader.follower_link_closed(),
        "the follower link is alive and streaming; only its ACKS are withheld — otherwise this test \
         measures a dead link rather than a stalled majority"
    );

    // ── Phase 2: the majority returns; the whole backlog must drain to full conservation. ──
    let mut drained = false;
    for _ in 0..MAX_DRIVE_ITERS {
        leader.service_cycle();
        follower.pump();
        follower.ack_received_boundary();
        client.drain();
        if client.responses.len() >= BACKLOG_COMMANDS {
            drained = true;
            break;
        }
    }
    assert!(
        drained,
        "★ AC8, the recovery half (the link never died — its ACKS resumed; L5.0 ships no reconnect path). \
         ★ Once the majority acks again the backlog must drain completely; {} of \
         {BACKLOG_COMMANDS} responses arrived. A command ACCEPTED before the stall may never be lost",
        client.responses.len()
    );

    assert_eq!(
        leader.append_position(),
        BACKLOG_COMMANDS as u64 * COMMAND_FRAME_BYTES,
        "★ AC9, conservation. ★ Every offered command must be appended EXACTLY ONCE: the commands ingress \
         ABORTed during the stall are redelivered, not dropped and not duplicated"
    );
    assert_eq!(
        client.values(),
        expected,
        "★ AC9. ★ Every command applied exactly once, in append order — the responses are the \
         order-sensitive post-apply register trajectory computed by an independent reference `State`"
    );
    assert_eq!(
        client.seqs(),
        (1..=BACKLOG_COMMANDS as u64).collect::<Vec<_>>(),
        "★ AC9. ★ Responded exactly once each, in seq order (the FIFO correlation is untouched by L5)"
    );
    assert!(!leader.is_closed(), "and the session is still open after the drain");
}

/// PROVES (**AC8**, the back-pressure half): with the majority stalled, the leader stops consuming
/// ingress and the CLIENT's own socket writes block — the back-pressure reaches the sender rather than
/// being absorbed by unbounded buffering inside the node.
///
/// ANTI-FAKE — the construction is what stops this from being vacuous. A client that simply writes at a
/// node nobody is driving blocks on ANY implementation, gated or not; so does a client that never reads
/// the responses it is sent (the node's egress fills, the response ring fills, apply ABORTs, ingress
/// ABORTs). This probe therefore does BOTH of the things that make a leader-local leader keep up: it
/// drives a leader duty cycle for every command it writes, and it drains every response the leader
/// sends.
///
/// ★ WHICH ASSERTION CARRIES THE DISCRIMINATION — MEASURED against the shipped tree, not reasoned. ★
/// The `blocked` assertion ALONE is NOT a discriminator, and saying otherwise would be exactly the false
/// rationale CLAUDE.md rule 1 forbids. Run against the shipped leader-local tree, this probe DOES reach
/// `blocked` — at `append_position = 1_048_560`, i.e. the 1 MiB log is FULL (43 690 frames), `Log::append`
/// starts returning `LogFull`, ingress ABORTs, and the socket back-pressures for a reason that has
/// nothing to do with a majority. So the load-bearing assertion is the SECOND one: when the client
/// blocks, the leader must have appended **at most the in-flight ceiling** — 256 frames, three orders of
/// magnitude below where a full log would stop it. That is the assertion that was RED at the L4.1b tip
/// (it reported `1_048_560`) and that a leader-local commit can never satisfy. The `blocked` assertion is retained as
/// the necessary precondition (back-pressure must actually reach the sender at all), not as the
/// discriminator.
#[test]
fn a_stalled_majority_back_pressures_the_client_socket() {
    let (client_end, node_client) = loopback_pair();
    let (node_follower, follower_end) = loopback_pair();

    let mut client = ClientWire::attach(client_end);
    client.preload_session(NODE_TOKEN, &[]);
    client.start();

    let mut leader = LeaderNode::new(
        node_client,
        node_follower,
        Log::with_capacity(LOG_CAPACITY),
        ConstantToken::new(NODE_TOKEN.to_vec()),
        FixedClock,
    );
    let mut follower = ScriptedFollower::join(follower_end);

    // Let the handshake complete so the session is authenticated before the flood.
    for _ in 0..SETTLE_ITERS {
        leader.service_cycle();
        follower.pump();
        client.drain();
        if client.opened {
            break;
        }
    }
    assert!(
        client.opened,
        "the session must open before the back-pressure probe begins"
    );

    let record = workload(1)[0];
    let mut seq: u64 = 1;
    let mut offered_bytes = 0usize;
    let mut blocked = false;
    while offered_bytes < BACKPRESSURE_BYTE_CAP {
        let mut batch = Vec::with_capacity(BACKPRESSURE_BATCH * 40);
        for _ in 0..BACKPRESSURE_BATCH {
            batch.extend_from_slice(&encode_command(FIRST_SESSION_ID, seq, &record));
            seq += 1;
        }
        let accepted = client.try_write_all(&batch);
        offered_bytes += accepted;
        if accepted < batch.len() {
            blocked = true;
            break;
        }
        // Give the leader every chance to keep up: one duty cycle per command written, and drain
        // whatever it sends back so the client is never the thing that stalls.
        for _ in 0..BACKPRESSURE_BATCH {
            leader.service_cycle();
            follower.pump();
        }
        client.drain();
    }

    assert!(
        blocked,
        "★ AC8, back-pressure. ★ The client wrote {offered_bytes} bytes without EVER being blocked, \
         while a duty cycle was driven for each command and every response was drained. Under a stalled \
         majority the leader must stop consuming ingress at the in-flight ceiling, so the node's bounded \
         receive buffer and the socket buffers fill and the client's own write back-pressures. A client \
         that can push 32 MiB into a node whose majority is dead is a leader that answered without a \
         majority (leader-local commit) or one that buffers without bound"
    );
    assert!(
        leader.append_position() <= MAX_IN_FLIGHT * COMMAND_FRAME_BYTES,
        "the leader may have appended at most the in-flight ceiling ({MAX_IN_FLIGHT} frames) while \
         commit is stalled; it appended {} bytes. The block above must be the leader ceasing to consume, \
         not some other stall",
        leader.append_position()
    );
    assert!(
        client.responses.is_empty(),
        "and no response may have been emitted: {} arrived",
        client.responses.len()
    );
    assert!(
        !leader.is_closed(),
        "back-pressure is not a close: the session stays open while the client is throttled (BEND)"
    );
}

/// PROVES (**AC8**, the LIVENESS half — the fix-round arm): a commit stall LONGER than the client session
/// timeout must not make the leader evict the very client it is back-pressuring. The node must never
/// measure its OWN inability to progress as its CLIENT's silence.
///
/// # The defect this arm exists to catch
///
/// The first L5.0 implementation stalled commit correctly and then broke on the way out. Chain, with a
/// live client and a majority that stops acking: commit stalls ⇒ `poll_apply` is Idle ⇒ the pending-seq
/// FIFO never drains ⇒ ingress ABORT/redelivers at `MAX_IN_FLIGHT` ⇒ that ABORT reported
/// `IngressActivity::None` ⇒ the L3.1b liveness duty saw a session with no activity and, one
/// `DEFAULT_SESSION_TIMEOUT` later, returned `Timeout` ⇒ `SessionNode::service_cycle` CLOSED the
/// connection ⇒ `LeaderNode::run` returned. Keep-alives could not save it either: the ingress duty only
/// refills its receive buffer when it does NOT already hold a complete frame, so the ABORTing command
/// frame pins the buffer and a keep-alive queued behind it is never read. That is the SPEC v1.17
/// stale-anchor defect class re-entering through a PEER — and in a container a follower absent for ten
/// seconds is routine (a rolling restart, a reschedule, a drain, a spot preemption), so the eviction is
/// not an exotic case. **A break is a BLOCKER, not a NOTE.**
///
/// ★ WHICH ASSERTION CARRIES THE DISCRIMINATION — MEASURED against the defective tree, not reasoned. ★
/// It is the `!leader.is_closed()` check at the end of the stalled phase, and ONLY that one. Every other
/// stalled-phase assertion here PASSES against the defective tree, because an evicted session appends
/// nothing more and answers nothing: the append frontier still sits at the in-flight ceiling and the
/// response list is still empty whether the client was evicted or not. The drain phase then re-proves the
/// same thing behaviorally — an evicted connection is dropped, so its client could never receive the
/// backlog — which is what keeps "still open" from being a flag read.
///
/// ANTI-VACUITY (this arm's own trap, and why the sibling arms cannot cover it): with a frozen clock the
/// eviction is structurally impossible, so the assertion would hold on a node that evicts eagerly. Two
/// things must therefore be true BEFORE the stalled phase is allowed to conclude anything, and both are
/// asserted: the logical clock advanced past `MIN_STALL_TIMEOUT_MULTIPLE` x the injected timeout, and the
/// node SAMPLED that clock at least `MIN_STALL_SAMPLES` times — because the liveness duty compares a
/// CACHED reading, so an advanced clock nobody looked at could not have expired anything either.
///
/// ANTI-FAKE: the ABORT regime must genuinely be entered, or the test proves nothing about the ABORT
/// path — so the stalled phase also pins the append frontier at EXACTLY the in-flight ceiling (more means
/// an unbounded backlog, less means the leader stopped consuming its client altogether) and pins that the
/// follower LINK is alive, so the subject is a withheld ack rather than a dead peer.
///
/// MANDATORY NEGATIVE (phase 3): once the pressure clears and the client falls genuinely silent, the
/// session MUST still be closed. Without it, "never evict a back-pressured client" could be satisfied by
/// disabling the timeout, or by an ABORT signal that keeps refreshing a deadline after the frame it was
/// evidence of has been consumed. That is the counterweight the whole fix rests on, and it is the reason
/// this arm — not the frozen-clock ones — is where the back-pressure signal is proven.
#[test]
fn a_stalled_majority_never_evicts_the_client_it_is_back_pressuring() {
    let commands = workload(BACKLOG_COMMANDS);
    let expected = expected_values(&commands);

    let (client_end, node_client) = loopback_pair();
    let (node_follower, follower_end) = loopback_pair();

    let mut client = ClientWire::attach(client_end);
    client.preload_session(NODE_TOKEN, &commands);
    client.start();

    let clock = StallClock::new();
    let mut leader = LeaderNode::new(
        node_client,
        node_follower,
        Log::with_capacity(LOG_CAPACITY),
        ConstantToken::new(NODE_TOKEN.to_vec()),
        clock.clone(),
    )
    .with_timeout(STALL_TIMEOUT);
    let mut follower = ScriptedFollower::join(follower_end);
    let construction_reads = clock.reads();

    // ── Phase 1: the majority is stalled for FAR longer than the client's session timeout. ──
    // The client is NOT silent — it has a complete, well-formed, authenticated command frame sitting at
    // the front of the node's receive buffer for the whole stall, which the node re-examines and refuses
    // every cycle because IT cannot commit. Logical time is advanced by the TEST, one fixed step per
    // driven cycle, so the span below is an exact function of the cycles driven and not of the box.
    for _ in 0..SETTLE_ITERS {
        clock.advance(STALL_ADVANCE_PER_CYCLE_NANOS);
        leader.service_cycle();
        follower.pump();
        client.drain();
    }

    assert!(client.opened, "the session must open even though commit is stalled");

    let elapsed = clock.peek();
    let samples = clock.reads() - construction_reads;
    assert!(
        elapsed >= MIN_STALL_TIMEOUT_MULTIPLE * STALL_TIMEOUT_NANOS,
        "ANTI-VACUITY: the injected clock advanced only {elapsed} ns across {SETTLE_ITERS} stalled duty \
         cycles, which is under {MIN_STALL_TIMEOUT_MULTIPLE}x the {STALL_TIMEOUT_NANOS} ns session \
         timeout. The eviction assertion below would then hold on a node that evicts eagerly — the \
         deadline has to be REACHABLE, several times over, before 'the session is still open' means \
         anything at all"
    );
    assert!(
        samples >= MIN_STALL_SAMPLES,
        "ANTI-VACUITY: the node sampled its real clock only {samples} times across {SETTLE_ITERS} stalled \
         duty cycles (at least {MIN_STALL_SAMPLES} are needed). The liveness duty compares a CACHED \
         reading, so an advanced clock it never looked at could not have expired this session either, and \
         the assertion below would again mean nothing. Zero would mean the clock is not wired at all"
    );

    assert!(
        !leader.is_closed(),
        "★ AC8, the liveness half. ★ The leader CLOSED its client's session after {elapsed} ns of stalled \
         commit — more than {MIN_STALL_TIMEOUT_MULTIPLE}x its {STALL_TIMEOUT_NANOS} ns timeout — while \
         that client was NOT silent: a complete, well-formed, AUTHENTICATED command frame of its was \
         buffered and being refused by the node on every single one of those cycles. An ABORT taken \
         because WE cannot commit is positive evidence the client is ALIVE; collapsing it into 'nothing \
         arrived' makes the node measure its OWN inability to progress as its CLIENT's silence (the SPEC \
         v1.17 stale-anchor defect class, re-entered through a peer). A stalled majority may BEND the \
         leader; evicting a live client is a BREAK, and a break is a BLOCKER"
    );
    assert_eq!(
        leader.append_position(),
        MAX_IN_FLIGHT * COMMAND_FRAME_BYTES,
        "the stall must genuinely be the in-flight-ceiling ABORT regime this arm is about: the append \
         frontier must sit at exactly {MAX_IN_FLIGHT} frames. MORE is an unbounded backlog; LESS means \
         the leader stopped consuming its client, in which case there is no ABORTing frame in its buffer \
         and this test would be measuring something else entirely"
    );
    assert!(
        client.responses.is_empty(),
        "no command is held by a majority, so no response may be emitted — {} arrived",
        client.responses.len()
    );
    assert!(
        !leader.follower_link_closed(),
        "the follower link is alive and streaming; only its ACKS are withheld — otherwise this test \
         measures a dead link rather than a stalled majority"
    );

    // ── Phase 2: the majority returns. A session that survived the stall must still be USABLE — an
    //    evicted connection is dropped, so its client could never receive the backlog. ──
    // Logical time is HELD STILL here, deliberately. How many duty cycles a drain takes depends on
    // loopback delivery timing, so advancing the clock per cycle across this phase would re-couple
    // logical time to the scheduler and make the arm a coin flip on a loaded box (measured: a 510-cycle
    // tail survived, a longer one evicted). The stall above is where the deadline is under test; the
    // drain is where USABILITY is, and phase 3 puts the deadline back under test on a silent client.
    let mut drained = false;
    for _ in 0..MAX_DRIVE_ITERS {
        leader.service_cycle();
        follower.pump();
        follower.ack_received_boundary();
        client.drain();
        if client.responses.len() >= BACKLOG_COMMANDS {
            drained = true;
            break;
        }
    }
    assert!(
        drained,
        "the session survived the stall, so the backlog must drain once the majority returns; {} of \
         {BACKLOG_COMMANDS} responses arrived. This is what makes 'still open' a BEHAVIORAL claim rather \
         than a flag read",
        client.responses.len()
    );
    assert_eq!(
        client.values(),
        expected,
        "★ AC9. ★ Every command applied exactly once, in append order, across a stall that outlasted the \
         session timeout — the order-sensitive post-apply register trajectory of an independent reference \
         `State`"
    );
    assert_eq!(
        client.seqs(),
        (1..=BACKLOG_COMMANDS as u64).collect::<Vec<_>>(),
        "★ AC9. ★ Responded exactly once each, in seq order"
    );
    assert!(
        !leader.is_closed(),
        "the session is still open after the drain — it was never evicted at any point"
    );

    // ── Phase 3, THE MANDATORY NEGATIVE: the pressure has cleared and the client is now genuinely
    //    silent (every command it sent has been consumed and answered, so the node holds no frame of
    //    its). The timeout must govern again. ──
    // The window that contains the last dispatched frame is closed FIRST, on the node's own read count,
    // so the silent span below provably lands in a window with NO client frame in it — the same barrier
    // `liveness_stale_anchor.rs::close_cadence_window` takes, and for the same reason: a frame and a
    // clock leap inside ONE cadence window are, correctly and unavoidably, indistinguishable to the duty.
    let before_barrier = clock.reads();
    let mut window_closed = false;
    for _ in 0..MAX_EVICTION_CYCLES {
        leader.service_cycle();
        follower.pump();
        follower.ack_received_boundary();
        client.drain();
        if clock.reads() > before_barrier {
            window_closed = true;
            break;
        }
    }
    assert!(
        window_closed,
        "the node took NO fresh clock sample in {MAX_EVICTION_CYCLES} duty cycles — its cadence is not \
         wired, so it could never detect an idle timeout at all and the negative below would be vacuous"
    );
    assert!(
        !leader.is_closed(),
        "the client has been silent for no logical time at all yet — nothing may have closed here"
    );

    clock.advance(MIN_STALL_TIMEOUT_MULTIPLE * STALL_TIMEOUT_NANOS);
    let mut evicted = false;
    for _ in 0..MAX_EVICTION_CYCLES {
        leader.service_cycle();
        follower.pump();
        follower.ack_received_boundary();
        client.drain();
        if leader.is_closed() {
            evicted = true;
            break;
        }
    }
    assert!(
        evicted,
        "★ THE MANDATORY NEGATIVE. ★ A client that has gone GENUINELY silent — the pressure cleared, every \
         one of its commands consumed and answered, nothing of its buffered in the node — must STILL be \
         timed out after {MIN_STALL_TIMEOUT_MULTIPLE}x its {STALL_TIMEOUT_NANOS} ns timeout. A fix for the \
         back-pressure eviction that simply stops timing sessions out, or that lets a back-pressure ABORT \
         keep refreshing a deadline after the frame it was evidence of has been consumed, trades a false \
         eviction for a worse false RETENTION: a silent squatter would hold the hard cap of one session \
         slot forever (D14 safe default + the D15 one-slot DoS defense)"
    );
}

// ─── The PEER-GONE reclaim: an ABORT that pins a frame must not blind the node to its client's EOF ───────

/// A leader log sized to fill LONG before the in-flight cap, so the `LogFull` ABORT — the OTHER site that
/// returns `BackPressured` — is the one under test. `SMALL_LOG_FRAMES` frames fit; the cap is 256.
const SMALL_LOG_FRAMES: u64 = 100;
const SMALL_LOG_CAPACITY: usize = (SMALL_LOG_FRAMES * COMMAND_FRAME_BYTES) as usize;
const _: () = assert!(SMALL_LOG_FRAMES < MAX_IN_FLIGHT);

/// Cycles a reclaim probe drives after the client hangs up before declaring the node unreapable. A
/// correct node observes EOF on its very NEXT ingress poll; this is five orders of magnitude of slack, so
/// the assertion is about REACHABILITY and never about how fast the box runs.
const MAX_RECLAIM_CYCLES: usize = 100_000;

/// Drive the leader until its client connection is closed, or fail after [`MAX_RECLAIM_CYCLES`].
///
/// The peers are deliberately NOT pumped and the client is gone, so nothing but the leader runs: a close
/// that does not happen here cannot happen later either, which is what makes the bound a real assertion
/// rather than a timeout in disguise. Returns the cycle it closed on.
fn drive_until_closed<A: conclave_core::session::Authenticator, C: Clock>(
    leader: &mut LeaderNode<A, C>,
    shape: &str,
) -> usize {
    for cycle in 1..=MAX_RECLAIM_CYCLES {
        leader.service_cycle();
        if leader.is_closed() {
            return cycle;
        }
    }
    panic!(
        "★ AN IMMORTAL ZOMBIE. ★ The client HUNG UP while a frame was pinned by the {shape} ABORT, and \
         {MAX_RECLAIM_CYCLES} duty cycles later the leader still holds the session open. While an ABORT \
         pins a frame the node consumes nothing, so it takes no `read()`; under a stall it produces no \
         response, so it takes no `write()` either — and with neither syscall running the peer's FIN is \
         PHYSICALLY UNOBSERVABLE, which makes `IngressActivity::BackPressured` an unfalsifiable claim that \
         the client is alive. `run` returns only on `is_closed()`, so this node never exits: a supervisor \
         never restarts it, it burns a core under `--idle spin`, and at this rung it can never serve \
         another client. The pre-fix failure was LOUD and RECOVERABLE (an idle timeout); this would be \
         SILENT and PERMANENT, which is strictly worse"
    );
}

/// PROVES (FIND-4.6-5, the in-flight-cap shape): a client that HANGS UP while its frame is pinned by the
/// in-flight-cap ABORT is reclaimed — the duty loop observes EOF and returns.
///
/// ★ WHY THIS ARM EXISTS AT ALL, and it is the lesson not the test. ★ The round-1 fix made a pinned ABORT
/// refresh the liveness deadline, which is right for a LIVE client and removed the connection's ONLY
/// reclaim path for a GONE one. The entire first fix round exercised only a live client, so a full review
/// round passed over it. An activity signal is only as good as the syscall that would have CONTRADICTED
/// it: while the ABORT is pinned there is no `read()` and no `write()` on that socket, so the signal was
/// unfalsifiable by construction. The fix is that an ABORT cycle takes the read the rest of the cycle no
/// longer does.
///
/// ANTI-FAKE: the workload is EXACTLY `MAX_IN_FLIGHT + 1` commands, which matters twice. It guarantees
/// the ABORT is genuinely the in-flight-cap one (the append frontier is pinned at the ceiling, asserted),
/// and it leaves the node's bounded receive buffer holding only that ONE 40-byte frame — so there is free
/// tail for the EOF-detecting read. A flood would fill all 264 bytes and this arm would then be measuring
/// the buffer-full residual instead, which is a different (and still open) case.
#[test]
fn a_client_that_hangs_up_while_the_in_flight_cap_pins_its_frame_is_reclaimed() {
    let commands = workload(MAX_IN_FLIGHT as usize + 1);

    let (client_end, node_client) = loopback_pair();
    let (node_follower, follower_end) = loopback_pair();

    let mut client = ClientWire::attach(client_end);
    client.preload_session(NODE_TOKEN, &commands);
    client.start();

    let mut leader = LeaderNode::new(
        node_client,
        node_follower,
        Log::with_capacity(LOG_CAPACITY),
        ConstantToken::new(NODE_TOKEN.to_vec()),
        FixedClock,
    );
    let mut follower = ScriptedFollower::join(follower_end);

    // Reach the ABORT regime: the majority withholds its acks, so apply never advances and ingress pins
    // command 257 at the in-flight ceiling.
    for _ in 0..SETTLE_ITERS {
        leader.service_cycle();
        follower.pump();
        client.drain();
    }
    assert_eq!(
        leader.append_position(),
        MAX_IN_FLIGHT * COMMAND_FRAME_BYTES,
        "the probe must genuinely be in the in-flight-cap ABORT regime before the client leaves — a \
         different frontier means a different (or no) frame is pinned and this arm proves nothing"
    );
    assert!(
        !leader.is_closed(),
        "and the session must still be open at the moment the client hangs up, or the reclaim below would \
         be trivially satisfied by an eviction that had already happened for another reason"
    );

    client.hang_up();

    let cycle = drive_until_closed(&mut leader, "in-flight-cap");
    assert!(
        cycle <= MAX_RECLAIM_CYCLES,
        "reclaimed at cycle {cycle}, within the bound"
    );

    // The literal property: `run` RETURNS. It cannot hang here — the assertion above already established
    // `is_closed()`, and `run` checks exactly that — so this is a proof, not a risk.
    let never_stop = std::sync::atomic::AtomicBool::new(false);
    leader.run(&never_stop);
}

/// PROVES (FIND-4.6-5, the `LogFull` shape): the same reclaim on the OTHER `BackPressured` site — a
/// client that hangs up while its frame is pinned because the LOG is full.
///
/// ★ WHY BOTH SITES NEED THEIR OWN ARM. ★ They are reached by different clients in different states and
/// only one of them involves a stall at all. `LogFull` is TERMINAL at this rung — nothing ever frees a
/// region byte (`log.rs` refuses rather than wraps; truncation is L8), so commit advancing cannot help —
/// and it is reached here by a client whose majority is HEALTHY and whose responses it has drained. A fix
/// that restored EOF observation on only the in-flight-cap path would leave this one immortal, and no
/// assertion in the sibling arm could see it.
///
/// ANTI-FAKE: the log is sized to `SMALL_LOG_FRAMES` so it fills at 100 frames, LONG before the in-flight
/// cap of 256 — asserted through the append frontier, so the ABORT under test cannot silently be the
/// other one. The follower acks honestly throughout, so this arm contains no commit stall whatsoever:
/// what pins the frame is the log, not the majority.
#[test]
fn a_client_that_hangs_up_while_a_full_log_pins_its_frame_is_reclaimed() {
    let commands = workload(SMALL_LOG_FRAMES as usize + 1);

    let (client_end, node_client) = loopback_pair();
    let (node_follower, follower_end) = loopback_pair();

    let mut client = ClientWire::attach(client_end);
    client.preload_session(NODE_TOKEN, &commands);
    client.start();

    let mut leader = LeaderNode::new(
        node_client,
        node_follower,
        Log::with_capacity(SMALL_LOG_CAPACITY),
        ConstantToken::new(NODE_TOKEN.to_vec()),
        FixedClock,
    );
    let mut follower = ScriptedFollower::join(follower_end);

    // An HONEST majority: the follower acks, so commit advances, every appended command is answered and
    // the client drains its responses. The only thing that stops progress is the full log.
    for _ in 0..SETTLE_ITERS {
        leader.service_cycle();
        follower.pump();
        follower.ack_received_boundary();
        client.drain();
    }
    assert_eq!(
        leader.append_position(),
        SMALL_LOG_FRAMES * COMMAND_FRAME_BYTES,
        "the log must be FULL — {SMALL_LOG_FRAMES} frames appended and the next refused — so the pinned \
         frame is held by `LogFull` and not by the in-flight cap (which is {MAX_IN_FLIGHT}, never reached \
         here)"
    );
    assert_eq!(
        client.responses.len(),
        SMALL_LOG_FRAMES as usize,
        "and the client has been ANSWERED for every command the log accepted, with a healthy majority — \
         so this arm contains no commit stall at all, and the reclaim below cannot be attributed to one"
    );
    assert!(
        !leader.is_closed(),
        "the session is open at the moment the client leaves"
    );

    client.hang_up();

    let cycle = drive_until_closed(&mut leader, "LogFull");
    assert!(
        cycle <= MAX_RECLAIM_CYCLES,
        "reclaimed at cycle {cycle}, within the bound"
    );

    let never_stop = std::sync::atomic::AtomicBool::new(false);
    leader.run(&never_stop);
}

// ─── FIND-2-3: the WAITING client — what a stall obliges of a client that has offered less than the cap ──

/// Commands the waiting client offers: comfortably BELOW [`MAX_IN_FLIGHT`], so nothing is ever refused
/// and `IngressActivity::BackPressured` never fires. This is the ordinary request/response client, and it
/// is the case the back-pressure signal deliberately does NOT cover.
const WAITING_COMMANDS: usize = 8;

/// Cycles between the waiting client's keep-alives, in its keep-alive'ing arm. Below the node's clock
/// cadence (`CLOCK_REFRESH_CYCLES` = 1024) and far below the ~1000 cycles in which this test's logical
/// clock advances a whole timeout, so a correct node re-anchors long before the deadline.
const KEEPALIVE_EVERY_CYCLES: usize = 256;

/// Drive a client that has `WAITING_COMMANDS` outstanding through a stall that outlasts its session
/// timeout, optionally sending keep-alives, and report what the node did.
///
/// The ONE variable between the two arms is the keep-alive. Everything else — the workload, the clock
/// schedule, the withheld acks, the cycle count — is identical by construction, so the difference in
/// outcome is attributable to the keep-alive and to nothing else.
fn stall_a_waiting_client(send_keepalives: bool) -> (bool, u64, usize) {
    let commands = workload(WAITING_COMMANDS);

    let (client_end, node_client) = loopback_pair();
    let (node_follower, follower_end) = loopback_pair();

    let mut client = ClientWire::attach(client_end);
    client.preload_session(NODE_TOKEN, &commands);
    client.start();

    let clock = StallClock::new();
    let mut leader = LeaderNode::new(
        node_client,
        node_follower,
        Log::with_capacity(LOG_CAPACITY),
        ConstantToken::new(NODE_TOKEN.to_vec()),
        clock.clone(),
    )
    .with_timeout(STALL_TIMEOUT);
    let mut follower = ScriptedFollower::join(follower_end);

    for cycle in 0..SETTLE_ITERS {
        clock.advance(STALL_ADVANCE_PER_CYCLE_NANOS);
        if send_keepalives && cycle % KEEPALIVE_EVERY_CYCLES == 0 {
            client.try_write(&encode_keepalive(FIRST_SESSION_ID));
        }
        leader.service_cycle();
        follower.pump();
        client.drain();
    }
    (leader.is_closed(), clock.peek(), client.responses.len())
}

/// PROVES (**FIND-2-3**, and it is the CONTRACT as much as the code): while a commit stall leaves its
/// commands unanswered, a client that keeps sending keep-alives keeps its session; a client that sends
/// NOTHING is closed. Both halves are pinned, because only the pair says what a client must actually do.
///
/// # Why the closed half is CORRECT and not the round-1 blocker wearing a new hat
///
/// The distinction is what evidence the node holds. In round 1 it held POSITIVE evidence of life — a
/// complete, authenticated frame of the client's, which it was refusing for its own reasons — and evicted
/// anyway; that was the defect, and `IngressActivity::BackPressured` is its fix. Here it holds NONE. *"We
/// owe you a response"* is not evidence you still exist: a client that has been partitioned, power-cycled
/// or `SIGKILL`ed mid-wait is byte-for-byte indistinguishable at the socket from one patiently waiting,
/// and a rule that retained both would make a session that can never be reclaimed — the same
/// unfalsifiable-signal failure, one door along. So the obligation moves to the client, exactly as it does
/// in Aeron: **a client with an outstanding command must keep-alive.** That contract is written in
/// `conclave_core::liveness`'s module docs, and this test is what makes it executable rather than a hope.
///
/// ANTI-FAKE — a ONE-VARIABLE differential from one construction. The two arms share workload, clock
/// schedule, withheld acks and cycle count; only the keep-alive differs, so neither outcome can be
/// produced by a node that always closes or never closes, and the anti-vacuity checks below refuse a run
/// in which the deadline was never reachable. The workload is deliberately below the in-flight cap so
/// `BackPressured` NEVER fires: this arm covers precisely the client the back-pressure signal cannot.
#[test]
fn a_waiting_client_survives_a_stall_only_by_keeping_alive() {
    let (kept_closed, kept_elapsed, kept_responses) = stall_a_waiting_client(true);
    let (silent_closed, silent_elapsed, silent_responses) = stall_a_waiting_client(false);

    // ANTI-VACUITY, both arms: the deadline has to have been REACHABLE, several times over, or "the
    // session stayed open" means nothing at all.
    for (arm, elapsed) in [("keep-alive'ing", kept_elapsed), ("silent", silent_elapsed)] {
        assert!(
            elapsed >= MIN_STALL_TIMEOUT_MULTIPLE * STALL_TIMEOUT_NANOS,
            "ANTI-VACUITY ({arm} arm): the clock advanced only {elapsed} ns, under \
             {MIN_STALL_TIMEOUT_MULTIPLE}x the {STALL_TIMEOUT_NANOS} ns timeout"
        );
    }
    assert!(
        kept_responses == 0 && silent_responses == 0,
        "neither arm may be answered — commit is stalled in both, so a response would mean the stall was \
         not real and the whole differential would be measuring something else ({kept_responses} / \
         {silent_responses} arrived)"
    );

    assert!(
        !kept_closed,
        "★ FIND-2-3. ★ A client with {WAITING_COMMANDS} commands outstanding, sending keep-alives \
         throughout, was CLOSED after {kept_elapsed} ns of stalled commit. Keep-alives are the ONLY way \
         this client can prove it exists — it is below the in-flight cap, so nothing of its is ever \
         refused and `BackPressured` never fires — so if they do not hold its session, no correct client \
         can survive a stall at all and the L5 commit gate is unusable by a request/response client"
    );
    assert!(
        silent_closed,
        "★ THE MANDATORY NEGATIVE. ★ The SAME client, sending nothing for {silent_elapsed} ns (over \
         {MIN_STALL_TIMEOUT_MULTIPLE}x its timeout), must be CLOSED. Retaining it would mean an \
         outstanding command alone keeps a session alive — and then a client partitioned or power-cycled \
         mid-wait is never reclaimed, because no EOF arrives and nothing of its is buffered for the ABORT \
         path to notice. That is the unfalsifiable-signal defect again, and it is what makes the \
         keep-alive an OBLIGATION rather than an optimisation"
    );
}

// ─── FIND-4.6-9: a peer may not own the leader's duty-cycle rate ─────────────────────────────────────────

/// Duplicate acks the flooding peer sends. Far more than the cycles driven, so the leader's ack duty is
/// never starved of one to consume — if repeats counted as work, EVERY driven cycle would report some.
const DUPLICATE_ACKS: usize = 4_000;

/// PROVES (**FIND-4.6-9**): an accepted ack that ADVANCES NOTHING reports NO work, so **at a configured
/// n=2** a peer cannot reset the leader's D13 backoff ladder and take ownership of its duty-cycle rate.
///
/// ★ THE ARITY IS PART OF THE CLAIM. ★ The clause before "so" holds at every `n`; the conclusion after it
/// does not. At n=2 the commit watermark IS the one follower's frontier, so "advanced its cursor" and
/// "advanced commit" are the same event. At n >= 3 `commit` is the k-th largest, and a LAGGARD advancing
/// strictly BELOW the watermark reports work on every ack while commit stands still — peer-chosen work
/// with no progress, the same channel one level up. Owed at **PLAN L5.3 item (iii)**; the shape is
/// `advanced && position > commit_before`, or DEBT-17's arrival-aware wait. This test is registry-guarded
/// under its current name in both halves, so the NAME stays as it is and the arity lives here.
///
/// # The channel, and why the work count is where it has to be closed
///
/// `ack_poll`'s accepted arm returned `1` for every well-formed ack, including a repeat at the frontier
/// the link already holds — which the validation ACCEPTS on purpose (the monotonicity clause is `<`, not
/// `<=`) and which is exactly what a HEARTBEAT ack is, shipping deliberately at L5.1. That count feeds
/// `idle.idle(work)`, so a JOINed peer flooding duplicates kept the leader off its idle strategy
/// permanently: OBSERVED at ~3 ORDERS OF MAGNITUDE of peer-chosen acceleration, with `link_closed=false`
/// and nothing malformed on the wire. Since `MAX_STALLED_ABORT_CYCLES` is a WORK budget, that collapses
/// its ~32 h of reclaim slack into minutes and restores the round-1 eviction on the peer's schedule,
/// against a client that was keep-aliving throughout. (D3: an UNARCHIVED in-process observation on the
/// dev box, MAGNITUDE ONLY — no harness, environment or run artifact is named, because none was kept.
/// The argument needs only the direction and the order of magnitude, and BOTH survive the weaker label;
/// what is asserted below is the work count itself, which needs no figure at all.)
///
/// It also falsified the budget's own premise that "a work budget can delay reclamation and never
/// accelerate an eviction": true of the client duty alone, false for `service_cycle`, which is
/// `client + replication_cycle()`. **The quantity that cancelled was the peer's contribution.**
///
/// ANTI-FAKE, and the ordering of the two assertions is the whole design. Asserting only "work is 0"
/// would pass on a link that had silently failed closed — a dead link's polls are no-ops, so it reports
/// zero work for entirely the wrong reason. So the link is asserted OPEN and the acks asserted ACCEPTED
/// (`follower_durable` sits at the acked frontier) FIRST; only then does zero work mean what it says. The
/// positive control is the same rig's advancing ack, which MUST report work — without it this test would
/// pass on an `ack_poll` hard-wired to `0`, which would break the idle strategy in the other direction.
#[test]
fn a_peer_flooding_non_advancing_acks_reports_no_work_and_cannot_own_the_leaders_cycle_rate() {
    let commands = workload(WAITING_COMMANDS);

    let (client_end, node_client) = loopback_pair();
    let (node_follower, follower_end) = loopback_pair();

    let mut client = ClientWire::attach(client_end);
    client.preload_session(NODE_TOKEN, &commands);
    client.start();

    let mut leader = LeaderNode::new(
        node_client,
        node_follower,
        Log::with_capacity(LOG_CAPACITY),
        ConstantToken::new(NODE_TOKEN.to_vec()),
        FixedClock,
    );
    let mut follower = ScriptedFollower::join(follower_end);

    // Settle: the client's commands are appended and streamed, and the peer acks ONE real boundary so the
    // frontier it will then repeat is a legitimate, accepted one.
    for _ in 0..SETTLE_ITERS {
        leader.service_cycle();
        follower.pump();
        client.drain();
    }
    let boundary = WAITING_COMMANDS as u64 * COMMAND_FRAME_BYTES;
    assert_eq!(
        leader.append_position(),
        boundary,
        "the rig must have appended the whole workload before the flood, or the acks below are not at a \
         real frame boundary and would be refused for an unrelated reason"
    );

    // ── The POSITIVE CONTROL: an ADVANCING ack must report work. Without this arm, an `ack_poll` wired
    //    to always return 0 would satisfy the flood assertion below and quietly break the idle strategy.
    follower.ack(boundary);
    let mut advanced_work = 0usize;
    for _ in 0..SETTLE_ITERS {
        advanced_work += leader.service_cycle();
        follower.pump();
        client.drain();
        if leader.follower_durable() == boundary {
            break;
        }
    }
    assert_eq!(
        leader.follower_durable(),
        boundary,
        "the advancing ack must have been consumed and the frontier advanced — the control has to actually \
         happen before its work count means anything"
    );
    assert!(
        advanced_work > 0,
        "POSITIVE CONTROL: a REAL ack that advances the durable frontier is forward progress and MUST \
         report work. An `ack_poll` that never reports work would pass the flood assertion below while \
         parking a leader that has replication to do"
    );

    // ── QUIESCE before measuring. The advancing ack raised commit, so the client path still has applies
    //    and responses to do — and those are LEGITIMATE work that would land in the flood window and be
    //    misread as the peer's. (Measured: 16 work units leaked in this way before the window was
    //    purified, which is exactly the kind of contamination that makes a number mean the wrong thing.)
    for _ in 0..SETTLE_ITERS {
        leader.service_cycle();
        follower.pump();
        client.drain();
    }
    assert_eq!(
        client.responses.len(),
        WAITING_COMMANDS,
        "the client must be fully answered before the flood window opens, so the only work source left in \
         it is the peer"
    );
    assert_eq!(
        leader.service_cycle(),
        0,
        "and a quiesced cycle must report ZERO work — the window's baseline. Without this the flood \
         assertion could be satisfied (or broken) by client work that has nothing to do with the peer"
    );

    // ── The SUBJECT: a flood of repeats at the SAME frontier. Accepted, never advancing.
    for _ in 0..DUPLICATE_ACKS {
        follower.ack(boundary);
    }
    let mut flood_work = 0usize;
    for _ in 0..SETTLE_ITERS {
        flood_work += leader.service_cycle();
        follower.pump();
        client.drain();
    }

    assert!(
        !leader.follower_link_closed(),
        "the repeats must be ACCEPTED, not refused — a repeat is what a HEARTBEAT ack is, and L5.1 ships \
         them deliberately. If the link closed here this test would be measuring a rejection, and its zero \
         work count would mean nothing at all"
    );
    assert_eq!(
        leader.follower_durable(),
        boundary,
        "and the frontier must still sit exactly where it did: these acks advance nothing, which is the \
         entire premise"
    );
    assert_eq!(
        flood_work, 0,
        "★ FIND-4.6-9. ★ {DUPLICATE_ACKS} accepted-but-non-advancing acks reported {flood_work} work \
         across {SETTLE_ITERS} duty cycles. Work is FORWARD PROGRESS, not a frame handled: this count \
         feeds `idle.idle(work)`, so any non-zero value lets a peer reset the D13 backoff ladder every \
         cycle and own the leader's duty-cycle rate — observed at ~3 orders of magnitude, which collapses \
         the work budget's reclaim slack from hours to minutes and evicts a keep-aliving client on the \
         PEER's schedule. It is the same rule `IngressActivity::work_count` already applies to a \
         back-pressure ABORT"
    );
}
