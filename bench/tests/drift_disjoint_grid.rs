//! S0.1 carried-F7 item (b) — the differ must FAIL CLOSED on a disjoint grid.
//!
//! F7 FIND-1-3: the D4 tail check compares p99.9 only at offered rates present in
//! BOTH curves. If a baseline and a candidate (same metric, both valid) share ZERO
//! offered rates, the pre-item-(b) `diff` runs the shared-rate loop over an empty
//! set, finds no regression, and returns `WithinBudget` — a SILENT tail pass on
//! curves that were never actually compared. S0.1 closes this on the differ side:
//! two valid, same-metric curves that share zero offered rates are a FAIL.
//!
//! These tests assert ONLY on the observable outputs a caller sees — the
//! `is_pass()` decision from `diff`, and the `drift-gate` binary's exit status and
//! printed report. They do NOT name the new `DriftVerdict` variant (the design
//! specifies it only as `e.g. DisjointGrid`), so the implementer is free to pick
//! the mechanism; what is pinned is the un-fakeable invariant: a disjoint-grid pair
//! is never a silent pass.
//!
//! This file uses only the already-shipped `conclave_bench::drift` API and the
//! existing `drift-gate` binary, so it compiles today; the NEW behavior it asserts
//! (the disjoint-grid fail) does not exist until Step 3 lands item (b) — that is the
//! intended RED.

use std::path::{Path, PathBuf};
use std::process::Command;

use conclave_bench::drift::{self, DriftVerdict};

/// Absolute path to a committed fixture, independent of the test's CWD.
fn fixture(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures").join(name)
}

/// Loads a fixture into a `RunArtifact`, failing loudly if `load` rejects a
/// schema-valid artifact.
fn load(name: &str) -> drift::RunArtifact {
    drift::load(&fixture(name)).unwrap_or_else(|e| panic!("load({name}) must succeed: {e:?}"))
}

/// Runs the `drift-gate` binary and returns `(success, combined stdout+stderr)`.
fn run_drift_gate(args: &[&str]) -> (bool, String) {
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_drift-gate"));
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

/// PROVES (item b, the teeth): two `valid`, same-metric artifacts whose curves
/// share ZERO offered rates are NOT a silent pass — `diff` fails.
///
/// ANTI-FAKE: the candidate is `valid: true`, same `metric` as the baseline, and
/// its `max_throughput_ops_per_sec` (480000) is EQUAL to the baseline's, so the throughput
/// half of D4 passes and NO shared offered rate exists to trip the tail half. Under
/// the pre-item-(b) differ this pair returns `WithinBudget` (the exact silent pass
/// FIND-1-3 describes) and this test FAILS. Only a differ that fails closed on a
/// zero-overlap grid makes `!is_pass()` hold. It cannot be faked by the throughput
/// or tail checks — both are within budget by construction.
#[test]
fn disjoint_grid_same_metric_valid_pair_is_not_a_silent_pass() {
    let baseline = load("baseline.json");
    let candidate = load("candidate_disjoint_grid.json");

    let verdict = drift::diff(Some(&baseline), &candidate);
    let report = verdict.report();

    assert!(
        !verdict.is_pass(),
        "a valid, same-metric candidate that shares ZERO offered rates with the \
         baseline must FAIL (a disjoint grid is a silent tail pass otherwise): {report}"
    );
    assert!(
        !matches!(verdict, DriftVerdict::WithinBudget),
        "a disjoint-grid pair must not be reported as WithinBudget — nothing was \
         actually compared: {report}"
    );
}

/// PROVES (item b, the positive control): the new disjoint-grid rule does NOT
/// over-fire — a candidate that DOES share offered rates with the baseline and is
/// within budget still PASSES on the shared rates.
///
/// ANTI-FAKE: this is the counterweight. An implementation that "closes the grid"
/// by failing on ANY non-identical curve, or that fails whenever it cannot find a
/// perfect overlap, breaks here. `candidate_within_budget.json` shares both offered
/// rates (100000, 300000) with the baseline and sits just inside D4, so the correct
/// verdict is the specific `WithinBudget`. Together with the fail test this pins the
/// rule at exactly "zero shared rates", not "grids differ".
#[test]
fn overlapping_grid_within_budget_still_compares_and_passes() {
    let baseline = load("baseline.json");
    let candidate = load("candidate_within_budget.json");

    let verdict = drift::diff(Some(&baseline), &candidate);
    let report = verdict.report();

    assert!(
        verdict.is_pass(),
        "a candidate that shares offered rates and is within D4 must still pass — \
         the disjoint-grid rule must not fire when rates overlap: {report}"
    );
    assert!(
        matches!(verdict, DriftVerdict::WithinBudget),
        "expected WithinBudget for an overlapping, within-budget candidate: {report}"
    );
}

/// PROVES (item b, at the process boundary `just ci` gates on): the `drift-gate`
/// binary exits NON-ZERO on a disjoint-grid pair and names the affected metric.
///
/// ANTI-FAKE: the exit code is the contract `just ci` enforces; a binary that
/// silently passes a zero-overlap comparison exits 0 and fails the status
/// assertion. The metric-name check ties the fail to `udp-loopback-rt` (the shared
/// metric), so a canned non-zero exit unrelated to the disjoint grid still has to
/// surface the real metric. The primary assertion is the exit code (the invariant);
/// the metric name is the design-specified secondary detail.
#[test]
fn drift_gate_binary_exits_nonzero_on_disjoint_grid() {
    let baseline = fixture("baseline.json");
    let candidate = fixture("candidate_disjoint_grid.json");
    let (success, printed) = run_drift_gate(&[
        "--baseline",
        baseline.to_str().unwrap(),
        "--candidate",
        candidate.to_str().unwrap(),
    ]);

    assert!(
        !success,
        "drift-gate must exit non-zero when baseline and candidate share zero \
         offered rates (a disjoint grid is not a silent pass); printed: {printed}"
    );
    assert!(
        printed.contains("udp-loopback-rt"),
        "the disjoint-grid failure report must name the affected metric: {printed}"
    );
}
