//! F7 drift-gate — binary-level behavioral tests for the `drift-gate` executable.
//!
//! These invoke the real `drift-gate` binary the way `just ci` does and assert on
//! the OUTSIDE-observable process results: the exit status and the printed
//! `report()` line. Exit code is the contract `just ci` gates on
//! ("exits non-zero iff !verdict.is_pass()").
//!
//! The binary path is resolved at compile time by Cargo's `CARGO_BIN_EXE_<name>`
//! env var — no hard-coded path, no TODO. It resolves the moment Step 3 adds the
//! `src/bin/drift-gate.rs` target named `drift-gate`; until then this file does not
//! compile, which is the intended RED state.
//!
//! NOTE: we deliberately do NOT spawn `just ci` itself — `just ci` runs the whole
//! `cargo test` suite, so invoking it from within a test would recurse. Instead we
//! invoke the exact binary `just ci` delegates to, in each of its modes.

use std::path::{Path, PathBuf};
use std::process::Command;

/// A `Command` for the built `drift-gate` binary.
fn drift_gate() -> Command {
    Command::new(env!("CARGO_BIN_EXE_drift-gate"))
}

/// Absolute path to a committed fixture, independent of the test's CWD.
fn fixture(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures").join(name)
}

/// Runs the gate and returns `(success, combined stdout+stderr)`. Combining the
/// streams keeps the report-token assertions robust to whether the binary prints
/// the report line to stdout or stderr.
fn run(args: &[&str]) -> (bool, String) {
    let mut cmd = drift_gate();
    for a in args {
        cmd.arg(a);
    }
    let out = cmd.output().expect("drift-gate binary must be invocable");
    let printed = format!(
        "{}{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    (out.status.success(), printed)
}

/// PROVES: the binary exits NON-ZERO on a regressed pair — the exit code `just ci`
/// gates on — and prints the report naming the drift.
///
/// ANTI-FAKE: a binary hard-wired to `exit(0)` fails the status assertion; a binary
/// that never prints the numbers fails the report assertion. The regression is on
/// both axes, so both must surface.
#[test]
fn binary_exits_nonzero_on_regressed_pair() {
    let baseline = fixture("baseline.json");
    let candidate = fixture("candidate_regressed_both.json");
    let (success, printed) = run(&[
        "--baseline",
        baseline.to_str().unwrap(),
        "--candidate",
        candidate.to_str().unwrap(),
    ]);

    assert!(
        !success,
        "drift-gate must exit non-zero on a regressed pair; printed: {printed}"
    );
    assert!(
        printed.contains("15300") && printed.contains("100000"),
        "drift-gate must print the p99.9 tail regression (15300 ns @ 100000 Hz): {printed}"
    );
    assert!(
        printed.contains("240000") && printed.contains("480000"),
        "drift-gate must print the throughput regression (240000 vs 480000 Hz): {printed}"
    );
}

/// PROVES: the binary exits ZERO within budget — the gate is not trivially
/// always-fail.
///
/// ANTI-FAKE: a binary hard-wired to `exit(1)` (to pass the regressed test) fails
/// here.
#[test]
fn binary_exits_zero_within_budget() {
    let baseline = fixture("baseline.json");
    let candidate = fixture("candidate_within_budget.json");
    let (success, printed) = run(&[
        "--baseline",
        baseline.to_str().unwrap(),
        "--candidate",
        candidate.to_str().unwrap(),
    ]);

    assert!(
        success,
        "drift-gate must exit zero when the candidate is within the D4 budget; printed: {printed}"
    );
}

/// PROVES (the `just ci`-today path): invoked with NO `--baseline` (none recorded
/// pre-S0), the binary exits ZERO via the NoBaseline path. This is precisely why
/// `just ci` is green today — not because the check is skipped, but because
/// "no baseline" is a legitimate pass.
///
/// ANTI-FAKE: a binary that errors (non-zero) when the baseline is absent would
/// make `just ci` red today; a binary that always exits zero is caught by
/// `binary_exits_nonzero_on_regressed_pair`. This pins the no-baseline pass as a
/// distinct, real code path.
#[test]
fn binary_exits_zero_with_no_baseline_the_just_ci_today_path() {
    let candidate = fixture("candidate_within_budget.json");
    let (success, printed) = run(&["--candidate", candidate.to_str().unwrap()]);

    assert!(
        success,
        "drift-gate must exit zero when no baseline is recorded (pre-S0 / just ci today); \
         printed: {printed}"
    );
}

/// PROVES (never a silent pass across unlike layers): comparing two artifacts with
/// different `metric` ids exits NON-ZERO.
///
/// ANTI-FAKE: the mismatched candidate is otherwise a within-budget, valid
/// artifact, so a silent pass (exit 0) would mean the gate compared incomparable
/// layers. The `diff` API has no "metric mismatch" verdict variant, so this is
/// asserted at the process boundary where "never a silent pass" is unambiguously
/// observable regardless of the mechanism the implementer chooses (load guard,
/// diff guard, or a binary-level check).
#[test]
fn binary_exits_nonzero_on_metric_mismatch() {
    let baseline = fixture("baseline.json");
    let candidate = fixture("candidate_metric_mismatch.json");
    let (success, printed) = run(&[
        "--baseline",
        baseline.to_str().unwrap(),
        "--candidate",
        candidate.to_str().unwrap(),
    ]);

    assert!(
        !success,
        "drift-gate must NOT silently pass when baseline and candidate metrics differ; \
         printed: {printed}"
    );
}

/// PROVES (AC7, baseline side): a `valid: false` baseline is a hard error — the
/// binary exits NON-ZERO rather than certifying a candidate against a bad baseline.
///
/// ANTI-FAKE: the candidate here is within budget and valid, so the only reason to
/// fail is the invalid baseline. A gate that ignores `baseline.valid` would exit
/// zero (a silent pass on an unusable baseline). Asserted at the process boundary
/// because the design leaves the mechanism open ("surface via load / a guard") —
/// the invariant "never a silent pass" is what is pinned.
#[test]
fn binary_exits_nonzero_on_invalid_baseline() {
    let baseline = fixture("baseline_invalid.json");
    let candidate = fixture("candidate_within_budget.json");
    let (success, printed) = run(&[
        "--baseline",
        baseline.to_str().unwrap(),
        "--candidate",
        candidate.to_str().unwrap(),
    ]);

    assert!(
        !success,
        "drift-gate must exit non-zero when the baseline is valid:false (unusable baseline); \
         printed: {printed}"
    );
}

/// PROVES (AC7, candidate side, at the process boundary): a `valid: false`
/// candidate makes the binary exit NON-ZERO.
///
/// ANTI-FAKE: numbers identical to the passing within-budget candidate; only the
/// `valid` flag differs, so exit-zero here would prove the validity gate is not
/// wired through to the binary's exit code.
#[test]
fn binary_exits_nonzero_on_invalid_candidate() {
    let baseline = fixture("baseline.json");
    let candidate = fixture("candidate_invalid.json");
    let (success, printed) = run(&[
        "--baseline",
        baseline.to_str().unwrap(),
        "--candidate",
        candidate.to_str().unwrap(),
    ]);

    assert!(
        !success,
        "drift-gate must exit non-zero on a valid:false candidate; printed: {printed}"
    );
}
