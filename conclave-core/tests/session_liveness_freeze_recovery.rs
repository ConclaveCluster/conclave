//! L3.1b-fix — the STALE-ANCHOR false eviction, proven END-TO-END through the PRODUCTION entry point:
//! the real `conclave_core::session_node::SessionNode` duty loop over a real loopback `TcpStream`, the
//! same surface the bench `conclave-node` child and every real client use. Every assertion is on what a
//! wire client observes: the `SESSION_RESPONSE` frames it gets back, and whether the node CLOSES the
//! connection (the client's read returns EOF). No node internal is inspected.
//!
//! # How a node freeze is simulated — deterministically, with no sleep and no real SIGSTOP
//!
//! The clock is INJECTED (`conclave_core::clock::Clock`, a generic on `SessionNode`), so this file
//! injects a [`FreezeClock`]: a logical clock whose reading the test sets, and which can HOLD the node's
//! duty loop inside its `now_nanos()` call. That gate is a faithful model of an off-CPU node (SIGSTOP, a
//! VM pause / live migration, extreme vCPU steal, heavy swap), because while it is held:
//!   * the duty loop runs NO cycle — so it polls no ingress and the client's frames pile up in the TCP
//!     receive buffer, exactly as during a real freeze; and
//!   * the read RETURNS THE PRE-FREEZE READING (the value is sampled before the gate) — so on resume the
//!     node carries a STALE cached clock, exactly as a real process resumed by SIGCONT does.
//!
//! The test then advances the logical clock across the frozen span and releases the gate. Nothing here
//! depends on wall-clock timing: the freeze span is logical, and every wait is a bounded condition wait.
//!
//! RED against the shipped code on the three tests whose client HAS traffic across the freeze
//! (`..._keeps_its_session_and_keeps_being_served`, `..._still_times_out_once_it_goes_silent`,
//! `..._does_not_perturb_the_deterministic_applied_state`); the silent/squatter tests are the
//! anti-regression negatives that a lazy "never time out" fix would break.

#[path = "session_wire/mod.rs"]
mod wire;

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::thread;
use std::time::{Duration, Instant};

use conclave_core::clock::Clock;
use conclave_core::idle::IdleStrategy;

use wire::{SessionHarness, add_cmd};

/// A generous SessionNode log capacity (each command appends a small frame).
const LOG_CAPACITY: usize = 1 << 20;

/// The session idle timeout injected into every node here — the D14 default's magnitude, in LOGICAL
/// time (the clock is test-driven, so no test waits 10 seconds).
const TIMEOUT: Duration = Duration::from_secs(10);

/// The timeout in nanoseconds.
const TIMEOUT_NANOS: u64 = 10_000_000_000;

/// The simulated node-freeze span: 30 s of logical time — LONGER than the timeout, the only regime in
/// which the stale anchor can bite (fix-design §1: a CFS-throttle stall of the ~100 ms class is far
/// below the 10 s default and cannot trigger this).
const FREEZE_NANOS: u64 = 30_000_000_000;

/// Commands the client queues in the TCP buffer WHILE the node is frozen; the node drains them on
/// resume. Far below the duty loop's clock-refresh cadence (design-pinned at 1024 cycles) and below the
/// in-flight cap, so the whole backlog is dispatched BEFORE the cadence installs the fresh reading —
/// the defect's exact pre-condition (fix-design §1, failure-trace steps 2–3).
const BACKLOG: u64 = 16;

/// Bound on the deterministic condition wait for the node to reach the freeze gate. Generous: the node
/// hits its clock cadence within ~1024 BusySpin duty cycles (microseconds), so exceeding this means the
/// node never read the injected clock at all — which is itself a failure (a phantom liveness duty).
const FREEZE_GATE_DEADLINE: Duration = Duration::from_secs(10);

/// The injected logical clock that can hold the node's duty loop OFF-CPU inside a clock read — the
/// deterministic stand-in for SIGSTOP / a VM pause / extreme vCPU steal. It is a plain impl of the
/// PUBLIC `conclave_core::clock::Clock` trait (no test-only production seam); cloning shares one state,
/// so the test keeps one handle and the node gets the other.
///
/// Two properties make it a FAITHFUL model of a frozen node, and both are load-bearing:
///  1. The reading is sampled BEFORE the gate, so a held read returns the PRE-freeze value: the node
///     resumes carrying a STALE cached clock, exactly as a process resumed by SIGCONT does. (Returning
///     the post-freeze value would model a node that magically learns the new time mid-stall — a
///     different, easier system.)
///  2. The node is held on the SECOND clock read after the gate is armed, never the first. The first
///     armed read CLOSES the cadence window that may still contain a frame the node dispatched just
///     before the test armed the gate; the hold then lands a full cadence window later. This matters:
///     the node samples its clock only on the cadence, so a frame dispatched anywhere inside the frozen
///     window is — correctly and unavoidably — indistinguishable from one dispatched just after the
///     freeze, and re-anchoring it is legitimate (a cadence window that CONTAINS a freeze is still one
///     window: the fix's bounded, conservative slack). Holding on the second read keeps the frozen
///     window provably empty of dispatched frames, so the negative tests below decide the fix's real
///     discriminator and can never flake on that ambiguity.
#[derive(Clone)]
struct FreezeClock {
    state: Arc<FreezeState>,
}

/// The shared state behind a [`FreezeClock`].
struct FreezeState {
    /// The monotonic logical reading the clock reports.
    nanos: AtomicU64,
    /// Armed by the test: the node's clock reads hold the duty loop (the node is "off-CPU").
    frozen: AtomicBool,
    /// Clock reads the node has performed since the gate was armed — the first is let through (see the
    /// type docs), the rest are held.
    reads_since_armed: AtomicU64,
    /// Monotonically counts every time the node ENTERS the gate. The test waits for this to advance, so
    /// "the node is now off-CPU" is a real observed condition, never a guessed sleep.
    holds: AtomicU64,
}

impl FreezeClock {
    /// A logical clock seeded at `start` nanoseconds, not frozen.
    fn new(start: u64) -> FreezeClock {
        FreezeClock {
            state: Arc::new(FreezeState {
                nanos: AtomicU64::new(start),
                frozen: AtomicBool::new(false),
                reads_since_armed: AtomicU64::new(0),
                holds: AtomicU64::new(0),
            }),
        }
    }

    /// Set the logical reading (monotonic non-decreasing — the `Clock` trait's contract).
    fn set(&self, nanos: u64) {
        assert!(
            nanos >= self.state.nanos.load(Ordering::Acquire),
            "a monotonic clock never runs backwards"
        );
        self.state.nanos.store(nanos, Ordering::Release);
    }

    /// FREEZE the node: arm the gate, then WAIT (a bounded condition wait on the node's OWN gate entry —
    /// never a sleep) until the duty loop is actually held inside a clock read. On return the node is
    /// provably off-CPU: it polls no ingress, so anything the client sends now piles up in the TCP
    /// receive buffer, exactly as during a real SIGSTOP / VM pause. The caller must not have any frame
    /// in flight when it arms the gate (see the type docs, property 2).
    fn freeze_node(&self) {
        let before = self.state.holds.load(Ordering::Acquire);
        self.state.reads_since_armed.store(0, Ordering::Release);
        self.state.frozen.store(true, Ordering::Release);
        let deadline = Instant::now() + FREEZE_GATE_DEADLINE;
        while self.state.holds.load(Ordering::Acquire) == before {
            assert!(
                Instant::now() < deadline,
                "the node never reached the injected clock within {FREEZE_GATE_DEADLINE:?} — its duty \
                 loop is not reading the injected Clock at all (a phantom liveness duty), so a freeze \
                 cannot be simulated and the idle timeout cannot be honest"
            );
            thread::yield_now();
        }
    }

    /// RESUME the node (SIGCONT). The held read returns the PRE-freeze reading, so the node comes back
    /// with a stale cached clock — the whole point.
    fn resume_node(&self) {
        self.state.frozen.store(false, Ordering::Release);
    }
}

impl Clock for FreezeClock {
    fn now_nanos(&self) -> u64 {
        // Sample FIRST (property 1 in the type docs): the node resumes holding the PRE-freeze reading.
        let sampled = self.state.nanos.load(Ordering::Acquire);
        if self.state.frozen.load(Ordering::Acquire) && self.state.reads_since_armed.fetch_add(1, Ordering::AcqRel) >= 1
        {
            // Property 2: the first armed read is let through (it closes the cadence window that may
            // still hold a just-dispatched frame); the node is frozen from the NEXT one on.
            self.state.holds.fetch_add(1, Ordering::AcqRel);
            while self.state.frozen.load(Ordering::Acquire) {
                thread::yield_now();
            }
        }
        sampled
    }
}

/// Start the production `SessionNode` over a real loopback socket with an injected [`FreezeClock`] and
/// the `TIMEOUT` above. BusySpin idle is REQUIRED here: the clock cadence fires once per ~1024 duty
/// cycles, so under BusySpin a post-resume timeout decision lands within microseconds (well inside the
/// harness's bounded probes). Under the product-default backoff the node parks up to 1 ms per idle
/// cycle, so those same 1024 cycles could take ~1 s of wall time — which would let a still-broken node
/// slip past a bounded still-open probe and turn this suite GREEN against the defect.
fn start_freezable() -> (SessionHarness, FreezeClock) {
    let clock = FreezeClock::new(0);
    let harness = SessionHarness::start_with_clock(
        wire::NODE_TOKEN,
        LOG_CAPACITY,
        clock.clone(),
        TIMEOUT,
        IdleStrategy::BusySpin,
    );
    (harness, clock)
}

/// PROVES (fix-design §3.1/§3.5 — the DEFECT, end-to-end at the wire boundary a real client uses): a
/// client whose COMMANDs the node drains right after a freeze longer than the session timeout KEEPS its
/// session and KEEPS being served — it is not evicted when the clock cadence installs the fresh
/// post-freeze reading.
///
/// ANTI-FAKE: this runs the whole production pipeline — a real `TcpStream`, the real `SessionNode::run`
/// composed duty loop (ingress + apply + egress + liveness), the real fail-closed connection — and
/// asserts only on wire observables: the `SESSION_RESPONSE` values (each the order-sensitive running
/// register sum, so the responses cannot be faked by dropping/duplicating apply work) and EOF-vs-open.
/// The node is genuinely off-CPU while the client's backlog piles up in the TCP buffer (the freeze gate
/// is a bounded condition wait on the node actually entering the injected clock — which doubles as proof
/// the clock is really wired into the duty loop: an unwired clock never reaches the gate and the test
/// fails there). Against the SHIPPED code the node drains and answers the backlog, then — on the very
/// next cadence, microseconds later — leaps its cache forward by the freeze span while the deadline
/// anchor still holds the pre-freeze epoch, and CLOSES the client it just served; `assert_still_open`
/// sees the EOF and this test is RED. It cannot be passed by never timing out (its siblings
/// `a_silent_session_across_the_same_node_freeze_is_still_closed`,
/// `a_silent_preauth_squatter_across_a_node_freeze_is_still_evicted` and
/// `a_session_rescued_across_a_freeze_still_times_out_once_it_goes_silent` all fail such an
/// implementation), nor by reading the clock on the command path (the structural oracles in
/// `session_liveness_clock_drift.rs` and `liveness_stale_anchor.rs` fail that).
#[test]
fn a_client_served_across_a_node_freeze_keeps_its_session_and_keeps_being_served() {
    let (mut node, clock) = start_freezable();
    let session_id = node.open_session();

    // Healthy pre-freeze traffic.
    node.send_command(session_id, 1, add_cmd(10));
    let (seq, value) = node.read_response().expect("the pre-freeze command must be answered");
    assert_eq!((seq, value), (1, 10), "the pre-freeze ADD applies once (reg[0] = 10)");

    // THE FREEZE: the node goes off-CPU (it polls no ingress until resumed).
    clock.freeze_node();

    // The client keeps working: its commands queue in the TCP receive buffer, unread by the frozen node.
    let mut running = 10u64;
    let mut expected = Vec::with_capacity(BACKLOG as usize);
    for i in 1..=BACKLOG {
        let operand = i + 1; // varying → the response value is the order-sensitive running sum
        running += operand;
        expected.push(running);
        node.send_command(session_id, 1 + i, add_cmd(operand));
    }

    // Real time leaps forward across the frozen span (30 s > the 10 s timeout), then the node resumes —
    // with a STALE cached clock, exactly as after SIGCONT.
    clock.set(FREEZE_NANOS);
    clock.resume_node();

    // The node drains the backlog and answers every command CORRECTLY: it has direct, fresh evidence of
    // this client's liveness — it is dispatching their frames.
    for (i, want) in expected.iter().enumerate() {
        let seq = 2 + i as u64;
        let (echoed, value) = node.read_response().unwrap_or_else(|| {
            panic!(
                "the node must answer backlog command seq={seq}, drained microseconds after recovery — \
                 it CLOSED the connection instead (stale-anchor false eviction: the deadline anchor \
                 still holds the pre-freeze clock epoch, so the fresh cadence reading measures the \
                 NODE's freeze, not the CLIENT's silence)"
            )
        });
        assert_eq!(echoed, seq, "responses pair one-per-command, in order");
        assert_eq!(
            value, *want,
            "the response for seq={seq} must be the running register sum {want} — the applied state is \
             untouched by the freeze"
        );
    }

    // THE DEFECT ASSERTION: having just served this client, the node must NOT evict it.
    node.assert_still_open(
        "STALE-ANCHOR FALSE EVICTION: the node CLOSED a session whose 16 COMMANDs it dispatched and \
         answered microseconds ago, right after recovering from the freeze. Its own contract closes only \
         a session with 'no client traffic' — this client HAD traffic (fix-design §1/§2)",
    );

    // And the session must still be USABLE, not merely un-closed: a post-recovery command round-trips.
    node.send_command(session_id, 2 + BACKLOG, add_cmd(1000));
    let (seq, value) = node
        .read_response()
        .expect("a post-recovery command must still be served on the surviving session");
    assert_eq!(seq, 2 + BACKLOG, "the post-recovery response pairs with its command");
    assert_eq!(
        value,
        running + 1000,
        "the post-recovery response must continue the SAME running register sum — the session (and its \
         applied state) survived the freeze intact"
    );
    node.assert_still_open("the session must remain open while the client keeps sending commands");
}

/// PROVES (fix-design §2 constraint 4 + §3.2 — the rescue is not immortality): a session that the fix
/// correctly carries across a node freeze IS STILL closed once it then goes genuinely silent past the
/// timeout. The re-anchor re-bases a deadline; it does not remove one.
///
/// ANTI-FAKE: this is the composite that kills the lazy fix in the very scenario the lazy fix would be
/// written for. It first reproduces the RED half (the client is served across the freeze and must stay
/// open — a still-broken node fails here), and then, on that SAME rescued session, advances the logical
/// clock past the timeout with NO client traffic and requires the client to observe EOF. A "fix" that
/// re-anchors unconditionally on the cadence, or that stops timing out, or that marks a once-rescued
/// session immune, passes the first half and FAILS the second. Both halves are wire observables (a
/// correct response / an EOF), never an internal field.
#[test]
fn a_session_rescued_across_a_freeze_still_times_out_once_it_goes_silent() {
    let (mut node, clock) = start_freezable();
    let session_id = node.open_session();

    clock.freeze_node();
    for i in 1..=BACKLOG {
        node.send_command(session_id, i, add_cmd(1));
    }
    clock.set(FREEZE_NANOS);
    clock.resume_node();

    for i in 1..=BACKLOG {
        let (seq, value) = node.read_response().unwrap_or_else(|| {
            panic!("the node must answer backlog command seq={i} it drained after recovery, not close the client")
        });
        assert_eq!(seq, i, "responses pair one-per-command, in order");
        assert_eq!(value, i, "the running register sum after {i} ADD-1 commands is {i}");
    }
    node.assert_still_open(
        "the node must not evict a client whose commands it just drained and answered post-recovery \
         (the stale-anchor false eviction)",
    );

    // The rescued session now goes GENUINELY silent, well past the timeout in logical time.
    clock.set(FREEZE_NANOS + TIMEOUT_NANOS + TIMEOUT_NANOS / 10);
    node.assert_closed(
        "a session rescued across a node freeze must STILL time out once the CLIENT itself falls silent \
         past the timeout — the fix re-bases the deadline onto the fresh clock epoch, it does not grant \
         immortality. A fix that re-anchors unconditionally (or that stops timing out) fails here, and \
         a silent squatter would hold the hard cap of one session slot forever (fix-design §2 \
         constraint 4)",
    );
}

/// PROVES (fix-design §2 constraint 4 / §3.2 — THE MANDATORY NEGATIVE, the anti-regression twin of the
/// RED test): a session that dispatches NO frame across the SAME node freeze IS still closed — the
/// client observes EOF.
///
/// ANTI-FAKE: identical rig, identical freeze, identical clock jump as
/// `a_client_served_across_a_node_freeze_keeps_its_session_and_keeps_being_served` — the ONLY difference
/// is that this client sends nothing while the node is off-CPU. So the pair pins the fix's discriminator
/// exactly: "was a client frame DISPATCHED in the window since the previous clock sample?" — not "did
/// this session ever have traffic" (this one HAD pre-freeze traffic, and must still be evicted), and not
/// "always re-anchor" (which never times out and fails here). Every lazy fix that passes the RED test by
/// simply never closing a session fails at this EOF. Deleting the liveness duty entirely also fails here
/// (the session would stay open forever), so the feature cannot be phantom-wired.
#[test]
fn a_silent_session_across_the_same_node_freeze_is_still_closed() {
    let (mut node, clock) = start_freezable();
    let session_id = node.open_session();

    // The SAME healthy pre-freeze traffic as the RED test — so "the session once had traffic" cannot be
    // the discriminator a fix keys on.
    node.send_command(session_id, 1, add_cmd(10));
    let (seq, value) = node.read_response().expect("the pre-freeze command must be answered");
    assert_eq!((seq, value), (1, 10), "the pre-freeze ADD applies once");

    // The SAME freeze and the SAME clock jump — but this client sends NOTHING across it.
    clock.freeze_node();
    clock.set(FREEZE_NANOS);
    clock.resume_node();

    node.assert_closed(
        "a session that dispatched NO client frame across a 30 s span (> its 10 s timeout) MUST still be \
         CLOSED — it is genuinely silent. A fix for the stale-anchor eviction that re-anchors \
         unconditionally, or that stops timing out, trades a false eviction for a worse false RETENTION \
         (fix-design §2 constraint 4; the D14 safe default and the D15 one-slot DoS defense both depend \
         on this close)",
    );
}

/// PROVES (fix-design §2 constraint 4, the D15 DoS defense — the connection-level liveness seed survives
/// the fix): a connection that opens the socket and NEVER authenticates is still evicted across a node
/// freeze, so a silent pre-auth squatter cannot hold the hard cap of one session slot.
///
/// ANTI-FAKE: no `SESSION_CONNECT` is ever sent, so no session exists and no frame is ever dispatched —
/// the liveness deadline is seeded at CONSTRUCTION or this connection lives forever. A fix that keys its
/// re-anchor on anything looser than a dispatched client frame (say, "the connection is established", or
/// "the node is healthy after a freeze") keeps this squatter alive and FAILS here. The observable is the
/// client's EOF at the wire.
#[test]
fn a_silent_preauth_squatter_across_a_node_freeze_is_still_evicted() {
    let (mut node, clock) = start_freezable();
    // Deliberately do NOT authenticate: hold the socket open and stay silent.

    clock.freeze_node();
    clock.set(FREEZE_NANOS);
    clock.resume_node();

    node.assert_closed(
        "a connection that opened the socket but never authenticated must STILL time out and close \
         across a node freeze (the connection-level liveness seed — the D15 DoS defense for the hard cap \
         of one session slot)",
    );
}

/// PROVES (fix-design §2, the exact discriminator — the re-anchor must key on a DISPATCHED FRAME, never
/// on RECEIVED BYTES): a squatter that sends an incomplete frame during the freeze and then goes silent
/// is still evicted.
///
/// ANTI-FAKE: this is the sharpest negative in the suite, aimed at the most plausible sloppy fix. The
/// squatter sends 4 bytes — less than the 8-byte frame header — while the node is off-CPU. On resume the
/// node READS those bytes (they are real ingress traffic at the socket) but can DISPATCH nothing: the
/// frame is incomplete, so the ingress duty reports `IngressActivity::None`. A fix that re-anchors the
/// liveness deadline whenever the connection received bytes (rather than when a complete client FRAME was
/// validated) keeps this squatter alive forever on the single session slot — a trivially cheap DoS: one
/// byte per timeout window, never a valid frame, never authenticated. It FAILS here. The correct fix —
/// re-anchor only on a COMPLETE, VALID, AUTHENTICATED frame — closes it. (L5.0 widened that set by one:
/// `IngressActivity::BackPressured`, a fully validated command the node is REFUSING under back-pressure,
/// which this squatter equally cannot produce — it never gets past `classify`.) The observable is the
/// client's EOF.
#[test]
fn a_partial_frame_squatter_across_a_node_freeze_is_still_evicted() {
    let (mut node, clock) = start_freezable();

    clock.freeze_node();
    // 4 bytes of a would-be frame header (a plausible LE `len` of 40) — never completed. Fewer than the
    // 8 header bytes, so the node can classify nothing and dispatches nothing.
    node.send(&[0x28, 0x00, 0x00, 0x00]);
    clock.set(FREEZE_NANOS);
    clock.resume_node();

    node.assert_closed(
        "a squatter that sent an INCOMPLETE frame (4 bytes, never a dispatchable frame) and went silent \
         must STILL be evicted: received BYTES are not a dispatched client FRAME. A fix that re-anchors \
         the deadline on any socket read keeps this connection alive forever on the single session slot \
         — a one-byte-per-window DoS that never authenticates (D15). The re-anchor must key on a \
         dispatched IngressActivity::Command/Keepalive (fix-design §2)",
    );
}

/// PROVES (the KEEPALIVE liveness path is untouched by the fix, and the defect is specific to the CACHED
/// command anchor): a client that holds a SILENT session open with keep-alives alone keeps it across a
/// node freeze and can then still command it.
///
/// ANTI-FAKE: a keep-alive is OFF the measured command path, so the shipped code already reads the clock
/// FRESH for it and anchors the deadline to that fresh reading — which is exactly why a keep-alive'd
/// client is immune to the stale-anchor bug while a COMMANDing client is not. This test pins that
/// asymmetry so the fix cannot "repair" the command path by breaking (or by regressing to a cached
/// anchor on) the keep-alive path: the keep-alive queued during the freeze must still refresh the
/// deadline from the POST-freeze epoch. It sends NO command across the freeze, so nothing but the
/// keep-alive can be keeping the session alive; the surviving session is then proven usable by a command
/// round-trip whose value is the order-sensitive running sum.
#[test]
fn keepalives_alone_carry_a_silent_session_across_a_node_freeze() {
    let (mut node, clock) = start_freezable();
    let session_id = node.open_session();

    node.send_command(session_id, 1, add_cmd(7));
    let (seq, value) = node.read_response().expect("the pre-freeze command must be answered");
    assert_eq!((seq, value), (1, 7), "the pre-freeze ADD applies once");

    // Off-CPU; the client sends ONLY a keep-alive across the freeze (no command).
    clock.freeze_node();
    node.send_keepalive(session_id);
    clock.set(FREEZE_NANOS);
    clock.resume_node();

    node.assert_still_open(
        "a keep-alive dispatched after the node recovered must refresh the liveness deadline from the \
         POST-freeze clock epoch — a keep-alive is off the measured path and reads the clock FRESH, so it \
         is immune to the stale cached anchor. The fix must not regress it onto the cached value",
    );

    node.send_command(session_id, 2, add_cmd(3));
    let (seq, value) = node
        .read_response()
        .expect("the keep-alive'd session must still serve commands after the freeze");
    assert_eq!(seq, 2, "the response pairs with its command");
    assert_eq!(
        value, 10,
        "the running register sum is 7 + 3 = 10 — the session survived intact"
    );
}

/// PROVES (fix-design §2 constraint 3 / §3.6 — the determinism spine is untouched): a 30-second clock
/// leap across a node freeze changes NOTHING about the applied state. The response-value projection of
/// an identical command sequence is byte-for-byte identical with and without the freeze, and two fresh
/// nodes assign the same session id.
///
/// ANTI-FAKE: the response values ARE the post-apply register values — the observable projection of the
/// serialized state — and the sequence is an order-sensitive running sum, so a skipped, duplicated,
/// reordered or clock-perturbed apply cannot reproduce it. If the fix let the clock reach the log, a
/// response, or the state (or if it made the apply path depend on the liveness duty at all), the frozen
/// run's projection would diverge from the unfrozen run's despite identical ordered inputs — the exact
/// violation the correctness spine forbids (SPEC §1/§6). The projection deliberately CONTINUES PAST the
/// recovery (a final command is issued after the node is back), so the frozen run must SURVIVE the
/// freeze to produce a comparable sequence at all — which makes this test RED against the shipped
/// stale-anchor eviction too (a node that answers the backlog and then closes the client cannot answer
/// the post-recovery command). The session id is also compared: it is a node-local monotonic counter, so
/// a clock/RNG leak into it would show up as a divergence. The absolute value sequence is pinned to a
/// literal, so the equality is not a vacuous comparison of two empty runs. (The Position-0 byte-identical
/// replay of the retained log itself stays proven, unchanged, by `determinism_replay.rs` — this test adds
/// the freeze regime the fix touches.)
#[test]
fn a_node_freeze_does_not_perturb_the_deterministic_applied_state() {
    /// A fixed, byte-asymmetric, order-sensitive ADD sequence (the same shape the L2/L3.1b determinism
    /// oracles use): its running sum is a distinctive projection a constant/skipping apply cannot fake.
    /// The last operand is issued AFTER the node recovers, so the projection spans the recovery.
    const OPERANDS: [u64; 7] = [5, 9, 900, 1, 100, 7, 2];
    /// The command index (1-based `seq`) at which the node is frozen — the ones after it queue in the
    /// TCP receive buffer while the node is off-CPU.
    const FREEZE_AT_SEQ: u64 = 4;
    /// The `seq` issued only AFTER the node has recovered (and, in the shipped code, after the cadence
    /// would have falsely evicted the client).
    const POST_RECOVERY_SEQ: u64 = 7;

    /// Drive one fresh node through OPERANDS; when `freeze`, the node is taken off-CPU for a 30 s
    /// logical span mid-sequence (the commands after `FREEZE_AT_SEQ` queue in the TCP buffer and drain
    /// on resume), and the final command is issued after recovery. Returns the assigned session id and
    /// the observed response-value sequence.
    fn run(freeze: bool) -> (u64, Vec<u64>) {
        let (mut node, clock) = start_freezable();
        let session_id = node.open_session();
        let mut values = Vec::with_capacity(OPERANDS.len());

        // The commands BEFORE the freeze point, each round-tripped (so no frame is in flight when the
        // gate is armed — the `FreezeClock` precondition).
        for seq in 1..FREEZE_AT_SEQ {
            node.send_command(session_id, seq, add_cmd(OPERANDS[seq as usize - 1]));
            let (echoed, value) = node
                .read_response()
                .unwrap_or_else(|| panic!("the node must answer pre-freeze command seq={seq} (freeze={freeze})"));
            assert_eq!(
                echoed, seq,
                "responses pair one-per-command, in order (freeze={freeze})"
            );
            values.push(value);
        }

        if freeze {
            // THE FREEZE: the node goes off-CPU and the remaining commands pile up in the TCP buffer.
            clock.freeze_node();
        }
        for seq in FREEZE_AT_SEQ..POST_RECOVERY_SEQ {
            node.send_command(session_id, seq, add_cmd(OPERANDS[seq as usize - 1]));
        }
        if freeze {
            // Real time leaps 30 s across the frozen span (> the 10 s timeout), then the node resumes
            // with a stale cached clock and drains the backlog.
            clock.set(FREEZE_NANOS);
            clock.resume_node();
        }
        for seq in FREEZE_AT_SEQ..POST_RECOVERY_SEQ {
            let (echoed, value) = node.read_response().unwrap_or_else(|| {
                panic!(
                    "the node must answer command seq={seq} (freeze={freeze}) — it closed the \
                     connection instead (the stale-anchor false eviction closes a client whose commands \
                     it drained microseconds earlier)"
                )
            });
            assert_eq!(
                echoed, seq,
                "responses pair one-per-command, in order (freeze={freeze})"
            );
            values.push(value);
        }

        // The session must have SURVIVED the freeze it was served across — otherwise the two runs would
        // be compared as a full sequence against a truncated one.
        node.assert_still_open(&format!(
            "the node must still hold the session it served across the freeze (freeze={freeze}) — the \
             projection continues past the recovery"
        ));
        node.send_command(session_id, POST_RECOVERY_SEQ, add_cmd(OPERANDS[6]));
        let (echoed, value) = node.read_response().unwrap_or_else(|| {
            panic!(
                "the node must answer the POST-RECOVERY command seq={POST_RECOVERY_SEQ} \
                 (freeze={freeze}) — a stale-anchor eviction closes the client microseconds after \
                 draining its backlog, so the recovered session can no longer be commanded"
            )
        });
        assert_eq!(
            echoed, POST_RECOVERY_SEQ,
            "the post-recovery response pairs with its command"
        );
        values.push(value);

        (session_id, values)
    }

    let (plain_id, plain) = run(false);
    let (frozen_id, frozen) = run(true);

    assert_eq!(
        plain,
        vec![5, 14, 914, 915, 1015, 1022, 1024],
        "the response values must be the order-sensitive running register sum — pinning that the \
         equalities below are over real applied state, not a vacuous constant"
    );
    assert_eq!(
        frozen, plain,
        "a 30-second clock leap across a node freeze must NOT change the applied-state projection: \
         identical ordered inputs must produce identical state, forever. A divergence means the liveness \
         clock reached the log, a response, or the serialized state — the determinism spine (SPEC §1/§6) \
         and the byte-for-byte-UNCHANGED apply path (fix-design §2 constraint 3)"
    );
    assert_eq!(
        frozen_id, plain_id,
        "two fresh nodes must assign the SAME first session id whether or not one was frozen — it is a \
         node-local monotonic counter, never derived from the clock/RNG"
    );
}
