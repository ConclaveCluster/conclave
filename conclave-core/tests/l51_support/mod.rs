//! Shared harness for the L5.1 LEADERSHIP-LIVENESS behavioural suite (SPEC §12 rung L5.1,
//! `deploy/l5/L5.1-LAYER-DESIGN.md`).
//!
//! Every proof drives the REAL `conclave_core` composition roots
//! ([`conclave_core::repl_node::LeaderNode`], [`conclave_core::replication::FollowerLink`],
//! [`conclave_core::replication::FollowerNode`]) over REAL loopback `TcpStream`s — the same socket surface
//! the bench `conclave-node` / `conclave-follower` children instantiate — and asserts ONLY on what an
//! outside observer sees.
//!
//! # ★ This module deliberately names NO new L5.1 symbol ★
//!
//! Load-bearing, and the same discipline `l5_support` carries: it lets the files that hold the RED-before-
//! implementation EXISTENCE PROOFS (`l51_progress_timeout.rs`, `l51_reanchor.rs`, `l51_measured_terms.rs`)
//! compile against the SHIPPED tree and fail on an ASSERTION rather than on `error[E0433]: failed to
//! resolve`. A test that fails to compile proves nothing about behaviour; a test that compiles and reports
//! *"the leader observed 0 quorum backtracks after 300 s of logical silence"* is an existence proof that the
//! progress timeout is not a re-description of what L5.0 already did. The files that DO need the new surface
//! (`l51_arrival_observation.rs`, `l51_heartbeat_arm.rs`, `l51_derivation.rs`) name it in their own headers;
//! the AUTHORITATIVE statement of the required surface is the header of `l51_arrival_observation.rs`.
//!
//! It re-exports the L5.0 harness as [`base`] rather than copying it, so a `ScriptedFollower` built here and
//! a `ScriptedFollower` used in a test file are the SAME type (two `#[path]` inclusions of one file inside
//! one test binary would be two incompatible types).
//!
//! # Timing discipline
//!
//! NO fixed `sleep` is used as synchronization anywhere. Wall-clock time is not an input to any assertion:
//! the leader's clock is the injected [`ManualClock`], whose reading the TEST sets, and every wait is a
//! bounded iteration count over single-threaded duty cycles (a livelock is then a LOUD failure, never a
//! flake) or a bounded condition wait on a real socket observable.

#![allow(dead_code)]

use std::io::{ErrorKind, Read, Write};
use std::net::TcpStream;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

use conclave_core::clock::Clock;
use conclave_core::log::Log;
use conclave_core::repl_node::LeaderNode;
use conclave_core::replication::{FollowerLink, REPL_ACK_FRAME_LEN};
use conclave_core::session::ConstantToken;

#[path = "../l5_support/mod.rs"]
pub mod base;

use base::{ClientWire, LOG_CAPACITY, NODE_TOKEN, ScriptedFollower, WIRE_DEADLINE, loopback_pair};

// ─── the schedule constants, DERIVED from the terms SPEC §10 records as MEASURED ────────────────────────

/// A control frame (`REPL_JOIN` / `REPL_ACK`) is 24 bytes — the header plus `{term, position}`. Taken from
/// the production constant so the two can never diverge.
pub const CONTROL_FRAME_BYTES: usize = REPL_ACK_FRAME_LEN;

/// The CLIENT session's idle timeout in every rig here: 24 hours of LOGICAL time. These tests advance the
/// injected clock by hundreds of seconds to reach a per-link progress timeout, and a client that fell out
/// of its own D14 session timeout mid-arm would end the arm for an unrelated reason. It is set far above
/// every logical span this suite ever advances, so the client's liveness duty is provably out of the way —
/// which is what makes an observed close attributable to the LINK duty under test.
pub const SESSION_TIMEOUT: Duration = Duration::from_secs(24 * 3600);

/// ★ THE HEARTBEAT STEP — DERIVED, NOT CHOSEN. ★ The logical span the clock advances between two scripted
/// heartbeats in the "a live-but-throttled member STAYS in the bag" arm.
///
/// THE DERIVATION: SPEC §10 records the TCP retransmit floor as **MEASURED at 213–215 ms**, and binds the
/// design with *"a progress timeout `T` below ~214 ms manufactures the failures it detects"*. So every
/// ADMISSIBLE `T` is strictly above 214 ms. 100 ms is below that floor, hence strictly below every
/// admissible `T`, hence a peer heartbeating on this step can never be "too slow" for ANY timeout the
/// slice may legitimately ratify. That is what keeps the negative arm from silently becoming a test of the
/// particular number the implementer picked: it is bound to the MEASURED floor, not to `T`.
pub const HEARTBEAT_STEP: Duration = Duration::from_millis(100);

/// Duty cycles driven per [`HEARTBEAT_STEP`]. Chosen against the DETECTOR's own granularity rather than
/// against wall-clock: the leader samples its real clock once per
/// [`conclave_core::liveness::CLOCK_REFRESH_CYCLES`] = 1024 duty cycles, so 64 cycles/step means one clock
/// sample per 16 steps — the leader's view of time therefore advances in **1.6 s** logical jumps. That
/// window has to stay comfortably below any admissible `T` (the consult's opening `T ≈ 5 s`), or the
/// detector's own coarseness, rather than the peer's silence, would be what fires the timeout.
pub const CYCLES_PER_STEP: usize = 64;

/// How many [`HEARTBEAT_STEP`]s a silence/heartbeat arm runs for: 3 000 x 100 ms = **300 s of LOGICAL
/// time**, over 192 000 duty cycles.
///
/// ★ THE HONEST BOUND THIS SETS, STATED SO NOBODY WIDENS IT SILENTLY. ★ The positive arm proves exclusion
/// for any ratified `T < 300 s`. A `T` above that REDs here — and that is a FINDING to raise, not a number
/// to widen: a container liveness detector whose progress timeout exceeds five minutes has abandoned the
/// rolling-restart / reschedule / drain transients (measured at 50–89 ms under a CFS quota, 167–224 ms
/// under gVisor) that the whole rung exists to survive.
pub const SILENCE_STEPS: usize = 3_000;

/// [`HEARTBEAT_STEP`]s run AFTER a leader recovers from a freeze, in the AC4 arms: 200 x 100 ms = 20 s of
/// logical time over 12 800 duty cycles, i.e. **12 full clock-refresh windows**. Long enough that the
/// leader cannot avoid sampling its (leapt) real clock several times and acting on it — which is the whole
/// event under test — and short enough to stay fast.
pub const RESUME_STEPS: usize = 200;

/// The LOGICAL span a leader is held off-CPU for in the AC4 re-anchor arms: 30 minutes, in ONE leap. It is
/// deliberately enormous relative to any admissible `T`, because the re-anchor rule must hold for an
/// UNBOUNDED node freeze (a SIGSTOP, a VM pause / live migration, a `cgroup.freeze` checkpoint-restore,
/// extreme vCPU steal) — a rule that only survives short freezes is not the v1.17 rule.
pub const LEADER_FREEZE: Duration = Duration::from_secs(1800);

/// Bound on every deterministic drive loop here. A valid stream converges in a handful of iterations; the
/// bound exists ONLY so a stalled or livelocked implementation is a LOUD failure rather than a hung suite.
pub const MAX_DRIVE_ITERS: usize = 200_000;

/// How many cycles an "and it STAYS that way" assertion drives after reaching its observation. Large enough
/// that an implementation which merely acts LATE (rather than not at all) is caught, small enough to stay
/// fast. Chosen against the drive loop's shape, never against wall-clock.
pub const SETTLE_ITERS: usize = 20_000;

// ─── the injected clock: settable AND read-counting (one type, two jobs) ────────────────────────────────

/// The shared state behind a [`ManualClock`].
struct ManualClockState {
    /// The monotonic LOGICAL reading the clock reports, in nanoseconds. Only the test moves it.
    nanos: AtomicU64,
    /// How many times the node under test has READ this clock — the structural observable behind the
    /// "no clock read on the measured path" oracles, and the POSITIVE CONTROL that proves the clock is
    /// wired into the duty loop at all (RC8: a null from a probe that never produced a positive is the
    /// probe's silence, not a fact).
    reads: AtomicU64,
}

/// A settable, read-counting monotonic clock. The test owns the reading, so no wall-clock enters any
/// assertion and a 30-minute freeze costs no wall-clock time; cloning shares ONE state, so the test keeps a
/// handle while the node under test owns the other.
///
/// It is a plain impl of the PUBLIC [`Clock`] trait — no test-only production seam.
#[derive(Clone)]
pub struct ManualClock {
    state: Arc<ManualClockState>,
}

impl Default for ManualClock {
    fn default() -> ManualClock {
        ManualClock::new()
    }
}

impl ManualClock {
    /// A clock reading 0, with no reads recorded.
    pub fn new() -> ManualClock {
        ManualClock {
            state: Arc::new(ManualClockState {
                nanos: AtomicU64::new(0),
                reads: AtomicU64::new(0),
            }),
        }
    }

    /// The current LOGICAL reading, without counting a read (the TEST's own view; only the node under test
    /// goes through [`Clock::now_nanos`]).
    pub fn nanos(&self) -> u64 {
        self.state.nanos.load(Ordering::Acquire)
    }

    /// Advance the logical reading by `by`. A monotonic clock never runs backwards, so this only ever adds.
    pub fn advance(&self, by: Duration) {
        let delta = by.as_nanos() as u64;
        self.state.nanos.fetch_add(delta, Ordering::AcqRel);
    }

    /// How many times the node under test has read this clock.
    pub fn reads(&self) -> u64 {
        self.state.reads.load(Ordering::Acquire)
    }
}

impl Clock for ManualClock {
    fn now_nanos(&self) -> u64 {
        self.state.reads.fetch_add(1, Ordering::AcqRel);
        self.state.nanos.load(Ordering::Acquire)
    }
}

// ─── a raw wire peer: full control over the BYTES, in either direction ──────────────────────────────────

/// One end of a replication connection driven as RAW BYTES, with no production state machine behind it.
///
/// It plays BOTH roles the suite needs, because the D20 wire is direction-split over one socket:
///  * as the **follower** end (`l51_arrival_observation.rs`) it WRITES control frames — including halves of
///    a frame, which no `ScriptedFollower` and no honest `FollowerNode` can be made to emit — and drains
///    the leader's log stream;
///  * as the **leader** end (`l51_heartbeat_arm.rs`) it WRITES raw log bytes and READS the follower's
///    control frames, so the test can see exactly WHICH boundary the follower acked and WHEN.
///
/// Both directions go through the PRODUCTION codec (`encode_repl_join` / `encode_repl_ack` /
/// `decode_repl_ack`) at the call sites — rule 3: the REAL producer's bytes reach the REAL consumer.
pub struct RawPeer {
    stream: TcpStream,
    /// Total bytes read off this socket that were NOT consumed as control frames (the log stream, when
    /// this peer is the follower end).
    received: u64,
    /// Accumulates a partially-read inbound control frame across reads.
    control: Vec<u8>,
    /// Every COMPLETE 24-byte control frame read, in wire order.
    frames: Vec<[u8; CONTROL_FRAME_BYTES]>,
}

impl RawPeer {
    /// Attach to one end of a connected loopback pair (non-blocking + `TCP_NODELAY`, matching a real peer).
    pub fn attach(stream: TcpStream) -> RawPeer {
        stream.set_nodelay(true).expect("raw peer set_nodelay");
        stream.set_nonblocking(true).expect("raw peer non-blocking");
        RawPeer {
            stream,
            received: 0,
            control: Vec::new(),
            frames: Vec::new(),
        }
    }

    /// Write `bytes` VERBATIM, retrying against a bounded condition wait if the socket back-pressures.
    /// Never a fixed sleep, and a peer that has stopped reading entirely is a LOUD failure rather than a
    /// hang.
    pub fn send(&mut self, bytes: &[u8]) {
        let deadline = Instant::now() + WIRE_DEADLINE;
        let mut written = 0usize;
        while written < bytes.len() {
            match self.stream.write(&bytes[written..]) {
                Ok(0) => panic!("the peer closed the connection mid-write"),
                Ok(count) => written += count,
                Err(ref error) if error.kind() == ErrorKind::WouldBlock => {
                    assert!(
                        Instant::now() < deadline,
                        "the peer accepted no bytes within {WIRE_DEADLINE:?} — it has stopped consuming \
                         this direction of the connection entirely"
                    );
                }
                Err(error) => panic!("raw peer write failed: {error}"),
            }
        }
    }

    /// Drain whatever the peer has sent, counting it as raw stream BYTES (the follower-end role: the
    /// leader->follower direction carries only log bytes, so nothing is framed here).
    pub fn pump(&mut self) {
        let mut scratch = [0u8; 16384];
        loop {
            match self.stream.read(&mut scratch) {
                Ok(0) => return,
                Ok(count) => self.received += count as u64,
                Err(ref error) if error.kind() == ErrorKind::WouldBlock => return,
                Err(_) => return,
            }
        }
    }

    /// Drain whatever the peer has sent as CONTROL FRAMES (the leader-end role: the follower->leader
    /// direction carries only 24-byte control frames), appending every COMPLETE frame to [`frames`].
    pub fn poll_control(&mut self) {
        let mut scratch = [0u8; 16384];
        loop {
            match self.stream.read(&mut scratch) {
                Ok(0) => break,
                Ok(count) => self.control.extend_from_slice(&scratch[..count]),
                Err(ref error) if error.kind() == ErrorKind::WouldBlock => break,
                Err(_) => break,
            }
        }
        while self.control.len() >= CONTROL_FRAME_BYTES {
            let mut frame = [0u8; CONTROL_FRAME_BYTES];
            frame.copy_from_slice(&self.control[..CONTROL_FRAME_BYTES]);
            self.frames.push(frame);
            self.control.drain(..CONTROL_FRAME_BYTES);
        }
    }

    /// Every complete control frame read so far, in wire order.
    pub fn frames(&self) -> &[[u8; CONTROL_FRAME_BYTES]] {
        &self.frames
    }

    /// Total raw stream bytes drained by [`pump`](RawPeer::pump).
    pub fn received(&self) -> u64 {
        self.received
    }
}

// ─── the live leader rig: a real LeaderNode on a manual clock, single-thread driven ─────────────────────

/// A real [`LeaderNode`] over real loopback sockets, with a raw [`ClientWire`] and one or more
/// [`ScriptedFollower`]s, driven ONE duty cycle at a time by the test so "the leader is off-CPU" is
/// modelled by simply not calling `service_cycle` — no thread, no gate, no sleep.
pub struct LiveLeaderRig {
    /// The production leader composition under test.
    pub leader: LeaderNode<ConstantToken, ManualClock>,
    /// The raw client end — the observer every client-visible assertion goes through.
    pub client: ClientWire,
    /// The scripted follower peers, in the order their links were configured.
    pub followers: Vec<ScriptedFollower>,
    /// The injected clock, shared with the leader.
    pub clock: ManualClock,
}

impl LiveLeaderRig {
    /// Assemble a TWO-member cluster (leader + one follower, so `k = 2`), pre-loading `commands` on the
    /// client and JOINing the follower at `{0, 0}`.
    pub fn two_member(commands: &[[u8; 16]]) -> LiveLeaderRig {
        let (client_end, node_client) = loopback_pair();
        let (node_follower, follower_end) = loopback_pair();

        let mut client = ClientWire::attach(client_end);
        client.preload_session(NODE_TOKEN, commands);
        client.start();

        let clock = ManualClock::new();
        let leader = LeaderNode::new(
            node_client,
            node_follower,
            Log::with_capacity(LOG_CAPACITY),
            ConstantToken::new(NODE_TOKEN.to_vec()),
            clock.clone(),
        )
        .with_timeout(SESSION_TIMEOUT);

        LiveLeaderRig {
            leader,
            client,
            followers: vec![ScriptedFollower::join(follower_end)],
            clock,
        }
    }

    /// Assemble a THREE-member cluster (leader + two followers, so `k = quorum_threshold(3) = 2`), through
    /// the general `with_links` composition root, pre-loading `commands` and JOINing both followers at
    /// `{0, 0}`.
    ///
    /// This is the configuration in which the rung's stated hazard actually bites: at n >= 3, excluding a
    /// merely-throttled member is a SELF-INFLICTED MAJORITY LOSS, because the surviving membership drops
    /// below `k` and the monotone watermark can never rise again.
    pub fn three_member(commands: &[[u8; 16]]) -> LiveLeaderRig {
        let (client_end, node_client) = loopback_pair();
        let (node_first, first_end) = loopback_pair();
        let (node_second, second_end) = loopback_pair();

        let mut client = ClientWire::attach(client_end);
        client.preload_session(NODE_TOKEN, commands);
        client.start();

        let clock = ManualClock::new();
        let leader = LeaderNode::with_links(
            node_client,
            vec![FollowerLink::new(node_first), FollowerLink::new(node_second)],
            Log::with_capacity(LOG_CAPACITY),
            ConstantToken::new(NODE_TOKEN.to_vec()),
            clock.clone(),
        )
        .with_timeout(SESSION_TIMEOUT);

        LiveLeaderRig {
            leader,
            client,
            followers: vec![ScriptedFollower::join(first_end), ScriptedFollower::join(second_end)],
            clock,
        }
    }

    /// ONE duty cycle of the whole rig: the leader's composed `service_cycle`, every follower's stream
    /// drain, and the client's frame drain.
    pub fn cycle(&mut self) {
        self.leader.service_cycle();
        for follower in self.followers.iter_mut() {
            follower.pump();
        }
        self.client.drain();
    }

    /// ONE duty cycle in which follower 0 also behaves like an HONEST peer: it acks the largest complete
    /// frame boundary it has received, whenever that advances. This is the cadence a real `FollowerNode`
    /// produces (ack on advance, on a boundary), so a rig driven this way is a cluster in NORMAL,
    /// committing operation rather than one in a stall.
    pub fn honest_cycle(&mut self) {
        self.cycle();
        self.followers[0].ack_received_boundary();
    }

    /// Drive at most `max_iters` cycles, stopping as soon as `done` holds. Returns whether it held. This
    /// is the bounded CONDITION WAIT the whole suite uses instead of a fixed cycle count: loopback
    /// delivery is not instant, so "the peer wrote a frame, drive 4 cycles, assert" is a flake generator.
    pub fn drive_until(&mut self, max_iters: usize, done: impl Fn(&LiveLeaderRig) -> bool) -> bool {
        for _ in 0..max_iters {
            self.cycle();
            if done(self) {
                return true;
            }
        }
        false
    }

    /// Drive exactly `iters` cycles unconditionally (the "and it STAYS that way" settle).
    pub fn settle(&mut self, iters: usize) {
        for _ in 0..iters {
            self.cycle();
        }
    }

    /// Re-send follower `index`'s LATEST acked boundary — a HEARTBEAT ack by the L5.1 definition: a control
    /// frame that arrives and advances nothing. Since L5.0's security fix `ack_poll` reports work `0` for
    /// exactly this frame, which is the rule-5 collapse the rung exists to repair.
    pub fn heartbeat(&mut self, index: usize) {
        let position = self.followers[index].last_acked();
        self.followers[index].ack(position);
    }

    /// Run `steps` of the shared silence/heartbeat schedule: each step drives [`CYCLES_PER_STEP`] duty
    /// cycles, advances the logical clock by [`HEARTBEAT_STEP`], and — iff `heartbeating` — re-sends
    /// follower 0's latest boundary at the top of the step.
    ///
    /// ★ THE ONE-VARIABLE DIFFERENTIAL. ★ Paired arms call this with `heartbeating` true and false and
    /// change NOTHING else: same cluster, same workload, same total logical span, same cycle count, same
    /// open socket. So a difference in the outcome is attributable to exactly one fact — whether control
    /// frames ARRIVED — which is the fact L5.0's `advanced as usize` work count can no longer report.
    pub fn run_schedule(&mut self, steps: usize, heartbeating: bool) {
        for _ in 0..steps {
            if heartbeating {
                self.heartbeat(0);
            }
            self.clock.advance(HEARTBEAT_STEP);
            self.settle(CYCLES_PER_STEP);
        }
    }

    /// The full-length [`SILENCE_STEPS`] schedule (300 s of logical time over 192 000 duty cycles).
    pub fn run_silence_schedule(&mut self, heartbeating: bool) {
        self.run_schedule(SILENCE_STEPS, heartbeating);
    }
}
