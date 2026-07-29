//! L3.1b-fix — the STALE-ANCHOR false eviction, proven EXACTLY on the real
//! [`conclave_core::liveness::SessionLiveness`] duty API (the fix-design doc §1/§2), with a
//! test-controlled logical clock. Zero sockets, zero threads, zero wall-clock: a "node freeze"
//! (SIGSTOP / VM pause / extreme vCPU steal) is simulated by advancing the logical clock across a span
//! in which NO duty cycle runs — which is precisely what an off-CPU node is. Deterministic by
//! construction; no sleep is used anywhere.
//!
//! These are the EXACT companions of the wire-level proofs in `session_liveness_freeze_recovery.rs`
//! (which drive the same behavior end-to-end through the production `SessionNode::run` entry point over
//! a real socket). They pin three things a wire test cannot pin exactly:
//!   * the defect itself, cycle-for-cycle (the anchor and the cache denominated in incomparable clock
//!     epochs after a freeze);
//!   * the BOUNDED, CONSERVATIVE slack the fix is allowed (fix-design §2 constraint 5: a re-anchor may
//!     DELAY a timeout by at most ONE cadence window, and may NEVER make one fire early);
//!   * the co-equal STRUCTURAL drift oracle in exact form — a COMMAND cycle reads NO clock, and the
//!     real-clock cadence stays bounded (fix-design §2 constraint 1/2: the committed `session-tcp-rt`
//!     baseline is REUSED, not re-recorded, so a per-command clock read is a BLOCKER). This is co-equal
//!     with the behavioral tests and may not be weakened. Being a single-thread `Cell`-clock with no
//!     sockets/threads, it is BOX-INDEPENDENT and cannot flake — so, with the forbidden-pattern trace,
//!     it is one of the two LOAD-BEARING proofs of the baseline reuse (ENVELOPE §1f). The wire-level
//!     measured-regime oracle in `session_liveness_clock_drift.rs` (synchronous ping-pong under BusySpin at
//!     the 10k rate) is a SECOND box-independent proof since DEBT-5: its `reads_A − reads_B < N/4` A/B
//!     DIFFERENTIAL cancels the box-dependent cadence term, so its ASSERTION no longer scales with box speed
//!     (only its RUNNING is environmentally gated — it RUN-INVALID-skips when the box cannot reproduce the
//!     10k regime). The two are complementary co-equal proofs; this deterministic `Cell`-clock oracle is the
//!     always-on backstop that cannot flake even when the wire arm environmental-skips.
//!
//! RED against the shipped code on `a_backlog_drained_after_a_node_freeze_is_not_evicted_by_a_stale_anchor`
//! and `the_reanchor_never_fires_early_and_delays_a_deadline_by_at_most_one_cadence_window`.

use std::cell::Cell;
use std::time::Duration;

use conclave_core::clock::Clock;
use conclave_core::connection::IngressActivity;
use conclave_core::liveness::{LivenessAction, SessionLiveness};

/// The session idle timeout under test — the D14 default's magnitude, in LOGICAL time (the clock here
/// is test-driven, so nothing waits).
const TIMEOUT: Duration = Duration::from_secs(10);

/// The timeout in nanoseconds.
const TIMEOUT_NANOS: u64 = 10_000_000_000;
const _: () = assert!(TIMEOUT_NANOS == TIMEOUT.as_nanos() as u64);

/// The simulated node-freeze span: 30 s — LONGER than the timeout, which is the only regime in which
/// the stale anchor can bite (fix-design §1, "bounding the blast radius": a CFS-throttle stall of the
/// ~100 ms class is far below the 10 s default and cannot trigger this).
const FREEZE_NANOS: u64 = 30_000_000_000;
const _: () = assert!(FREEZE_NANOS > TIMEOUT_NANOS);

/// How many commands the client queued in the TCP buffer during the freeze and the node drains on
/// resume. Deliberately FAR below the `CLOCK_REFRESH_CYCLES` cadence (design-pinned at 1024), so the
/// whole backlog is dispatched BEFORE the cadence installs the fresh reading — the defect's exact
/// pre-condition (fix-design §1, failure trace steps 2–3). The lower bound on the cadence that this
/// relies on is itself asserted by `a_command_cycle_reads_no_clock_and_the_clock_cadence_stays_bounded`.
const BACKLOG: u64 = 16;

/// A generous duty-cycle budget for "let the loop spin until the cadence has certainly fired": ~100×
/// the design-pinned cadence, so the tests assert on the OUTCOME (evicted / not evicted) and never
/// couple to the exact value of the private `CLOCK_REFRESH_CYCLES` constant.
const CYCLES_PER_PROBE: u64 = 100_000;

/// The logical span the test lets elapse between the client's frame and the next cadence sample — ONE
/// cadence window, in logical time. Under the timeout, so a correct deadline still has room.
const CADENCE_WINDOW_NANOS: u64 = 1_000_000_000;
const _: () = assert!(CADENCE_WINDOW_NANOS < TIMEOUT_NANOS);

/// A timeout far above any clock value used by the structural oracle, so the liveness verdict there is
/// always `Alive` and the subject is strictly the clock-READ COUNT.
const NO_TIMEOUT: Duration = Duration::from_secs(86_400);

/// A single-threaded logical [`Clock`] the TEST drives: it reports exactly the value the test `set`s
/// (never a wall clock) and COUNTS every `now_nanos()` the duty performs. The count is the observable
/// of the node's syscall behavior for the structural drift oracle; the value is the observable of
/// logical time for the freeze simulation. Implements the PUBLIC `Clock` trait — no test-only
/// production seam.
struct TestClock {
    /// The monotonic reading this clock reports.
    nanos: Cell<u64>,
    /// Every completed `now_nanos()` call (the structural observable).
    reads: Cell<u64>,
}

impl TestClock {
    /// A logical clock seeded at `start` nanoseconds with a zero read count.
    fn new(start: u64) -> TestClock {
        TestClock {
            nanos: Cell::new(start),
            reads: Cell::new(0),
        }
    }

    /// Set the logical reading. Monotonic non-decreasing — the `Clock` trait's contract (a real
    /// monotonic clock never runs backwards); asserted so a test can never fabricate an impossible
    /// clock and pass vacuously.
    fn set(&self, nanos: u64) {
        assert!(
            nanos >= self.nanos.get(),
            "a monotonic clock never runs backwards ({} -> {nanos})",
            self.nanos.get()
        );
        self.nanos.set(nanos);
    }

    /// How many times the duty has read the real clock so far.
    fn reads(&self) -> u64 {
        self.reads.get()
    }
}

impl Clock for TestClock {
    fn now_nanos(&self) -> u64 {
        self.reads.set(self.reads.get() + 1);
        self.nanos.get()
    }
}

/// Drive `cycles` idle duty cycles (no client frame dispatched) and return the cycle index at which the
/// liveness duty first returned [`LivenessAction::Timeout`] (i.e. the node would CLOSE the connection),
/// or `None` if it stayed `Alive` throughout. A pure condition drive — no wall-clock, no sleep.
fn idle_until_timeout(liveness: &mut SessionLiveness, clock: &TestClock, cycles: u64) -> Option<u64> {
    (0..cycles).find(|_| liveness.on_cycle(IngressActivity::None, clock) == LivenessAction::Timeout)
}

/// Drive idle duty cycles until the liveness duty has taken at least one FRESH clock sample — i.e. until
/// the cadence window that contains the last dispatched client frame is CLOSED. The barrier is observed
/// on the clock's own read count, so it is exact and does NOT couple to the private cadence constant.
///
/// Why every freeze test needs this: the duty reads its clock only on the cadence, so a frame dispatched
/// anywhere inside one window is — correctly and unavoidably — indistinguishable in time from any other
/// frame in that same window. A freeze that lands in the SAME window as a client frame therefore
/// legitimately re-anchors across the freeze (the fix's bounded slack is "at most one cadence window",
/// and a window that contains a freeze is a long window). A test that does not close the window first is
/// measuring that ambiguity instead of the property it claims to measure. Closing it makes the frozen
/// window provably EMPTY of dispatched frames, so the assertions below are about the real discriminator.
///
/// Doubles as an anti-phantom check: a duty that never samples its clock can time nothing out, and
/// panics here.
fn close_cadence_window(liveness: &mut SessionLiveness, clock: &TestClock) {
    let before = clock.reads();
    for cycle in 0..CYCLES_PER_PROBE {
        assert_eq!(
            liveness.on_cycle(IngressActivity::None, clock),
            LivenessAction::Alive,
            "the logical clock has not moved, so no session may be timed out while closing the cadence \
             window (idle cycle {cycle})"
        );
        if clock.reads() > before {
            return;
        }
    }
    panic!(
        "the liveness duty took NO fresh clock sample in {CYCLES_PER_PROBE} idle duty cycles — its \
         cadence is not wired, so it can never detect an idle timeout at all"
    );
}

/// PROVES (fix-design §1/§2 — THE DEFECT, and the invariant that repairs it): a session whose queued
/// COMMANDs the node drains right after a freeze longer than the timeout is **NOT** evicted when the
/// clock cadence installs the fresh (post-freeze) reading. The node had direct, fresh evidence of client
/// liveness — it *dispatched their frames* — so it must not close them.
///
/// ANTI-FAKE: this reproduces the defect's exact mechanics against the REAL `SessionLiveness::on_cycle`
/// duty API, cycle for cycle, with no stub surface to hide behind. The freeze is modelled the only way
/// an off-CPU node can be modelled: the logical clock advances across a span in which NO duty cycle runs
/// — so on resume the duty's CACHE is stale by the freeze span (exactly a SIGSTOP/VM-pause). The
/// backlog then drains through `IngressActivity::Command`, which by design (and by the co-equal
/// structural oracle below) reads NO clock and anchors to the CACHED value. The shipped code then leaps
/// the cache forward on the next cadence WITHOUT touching the anchor, so `cached - last_activity ≈ 30 s
/// ≥ 10 s` ⇒ `Timeout` ⇒ the node closes a client it served microseconds earlier. This test is RED
/// against that code and can only go GREEN if a dispatched frame in the window since the previous clock
/// sample re-anchors the deadline to the fresh reading. It cannot be passed by never timing out: its
/// twin (`a_session_with_no_dispatched_frame_across_the_same_freeze_is_still_timed_out`) and the
/// bounded-slack test both fail such an implementation. It cannot be passed by reading the clock on the
/// command path: the structural oracle here and the measured-regime oracle in
/// `session_liveness_clock_drift.rs` both fail that.
#[test]
fn a_backlog_drained_after_a_node_freeze_is_not_evicted_by_a_stale_anchor() {
    let clock = TestClock::new(0);
    let mut liveness = SessionLiveness::new(TIMEOUT, &clock);

    // Healthy pre-freeze traffic: a client frame is dispatched at logical time 0.
    assert_eq!(
        liveness.on_cycle(IngressActivity::Command, &clock),
        LivenessAction::Alive,
        "a session with fresh client traffic is alive"
    );
    // Close the cadence window that frame sits in, so the freeze below lands in a window with NO
    // dispatched frame — the ONLY thing that may rescue this session is the BACKLOG drained AFTER the
    // resume, never the pre-freeze traffic.
    close_cadence_window(&mut liveness, &clock);

    // THE FREEZE (30 s > the 10 s timeout). The node is off-CPU: NO duty cycle runs across this line,
    // so its cached clock reading stays at the PRE-freeze value while real time leaps forward. The
    // client's commands queue in the TCP buffer.
    clock.set(FREEZE_NANOS);

    // RESUME. The backlog drains. Each COMMAND anchors its deadline to the CACHED (pre-freeze) value —
    // by design, a command reads no clock (that is what keeps the reused session-tcp-rt baseline honest).
    for command in 1..=BACKLOG {
        assert_eq!(
            liveness.on_cycle(IngressActivity::Command, &clock),
            LivenessAction::Alive,
            "the node must not evict a session while it is DISPATCHING that session's command \
             (backlog command {command}/{BACKLOG}, drained microseconds after recovery)"
        );
    }

    // The duty loop now spins far faster than commands arrive, so the cadence lands on a cycle that
    // dispatched nothing and installs the FRESH (post-freeze) reading. THE SESSION MUST SURVIVE: it had
    // dispatched frames in the window since the previous clock sample.
    let evicted = idle_until_timeout(&mut liveness, &clock, CYCLES_PER_PROBE);
    assert_eq!(
        evicted,
        None,
        "STALE-ANCHOR FALSE EVICTION: the node closed a session {} idle cycles after dispatching \
         {BACKLOG} of its COMMANDs — a client it served microseconds ago, post-recovery. The deadline \
         anchor (the pre-freeze cached epoch) and the cache (the fresh post-freeze epoch) are \
         denominated in incomparable clock epochs; when the cadence installed the fresh reading, \
         `cached - last_activity` measured the NODE's {FREEZE_NANOS} ns freeze, not the CLIENT's \
         silence. The documented contract closes only a session with 'no client traffic' — this client \
         HAD traffic (fix-design §1/§2)",
        evicted.unwrap_or(0)
    );
}

/// PROVES (fix-design §2 constraint 4 — the anti-regression twin, and the MANDATORY NEGATIVE): a session
/// that dispatched NO frame across the same freeze IS still timed out. The fix must not trade a false
/// eviction for a worse false RETENTION.
///
/// ANTI-FAKE: it is the same rig, the same freeze span and the same clock jump as the RED test above —
/// the ONLY difference is that no client frame is dispatched in the window since the previous clock
/// sample. So the two tests together pin the fix's discriminator EXACTLY: "was there client traffic in
/// this window?", not "did this session ever have traffic" (the session HAD pre-freeze traffic here and
/// must still be evicted), and not "always re-anchor" (that never times out and fails here). (L5.0
/// widened "client traffic" by one variant — `IngressActivity::BackPressured`, a fully validated command
/// the node is REFUSING under back-pressure — which changes nothing for these two tests: neither feeds
/// it, and a session that produced one is by construction not silent.) Every lazy fix that passes the RED
/// test by simply never closing a session — an unconditional
/// re-anchor on the cadence, an anchor refreshed every cycle, a removed timeout check — fails HERE. The
/// observable is the duty's `Timeout` verdict, which is exactly what makes `SessionNode` close the
/// connection (`session_node.rs`'s run loop); its wire-level twin asserts the client's EOF directly.
#[test]
fn a_session_with_no_dispatched_frame_across_the_same_freeze_is_still_timed_out() {
    let clock = TestClock::new(0);
    let mut liveness = SessionLiveness::new(TIMEOUT, &clock);

    // The SAME healthy pre-freeze traffic as the RED test, in the SAME closed cadence window — so
    // "the session once had traffic" cannot be the discriminator a fix keys on.
    assert_eq!(
        liveness.on_cycle(IngressActivity::Command, &clock),
        LivenessAction::Alive,
        "a session with fresh client traffic is alive"
    );
    close_cadence_window(&mut liveness, &clock);

    // The SAME freeze and the SAME clock jump. But this client sent NOTHING: no frame is queued, so the
    // node dispatches none on resume. It has been silent for 30 s > the 10 s timeout.
    clock.set(FREEZE_NANOS);

    let evicted = idle_until_timeout(&mut liveness, &clock, CYCLES_PER_PROBE);
    assert!(
        evicted.is_some(),
        "a session that dispatched NO client frame across a {FREEZE_NANOS} ns span (> the \
         {TIMEOUT_NANOS} ns timeout) MUST still be timed out — it is genuinely silent. A fix for the \
         stale-anchor eviction that re-anchors unconditionally (or simply stops timing out) trades a \
         false eviction for a worse false RETENTION: a silent squatter would hold the hard cap of one \
         session slot forever (fix-design §2 constraint 4; D14 safe default + D15 DoS defense)"
    );
}

/// PROVES (fix-design §2 constraint 5 — the slack the fix introduces is BOUNDED and CONSERVATIVE): the
/// re-anchor may DELAY a timeout by at most ONE cadence window and may NEVER make one fire early. Both
/// halves are asserted, so the bound is not left unstated.
///
/// ANTI-FAKE: the test controls exactly when the cadence's fresh reading lands, so the "cadence window"
/// is an explicit logical span (`CADENCE_WINDOW_NANOS`) rather than a wall-clock guess.
///   * CONSERVATIVE half (never early): the client's frame arrives at TRUE time `FREEZE_NANOS`, so the
///     session is genuinely alive everywhere the true clock is below `FREEZE_NANOS + TIMEOUT`. The
///     shipped code fires the moment the fresh reading lands (it measures the node's freeze, not the
///     client's silence) ⇒ RED. A fix that anchors to anything older than the frame's true arrival also
///     fires early ⇒ RED.
///   * BOUNDED half (never immortal): by exactly ONE cadence window past the ideal deadline the session
///     MUST have timed out. A fix that re-anchors on every cadence, or that pins the deadline forward,
///     never fires ⇒ RED. So the allowed extension is pinned from BOTH sides: it is at least the ideal
///     deadline and at most one cadence window beyond it — the same detection-slack class the cached
///     clock already documents.
#[test]
fn the_reanchor_never_fires_early_and_delays_a_deadline_by_at_most_one_cadence_window() {
    let clock = TestClock::new(0);
    let mut liveness = SessionLiveness::new(TIMEOUT, &clock);

    // THE FREEZE: real time leaps to FREEZE_NANOS with no duty cycle running (an off-CPU node).
    clock.set(FREEZE_NANOS);

    // The client's command is dispatched at TRUE time FREEZE_NANOS (stamped with the STALE cached value
    // — a command reads no clock, by design).
    assert_eq!(
        liveness.on_cycle(IngressActivity::Command, &clock),
        LivenessAction::Alive,
        "a freshly dispatched command is alive"
    );

    // ONE cadence window later, the cadence installs the fresh reading.
    clock.set(FREEZE_NANOS + CADENCE_WINDOW_NANOS);

    // CONSERVATIVE: the client's last frame arrived at TRUE time FREEZE_NANOS, so nothing may fire while
    // the true clock is below FREEZE_NANOS + TIMEOUT. Probe at the fresh reading, then just under the
    // ideal deadline.
    let early = idle_until_timeout(&mut liveness, &clock, CYCLES_PER_PROBE);
    assert_eq!(
        early,
        None,
        "FALSE (EARLY) EVICTION at true time {} ns: the client's frame arrived at {FREEZE_NANOS} ns and \
         the timeout is {TIMEOUT_NANOS} ns, so the session cannot legitimately be closed before \
         {} ns. The re-anchor must only ever DELAY a timeout, never fire one early (fix-design §2 \
         constraint 5)",
        FREEZE_NANOS + CADENCE_WINDOW_NANOS,
        FREEZE_NANOS + TIMEOUT_NANOS
    );

    clock.set(FREEZE_NANOS + TIMEOUT_NANOS - 1);
    let early = idle_until_timeout(&mut liveness, &clock, CYCLES_PER_PROBE);
    assert_eq!(
        early,
        None,
        "FALSE (EARLY) EVICTION 1 ns before the ideal deadline: the client's frame arrived at \
         {FREEZE_NANOS} ns, so at true time {} ns the session has been silent for less than its \
         {TIMEOUT_NANOS} ns timeout",
        FREEZE_NANOS + TIMEOUT_NANOS - 1
    );

    // BOUNDED: by ONE cadence window past the ideal deadline, the timeout MUST have fired. The re-anchor
    // moved the deadline from (frame stamp + timeout) to (the first cadence sample after the frame +
    // timeout) — an extension of exactly one cadence window, and no more.
    clock.set(FREEZE_NANOS + CADENCE_WINDOW_NANOS + TIMEOUT_NANOS);
    let fired = idle_until_timeout(&mut liveness, &clock, CYCLES_PER_PROBE);
    assert!(
        fired.is_some(),
        "UNBOUNDED SLACK: the session was still alive at true time {} ns — a full {CADENCE_WINDOW_NANOS} \
         ns cadence window PAST the ideal deadline ({} ns) for a client whose last frame was at \
         {FREEZE_NANOS} ns. The re-anchor may extend a deadline by AT MOST one cadence window; a fix \
         that re-anchors without dispatched traffic (or that never times out) fails here (fix-design §2 \
         constraint 5)",
        FREEZE_NANOS + CADENCE_WINDOW_NANOS + TIMEOUT_NANOS,
        FREEZE_NANOS + TIMEOUT_NANOS
    );
}

/// PROVES (fix-design §2 constraints 1 + 2 — the CO-EQUAL STRUCTURAL DRIFT ORACLE, exact form): a
/// COMMAND cycle — the MEASURED path — reads NO clock, and the real-clock cadence stays bounded. This is
/// what makes REUSING the committed `session-tcp-rt` baseline (no re-record) honest, and the implementer
/// may not weaken it.
///
/// ANTI-FAKE: the injected clock COUNTS every `now_nanos()` the duty performs — a read count is an
/// external observable of the node's syscall behavior, not an internal field. 100 000 consecutive
/// `IngressActivity::Command` cycles (the measured path, saturated) must accrue AT MOST
/// `CYCLES / 256` real clock reads (the assertion is `reads <= CYCLES / 256`). A correct cached-clock
/// accrues `cycles / CLOCK_REFRESH_CYCLES` ≈ 97
/// (design-pinned cadence 1024) — a 4× margin under the ceiling. The two tempting WRONG fixes for the
/// stale anchor both die here, with no wall-clock sensitivity at all:
///   * "make the COMMAND read the clock fresh" (the exact L3.1b round-1 BLOCKER) accrues ≥ 100 000 reads
///     — 256× over the ceiling;
///   * "shrink the cadence so the cache is never stale" accrues `cycles / cadence`, which exceeds the
///     ceiling for any cadence below 256 cycles — so the fix cannot buy correctness by putting a vDSO
///     call back on the hot path.
///
/// `reads > 0` additionally catches a wholly UNWIRED clock (a phantom liveness duty would read nothing).
/// Being a single-thread `Cell`-clock (no sockets/threads), this oracle is BOX-INDEPENDENT and cannot
/// flake, so — with the forbidden-pattern trace — it is one of the two LOAD-BEARING proofs of the baseline
/// reuse (ENVELOPE §1f). The wire-level measured-regime oracle in `session_liveness_clock_drift.rs` (a
/// synchronous ping-pong under BusySpin at the 10k rate, the regime the baseline was actually recorded in)
/// is a SECOND box-independent proof since DEBT-5 — its `reads_A − reads_B < N/4` A/B differential cancels
/// the box-dependent cadence term, so its assertion no longer scales with box speed (only its RUNNING
/// environmental-skips under oversubscription). Both are complementary co-equal proofs; this deterministic
/// oracle is the always-on backstop that holds even when the wire arm environmental-skips.
#[test]
fn a_command_cycle_reads_no_clock_and_the_clock_cadence_stays_bounded() {
    let clock = TestClock::new(1); // a fixed reading far below NO_TIMEOUT — the subject is the READ COUNT
    let mut liveness = SessionLiveness::new(NO_TIMEOUT, &clock);

    // The construction seed is the one legitimate clock read before the duty loop starts.
    let seed_reads = clock.reads();
    assert!(
        seed_reads >= 1,
        "the liveness duty must seed its cache from the injected clock at construction — a zero read \
         count means the clock is not wired at all (phantom)"
    );

    for cycle in 1..=CYCLES_PER_PROBE {
        assert_eq!(
            liveness.on_cycle(IngressActivity::Command, &clock),
            LivenessAction::Alive,
            "a saturated command stream is never idle-timed-out (cycle {cycle})"
        );
    }

    let reads = clock.reads() - seed_reads;
    assert!(
        reads > 0,
        "across {CYCLES_PER_PROBE} duty cycles the liveness duty must sample the real clock at least \
         once on its cadence — a zero count means the cadence (and therefore the idle timeout itself) is \
         not wired"
    );
    assert!(
        reads <= CYCLES_PER_PROBE / 256,
        "STRUCTURAL DRIFT: the liveness duty read the real clock {reads} times across \
         {CYCLES_PER_PROBE} COMMAND cycles — it must stay at or below {} (< one read per 256 cycles). A \
         COMMAND is the MEASURED path: a per-command clock read (≥ {CYCLES_PER_PROBE} here) is the \
         forbidden per-command syscall (SPEC §5 forbidden-pattern-2/6) and INVALIDATES the reused \
         session-tcp-rt baseline; so does shrinking the sample cadence below 256 duty cycles. The fix \
         for the stale anchor must be a plain in-struct field/branch — no clock read, no syscall, no \
         allocation, no lock/CAS on the command path (fix-design §2 constraints 1/2). Co-equal with the \
         behavioral tests; not weakenable.",
        CYCLES_PER_PROBE / 256
    );
}
