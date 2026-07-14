//! L3.0-AC1 + AC2 (anti-phantom) — the TCP-loopback round-trip must ACTUALLY cross
//! the PROCESS boundary through a connected `127.0.0.1` TCP stream; the echoed token
//! must depend on the request, the echo must genuinely live in a SEPARATE OS process,
//! and the driver's accepted stream must have `TCP_NODELAY` set (else the floor measures
//! Nagle's batching timer, not the transport).
//!
//! These drive the REAL production `TcpProbe` (the same type `floor --probe tcp`
//! instantiates) — which spawns a real `tcp-echo` child process and communicates with it
//! only over a connected loopback TCP stream — through the real `measure_rate` engine, and
//! assert on the engine's observable verdict (and, for the pid/nodelay guards, on the
//! probe's OS-observable accessors). This is the TCP analogue of the shared-memory floor's
//! `shm_crossing.rs` (cross-PROCESS, S0.4 lineage) — NOT the ring's cross-THREAD hand-off —
//! with anti-phantom axes neither a same-process thread-backed fake nor a no-op stub can
//! satisfy:
//!
//!   1. The VALUE genuinely crosses the connection (the response depends on the request):
//!      a corrupting echo child (`tcp-echo --corrupt`, which echoes `token + 1`) is
//!      DETECTED as a lost sample, because `round_trip` identity-verifies the token it
//!      reads back and the driver is transform-UNAWARE. A phantom round-trip that returned
//!      a locally-remembered / constant value, or never read the reply, cannot observe the
//!      corruption. (This is the design's mandatory negative / anti-phantom test.)
//!   2. The echo is a REAL separate PROCESS (not a thread pretending to be one): its OS PID
//!      differs from the driver's, and SIGKILL-ing that PID mid-run makes the next round
//!      trip fail (a lost sample) within the bounded read timeout. A thread fake reports the
//!      driver's own pid and survives a kill of any other pid — failing both.
//!   3. The driver's accepted stream carries `TCP_NODELAY` (the anti-Nagle correctness
//!      guard): a probe that forgot `set_nodelay(true)` would silently measure Nagle's
//!      coalescing timer instead of the transport speed-of-light.
//!
//! Intended RED: this file does not compile until Step 3 lands
//! `conclave_bench::probes::tcp` and the `tcp-echo` binary. The exact constructor /
//! accessor NAMES are a coordination point with the implementer; the un-fakeable SEMANTICS
//! asserted here are design-mandated. The surface these tests are written against:
//!
//!   * `TcpProbe::new() -> io::Result<TcpProbe>` — production, identity echo, spawns the
//!     real `tcp-echo` child, completes the accept handshake, `TCP_NODELAY` + read timeout
//!     set on the accepted stream; fallible (bind / spawn / accept can each fail).
//!   * `TcpProbe::with_corrupt_echo() -> io::Result<TcpProbe>` — spawns `tcp-echo --corrupt`
//!     (echoes `token + 1`), the anti-phantom test seam.
//!   * `TcpProbe::child_pid(&self) -> Option<u32>` — the OS pid of the spawned `tcp-echo` child
//!     (`None` only in the L3.C two-pod `--peer` mode, where the echo runs in another POD).
//!   * `TcpProbe::stream(&self) -> &std::net::TcpStream` — a shared reference to the
//!     driver's OWN accepted, connected loopback stream (the same one `round_trip` writes
//!     and reads), so a test can query its real `TCP_NODELAY` socket option via
//!     `TcpStream::nodelay()` (a `getsockopt` syscall, not a probe-owned bool a stub could
//!     hard-code).
//!   * `impl Probe for TcpProbe` whose `metric()` is `TCP_METRIC` (`"tcp-loopback-rt"`) and
//!     whose `round_trip` writes the 8-byte token, reads the 8-byte reply, and
//!     identity-verifies it equals the token sent (`Err`/`LostSample` on mismatch/timeout).
//!   * the `tcp-echo` binary (`--connect <addr> [--corrupt]`) with a fail-closed CLI.

use std::process::Command;

use conclave_bench::harness::{InvalidReason, Validity, measure_rate};
use conclave_bench::probes::tcp::TcpProbe;

/// PROVES (positive control): the REAL production TCP probe (`TcpProbe::new()`, identity
/// echo) round-trips every one of the scheduled tokens across the loopback TCP connection —
/// served by a real child process — with no loss: the honest baseline case.
///
/// ANTI-FAKE: this is the counterweight to the corruption test. An over-eager `round_trip`
/// that ALWAYS reports a mismatch (to pass the corruption test) would lose every sample here
/// and fail. So the two together pin `round_trip` to REAL token correspondence: right on
/// identity, wrong on corruption. 20_000 round-trips/second is a 50 µs period — far above any
/// plausible same-host TCP-loopback round-trip — and TCP is reliable/ordered with strictly
/// one token in flight, so a genuine loss cannot occur; `LostSample` here would mean
/// `round_trip` mis-verified a correct echo. Asserting no `LostSample` (rather than fully
/// `Valid`) keeps this robust to host jitter that could make timing occasionally
/// `Unsustainable` without any token actually lost; `point.n == 200` is likewise robust — the
/// engine records every completed sample regardless of the sustain verdict, so it drops below
/// 200 only if a round-trip was genuinely lost.
#[test]
fn real_tcp_completes_every_round_trip_with_an_identity_child() {
    let mut probe = TcpProbe::new()
        .expect("binding the loopback listener, spawning the tcp-echo child, and accepting must succeed");
    let run = measure_rate(&mut probe, 20_000, 200, 0);

    assert!(
        !matches!(run.verdict, Validity::Invalid(InvalidReason::LostSample)),
        "the real identity-echo TCP probe must not lose any round-trip — every token must \
         return unchanged across the loopback TCP connection from the echo process"
    );
    assert_eq!(
        run.point.n, 200,
        "with no sample lost, every scheduled cross-process round-trip must be recorded"
    );
}

/// PROVES (L3.0-AC1 + AC2, the anti-phantom teeth / THE MANDATORY NEGATIVE TEST): the TCP
/// round-trip genuinely reads the reply the echo PROCESS writes back over the connection — a
/// corrupting child is DETECTED as a lost sample.
///
/// ANTI-FAKE: the echo child here (`tcp-echo --corrupt`) writes back `token + 1` instead of
/// `token`. If `round_trip` really writes the token over the stream and verifies the reply it
/// `read_exact`s decodes to the token sent, EVERY sample mismatches and the run is
/// `Invalid(LostSample)`. A PHANTOM `round_trip` — one that returns `Ok` without actually
/// reading the reply, or that returns the locally-remembered token, or a constant/no-op — can
/// never observe the corruption and would report the run valid, failing this assertion. This
/// is the proof that the measured round-trip is a real cross-process dependency over the TCP
/// connection (the response depends on the request), not a stubbed constant. It is the
/// mandatory negative test for this slice: change the new component's behavior (corrupt the
/// child's echo) and the observable verdict must flip.
#[test]
fn a_corrupting_child_is_detected_so_the_round_trip_really_crosses_the_connection() {
    let mut probe = TcpProbe::with_corrupt_echo()
        .expect("binding the listener and spawning the tcp-echo --corrupt child must succeed");
    let run = measure_rate(&mut probe, 20_000, 200, 0);

    assert!(
        matches!(run.verdict, Validity::Invalid(InvalidReason::LostSample)),
        "a corrupting echo child (writes back request+1) must be detected as LostSample; a run \
         reported valid here proves round_trip never read the peer's reply off the connection \
         (a phantom round-trip that did not actually cross the TCP stream)"
    );
}

/// PROVES (cross-process proof (a), L3.0-AC2 — the S0.4 lineage): the echo genuinely runs in
/// a SEPARATE OS process — its process id differs from the driver's.
///
/// ANTI-FAKE: L3.0 is cross-PROCESS (the stronger S0.4 anti-phantom), NOT the ring's
/// cross-THREAD hand-off. An implementer who "satisfied" the loopback protocol with an
/// in-process echo thread (the cheap way to pass the identity/corruption tests) would have no
/// distinct pid to report: `child_pid()` would return either the driver's own pid
/// (`std::process::id()`) or a fabricated constant. Requiring a pid that differs from the
/// driver's forces a real spawned process. Combined with the identity/corruption tests (which
/// prove data crosses the connection) and the kill test below (which proves the peer's
/// liveness IS that process's liveness), a thread-backed fake is excluded.
#[test]
fn the_echo_runs_in_a_separate_os_process_with_a_distinct_pid() {
    let probe = TcpProbe::new().expect("binding the listener, spawning the tcp-echo child, and accepting must succeed");

    // `child_pid()` is `Option<u32>` since the L3.C two-pod floor (`--peer`), where the echo is a process in
    // ANOTHER POD that this driver did not spawn and must not reap — an honest `None` rather than a `0`
    // sentinel, because this test feeds the pid to `kill(1)`. The SPAWN path always owns a child.
    let child = probe
        .child_pid()
        .expect("the spawn path owns a tcp-echo child, so it must report that child's pid");
    let driver = std::process::id();
    assert_ne!(
        child, driver,
        "the echo must run in a SEPARATE OS process: its pid ({child}) must differ from the \
         driver's ({driver}). A thread-backed fake reporting the driver's own pid — or any \
         in-process stand-in — fails here (L3.0 is cross-process, the S0.4 lineage, not the \
         cross-thread ring)"
    );
}

/// PROVES (cross-process proof (b) / the REMOVAL negative test): the TCP echo's liveness IS a
/// real OS process's liveness — SIGKILL-ing that process mid-run makes the round-trip fail
/// within the bounded read timeout (a lost sample), not hang.
///
/// ANTI-FAKE: this removes the new component the hardest way possible — it kills the peer's OS
/// process out from under the running probe using ONLY the pid `child_pid()` reports, with
/// `kill(1)`, which the probe does not cooperate in. SIGKILL cannot be caught or ignored, so a
/// genuine child stops serving immediately: the kernel closes its socket, and the driver's
/// next `write_all`/`read_exact` errors (a reset / EOF) or times out ⇒ `LostSample`. A
/// thread-backed fake fails two ways: `child_pid()` returns a pid that is either the driver's
/// own (caught by the pre-kill guard below, which refuses to signal ourselves) or an
/// unrelated/nonexistent one (killing it leaves the in-process echo thread running, so the
/// post-kill run stays valid and this fails). Only a real, separately killable echo PROCESS
/// passes. This is stronger than a cooperative `kill_child()` method, which a thread could
/// emulate with a stop flag: the kill here comes from the OS via the reported pid, so passing
/// it REQUIRES that pid to name the process whose death stops the echo.
#[test]
fn killing_the_echo_process_makes_the_round_trip_fail_proving_it_is_a_real_process() {
    let mut probe =
        TcpProbe::new().expect("binding the listener, spawning the tcp-echo child, and accepting must succeed");

    // Precondition: the live identity child echoes cleanly before we kill it, so a post-kill
    // LostSample can only be caused by the kill (not a pre-existing fault).
    let before = measure_rate(&mut probe, 20_000, 64, 0);
    assert!(
        !matches!(before.verdict, Validity::Invalid(InvalidReason::LostSample)),
        "precondition: the live identity echo process must round-trip cleanly before the kill"
    );

    let child = probe
        .child_pid()
        .expect("the spawn path owns a tcp-echo child, so it must report that child's pid");
    let driver = std::process::id();
    // Safety guard: NEVER signal ourselves. A fake that returned the driver's own pid is
    // caught here BEFORE any kill is issued, so this test can never SIGKILL the test runner
    // even if the distinct-pid test is skipped or reordered.
    assert_ne!(
        child, driver,
        "refusing to issue kill: child_pid() returned the driver's own pid ({driver}) — the \
         echo is not a separate process (an in-process/thread fake)"
    );

    // Remove the new component: SIGKILL the echo PROCESS. `kill -9` is universal on the unix
    // dev box (macOS/Linux); success proves the OS knows the pid as a real, separately-signalable
    // process.
    let killed = Command::new("kill")
        .args(["-9", &child.to_string()])
        .output()
        .expect("issuing `kill -9 <child pid>` must be possible on a unix dev box");
    assert!(
        killed.status.success(),
        "kill -9 of the echo pid {child} must succeed — proving the OS knows it as a real, \
         separately-killable process; stderr: {}",
        String::from_utf8_lossy(&killed.stderr)
    );

    // With the peer dead, the kernel closes its end of the connection, so each scheduled
    // round-trip errors (a reset / EOF) or times out with no reply. `measure_rate` returns
    // `Invalid(LostSample)` the moment the first sample errors; the dead process guarantees at
    // least one (in practice every) sample is lost.
    let after = measure_rate(&mut probe, 20_000, 200, 0);
    assert!(
        matches!(after.verdict, Validity::Invalid(InvalidReason::LostSample)),
        "after the echo PROCESS is SIGKILL-ed, the round-trip must surface as LostSample (the \
         connection breaks / the bounded read timeout fires with no answer from the dead peer). \
         A run still reported valid here means the 'echo' outlived its own SIGKILL — i.e. \
         child_pid() did not name the process serving the connection (an in-process fake), so \
         this is not really cross-process IPC"
    );
}

/// PROVES (L3.0-AC1/AC2, the anti-Nagle correctness guard): the driver's accepted stream has
/// `TCP_NODELAY` set — so the floor measures the transport's speed-of-light, not Nagle's
/// batching timer.
///
/// ANTI-FAKE: the assertion queries the REAL socket option on the driver's OWN accepted
/// stream via `TcpStream::nodelay()` (a `getsockopt(TCP_NODELAY)` syscall reading kernel
/// state), NOT a probe-owned boolean a stub could hard-code — `stream()` hands back the exact
/// `&TcpStream` that `round_trip` writes and reads (the identity test above exercises that
/// same stream), so an implementer cannot both carry real round-trips over it AND lie about
/// its `TCP_NODELAY`. A probe that forgot `set_nodelay(true)` leaves the socket at the OS
/// default (Nagle ON ⇒ `nodelay() == false`) and fails here. Without this guard a floor could
/// report a phantom (Nagle-batched) latency and every downstream tail assertion would be
/// meaningless. (The design also sets `TCP_NODELAY` in the `tcp-echo` child; the child-side
/// option is not observable from the driver here — it is covered by the measured D10 latency
/// magnitude and the reviewer's code read.)
#[test]
fn the_accepted_stream_has_tcp_nodelay_set_so_the_floor_measures_transport_not_nagle() {
    let probe = TcpProbe::new().expect("binding the listener, spawning the tcp-echo child, and accepting must succeed");

    let nodelay = probe
        .stream()
        .nodelay()
        .expect("querying TCP_NODELAY on the driver's accepted stream must succeed");
    assert!(
        nodelay,
        "the driver's accepted TCP stream must have TCP_NODELAY set (Nagle OFF); a false here \
         means the probe forgot set_nodelay(true) and would silently measure Nagle's batching \
         timer instead of the transport — a phantom latency floor"
    );
}

/// PROVES (L3.0-AC2, fail-closed / no-stub): the `tcp-echo` child binary FAILS CLOSED on a bad
/// `--connect` — it exits NON-ZERO (never exits 0, never hangs) when its required connect
/// target is missing.
///
/// ANTI-FAKE: `tcp-echo` is a measurement-only peer that must fail closed on bad input (L3.0-AC2
/// / design §7 axis 3: "no stub, no silent no-op"). Invoked with NO `--connect` target, and
/// with `--connect` present but valueless, a correctly-built child rejects the CLI immediately
/// and exits FAILURE — a pure-CLI, zero-network, zero-DNS check with no hang. A stub `tcp-echo`
/// that exits 0 regardless (or that ignores its arguments and blocks) fails this: exit 0 trips
/// `!success`, and a hang trips the test as a wedge. This is the observable, deterministic
/// fail-closed proof; the `new()`-level missing-binary path fails closed through the same
/// `resolve_echo_binary` discipline the shm floor uses (reviewer code read), and a bad connect
/// TARGET fails closed through the driver's bounded accept handshake.
#[test]
fn tcp_echo_fails_closed_on_a_bad_connect_no_stub_no_hang() {
    // No arguments at all: the required `--connect` is absent ⇒ hard CLI error ⇒ exit non-zero.
    let no_args = Command::new(env!("CARGO_BIN_EXE_tcp-echo"))
        .output()
        .expect("the tcp-echo binary must be invocable");
    assert!(
        !no_args.status.success(),
        "tcp-echo with no --connect must fail closed (exit non-zero); a zero exit means it is a \
         stub that ignores its required connect target. stdout: {}\nstderr: {}",
        String::from_utf8_lossy(&no_args.stdout),
        String::from_utf8_lossy(&no_args.stderr)
    );

    // `--connect` present but with no following value ⇒ hard CLI error ⇒ exit non-zero.
    let missing_value = Command::new(env!("CARGO_BIN_EXE_tcp-echo"))
        .arg("--connect")
        .output()
        .expect("the tcp-echo binary must be invocable");
    assert!(
        !missing_value.status.success(),
        "tcp-echo with a valueless --connect must fail closed (exit non-zero); a zero exit means \
         the CLI does not fail closed on a bad connect argument. stdout: {}\nstderr: {}",
        String::from_utf8_lossy(&missing_value.stdout),
        String::from_utf8_lossy(&missing_value.stderr)
    );
}

/// PROVES (SPEC §7 security, round-1 FIND-1-3): the `tcp-echo` peer REFUSES a non-loopback
/// `--connect` target — the module doc's "MUST NEVER accept a peer/attacker-supplied target"
/// enforced at the single `echo_serve` choke point, not merely documented.
///
/// ANTI-FAKE: the target is `192.0.2.1:80`, a guaranteed-non-routable RFC-5737 TEST-NET-1
/// address, so the `is_loopback()` guard fires DETERMINISTICALLY (with `InvalidInput`, BEFORE
/// any `connect` attempt). The assertion is on the guard's error MESSAGE (stderr names the
/// loopback refusal), NEVER on connect timing — so it can neither flake on a slow connect nor
/// pass by accident on a connect failure to a real host. A `tcp-echo` that dropped the loopback
/// guard would instead attempt the connect and fail with a DIFFERENT error (or hang on the
/// timeout), failing the "non-loopback" message assertion. Deleting the `is_loopback()` guard in
/// `echo_serve` (bench/src/probes/tcp.rs) is exactly the mutation this test detects.
#[test]
fn tcp_echo_refuses_a_non_loopback_connect_target() {
    // 192.0.2.1 is RFC-5737 TEST-NET-1: guaranteed non-routable, so the guard's is_loopback()
    // check fails IMMEDIATELY (InvalidInput) before any connect — deterministic, no network,
    // no timeout dependence.
    let output = Command::new(env!("CARGO_BIN_EXE_tcp-echo"))
        .args(["--connect", "192.0.2.1:80"])
        .output()
        .expect("the tcp-echo binary must be invocable");

    let stdout = String::from_utf8_lossy(&output.stdout).into_owned();
    let stderr = String::from_utf8_lossy(&output.stderr).into_owned();
    assert!(
        !output.status.success(),
        "tcp-echo must REFUSE a non-loopback --connect target (exit non-zero); a zero exit means \
         the loopback guard is missing and the measurement peer would connect to an \
         attacker-supplied off-host target. stdout: {stdout}\nstderr: {stderr}"
    );
    assert!(
        stderr.contains("non-loopback"),
        "the refusal must NAME the loopback constraint (the echo_serve is_loopback() guard), not \
         some other error — proving it fails on the NON-LOOPBACK target specifically, before any \
         connect attempt. stderr: {stderr}"
    );
}

/// PROVES (L3.0-AC2, fail-closed construction / no-stub, round-1 FIND-1-5): `TcpProbe::new()`
/// FAILS CLOSED when the `tcp-echo` child binary cannot be located — the `resolve_echo_binary`
/// `NotFound` path — rather than stubbing a fake echo or hanging.
///
/// ANTI-FAKE / why this exact shape: `resolve_echo_binary` locates `tcp-echo` RELATIVE TO
/// `current_exe()` (next to the running binary, else one dir up), NOT relative to the CWD — so a
/// "run from an empty CWD" test would be VACUOUS (the binary is always found next to the test
/// runner, and `new()` would SUCCEED). The only genuine, deterministic way to drive the NotFound
/// path is to run a REAL `floor` binary — the production entry point that constructs
/// `TcpProbe::new()` — from a location whose sibling AND parent both lack `tcp-echo`: copy
/// `floor` into a fresh isolated temp dir with no `tcp-echo` near it, and `floor --probe tcp`
/// must exit NON-ZERO naming the resolution failure. A stub floor/probe that fabricated an echo
/// would exit 0 here; this closes the missing-binary fail-closed path through the production
/// entry point (mirrors the shm/udp resolve-first discipline).
///
/// No `floor_serial()` lock is needed (contrast the `floor_*_probe` e2e sweeps): this invocation
/// fails at `resolve_echo_binary()` — the FIRST thing construction does — BEFORE binding any
/// socket, spawning any child, or running any sweep, so it cannot oversubscribe the box (the
/// DEBT-3 flake the lock prevents). It exits in milliseconds regardless of box load.
#[test]
fn tcp_probe_new_fails_closed_when_the_tcp_echo_binary_is_missing() {
    // A fresh, isolated dir tree with NO `tcp-echo` anywhere near it. `floor` is copied into the
    // `sub` leaf, so resolve_echo_binary's two candidates — `<sub>/tcp-echo` and its parent
    // `<base>/tcp-echo` — are BOTH absent (we own `<base>`), regardless of what the system temp
    // root happens to contain. This is the genuine NotFound trigger the CWD approach cannot reach.
    let base = std::env::temp_dir().join(format!("conclave-tcp-nobinary-{}", std::process::id()));
    let sub = base.join("sub");
    let _ = std::fs::remove_dir_all(&base); // best-effort clear of a prior aborted run
    std::fs::create_dir_all(&sub).expect("must be able to create the isolated no-binary dir tree");

    // fs::copy preserves the exec bit on unix, so the copied floor is runnable; it is an
    // independent file (not a symlink), so its `current_exe()` resolves to this isolated path.
    let floor_copy = sub.join("floor");
    std::fs::copy(std::path::Path::new(env!("CARGO_BIN_EXE_floor")), &floor_copy)
        .expect("must be able to copy the floor binary into the isolated no-binary dir");

    let out = base.join("unused-artifact.json");
    let output = Command::new(&floor_copy)
        .args([
            "--probe",
            "tcp",
            "--out",
            out.to_str().unwrap(),
            "--n",
            "1",
            "--env-note",
            "l3.0-missing-binary",
            "--run",
            "l3.0-tcp-missing-binary",
        ])
        .output()
        .expect("the copied floor binary must be invocable");

    let stdout = String::from_utf8_lossy(&output.stdout).into_owned();
    let stderr = String::from_utf8_lossy(&output.stderr).into_owned();

    // Best-effort cleanup BEFORE the assertions own the verdict, so a cleanup failure cannot mask
    // a real result. (floor fails before writing the artifact, so `out` never exists.)
    let _ = std::fs::remove_dir_all(&base);

    assert!(
        !output.status.success(),
        "floor --probe tcp must FAIL CLOSED (exit non-zero) when the tcp-echo binary cannot be \
         located — a zero exit means construction stubbed a fake echo instead of erroring. \
         stdout: {stdout}\nstderr: {stderr}"
    );
    assert!(
        stderr.contains("could not locate the `tcp-echo` binary"),
        "the failure must NAME the tcp-echo resolution error (the resolve_echo_binary NotFound \
         path), proving construction fails closed on a MISSING binary specifically, not on some \
         other error. stderr: {stderr}"
    );
}
