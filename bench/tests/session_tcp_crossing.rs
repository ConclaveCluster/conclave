//! L3.1a — the `session-tcp-rt` round-trip must ACTUALLY cross a fail-closed session handshake +
//! command/response over a REAL TCP connection to a REAL `conclave-node` child PROCESS running the
//! REAL `SessionNode`; the response must be the STATE the node applied (state-entangled, stronger than
//! an identity echo). This is the probe-level anti-phantom, the S0.4/L2/L3.0 lineage.
//!
//! These drive the production `SessionTcpProbe` (the same type `floor --probe session` instantiates)
//! through the real `measure_rate` engine and assert on the engine's observable verdict (and, for the
//! pid/kill/CLI guards, on OS-observable process facts). Anti-phantom axes neither a same-process fake
//! nor a stub can satisfy:
//!   1. The response depends on the applied STATE: a `--corrupt` node (perturbs the applied value) is
//!      DETECTED as a lost sample — the design's mandatory negative.
//!   2. The node is a REAL separate PROCESS: its pid differs from the driver's, and SIGKILL-ing it
//!      mid-run makes the next round-trip fail (a lost sample) within the bounded read timeout.
//!   3. The `conclave-node` child fails CLOSED on a bad CLI (no stub, no hang).
//!
//! Because `SessionTcpProbe::new()` performs the D15 SESSION_CONNECT handshake with the KNOWN token
//! before measurement, a successful construction ALSO proves the fail-closed auth admitted the correct
//! token (the happy side of the handshake), end-to-end through a real socket.
//!
//! INTENDED RED until Step 3 lands `conclave_bench::probes::session_tcp` and the `conclave-node`
//! binary. The constructor/accessor NAMES are a coordination point with the implementer; the
//! un-fakeable SEMANTICS are design-mandated (design §8). The surface written against:
//!   * `SessionTcpProbe::new() -> io::Result<SessionTcpProbe>` — production: spawns the `conclave-node`
//!     child, accepts, sets TCP_NODELAY + read timeout, performs the SESSION_CONNECT handshake (session
//!     OPEN) in `new()`; `round_trip` sends `SESSION_COMMAND{session_id, seq++, ADD}` and verifies the
//!     `SESSION_RESPONSE`'s echoed seq AND value == a driver-local running count (state-entangled).
//!   * `SessionTcpProbe::with_corrupt_node() -> io::Result<SessionTcpProbe>` — spawns `conclave-node
//!     --corrupt` (a node that perturbs the applied value), the anti-phantom seam.
//!   * `SessionTcpProbe::child_pid(&self) -> u32` — the OS pid of the `conclave-node` child.
//!   * `impl Probe` whose `metric()` is `SESSION_TCP_METRIC` (`"session-tcp-rt"`).

use std::process::Command;

use conclave_bench::harness::{InvalidReason, Validity, measure_rate};
use conclave_bench::probes::session_tcp::SessionTcpProbe;

/// A 50 µs period (20k round-trips/sec) — comfortably above any same-host framed-session TCP round-trip
/// (~14 µs class), and reliable/ordered with one command in flight, so a `LostSample` here can only mean
/// a mis-verified response, a dead peer, or a broken handshake — never a genuine transport loss.
const RATE: u64 = 20_000;

/// PROVES (positive control + the happy handshake): the REAL production session probe
/// (`SessionTcpProbe::new()`, identity node) completes EVERY scheduled round-trip through the real
/// `conclave-node` child — SESSION_CONNECT (correct token) → OPEN, then COMMAND → RESPONSE with the
/// value tracking the applied register — with no loss.
///
/// ANTI-FAKE: this is the counterweight to the corruption test — a `round_trip` that ALWAYS reported a
/// mismatch (to pass corruption) loses every sample here and fails. Because `new()` performs the D15
/// handshake with the known token, its success proves the fail-closed auth ADMITTED the correct token
/// end-to-end (a node that rejected everything could not OPEN, and `new()` would fail). Asserting no
/// `LostSample` (not full `Valid`) stays robust to host jitter that could make timing `Unsustainable`
/// without any sample lost; `point.n == 200` is robust — every completed sample is recorded regardless
/// of the sustain verdict.
#[test]
fn real_session_probe_completes_every_round_trip_through_the_real_node() {
    let mut probe = SessionTcpProbe::new().expect(
        "spawning the conclave-node child, accepting, and completing the SESSION_CONNECT handshake must succeed",
    );
    let run = measure_rate(&mut probe, RATE, 200, 0);

    assert!(
        !matches!(run.verdict, Validity::Invalid(InvalidReason::LostSample)),
        "the real identity session probe must not lose any round-trip — every COMMAND must be answered \
         with a RESPONSE whose value tracks the applied register (the handshake must OPEN first)"
    );
    assert_eq!(
        run.point.n, 200,
        "with no sample lost, every scheduled session round-trip must be recorded"
    );
}

/// PROVES (design §8, the state-entangled anti-phantom / THE MANDATORY NEGATIVE): the round-trip
/// genuinely crosses append + apply in the node PROCESS — a `--corrupt` node that perturbs the applied
/// value is DETECTED as a lost sample, because the response is the STATE the node applied, not an echo.
///
/// ANTI-FAKE: `SessionTcpProbe::with_corrupt_node()` spawns `conclave-node --corrupt`, which still
/// authenticates (the corruption is in apply) but responds with a perturbed value. Since `round_trip`
/// is transform-UNAWARE and verifies the response against a driver-local running count, EVERY sample
/// mismatches and the run is `Invalid(LostSample)`. A phantom round-trip — one that returned `Ok`
/// without reading the reply, echoed a constant, or returned the locally-remembered value — could never
/// observe the corruption and would report the run valid, failing this. This is the mandatory negative:
/// change the new component's behavior (corrupt the node's apply) and the observable verdict flips.
#[test]
fn a_corrupting_node_is_detected_so_the_round_trip_really_crosses_apply() {
    let mut probe = SessionTcpProbe::with_corrupt_node()
        .expect("spawning the conclave-node --corrupt child and completing the handshake must succeed");
    let run = measure_rate(&mut probe, RATE, 200, 0);

    assert!(
        matches!(run.verdict, Validity::Invalid(InvalidReason::LostSample)),
        "a corrupting node (perturbs the applied value it responds with) must be detected as \
         LostSample; a run reported valid here proves round_trip never observed the applied state \
         (a phantom that did not actually cross the node's append + apply)"
    );
}

/// PROVES (design §8, cross-process proof (a)): the node genuinely runs in a SEPARATE OS process — its
/// pid differs from the driver's.
///
/// ANTI-FAKE: an implementer who "satisfied" the session protocol with an in-process node thread (the
/// cheap way to pass the identity/corruption tests) would have no distinct pid: `child_pid()` would
/// return the driver's own pid or a fabricated constant. Requiring a pid that differs from the driver's
/// forces a real spawned process — the L3.0/S0.4 lineage. Combined with the corruption test (data
/// crosses) and the kill test below (the peer's liveness IS that process's), a thread-backed fake is
/// excluded.
#[test]
fn the_node_runs_in_a_separate_os_process_with_a_distinct_pid() {
    let probe =
        SessionTcpProbe::new().expect("spawning the conclave-node child and completing the handshake must succeed");
    let child = probe
        .child_pid()
        .expect("a SPAWN-mode probe owns its node child, so it must report that child's pid");
    let driver = std::process::id();
    assert_ne!(
        child, driver,
        "the node must run in a SEPARATE OS process: its pid ({child}) must differ from the driver's \
         ({driver}). A thread-backed fake reporting the driver's own pid fails here (L3.1a is \
         cross-process, the L3.0/S0.4 lineage)"
    );
}

/// PROVES (design §8, cross-process proof (b) / the REMOVAL negative): the node's liveness IS a real OS
/// process's liveness — SIGKILL-ing that process mid-run makes the round-trip fail (a lost sample)
/// within the bounded read timeout, not hang.
///
/// ANTI-FAKE: this removes the new component the hardest way — it kills the node's OS process using
/// ONLY the pid `child_pid()` reports, via `kill(1)` (external, the probe does not cooperate). SIGKILL
/// cannot be caught, so a genuine node stops serving immediately: the kernel closes its socket and the
/// driver's next round-trip errors/times out ⇒ `LostSample`. A thread-backed fake fails two ways:
/// `child_pid()` returns the driver's own pid (caught by the pre-kill self-pid guard, which refuses to
/// signal ourselves) or an unrelated pid (killing it leaves the in-process node running, so the run
/// stays valid and this fails). Only a real, separately-killable node PROCESS passes.
#[test]
fn killing_the_node_process_makes_the_round_trip_fail_proving_it_is_a_real_process() {
    let mut probe =
        SessionTcpProbe::new().expect("spawning the conclave-node child and completing the handshake must succeed");

    // Precondition: the live node round-trips cleanly before the kill, so a post-kill LostSample can
    // only be caused by the kill (not a pre-existing fault).
    let before = measure_rate(&mut probe, RATE, 64, 0);
    assert!(
        !matches!(before.verdict, Validity::Invalid(InvalidReason::LostSample)),
        "precondition: the live node process must round-trip cleanly before the kill"
    );

    let child = probe
        .child_pid()
        .expect("a SPAWN-mode probe owns its node child, so it must report that child's pid");
    let driver = std::process::id();
    // Safety guard: NEVER signal ourselves — a fake returning the driver's own pid is caught here
    // BEFORE any kill, so this test can never SIGKILL the test runner.
    assert_ne!(
        child, driver,
        "refusing to issue kill: child_pid() returned the driver's own pid ({driver}) — the node is not \
         a separate process (an in-process/thread fake)"
    );

    let killed = Command::new("kill")
        .args(["-9", &child.to_string()])
        .output()
        .expect("issuing `kill -9 <child pid>` must be possible on a unix dev box");
    assert!(
        killed.status.success(),
        "kill -9 of the node pid {child} must succeed — proving the OS knows it as a real, \
         separately-killable process; stderr: {}",
        String::from_utf8_lossy(&killed.stderr)
    );

    let after = measure_rate(&mut probe, RATE, 200, 0);
    assert!(
        matches!(after.verdict, Validity::Invalid(InvalidReason::LostSample)),
        "after the node PROCESS is SIGKILL-ed, the round-trip must surface as LostSample (the \
         connection breaks / the bounded read timeout fires with no answer). A run still valid here \
         means the 'node' outlived its own SIGKILL — child_pid() did not name the serving process (an \
         in-process fake), so this is not really cross-process"
    );
}

/// PROVES (design §8, fail-closed CLI / no-stub): the `conclave-node` child binary FAILS CLOSED on a bad
/// `--connect` — it exits NON-ZERO (never 0, never hangs) when its required connect target is missing.
///
/// ANTI-FAKE: `conclave-node` is a measurement peer that must fail closed on bad input (design §7/§8:
/// no stub, no silent no-op). Invoked with NO `--connect`, and with `--connect` present but valueless,
/// a correctly-built child rejects the CLI immediately and exits FAILURE — a pure-CLI, zero-network,
/// no-hang check. A stub `conclave-node` that exits 0 regardless (or ignores its args and blocks) fails
/// this: exit 0 trips `!success`, a hang wedges the test. This closes the fail-closed-CLI path through
/// the real child binary (mirrors `tcp-echo`/`shm-echo`).
#[test]
fn conclave_node_fails_closed_on_a_bad_connect_no_stub_no_hang() {
    let no_args = Command::new(env!("CARGO_BIN_EXE_conclave-node"))
        .output()
        .expect("the conclave-node binary must be invocable");
    assert!(
        !no_args.status.success(),
        "conclave-node with no --connect must fail closed (exit non-zero); a zero exit means it is a \
         stub that ignores its required connect target. stdout: {}\nstderr: {}",
        String::from_utf8_lossy(&no_args.stdout),
        String::from_utf8_lossy(&no_args.stderr)
    );

    let missing_value = Command::new(env!("CARGO_BIN_EXE_conclave-node"))
        .arg("--connect")
        .output()
        .expect("the conclave-node binary must be invocable");
    assert!(
        !missing_value.status.success(),
        "conclave-node with a valueless --connect must fail closed (exit non-zero). stdout: {}\nstderr: {}",
        String::from_utf8_lossy(&missing_value.stdout),
        String::from_utf8_lossy(&missing_value.stderr)
    );
}
