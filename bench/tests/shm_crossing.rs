//! S0.4 AC5 + AC7 (anti-phantom) — the same-host shared-memory IPC round trip must
//! ACTUALLY cross the PROCESS boundary through the `MAP_SHARED` region; the echoed
//! token must depend on the request, AND the echo must genuinely live in a SEPARATE OS
//! process.
//!
//! These drive the REAL production `ShmProbe` (the same type `floor --probe shm`
//! instantiates) — which spawns a real `shm-echo` child process and communicates with
//! it only through an mmap'd region — through the real `measure_rate` engine, and
//! assert on the engine's observable verdict. This is the cross-PROCESS analogue of the
//! ring (AC2, cross-THREAD) and UDP (AC3, cross-socket) crossing tests, with TWO
//! anti-phantom axes, neither of which a thread-backed or no-op fake can satisfy:
//!
//!   1. The VALUE genuinely crosses the region (the response depends on the request):
//!      a corrupting echo child (`--corrupt`, which echoes `token + 1`) is DETECTED as
//!      a lost sample, because `round_trip` identity-verifies the token it reads back
//!      and the driver is transform-UNAWARE. A phantom round-trip that returned a
//!      locally-remembered/constant value, or never read the region, cannot observe the
//!      corruption. (This is the design's mandatory negative / anti-phantom test.)
//!   2. The echo is a REAL separate PROCESS (not a thread pretending to be one): its OS
//!      PID differs from the driver's, and SIGKILL-ing that PID mid-run makes the next
//!      round trip fail by its bounded deadline (a lost sample). A thread fake reports
//!      the driver's own pid and survives a kill of any other pid — failing both.
//!
//! Intended RED: this file does not compile until Step 3 lands
//! `conclave_bench::probes::shm` with `ShmProbe::new()` (production, identity echo,
//! spawns the real `shm-echo` child, fallible ⇒ `io::Result`), the corrupting-child
//! seam `ShmProbe::with_corrupt_echo()` (spawns `shm-echo --corrupt`), and the OS-PID
//! accessor `ShmProbe::child_pid()`. The exact constructor / accessor NAMES are a
//! coordination point with the implementer; the un-fakeable SEMANTICS asserted here are
//! design-mandated: `round_trip` verifies the echoed token so a corrupt child is
//! detected and a phantom cannot be, and the echo lives in a distinct, separately
//! killable OS process.

use std::process::Command;

use conclave_bench::harness::{InvalidReason, Validity, measure_rate};
use conclave_bench::probes::shm::ShmProbe;

/// PROVES (positive control): the REAL production shm probe (`ShmProbe::new()`, identity
/// echo) round-trips every one of the scheduled tokens through the shared-memory region
/// — served by a real child process — with no loss: the honest baseline case.
///
/// ANTI-FAKE: this is the counterweight to the corruption test. An over-eager
/// `round_trip` that ALWAYS reports a mismatch (to pass the corruption test) would lose
/// every sample here and fail. So the two together pin `round_trip` to REAL token
/// correspondence: right on identity, wrong on corruption. 20_000 round-trips/second is
/// a 50µs period — far above any plausible same-host shared-memory round-trip — and with
/// strictly one token in flight the region cannot overflow, so a genuine loss cannot
/// occur; `LostSample` here would mean `round_trip` mis-verified a correct echo.
/// Asserting no `LostSample` (rather than fully `Valid`) keeps this robust to host jitter
/// that could make timing occasionally `Unsustainable` without any token actually lost;
/// `point.n == 200` is likewise robust — the engine records every completed sample
/// regardless of the sustain verdict, so it drops below 200 only if a round-trip was
/// genuinely lost.
#[test]
fn real_shm_completes_every_round_trip_with_an_identity_child() {
    let mut probe =
        ShmProbe::new().expect("mapping the MAP_SHARED region and spawning the shm-echo child must succeed");
    let run = measure_rate(&mut probe, 20_000, 200, 0);

    assert!(
        !matches!(run.verdict, Validity::Invalid(InvalidReason::LostSample)),
        "the real identity-echo shm probe must not lose any round-trip — every token must \
         return unchanged through the shared-memory region from the echo process"
    );
    assert_eq!(
        run.point.n, 200,
        "with no sample lost, every scheduled cross-process round-trip must be recorded"
    );
}

/// PROVES (AC5 + AC7, the anti-phantom teeth / THE MANDATORY NEGATIVE TEST): the shm
/// round-trip genuinely reads the token the echo PROCESS writes back into the region — a
/// corrupting child is DETECTED as a lost sample.
///
/// ANTI-FAKE: the echo child here (`shm-echo --corrupt`) writes back `token + 1` instead
/// of `token`. If `round_trip` really publishes the token into the region and verifies
/// the value it reads back corresponds to the token sent, EVERY sample mismatches and the
/// run is `Invalid(LostSample)`. A PHANTOM `round_trip` — one that returns `Ok` without
/// actually observing the peer's write, or that returns the locally-remembered token, or
/// a constant/no-op — can never observe the corruption and would report the run valid,
/// failing this assertion. This is the proof that the measured round-trip is a real
/// cross-process dependency through the mapped region (the response depends on the
/// request), not a stubbed constant. It is the mandatory negative test for this slice:
/// change the new component's behavior (corrupt the child's echo) and the observable
/// verdict must flip.
#[test]
fn a_corrupting_child_is_detected_so_the_round_trip_really_crosses_the_region() {
    let mut probe = ShmProbe::with_corrupt_echo()
        .expect("mapping the region and spawning the shm-echo --corrupt child must succeed");
    let run = measure_rate(&mut probe, 20_000, 200, 0);

    assert!(
        matches!(run.verdict, Validity::Invalid(InvalidReason::LostSample)),
        "a corrupting echo child (writes back request+1) must be detected as LostSample; a \
         run reported valid here proves round_trip never read the peer's write out of the \
         region (a phantom round-trip that did not actually cross the shared memory)"
    );
}

/// PROVES (cross-process proof (a), SPEC §10 AC5 vs AC2): the echo genuinely runs in a
/// SEPARATE OS process — its process id differs from the driver's.
///
/// ANTI-FAKE: AC5 is IPC (cross-PROCESS), NOT the ring's cross-THREAD hand-off. An
/// implementer who "satisfied" the region protocol with an in-process echo thread (the
/// cheap way to pass the identity/corruption tests) would have no distinct pid to report:
/// `child_pid()` would return either the driver's own pid (`std::process::id()`) or a
/// fabricated constant. Requiring a pid that differs from the driver's forces a real
/// spawned process. Combined with the identity/corruption tests (which prove data crosses
/// the region) and the kill test below (which proves the peer's liveness is that
/// process's liveness), a thread-backed fake is excluded.
#[test]
fn the_echo_runs_in_a_separate_os_process_with_a_distinct_pid() {
    let probe = ShmProbe::new().expect("mapping the region and spawning the shm-echo child must succeed");

    let child = probe.child_pid();
    let driver = std::process::id();
    assert_ne!(
        child, driver,
        "the echo must run in a SEPARATE OS process: its pid ({child}) must differ from the \
         driver's ({driver}). A thread-backed fake reporting the driver's own pid — or any \
         in-process stand-in — fails here (this is IPC, SPEC §10 AC5, not the cross-thread \
         ring of AC2)"
    );
}

/// PROVES (cross-process proof (b) / the REMOVAL negative test): the shared-memory echo's
/// liveness IS a real OS process's liveness — SIGKILL-ing that process mid-run makes the
/// round-trip fail by its bounded deadline (a lost sample).
///
/// ANTI-FAKE: this removes the new component the hardest way possible — it kills the
/// peer's OS process out from under the running probe using ONLY the pid `child_pid()`
/// reports, with `kill(1)`, which the probe does not cooperate in. SIGKILL cannot be
/// caught or ignored, so a genuine child stops executing its echo loop immediately: the
/// region's echoed cell freezes and every subsequent `round_trip` spins to its deadline
/// with no answer ⇒ `LostSample`. A thread-backed fake fails two ways: `child_pid()`
/// returns a pid that is either the driver's own (caught by the pre-kill guard below,
/// which refuses to signal ourselves) or an unrelated/nonexistent one (killing it leaves
/// the in-process echo thread running, so the post-kill run stays valid and this fails).
/// Only a real, separately killable echo PROCESS passes. This is stronger than a
/// cooperative `kill_child()` method, which a thread could emulate with a stop flag: the
/// kill here comes from the OS via the reported pid, so passing it REQUIRES that pid to
/// name the process whose death stops the echo.
#[test]
fn killing_the_echo_process_makes_the_round_trip_fail_proving_it_is_a_real_process() {
    let mut probe = ShmProbe::new().expect("mapping the region and spawning the shm-echo child must succeed");

    // Precondition: the live identity child echoes cleanly before we kill it, so a
    // post-kill LostSample can only be caused by the kill (not a pre-existing fault).
    let before = measure_rate(&mut probe, 20_000, 64, 0);
    assert!(
        !matches!(before.verdict, Validity::Invalid(InvalidReason::LostSample)),
        "precondition: the live identity echo process must round-trip cleanly before the kill"
    );

    let child = probe.child_pid();
    let driver = std::process::id();
    // Safety guard: NEVER signal ourselves. A fake that returned the driver's own pid is
    // caught here BEFORE any kill is issued, so this test can never SIGKILL the test
    // runner even if the distinct-pid test is skipped or reordered.
    assert_ne!(
        child, driver,
        "refusing to issue kill: child_pid() returned the driver's own pid ({driver}) — the \
         echo is not a separate process (an in-process/thread fake)"
    );

    // Remove the new component: SIGKILL the echo PROCESS. `kill -9` is universal on the
    // unix dev box (macOS/Linux); success proves the OS knows the pid as a real,
    // separately-signalable process.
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

    // With the peer dead, the region's echoed cell can never change again, so each
    // scheduled round-trip spins to its bounded deadline with no answer. `measure_rate`
    // returns `Invalid(LostSample)` the moment the first sample errors; the dead process
    // guarantees at least one (in practice every) sample is lost.
    let after = measure_rate(&mut probe, 20_000, 200, 0);
    assert!(
        matches!(after.verdict, Validity::Invalid(InvalidReason::LostSample)),
        "after the echo PROCESS is SIGKILL-ed, the round-trip must surface as LostSample (the \
         bounded deadline fires with no answer from the dead peer). A run still reported valid \
         here means the 'echo' outlived its own SIGKILL — i.e. child_pid() did not name the \
         process serving the region (an in-process fake), so this is not really cross-process IPC"
    );
}

/// PROVES (security regression, round-3 FIND-2-1): the echo child's re-open-by-name refuses
/// to traverse a symlink swapped in at the region path — `Region::open` on a path whose final
/// component is a symlink fails closed with `ELOOP` and never maps or writes the link target.
/// This is the re-open-side complement of the driver's create-side `O_EXCL` (the S0.3
/// confused-deputy lesson, extended to the child).
///
/// ANTI-FAKE: this pins the load-bearing `custom_flags(libc::O_NOFOLLOW)` on `Region::open`
/// (bench/src/probes/shm.rs) against a silent refactor. The victim file is ≥ one page, so
/// WITHOUT `O_NOFOLLOW` the open would follow the symlink, succeed, and map the target
/// `MAP_SHARED` (returning `Ok`) — which flips the `err()`/`ELOOP` assertion red. Deleting that
/// one flag is exactly the mutation the orchestrator runs; this test is its detector. The
/// victim-integrity check is the second proof: even in refusal the target's bytes are
/// untouched (the open fails before any mapping), so the child can never be tricked into
/// mapping/writing an arbitrary file on a shared host.
#[cfg(unix)]
#[test]
fn region_open_refuses_a_symlinked_path_so_the_child_cannot_be_confused_deputied() {
    use conclave_bench::probes::shm::Region;
    use std::io::Write;

    // A page-plus of known bytes: ≥ one page so that WITHOUT O_NOFOLLOW the follow-through
    // open+map would SUCCEED (a sub-page target could incidentally fail to map at PAGE_BYTES),
    // leaving the ELOOP refusal the sole thing the O_NOFOLLOW flag is responsible for.
    let victim_bytes = vec![0xA5u8; 8192];
    let pid = std::process::id();
    let victim = std::env::temp_dir().join(format!("conclave-shm-nofollow-{pid}-victim"));
    let link = std::env::temp_dir().join(format!("conclave-shm-nofollow-{pid}-link"));

    // Fresh scratch: clear any stale artifacts from a previously aborted run (best effort).
    let _ = std::fs::remove_file(&victim);
    let _ = std::fs::remove_file(&link);

    // Create the victim FAIL-CLOSED, mirroring the production probe's `create_new(true)`
    // (O_CREAT|O_EXCL) discipline — the very confused-deputy idiom this test polices. A plain
    // `fs::write` after a best-effort remove would FOLLOW a foreign-owned symlink a hostile
    // co-tenant planted at this predictable /tmp path (the remove fails under the sticky bit,
    // then the write redirects); O_EXCL instead fails loudly with EEXIST on ANY pre-existing
    // path (a symlink included), never a silent redirect.
    std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&victim)
        .expect("must be able to create the victim file (O_EXCL, fails closed on a planted symlink)")
        .write_all(&victim_bytes)
        .expect("must be able to write the victim file");
    std::os::unix::fs::symlink(&victim, &link).expect("must be able to create the symlink at the region path");

    let result = Region::open(&link);

    // Read the target back for the integrity assertion BEFORE cleanup, so a cleanup failure
    // cannot mask a corruption.
    let after = std::fs::read(&victim).expect("must be able to read the victim file back");

    // Cleanup (best effort; the assertions below own the verdict).
    let _ = std::fs::remove_file(&link);
    let _ = std::fs::remove_file(&victim);

    let error = result
        .err()
        .expect("Region::open must REFUSE a symlinked final path component (O_NOFOLLOW), not follow and map it");
    assert_eq!(
        error.raw_os_error(),
        Some(libc::ELOOP),
        "the refusal must be O_NOFOLLOW's ELOOP (the load-bearing custom_flags(libc::O_NOFOLLOW) \
         on Region::open); a different errno — or an Ok — means the flag was dropped or the open \
         reached the link target. got: {error:?}"
    );
    assert_eq!(
        after, victim_bytes,
        "the symlink target's bytes must be UNCHANGED — Region::open must fail before mapping, so \
         the child can never be tricked into mapping/writing an arbitrary file (the S0.3 \
         confused-deputy lesson, re-open side)"
    );
}
