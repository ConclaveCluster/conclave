#![cfg(unix)]
//! L4.1b **AC1–AC4** — the DEBT-16 decoupled `offer`/`poll_completions` rig: the END-boundary completion
//! rule, coordinated-omission correctness with >1 sample in flight, the never-binding pending FIFO, and
//! the drain semantics (`deploy/l4/L4.1b-RIG-DESIGN.md` §3, §F3, §6 AC1–AC4).
//!
//! This is the Step-2 suite for the piece that shapes the API, so it is written FIRST (design §7 step 1).
//! Every assertion is on an OUTSIDE-OBSERVABLE of the engine: the [`RateRun`] verdict, the recorded tail
//! summary (`point.n` / `point.min` / `point.max`), the `RUN VALID` / `RUN INVALID` machine LINE, the
//! artifact curve, and — for the real probe — the bytes that crossed a real socket. No internal field of
//! the engine or the FIFO is inspected.
//!
//! # The contract these tests IMPOSE on the implementer (Step 3 conforms to it)
//!
//! A new module `conclave_bench::pipelined`, sitting BESIDE `harness` and NOT modifying it (every
//! committed baseline was recorded through `harness::run_probe` and must stay byte-identically
//! reproducible — design §3). It REUSES the existing verdict vocabulary and artifact schema, so the
//! machine lines and the JSON a pipelined sweep emits are the ones the gate already consumes (the
//! `RUN VALID` line byte-identical; a `RUN INVALID` line can carry ADDITIVE `drain=`/`pending=` tokens
//! the blocking engine never emits, which every existing consumer ignores):
//!
//! ```ignore
//! pub trait PipelinedProbe {
//!     fn metric(&self) -> &str;
//!     /// Offer one sample; returns the frame END boundary that completes it — the POST-append
//!     /// `log.append_position()`, NEVER the START position `Log::append` returns (design §2/C2).
//!     fn offer(&mut self) -> Result<Position, ProbeError>;
//!     /// Pump the SUT's duties (replicate + ack) and return the CURRENT acked frontier (monotonic).
//!     /// Both the gap-filler and the completion source (Aeron INVOKER mode).
//!     fn poll_completions(&mut self) -> Result<Position, ProbeError>;
//! }
//!
//! #[derive(Debug, Clone, Copy, PartialEq, Eq)]
//! pub struct DrainPolicy { pub stall_deadline: Duration, pub absolute_cap: Duration }
//! pub const DEFAULT_DRAIN_POLICY: DrainPolicy =
//!     DrainPolicy { stall_deadline: Duration::from_secs(5), absolute_cap: Duration::from_secs(60) };
//!
//! pub fn measure_rate_pipelined(
//!     probe: &mut impl PipelinedProbe, rate_ops_per_sec: u64, n: u64, warmup: u64, drain: DrainPolicy,
//! ) -> harness::RateRun;
//!
//! /// The SWEEP entry point `floor --probe repl` calls; uses `DEFAULT_DRAIN_POLICY` and the existing
//! /// `harness::samples_for_rate` per-rate ceiling (DEBT-4), and emits the SAME `RunArtifact` +
//! /// `RUN VALID/INVALID` lines as `harness::run_probe`.
//! pub fn run_pipelined_probe(
//!     probe: &mut impl PipelinedProbe, rates: &[u64], n_ceiling: u64, warmup: u64, provenance: Provenance,
//! ) -> (RunArtifact, Vec<String>);
//! ```
//!
//! The `DrainPolicy` PARAMETER is not a test seam: it is what lets the AC4 pair prove the stall deadline
//! and the absolute cap are TWO INDEPENDENT deadlines in bounded time. The ratified 5 s / 60 s values stay
//! the production defaults, and [`the_sweep_entry_point_uses_the_ratified_default_drain_policy`] pins
//! that the sweep path really uses them. Stated precisely: it DOES read the consts (correctly — that is
//! what binds the ratified value), and it adds a behavioural bracket around the observed elapsed time.
//! The bracket is coarse by construction — it separates "the ratified ~5 s stall deadline" from "no
//! deadline at all" or "a 60 s cap used as the stall bound", NOT 5 s from 6 s. Calling it purely
//! behavioural over-stated it.
//!
//! # The anti-fake axes
//!
//!  1. **AC1 / C2 — the END-boundary keying is proven against the REAL probe, on a REAL socket.** The
//!     off-by-one lives in `ReplAckProbe::offer`, not in the engine (both keyings use the predicate
//!     `key <= A`), so a scripted probe could never catch it. These tests drive the production
//!     `ReplAckProbe` against a SCRIPTED FOLLOWER that acks EXACTLY one chosen frontier — so the naive
//!     `Log::append`-return keying makes the last frame count complete while it is un-acked, and the
//!     zero-loss oracle turns from RED to green. Both directions are asserted in ONE test (differential).
//!  2. **AC2 — the CO correction is proven by a JITTER-MONOTONE tail bound, not a statistic.** One
//!     frontier advance completing the whole range gives latencies that differ by EXACTLY the schedule
//!     spacing, so `max - min` is a large constant a "measure from the ack instant" engine cannot fake;
//!     a deliberately BACKLOGGED offer path then separates "own INTENDED time" from "own SEND time" by an
//!     order of magnitude. Host load only INFLATES both bounds, so neither can flake low.
//!  3. **AC3 — the cap is proven un-bindable by the observable verdict**, never by reading a FIFO field.
//!  4. **AC4 — the two deadlines are proven SEPARATELY, each by a run the OTHER deadline cannot end.**
//!
//! This file was written INTENDED-RED, before `conclave_bench::pipelined` and
//! `conclave_bench::probes::repl` existed. Both SHIPPED with L4.1b Commit A, so it is green by
//! construction now; the note is kept in the past tense because the red-first provenance is what makes
//! these assertions a contract rather than a description of whatever the code happened to do.

use std::io::{Read, Write};
use std::net::{SocketAddr, TcpListener};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use conclave_bench::drift::Provenance;
use conclave_bench::harness::{InvalidReason, ProbeError, Validity};
use conclave_bench::pipelined::{
    DEFAULT_DRAIN_POLICY, DrainPolicy, PipelinedProbe, measure_rate_pipelined, run_pipelined_probe,
};
use conclave_bench::probes::repl::{REPL_ACK_LOOPBACK_METRIC, ReplAckProbe, render_capacity_preamble};
use conclave_bench::probes::tcp::{ImdsField, VenueIdentity, identity_preamble_line};
use conclave_core::log::Position;
use conclave_core::replication::{encode_repl_ack, encode_repl_join};

/// One appended sample is a DATA frame carrying a 16-byte command record: the 8-byte L1 header + 16 =
/// 24 bytes, already 8-aligned (`frame.rs` / `log.rs`). This is the SAME per-sample append size the
/// session probe's `session_log_capacity_for_sweep` sizes its child log with, and the number
/// `repl_log_capacity_for_sweep` (AC6) must agree with — so it is pinned as a literal here rather than
/// read back from the code it is pinning.
const FRAME_BYTES: u64 = 24;

/// A generous loopback log/region capacity for these tests (a few hundred frames at most).
const CAPACITY_BYTES: usize = 1 << 20;

/// How long the real probe waits for the scripted follower's listener. Generous — the listener is bound
/// BEFORE the connect, so this only bounds a genuinely broken rendezvous, never a hang.
const CONNECT_TIMEOUT: Duration = Duration::from_secs(5);

/// Bound on every `poll_completions` condition wait: a deadline, never a fixed sleep. A valid stream
/// converges over loopback in microseconds; this only turns a BUG into a loud failure.
const PUMP_DEADLINE: Duration = Duration::from_secs(10);

/// A short drain policy for the fast AC1/AC2/AC3 arms: the STALL deadline is what ends a genuinely
/// un-drainable run, and 300 ms is orders of magnitude above a loopback ack. The absolute cap is left
/// huge so it can never be the thing that fired (the AC4 pair pins the two deadlines separately).
const SHORT_DRAIN: DrainPolicy = DrainPolicy {
    stall_deadline: Duration::from_millis(300),
    absolute_cap: Duration::from_secs(120),
};

/// The scripted probe's metric id — a TEST id that is deliberately none of the committed/derived metric
/// names, so a scripted artifact can never be mistaken for a measurement of anything.
const SCRIPTED_METRIC: &str = "l41b-scripted-rig-rt";

// ─── the scripted BOX-B follower: a real socket peer whose acked frontier the test chooses exactly ──────

/// This end's identity for a LOOPBACK venue: no cross-node identity BY CONSTRUCTION (never a failed
/// read — those are different facts, `tcp.rs` `ImdsField`).
fn loopback_identity() -> VenueIdentity {
    VenueIdentity {
        instance_id: ImdsField::AbsentByConstruction,
        az: ImdsField::AbsentByConstruction,
    }
}

/// Spawn the test's stand-in for BOX B: it binds loopback, accepts the rig's connection, writes the
/// bench-layer preamble with the REAL producers (`identity_preamble_line` + `render_capacity_preamble` —
/// rule 3, never a hand-written mirror), sends the REAL `REPL_JOIN {0,0}` handshake, then reads the
/// leader's log bytes and writes EXACTLY ONE `REPL_ACK` at the chosen `ack_at` frontier and never
/// another. Returns the listener address and a handle yielding the total bytes it received.
///
/// This is what makes the AC1 keying assertion EXACT rather than statistical: a real `FollowerNode`
/// would ack everything, so the one frontier that separates the two keyings could never be observed.
fn spawn_scripted_follower(announced_capacity: usize, ack_at: Position) -> (SocketAddr, JoinHandle<u64>) {
    let listener = TcpListener::bind("127.0.0.1:0").expect("the scripted follower must bind loopback");
    let addr = listener
        .local_addr()
        .expect("the scripted follower must report its address");
    let handle = std::thread::spawn(move || {
        let (mut stream, _peer) = listener
            .accept()
            .expect("the rig must connect to the scripted follower");
        stream
            .write_all(identity_preamble_line(&loopback_identity()).as_bytes())
            .expect("the identity preamble must be writable");
        stream
            .write_all(render_capacity_preamble(announced_capacity).as_bytes())
            .expect("the capacity preamble must be writable");
        stream
            .write_all(&encode_repl_join(0, 0))
            .expect("the REPL_JOIN handshake must be writable");

        let mut received: u64 = 0;
        let mut acked = false;
        let mut buf = [0u8; 8192];
        loop {
            match stream.read(&mut buf) {
                Ok(0) => return received,
                Ok(read) => received += read as u64,
                Err(_) => return received,
            }
            if !acked && received >= ack_at && stream.write_all(&encode_repl_ack(0, ack_at)).is_ok() {
                acked = true;
            }
        }
    });
    (addr, handle)
}

/// Pump `poll_completions` until the observed acked frontier satisfies `reached`, or the deadline
/// expires. A deterministic CONDITION WAIT with an explicit deadline — never a fixed sleep. Returns the
/// last observed frontier.
fn pump_until(probe: &mut ReplAckProbe, reached: impl Fn(Position) -> bool) -> Position {
    let deadline = Instant::now() + PUMP_DEADLINE;
    loop {
        let frontier = probe.poll_completions().expect("the rig must pump without error");
        if reached(frontier) {
            return frontier;
        }
        assert!(
            Instant::now() < deadline,
            "the acked frontier never reached the awaited boundary within {PUMP_DEADLINE:?} (last \
             observed {frontier}) — the leader is not streaming, or the ack is not being consumed"
        );
    }
}

// ─── AC1 — the END-boundary completion rule (design §2/C2, the VERIFIED off-by-one) ──────────────────────

/// PROVES (**AC1**, the key half of C2): the REAL `ReplAckProbe::offer` keys each sample on the frame's
/// END boundary (the post-append `log.append_position()`), never on the START position `Log::append`
/// returns — and the key is on the same scale as the boundary a real follower acks over a real socket.
///
/// ANTI-FAKE: under the naive `append()`-return keying the FIRST sample's key is `0` and the second's is
/// `24`, so `k1 > 0` alone reds; and with the scripted follower acking EXACTLY the end of frame 1, the
/// naive second key `24` would satisfy `k2 <= frontier` — the assertion demands the opposite. Both
/// checks are expressed against the OBSERVED wire frontier, so neither can be satisfied by a probe that
/// returns a plausible constant. The follower's received-byte count closes the loop: the keys are the
/// boundaries of bytes that genuinely crossed a socket into another thread's buffer.
#[test]
fn the_offer_key_is_the_frame_end_boundary_never_the_append_start() {
    let (addr, follower) = spawn_scripted_follower(CAPACITY_BYTES, FRAME_BYTES);
    let mut probe = ReplAckProbe::connect_to_peer(addr, CAPACITY_BYTES, CONNECT_TIMEOUT)
        .expect("the rig must connect to the scripted follower and consume its preamble");

    let k1 = probe.offer().expect("the first offer must append");
    let k2 = probe.offer().expect("the second offer must append");

    assert!(
        k1 > 0,
        "the FIRST sample's completion key must be the frame's END boundary ({FRAME_BYTES}), not the \
         START position `Log::append` returns (0). A zero key is the design §2/C2 off-by-one verbatim: \
         every sample would count complete one frame early, and at the drain the LAST append would count \
         complete while its frame was un-acked — greening a lost tail frame"
    );
    assert_eq!(
        k1, FRAME_BYTES,
        "one offered sample is one 24-byte DATA frame (8-byte header + 16-byte command record), so the \
         first key is exactly the frame END. This is the same per-sample append size `repl_log_capacity_\
         for_sweep` must size the follower region with (AC6)"
    );
    assert_eq!(
        k2,
        2 * FRAME_BYTES,
        "consecutive samples are uniform frames, so the second key is the second frame's END"
    );

    // The scripted follower acks EXACTLY the end of frame 1 — the one frontier that separates the two
    // keyings, since it is simultaneously the START of frame 2.
    let frontier = pump_until(&mut probe, |acked| acked >= FRAME_BYTES);
    assert_eq!(
        frontier, FRAME_BYTES,
        "the rig must report the follower's acked frontier verbatim (the decoded REPL_ACK position)"
    );
    assert!(
        k1 <= frontier,
        "frame 1 is WHOLLY acked at this frontier, so its sample completes: {k1} <= {frontier}"
    );
    assert!(
        k2 > frontier,
        "frame 2 covers NO acked byte at this frontier, so its sample must NOT complete — but the naive \
         START keying would key it at {frontier}, satisfying `key <= frontier` and completing a sample \
         whose frame the follower has not applied (design claim 2)"
    );

    drop(probe); // closes the connection so the scripted follower reads EOF and returns
    let received = follower.join().expect("the scripted follower thread must not panic");
    assert!(
        received >= 2 * FRAME_BYTES,
        "the leader must have STREAMED both frames over the real socket (received {received} bytes) — \
         the keys are boundaries of bytes that genuinely crossed the wire, not local arithmetic"
    );
}

/// PROVES (**AC1**, the bite of C2 — the load-bearing test of this file): a run whose FINAL frame is
/// never acked is `RUN INVALID reason=LostSample`, while the SAME rig acked to the final frame's END is
/// not — the zero-loss oracle the D17 saturation characterization rests on.
///
/// ANTI-FAKE: this is a DIFFERENTIAL over one variable — the scripted follower's single ack position.
/// Arm 1 acks the START of the last frame; under the correct END keying the last sample can never
/// complete (LostSample, and EXACTLY one sample lost), while under the naive START keying its key EQUALS
/// that ack and it completes, flipping the verdict to a pass. Arm 2 acks the last frame's END and must
/// NOT be a lost sample, so a rig that simply always reports LostSample fails too. Neither arm asserts
/// sustain, so host load cannot flip either.
#[test]
fn an_unacked_final_frame_is_a_lost_sample_and_the_same_rig_fully_acked_is_not() {
    const N: u64 = 8;
    const RATE: u64 = 1_000;
    let total = N * FRAME_BYTES;

    // ARM 1 — the follower acks the START of the last frame (= the END of the second-to-last).
    let (addr, follower) = spawn_scripted_follower(CAPACITY_BYTES, total - FRAME_BYTES);
    let mut probe = ReplAckProbe::connect_to_peer(addr, CAPACITY_BYTES, CONNECT_TIMEOUT)
        .expect("the rig must connect to the scripted follower");
    let run = measure_rate_pipelined(&mut probe, RATE, N, 0, SHORT_DRAIN);
    drop(probe);
    let _ = follower.join().expect("the scripted follower thread must not panic");

    assert_eq!(
        run.verdict,
        Validity::Invalid(InvalidReason::LostSample),
        "the final frame was never acked, so its sample never completed: the rate must be RUN INVALID \
         reason=LostSample. A pass here means the sample was keyed on `Log::append`'s START return, whose \
         value EQUALS this ack position — the design §2/C2 off-by-one, which would green a lost tail frame"
    );
    assert_eq!(
        run.point.n,
        N - 1,
        "EXACTLY the un-acked final sample is missing from the histogram: {} of {N} were recorded",
        N - 1
    );

    // ARM 2 — the DIFFERENTIAL CONTROL: the same rig, acked to the final frame's END.
    let (addr, follower) = spawn_scripted_follower(CAPACITY_BYTES, total);
    let mut probe = ReplAckProbe::connect_to_peer(addr, CAPACITY_BYTES, CONNECT_TIMEOUT)
        .expect("the rig must connect to the scripted follower");
    let run = measure_rate_pipelined(&mut probe, RATE, N, 0, SHORT_DRAIN);
    drop(probe);
    let _ = follower.join().expect("the scripted follower thread must not panic");

    assert_ne!(
        run.verdict,
        Validity::Invalid(InvalidReason::LostSample),
        "every offered sample WAS acked, so nothing was lost — a rig that reports LostSample here would \
         make arm 1 vacuous (a verdict that fires unconditionally proves nothing)"
    );
    assert_eq!(
        run.point.n, N,
        "every offered sample must be recorded when the whole stream is acked"
    );
}

// ─── the scripted engine probe: a deterministic, injected frontier source (design §6 AC2) ────────────────

/// How the scripted probe publishes its acked frontier. Each variant is a deterministic INJECTED
/// frontier source, so the CO/FIFO/drain assertions below are exact rather than statistical.
#[derive(Clone, Copy)]
enum Frontier {
    /// Publish nothing until every one of `n` samples has been offered, then publish the WHOLE stream in
    /// ONE advance — the pipelined "one ack covers a range" shape.
    WithholdUntilAllOffered { n: u64 },
    /// Publish the END boundary of every sample offered so far (a follower keeping up).
    FollowEveryOffer,
    /// Never publish anything — a frozen frontier (a dead or wedged follower).
    Frozen,
    /// Publish ONE more frame every `step`, up to `n` frames — a SLOW but genuinely PROGRESSING follower.
    OneFramePer { step: Duration, n: u64 },
}

/// A `PipelinedProbe` whose frontier is scripted and whose per-offer cost is injectable — the
/// deterministic instrument the ENGINE's own properties (CO correction, FIFO capacity, drain) are proven
/// against. It touches no socket and no log: it exists to make the engine's behaviour the only variable.
struct ScriptedProbe {
    frontier: Frontier,
    /// Samples offered so far.
    offers: u64,
    /// The last frontier published (monotonic, like a real acked position).
    published: Position,
    /// How many times the published frontier ADVANCED — the "one ack completed the whole range" witness.
    advances: u64,
    /// The largest number of samples ever simultaneously un-completed (the FIFO's real occupancy).
    max_in_flight: u64,
    /// Deliberate per-offer cost, used to BACKLOG the pacer for the coordinated-omission proof. A
    /// busy-spin, so it is MEASURED probe work, never a synchronization sleep.
    offer_cost: Duration,
    /// When the first sample was offered — the origin of `OneFramePer`'s schedule.
    started: Option<Instant>,
}

impl ScriptedProbe {
    fn new(frontier: Frontier) -> ScriptedProbe {
        ScriptedProbe {
            frontier,
            offers: 0,
            published: 0,
            advances: 0,
            max_in_flight: 0,
            offer_cost: Duration::ZERO,
            started: None,
        }
    }

    /// Give every `offer` a deliberate cost, so the pacer falls behind its schedule (the CO backlog).
    fn with_offer_cost(mut self, cost: Duration) -> ScriptedProbe {
        self.offer_cost = cost;
        self
    }

    /// How many DISTINCT advancing frontiers this probe published — a probe-side observable, so
    /// "ONE ack completed n samples" is a counted fact, not an inference.
    fn advances(&self) -> u64 {
        self.advances
    }

    /// The peak number of simultaneously un-completed samples the probe observed.
    fn max_in_flight(&self) -> u64 {
        self.max_in_flight
    }
}

/// Busy-spin for `cost` — the probe's MEASURED work (never a synchronization sleep).
fn spin_for(cost: Duration) {
    let until = Instant::now() + cost;
    while Instant::now() < until {
        std::hint::spin_loop();
    }
}

impl PipelinedProbe for ScriptedProbe {
    fn metric(&self) -> &str {
        SCRIPTED_METRIC
    }

    fn offer(&mut self) -> Result<Position, ProbeError> {
        if self.started.is_none() {
            self.started = Some(Instant::now());
        }
        if !self.offer_cost.is_zero() {
            spin_for(self.offer_cost);
        }
        self.offers += 1;
        let completed = self.published / FRAME_BYTES;
        self.max_in_flight = self.max_in_flight.max(self.offers - completed);
        Ok(self.offers * FRAME_BYTES)
    }

    fn poll_completions(&mut self) -> Result<Position, ProbeError> {
        let candidate = match self.frontier {
            Frontier::Frozen => 0,
            Frontier::FollowEveryOffer => self.offers * FRAME_BYTES,
            Frontier::WithholdUntilAllOffered { n } => {
                if self.offers >= n {
                    n * FRAME_BYTES
                } else {
                    0
                }
            }
            Frontier::OneFramePer { step, n } => {
                let elapsed = self.started.map(|start| start.elapsed()).unwrap_or_default();
                let frames = (elapsed.as_nanos() / step.as_nanos().max(1)) as u64;
                (frames * FRAME_BYTES).min(n * FRAME_BYTES)
            }
        };
        if candidate > self.published {
            self.published = candidate;
            self.advances += 1;
        }
        Ok(self.published)
    }
}

/// The provenance every scripted sweep stamps (D3: no anonymous numbers, even in a test artifact).
fn scripted_provenance() -> Provenance {
    Provenance {
        harness: "l41b pipelined-rig acceptance suite".to_string(),
        environment: "offline scripted frontier".to_string(),
        run: "l41b-rig-ac1-ac4".to_string(),
        env_facts: None,
        instrument_env_facts: None,
    }
}

// ─── AC2 — coordinated-omission correctness with >1 sample in flight ─────────────────────────────────────

/// PROVES (**AC2**, the coalescing half): ONE frontier advance completes EVERY pending sample in the
/// range, and each is recorded against its OWN intended send time — so the recorded latencies differ by
/// exactly the schedule spacing.
///
/// ANTI-FAKE: two counted, jitter-monotone facts. (a) `advances == 1` and `point.n == N` together say ONE
/// ack completed N samples — a rig that completed one sample per ack could not produce both. (b) With one
/// completion instant `T`, latency_i = `T - intended_i`, so `max - min` is EXACTLY `(N-1) x period`,
/// while an engine measuring from the ACK INSTANT (or from `t0`) records N nearly-identical values and
/// `max - min` collapses to ~0. Host load delays `T` for every sample equally and only inflates `max`,
/// so the lower bound cannot flake low; the `min` bound then kills the mirror-image mutation (measuring
/// `intended_i - t0`, which would push EVERY value up to the far end of the schedule).
#[test]
fn one_ack_completes_the_whole_range_with_each_sample_measured_from_its_own_intended_time() {
    // A 1 ms period over 200 samples — a 199 ms schedule span, so the two bounds below sit ~100 ms and
    // ~160 ms away from the values a mutation produces. A tighter schedule would put the `min` bound
    // within reach of a single heavy-load stall at the drain; this one is not.
    const N: u64 = 200;
    const RATE: u64 = 1_000;
    const PERIOD_NS: u64 = 1_000_000_000 / RATE;

    let mut probe = ScriptedProbe::new(Frontier::WithholdUntilAllOffered { n: N });
    let run = measure_rate_pipelined(&mut probe, RATE, N, 0, SHORT_DRAIN);

    assert_eq!(
        run.point.n, N,
        "one ack covering the whole range must complete EVERY pending sample — that IS the pipelined \
         semantics (design §3 step 3)"
    );
    assert_eq!(
        probe.advances(),
        1,
        "the injected frontier advanced exactly ONCE, so all {N} completions came from ONE ack"
    );

    let spread = run.point.max - run.point.min;
    assert!(
        spread >= (N - 1) * PERIOD_NS * 8 / 10,
        "with ONE completion instant, each sample's latency is that instant MINUS ITS OWN INTENDED TIME, \
         so the spread must be ~(N-1) x period = {} ns; got max={} min={} spread={spread}. A spread near \
         zero means every sample was measured from the SAME origin (the ack instant, or t0) — the \
         coordinated-omission correction deleted",
        (N - 1) * PERIOD_NS,
        run.point.max,
        run.point.min
    );
    assert!(
        run.point.min <= (N - 1) * PERIOD_NS / 2,
        "the LAST sample completes almost immediately after its own intended time, so the minimum must \
         stay far below the schedule's full span ({} ns); got min={}. A minimum at the far end means every \
         latency was measured from t0 rather than from its own intended time",
        (N - 1) * PERIOD_NS / 2,
        run.point.min
    );
}

/// PROVES (**AC2**, the coordinated-omission half): when the offer path cannot keep up with the offered
/// rate, the whole SCHEDULE backlogs into the tail — the D3 correction — and the rate falls out as
/// `Unsustainable` carrying the REAL measured drain rate, which is the honest pipelined ceiling read-out
/// (design §F3(ii), the first number DEBT-16 buys).
///
/// ANTI-FAKE: each offer deliberately costs 11x the schedule period, so sample i waits ~`i x 10 x period`
/// beyond its intended time. A CO-correct engine records `max ~ (N-1) x 10 x period`; an engine measuring
/// from each sample's own SEND instant records ~one offer cost (`11 x period`) and an engine recording
/// only the schedule records `(N-1) x period` — both an order of magnitude below the asserted bound.
/// Host load only ADDS to the backlog, so the bound is jitter-monotone. The `achieved_ops_per_sec` upper
/// bound is likewise load-monotone (contention can only lower it) and proves the published ceiling is a
/// MEASURED drain rate, not the offered rate echoed back.
#[test]
fn a_backlogged_offer_path_puts_the_whole_schedule_into_the_tail_and_reports_the_measured_ceiling() {
    const N: u64 = 200;
    const RATE: u64 = 10_000;
    const PERIOD_NS: u64 = 1_000_000_000 / RATE;
    let offer_cost = Duration::from_nanos(PERIOD_NS * 11);

    let mut probe = ScriptedProbe::new(Frontier::FollowEveryOffer).with_offer_cost(offer_cost);
    let run = measure_rate_pipelined(&mut probe, RATE, N, 0, SHORT_DRAIN);

    assert_eq!(
        run.point.n, N,
        "a backlog is not a loss: every scheduled sample must still be recorded"
    );
    assert!(
        run.point.max >= 5 * (N - 1) * PERIOD_NS,
        "each offer costs 11x the period, so by the last sample the schedule is ~{} ns behind and the \
         CO-corrected tail must show it; got max={}. A max near one offer cost ({} ns) means latency was \
         measured from the SEND instant, and a max near {} ns means only the schedule was recorded — \
         either way the coordinated-omission correction is gone",
        (N - 1) * 10 * PERIOD_NS,
        run.point.max,
        offer_cost.as_nanos(),
        (N - 1) * PERIOD_NS
    );
    match run.verdict {
        Validity::Invalid(InvalidReason::Unsustainable { achieved_ops_per_sec }) => {
            assert!(
                achieved_ops_per_sec < RATE,
                "an unsustainable rate's achieved rate must be strictly below the offered one; got \
                 {achieved_ops_per_sec} against {RATE}"
            );
            let ceiling = 2 * 1_000_000_000 / offer_cost.as_nanos() as u64;
            assert!(
                achieved_ops_per_sec <= ceiling,
                "`achieved_ops_per_sec` must be the REAL measured drain rate (~{} ops/s for an offer \
                 costing {offer_cost:?}), not the offered rate echoed back; got {achieved_ops_per_sec}, \
                 above the load-monotone bound {ceiling}",
                1_000_000_000 / offer_cost.as_nanos() as u64
            );
        }
        other => panic!(
            "a rate the offer path cannot drain must fall out as Unsustainable carrying the measured \
             drain ceiling (the D17 read-out, design §F3(ii)); got {other:?}"
        ),
    }
}

/// PROVES (**the warmup contract**, design §F3(iv)): warmup completions are fully drained and the pending
/// FIFO is EMPTY before `t0`, so the measured histogram holds EXACTLY the `n` measured samples.
///
/// ANTI-FAKE: `point.n` is the observable. An engine that reset the histogram but left warmup samples
/// pending would complete them at the first measured frontier advance and record `warmup + n` values —
/// polluting the tail with samples timed against a pre-`t0` schedule. Asserting equality (not `>=`)
/// catches it.
#[test]
fn warmup_completions_are_drained_before_the_measured_window_opens() {
    const N: u64 = 100;
    const WARMUP: u64 = 50;
    const RATE: u64 = 20_000;

    let mut probe = ScriptedProbe::new(Frontier::FollowEveryOffer);
    let run = measure_rate_pipelined(&mut probe, RATE, N, WARMUP, SHORT_DRAIN);

    assert_eq!(
        run.point.n,
        N,
        "the histogram must hold EXACTLY the {N} MEASURED samples: a warmup completion leaking past t0 \
         would push n to {} and pollute the tail with pre-t0 schedule debt",
        N + WARMUP
    );
}

// ─── AC3 — the rig's pending FIFO can never bind ─────────────────────────────────────────────────────────

/// PROVES (**AC3**): the pending FIFO holds EVERY offered sample simultaneously, so THE FIFO'S CAPACITY
/// can never originate an `InvalidReason` — a binding rig cap would be the instrument manufacturing the
/// result (CLAUDE.md rule 4), publishing an `Unsustainable`/`LostSample` verdict the RIG caused as the
/// LAYER's.
///
/// ★ SCOPED, because the unqualified form is FALSE and this file ships a test proving it. ★ Other rig
/// bounds CAN originate a verdict and must: the drain's stall deadline and its absolute cap both yield
/// `LostSample` (design §5 row 3(b)(c) — `an_absolute_cap_ends_a_progressing_drain_the_stall_deadline_
/// never_would` asserts exactly that), the probe's own errors are a fourth path (3(d)), and
/// `Unsustainable` carries one unmeasured pump quantum (3(e), conservative). This test's IN-BODY
/// assertion is already correctly scoped to `LostSample`; only this summary needed narrowing. The test
/// NAME is Step-2-authored and deliberately left alone.
///
/// ANTI-FAKE: the assertion is on the engine's OBSERVABLE verdict and recorded sample count, never on a
/// FIFO field. `n` is 20 000, so any plausible fixed cap (1024 / 4096 / 8192) binds: the engine would
/// either drop a sample (`LostSample`, and `point.n < n`) or block on the full FIFO (coordinated
/// omission, which would also show as a missing sample once the frontier only advances at the end). The
/// probe-side `max_in_flight` witness proves all 20 000 really were in flight at once, so the test cannot
/// pass vacuously against an engine that simply completed samples early.
#[test]
fn the_pending_fifo_holds_every_offered_sample_so_no_verdict_can_originate_in_the_rig() {
    const N: u64 = 20_000;
    const RATE: u64 = 200_000;

    let mut probe = ScriptedProbe::new(Frontier::WithholdUntilAllOffered { n: N });
    let run = measure_rate_pipelined(&mut probe, RATE, N, 0, SHORT_DRAIN);

    assert_eq!(
        probe.max_in_flight(),
        N,
        "the frontier is withheld until the last offer, so ALL {N} samples are simultaneously in flight — \
         the FIFO must be sized to the rate's full sample count (design §F3(i))"
    );
    assert_eq!(
        run.point.n, N,
        "every one of the {N} in-flight samples must be recorded: a bound FIFO would drop or block, and \
         either way the count falls short"
    );
    assert_ne!(
        run.verdict,
        Validity::Invalid(InvalidReason::LostSample),
        "no InvalidReason may ORIGINATE in the rig (rule 4): with the whole stream acked, a LostSample \
         verdict could only have come from the instrument's own cap"
    );
    assert_eq!(
        probe.advances(),
        1,
        "exactly one frontier advance completed all {N} — the coalescing that makes the cap unreachable"
    );
}

// ─── AC4 — drain semantics: two INDEPENDENT deadlines, and never a truncated curve ───────────────────────

/// PROVES (**AC4**, the stall deadline): a frozen frontier ends the drain at the STALL deadline with
/// `LostSample`, and the run is NOT held to the absolute cap.
///
/// ANTI-FAKE: the policy pairs a 250 ms stall deadline with a 30 s absolute cap, so only the stall
/// deadline can end this run inside the asserted 10 s window. An implementation that only had the
/// absolute cap would take 30 s and red; one that never invalidated an un-drained rate would hang until
/// the cap and then pass — the verdict assertion catches that too. Together with
/// [`an_absolute_cap_ends_a_progressing_drain_the_stall_deadline_never_would`] (the mirror-image policy)
/// the two deadlines are pinned SEPARATELY: neither test can be satisfied by the other deadline.
#[test]
fn a_frozen_frontier_trips_the_stall_deadline_and_never_the_absolute_cap() {
    const N: u64 = 4;
    const RATE: u64 = 1_000;
    let stall = Duration::from_millis(250);
    let policy = DrainPolicy {
        stall_deadline: stall,
        absolute_cap: Duration::from_secs(30),
    };

    let mut probe = ScriptedProbe::new(Frontier::Frozen);
    let started = Instant::now();
    let run = measure_rate_pipelined(&mut probe, RATE, N, 0, policy);
    let elapsed = started.elapsed();

    assert_eq!(
        run.verdict,
        Validity::Invalid(InvalidReason::LostSample),
        "a drain that made ZERO frontier progress for the stall deadline is an un-drained sample: \
         RUN INVALID reason=LostSample, NEVER a silently truncated curve (design §F3(ii))"
    );
    assert_eq!(
        run.point.n, 0,
        "nothing was ever acked, so nothing may be recorded (a recorded value here would be fabricated)"
    );
    assert!(
        elapsed >= stall,
        "the drain must have WAITED the stall deadline before giving up; it returned after {elapsed:?}"
    );
    assert!(
        elapsed < Duration::from_secs(10),
        "the {stall:?} STALL deadline must be what ended this run, not the 30 s absolute cap; it took \
         {elapsed:?}"
    );
}

/// PROVES (**AC4**, the stall deadline is PROGRESS-RE-ARMED): a slow but genuinely progressing frontier
/// keeps the drain alive far past the stall deadline and drains to completion — beyond the ceiling a
/// legitimate backlog takes tens of seconds to drain, and D17 WANTS that drain observed (design §F3(ii),
/// the deliberate divergence from Aeron's fixed 3 s deadline).
///
/// ANTI-FAKE: the frontier advances one frame every 100 ms for 16 frames (1.6 s) against a 250 ms stall
/// deadline. A NON-re-arming (absolute) stall deadline gives up at 250 ms with `LostSample` — the verdict
/// reds. Asserting the elapsed time is at least 4x the stall deadline proves the drain genuinely
/// out-lived it rather than finishing early by luck. Host load can only DELAY the schedule, so the
/// elapsed bound is jitter-monotone.
#[test]
fn a_progressing_frontier_keeps_the_drain_alive_far_past_the_stall_deadline() {
    const N: u64 = 16;
    const RATE: u64 = 1_000;
    let stall = Duration::from_millis(250);
    let policy = DrainPolicy {
        stall_deadline: stall,
        absolute_cap: Duration::from_secs(30),
    };

    let mut probe = ScriptedProbe::new(Frontier::OneFramePer {
        step: Duration::from_millis(100),
        n: N,
    });
    let started = Instant::now();
    let run = measure_rate_pipelined(&mut probe, RATE, N, 0, policy);
    let elapsed = started.elapsed();

    assert_ne!(
        run.verdict,
        Validity::Invalid(InvalidReason::LostSample),
        "the frontier PROGRESSED every 100 ms, so the {stall:?} stall deadline must be RE-ARMED by that \
         progress: a run that drained completely is not a lost sample. An absolute (non-re-arming) \
         deadline would invalidate exactly the beyond-ceiling drain D17 exists to observe"
    );
    assert_eq!(
        run.point.n, N,
        "a completed drain records every offered sample, however long it took"
    );
    assert!(
        elapsed >= 4 * stall,
        "the drain must have out-lived the stall deadline several times over (16 frames x 100 ms), \
         proving re-arming rather than an early finish; it took {elapsed:?}"
    );
}

/// PROVES (**AC4**, the absolute cap): a drain that keeps making progress but never finishes is ended by
/// the ABSOLUTE cap with `LostSample` — the second, independent bound (design §F3(ii): cap hit ⇒
/// LostSample, disclosed).
///
/// ANTI-FAKE: the mirror image of the two tests above — a 10 s stall deadline with a 600 ms absolute cap,
/// against a frontier that progresses every 100 ms for 4 s. The stall deadline can NEVER fire (progress
/// re-arms it), so only the cap can end this run: an implementation missing the cap drains for the full
/// 4 s and returns a NON-LostSample verdict, redding both the verdict and the elapsed bound.
#[test]
fn an_absolute_cap_ends_a_progressing_drain_the_stall_deadline_never_would() {
    const N: u64 = 40;
    const RATE: u64 = 1_000;
    let cap = Duration::from_millis(600);
    let policy = DrainPolicy {
        stall_deadline: Duration::from_secs(10),
        absolute_cap: cap,
    };

    let mut probe = ScriptedProbe::new(Frontier::OneFramePer {
        step: Duration::from_millis(100),
        n: N,
    });
    let started = Instant::now();
    let run = measure_rate_pipelined(&mut probe, RATE, N, 0, policy);
    let elapsed = started.elapsed();

    assert_eq!(
        run.verdict,
        Validity::Invalid(InvalidReason::LostSample),
        "the drain would need 4 s of one-frame-per-100 ms progress to finish, so the {cap:?} absolute cap \
         must end it and the rate must be LostSample (disclosed, never a truncated curve)"
    );
    assert!(
        run.point.n < N,
        "the cap fired mid-drain, so strictly fewer than {N} samples can have been recorded; got {}",
        run.point.n
    );
    assert!(
        elapsed < Duration::from_secs(2),
        "the {cap:?} ABSOLUTE cap must be what ended this run — the 10 s stall deadline can never fire \
         against a frontier that progresses every 100 ms; it took {elapsed:?}"
    );
}

/// PROVES (**AC4**, the machine line + no truncation, THROUGH THE SWEEP ENTRY POINT): an un-drained rate
/// is reported as `RUN INVALID … reason=LostSample` and is EXCLUDED from the curve — never a silently
/// truncated point — while a drained rate at the same offered rate publishes one curve point.
///
/// ANTI-FAKE: the exact machine LINE is the outside-observable a human and the campaign runner read, and
/// the artifact's curve is what the gate consumes; asserting the invalid rate contributes NO curve point
/// forbids the "truncate the un-drained samples and publish the rest" shortcut, which would delete
/// precisely the slowest in-flight samples — the CO tail. The second arm makes it a differential, so a
/// sweep that always invalidated would fail.
#[test]
fn an_undrained_rate_is_run_invalid_lostsample_and_is_never_truncated_into_the_curve() {
    // The robust low anchor of the floor E2E family (`floor_tcp_probe.rs::PIPELINE_RATES`): a 400 ms
    // window carrying ~110 ms of sustain slack, so the DRAINED arm below cannot flake under load.
    const N: u64 = 5;
    const RATE: u64 = 10;

    let mut probe = ScriptedProbe::new(Frontier::Frozen);
    let (artifact, lines) = run_pipelined_probe(&mut probe, &[RATE], N, 0, scripted_provenance());

    assert_eq!(lines.len(), 1, "one offered rate produces exactly one machine line");
    assert_eq!(
        lines[0],
        format!("RUN INVALID metric={SCRIPTED_METRIC} offered_ops_per_sec={RATE} reason=LostSample"),
        "an un-drained sample must be reported with the EXACT existing machine-line vocabulary the \
         campaign runner and the operator read"
    );
    assert!(
        artifact.curve.is_empty(),
        "an invalidated rate contributes NO curve point: truncating the un-drained samples and \
         publishing the rest would delete exactly the slowest in-flight samples — the CO tail"
    );
    assert!(
        !artifact.valid,
        "a sweep whose only rate was invalidated recorded no usable curve"
    );

    // The DIFFERENTIAL CONTROL: the same offered rate, fully drained, publishes a point.
    let mut probe = ScriptedProbe::new(Frontier::FollowEveryOffer);
    let (artifact, lines) = run_pipelined_probe(&mut probe, &[RATE], N, 0, scripted_provenance());
    assert!(
        lines[0].starts_with(&format!(
            "RUN VALID metric={SCRIPTED_METRIC} offered_ops_per_sec={RATE} "
        )),
        "a drained, sustained rate must print the RUN VALID line; got {:?}",
        lines[0]
    );
    assert_eq!(artifact.curve.len(), 1, "a sustained rate publishes exactly one point");
    assert_eq!(
        artifact.curve[0].n, N,
        "the per-rate sample budget is the `--n` CEILING via the existing `samples_for_rate` (DEBT-4), \
         so a small ceiling is measured with exactly that many samples"
    );
    assert!(artifact.valid, "a sweep with a sustained point is valid");
    assert_eq!(
        artifact.metric, SCRIPTED_METRIC,
        "the artifact records the probe's own metric id"
    );
}

/// PROVES (**AC4**, the ratified defaults are REALLY what the sweep uses): `run_pipelined_probe` — the
/// entry point `floor --probe repl` calls — drains under the ratified 5 s stall deadline, not the 60 s
/// cap and not some other value.
///
/// ANTI-FAKE: this is BEHAVIORAL, not a const read. A frozen frontier makes the drain end at whatever
/// stall deadline the production path actually uses, and the elapsed time is bracketed: a 60 s cap (or a
/// forgotten deadline) overshoots the upper bound, a sub-second deadline undershoots the lower one. The
/// const assertion beside it names the ratified numbers so a reader can see WHICH values are bound
/// (design §F3(ii): 5 s of zero frontier progress under a 60 s absolute per-rate drain cap).
#[test]
fn the_sweep_entry_point_uses_the_ratified_default_drain_policy() {
    assert_eq!(
        DEFAULT_DRAIN_POLICY.stall_deadline,
        Duration::from_secs(5),
        "the ratified stall deadline is 5 s of ZERO frontier progress (design §F3(ii))"
    );
    assert_eq!(
        DEFAULT_DRAIN_POLICY.absolute_cap,
        Duration::from_secs(60),
        "the ratified absolute per-rate drain cap is 60 s (design §F3(ii))"
    );

    const N: u64 = 2;
    const RATE: u64 = 100;
    let mut probe = ScriptedProbe::new(Frontier::Frozen);
    let started = Instant::now();
    let (_artifact, lines) = run_pipelined_probe(&mut probe, &[RATE], N, 0, scripted_provenance());
    let elapsed = started.elapsed();

    assert!(
        lines[0].contains("reason=LostSample"),
        "a frozen frontier under the DEFAULT policy must still invalidate; got {:?}",
        lines[0]
    );
    assert!(
        elapsed >= Duration::from_secs(4) && elapsed < Duration::from_secs(20),
        "the sweep path must drain under the ratified 5 s stall deadline: a 60 s cap (or a missing \
         deadline) overshoots and a sub-second value undershoots; it took {elapsed:?}"
    );
}

/// PROVES (the rig's metric is the PROBE's, and the loopback repl metric id is what a loopback rig
/// records): `ReplAckProbe` built against a loopback peer reports `repl-ack-loopback-rt`, so a laptop
/// chain proof can never wear the cross-node floor's name (design §F4; the full table is AC5).
///
/// ANTI-FAKE: the metric is read off the REAL probe constructed against a REAL loopback peer, with no
/// IMDS available — proving the loopback classification happens BEFORE any IMDS read and cannot refuse
/// (design §F4, the `$0` rule-3b chain proof row).
#[test]
fn a_loopback_rig_records_the_loopback_repl_metric_without_any_imds_read() {
    let (addr, follower) = spawn_scripted_follower(CAPACITY_BYTES, FRAME_BYTES);
    let probe = ReplAckProbe::connect_to_peer(addr, CAPACITY_BYTES, CONNECT_TIMEOUT)
        .expect("a loopback rig must construct on a box with no IMDS — the peer ADDRESS is authoritative");
    assert_eq!(
        probe.metric(),
        REPL_ACK_LOOPBACK_METRIC,
        "a loopback rig records the LOOPBACK repl metric, never the cross-node one — the differ keys on \
         `metric`, so a loopback curve under the cross-node name would diff beautifully against the \
         48-86 us wire floor and PASS (the perfect phantom, design §F4)"
    );
    drop(probe);
    let _ = follower.join().expect("the scripted follower thread must not panic");
}
