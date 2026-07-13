//! S0.1 AC1 + AC7 — the open-loop, CO-corrected engine driven through its intended
//! `Probe` seam with controlled test probes.
//!
//! The engine is measured through the SAME `measure_rate` / `run_probe` entry points
//! `floor` calls; the controlled probes (a stall probe, a slow probe, an erroring
//! probe) are the DESIGN'S intended seam for exercising the honesty properties — NOT
//! a bypass. Every assertion is on the engine's OWN observable output: the recorded
//! tail on the `RateRun` point, the `Validity` verdict, and the assembled
//! `RunArtifact` the real differ then judges. No engine internal is inspected.
//!
//! These probes deliberately `thread::sleep` inside `round_trip`: that sleep is the
//! probe's SIMULATED round-trip work being MEASURED, not a test-synchronization
//! sleep — the flake rule ("no fixed sleep as synchronization") is about coordinating
//! between test threads, which none of these do.
//!
//! Intended RED: does not compile until Step 3 lands `conclave_bench::harness`
//! (`Probe`, `ProbeError`, `measure_rate`, `run_probe`, `RateRun`, `Validity`,
//! `InvalidReason`).

use std::time::Duration;

use conclave_bench::drift::{self, DriftVerdict, Provenance};
use conclave_bench::harness::{InvalidReason, Probe, ProbeError, Validity, measure_rate, run_probe};

/// A probe whose FIRST round-trip stalls for `stall`, then is instant. Models a
/// single scheduling hiccup so the CO test can observe accumulated intended-time debt.
struct StallProbe {
    calls: u64,
    stall: Duration,
}

impl Probe for StallProbe {
    fn metric(&self) -> &str {
        "co-stall-probe"
    }

    fn round_trip(&mut self) -> Result<(), ProbeError> {
        if self.calls == 0 {
            std::thread::sleep(self.stall);
        }
        self.calls += 1;
        Ok(())
    }
}

/// A probe whose every round-trip costs `per_call` — used to overload an offered
/// rate it cannot possibly sustain.
struct SlowProbe {
    per_call: Duration,
}

impl Probe for SlowProbe {
    fn metric(&self) -> &str {
        "slow-probe"
    }

    fn round_trip(&mut self) -> Result<(), ProbeError> {
        std::thread::sleep(self.per_call);
        Ok(())
    }
}

/// A probe that returns `Err` on exactly the `err_at`-th round-trip (0-based) and
/// `Ok` otherwise — models a single lost/errored sample mid-run.
struct ErrProbe {
    calls: u64,
    err_at: u64,
}

impl Probe for ErrProbe {
    fn metric(&self) -> &str {
        "err-probe"
    }

    fn round_trip(&mut self) -> Result<(), ProbeError> {
        let index = self.calls;
        self.calls += 1;
        if index == self.err_at {
            Err(ProbeError::new("injected lost sample"))
        } else {
            Ok(())
        }
    }
}

/// A probe that counts every `round_trip` the engine drives and always succeeds —
/// a mock used to observe how many round-trips the engine actually runs (warmup +
/// measured). `calls` is the probe's OWN field, not an engine internal.
struct CountingProbe {
    calls: u64,
}

impl Probe for CountingProbe {
    fn metric(&self) -> &str {
        "counting-probe"
    }

    fn round_trip(&mut self) -> Result<(), ProbeError> {
        self.calls += 1;
        Ok(())
    }
}

/// PROVES (AC1, the CO honesty hinge): latency is measured FROM THE INTENDED SEND
/// TIME, so a stall backlogs the whole schedule into the recorded tail — the defining
/// property of coordinated-omission correction.
///
/// ANTI-FAKE: at 20_000 Hz (50µs period) over 1_000 samples the scheduled window is
/// 50ms; stalling only the FIRST round-trip by 30ms leaves ~600 later samples firing
/// past their intended times, so their CO latencies span ~30ms→0 and the p99 (10th
/// from the top of 1_000) is ~29ms. A NAIVE actual-dispatch measurement
/// (`now_after - now_before`) marks only the single stalled sample large, so its p99
/// is ~microseconds. The 5ms floor cleanly separates the two. It needs NO env gate:
/// it is a lower bound driven by the INJECTED 30ms stall (host jitter only inflates
/// the debt, never deflates it), so it cannot flake low. A phantom that records 0
/// also fails.
#[test]
fn co_correction_surfaces_accumulated_scheduling_debt_in_the_tail() {
    let mut probe = StallProbe {
        calls: 0,
        stall: Duration::from_millis(30),
    };
    let run = measure_rate(&mut probe, 20_000, 1_000, 0);

    assert!(
        run.point.p99 >= 5_000_000,
        "CO-corrected p99 must reflect the ~30ms of accumulated scheduling debt \
         (>=5ms); a naive dispatch-time measurement would report ~microseconds — \
         got p99={} ns",
        run.point.p99
    );
}

/// PROVES (AC7): an offered rate the probe cannot keep up with is flagged
/// `Invalid(Unsustainable)` with a real achieved rate below the offered rate — the
/// harness cannot silently flatter a rate it did not actually sustain.
///
/// ANTI-FAKE: 500µs per round-trip caps throughput at ~2_000 Hz, far under the
/// 100_000 Hz offered. A stub that always returns `Valid` fails; a stub that returns
/// the WRONG invalid reason (`LostSample`) fails; a canned `achieved_ops_per_sec` that is not
/// actually below the offered rate fails the bound.
#[test]
fn unsustainable_offered_rate_is_flagged_invalid_unsustainable() {
    let mut probe = SlowProbe {
        per_call: Duration::from_micros(500),
    };
    let run = measure_rate(&mut probe, 100_000, 100, 0);

    match run.verdict {
        Validity::Invalid(InvalidReason::Unsustainable { achieved_ops_per_sec }) => {
            assert!(
                achieved_ops_per_sec < 100_000,
                "the achieved rate must be strictly below the 100000 Hz offered — got {achieved_ops_per_sec}"
            );
        }
        _ => panic!(
            "a probe that cannot keep up with the offered rate must be \
             Invalid(Unsustainable), not valid and not any other reason"
        ),
    }
}

/// PROVES (AC7): a SINGLE errored round-trip anywhere in the run invalidates it as
/// `Invalid(LostSample)` — a run that lost a sample is unusable.
///
/// ANTI-FAKE: the rate (10_000 Hz) is trivially sustainable and only round-trip #3
/// errors, so an engine that judges validity purely on timing would call this run
/// valid, and one that only checks the first sample would miss #3. Both fail. The
/// specific `LostSample` reason (not `Unsustainable`) is asserted.
#[test]
fn a_single_errored_round_trip_invalidates_the_run_as_lost_sample() {
    let mut probe = ErrProbe { calls: 0, err_at: 3 };
    let run = measure_rate(&mut probe, 10_000, 100, 0);

    assert!(
        matches!(run.verdict, Validity::Invalid(InvalidReason::LostSample)),
        "a run with one errored round-trip must be Invalid(LostSample)"
    );
}

/// THE MANDATORY NEGATIVE TEST (AC7 teeth): a run that sustains NO offered rate
/// assembles into a `valid:false` artifact with an empty curve, and the REAL differ
/// refuses to certify it (`InvalidCandidate`).
///
/// ANTI-FAKE / BYPASS FOR THE WIRING AUDITOR: the validity gate lives inside
/// `harness::measure_rate` / `run_probe`. Bypass mutation to try: make the verdict
/// ALWAYS `Validity::Valid` (delete the sustain/lost checks). With the gate removed,
/// `run_probe` would admit these unsustainable points, the artifact would be
/// `valid:true` with a non-empty curve, `diff(None, artifact)` would return the
/// `NoBaseline` PASS, and this test's `!is_pass()` assertion would FAIL. If deleting
/// the validity gate leaves the suite green, the gate is phantom-wired — this test is
/// what proves it is not. The SlowProbe (500µs) cannot sustain 50k or 100k Hz.
///
/// Also asserts the AC1 validity-gate OUTPUT: because every rate is unsustainable,
/// the machine lines `run_probe` returns (the exact text `floor` prints verbatim)
/// must be the `RUN INVALID reason=…` form and NONE may claim `RUN VALID`. This is
/// deterministic (the 500µs probe cannot sustain either rate) so it needs no timing
/// threshold or env gate.
#[test]
fn a_run_that_sustains_no_rate_is_an_uncertifiable_baseline() {
    let prov = Provenance {
        harness: "s0.1-harness-test".to_string(),
        environment: "controlled SlowProbe".to_string(),
        run: "s0.1-all-invalid".to_string(),
        env_facts: Default::default(),
        instrument_env_facts: Default::default(),
    };
    let mut probe = SlowProbe {
        per_call: Duration::from_micros(500),
    };
    let (artifact, lines) = run_probe(&mut probe, &[50_000, 100_000], 100, 0, prov);

    assert!(
        !artifact.valid,
        "a run that sustained no offered rate must assemble to valid:false"
    );
    assert!(
        artifact.curve.is_empty(),
        "no unsustainable point may be admitted to the curve"
    );

    // AC1 validity-gate OUTPUT: every rate here is unsustainable, so the machine
    // lines run_probe returns (the exact text floor prints verbatim) must be the
    // INVALID form naming the reason — and NONE may claim RUN VALID.
    assert!(
        !lines.iter().any(|line| line.contains("RUN VALID")),
        "no rate was sustainable, so no RUN VALID line may be emitted: {lines:?}"
    );
    let invalid_lines: Vec<&String> = lines.iter().filter(|line| line.contains("RUN INVALID")).collect();
    assert!(
        !invalid_lines.is_empty(),
        "an all-unsustainable sweep must emit a `RUN INVALID` line per rate: {lines:?}"
    );
    assert!(
        invalid_lines
            .iter()
            .any(|line| line.contains("reason=") && line.to_lowercase().contains("unsustainable")),
        "a `RUN INVALID` line must name the reason for an unsustainable rate \
         (reason=Unsustainable): {invalid_lines:?}"
    );

    let verdict = drift::diff(None, &artifact);
    assert!(
        !verdict.is_pass(),
        "the differ must refuse to certify a valid:false candidate: {}",
        verdict.report()
    );
    assert!(
        matches!(verdict, DriftVerdict::InvalidCandidate),
        "an all-invalid harness artifact must be rejected as InvalidCandidate: {}",
        verdict.report()
    );
}

/// PROVES (D10 / warmup): the engine actually RUNS the warmup round-trips (they are
/// not skipped) yet records ONLY the measured samples — warmup is excluded from the
/// recorded curve.
///
/// ANTI-FAKE: the CountingProbe increments its OWN `calls` on every round-trip the
/// engine drives (a mock observing the engine's behavior, not an engine internal).
/// With warmup=50 and n=100 the engine must call `round_trip` exactly 150 times, but
/// only the 100 MEASURED samples may reach the histogram. An engine that skips
/// warmup fails `calls == 150`; an engine that records warmup into the point fails
/// `point.n == 100`. Deterministic and env-gate-free: the CountingProbe is instant
/// and trivially sustains 10_000 Hz, so no timing threshold is involved.
#[test]
fn warmup_round_trips_run_but_are_excluded_from_the_recorded_curve() {
    let mut probe = CountingProbe { calls: 0 };
    let run = measure_rate(&mut probe, 10_000, 100, 50);

    assert_eq!(
        probe.calls, 150,
        "the engine must run warmup (50) + measured (100) = 150 round-trips"
    );
    assert_eq!(
        run.point.n, 100,
        "only the 100 measured samples may be recorded — warmup must be excluded from the curve"
    );
}
