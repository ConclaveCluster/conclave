//! F7 drift-gate — library-level behavioral tests for `conclave_bench::drift`.
//!
//! These assert ONLY on observable outputs of the public API: the `DriftVerdict`
//! a caller receives from `diff`, its `is_pass()` decision, and the
//! machine-readable string from `report()`. No internal field is inspected.
//!
//! Every `RunArtifact` here is built by `drift::load`-ing a JSON fixture under
//! `tests/fixtures/`, so the tests depend only on the *schema contract* (the JSON)
//! and the public `load`/`diff` API — never on the internal Rust field names.
//!
//! INTENDED RED: this file does not compile until Step 3 lands the
//! `conclave_bench::drift` module (types `RunArtifact`/`CurvePoint`/`Provenance`,
//! `DriftVerdict`, `Regression`, `load`, `diff`, `is_pass`, `report`). That is the
//! point: the tests are written against the contract before the implementation.

use std::path::{Path, PathBuf};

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

/// PROVES (core PLAN AC): a candidate whose p99.9 at a *shared* offered rate is
/// \>2x the baseline's is flagged as a regression, and `report()` names the p99.9
/// tail, the offered rate that breached, and the breaching value.
///
/// ANTI-FAKE: only the 100_000-Hz point regresses (300_000 Hz is unchanged), so a
/// stub that ignores per-rate matching, or that returns a canned message, cannot
/// produce the specific rate `100000` AND the breaching value `15300`. An
/// always-pass `diff` fails `!is_pass()`.
#[test]
fn candidate_p99_9_above_2x_at_a_shared_rate_is_flagged_and_named() {
    let baseline = load("baseline.json");
    let candidate = load("candidate_tail_regressed.json");

    let verdict = drift::diff(Some(&baseline), &candidate);
    let report = verdict.report();

    assert!(
        !verdict.is_pass(),
        "p99.9 at 3x baseline must be a regression, not a pass: {report}"
    );
    assert!(
        matches!(verdict, DriftVerdict::Regressed(_)),
        "expected Regressed for a >2x p99.9 breach: {report}"
    );
    assert!(
        report.contains("udp-loopback-rt"),
        "report must name the metric: {report}"
    );
    assert!(
        report.contains("100000"),
        "report must name the offered rate that regressed (100000 Hz): {report}"
    );
    assert!(
        report.contains("15300"),
        "report must name the breaching candidate p99.9 (15300 ns): {report}"
    );
    assert!(
        report.contains("p99"),
        "report must identify the drifted tail as p99.9: {report}"
    );
}

/// PROVES: a candidate whose max sustainable throughput falls below 80% of the
/// baseline is flagged as a regression, and `report()` names both throughput
/// numbers.
///
/// ANTI-FAKE: this fixture's tail is *unchanged* from the baseline, so the fail
/// can only come from the throughput half of D4. A `diff` that implements only the
/// tail check (or none) fails `!is_pass()`. The specific numbers 360000/480000
/// cannot be produced by a canned string.
#[test]
fn candidate_throughput_below_80pct_is_flagged_and_named() {
    let baseline = load("baseline.json");
    let candidate = load("candidate_throughput_regressed.json");

    let verdict = drift::diff(Some(&baseline), &candidate);
    let report = verdict.report();

    assert!(
        !verdict.is_pass(),
        "max throughput at 75% of baseline must be a regression: {report}"
    );
    assert!(
        matches!(verdict, DriftVerdict::Regressed(_)),
        "expected Regressed for a >20% throughput drop: {report}"
    );
    assert!(
        report.contains("udp-loopback-rt"),
        "report must name the metric: {report}"
    );
    assert!(
        report.contains("360000"),
        "report must name the candidate throughput (360000 Hz): {report}"
    );
    assert!(
        report.contains("480000"),
        "report must name the baseline throughput (480000 Hz): {report}"
    );
}

/// PROVES (boundary): a candidate at 1.9x p99.9 AND 0.85x throughput — just inside
/// the D4 budget on both axes — PASSES.
///
/// ANTI-FAKE: this is the counterweight to the regression tests. A gate that
/// trivially always returns `Regressed` (to pass the fail-side tests) fails here.
/// Together with the regression tests it pins the threshold at exactly D4.
#[test]
fn candidate_just_inside_both_budgets_passes() {
    let baseline = load("baseline.json");
    let candidate = load("candidate_within_budget.json");

    let verdict = drift::diff(Some(&baseline), &candidate);
    let report = verdict.report();

    assert!(
        verdict.is_pass(),
        "1.9x p99.9 and 0.85x throughput are within the D4 budget and must pass: {report}"
    );
    assert!(
        matches!(verdict, DriftVerdict::WithinBudget),
        "expected WithinBudget just inside the D4 thresholds: {report}"
    );
}

/// PROVES (AC7): a candidate marked `valid: false` can never be certified — `diff`
/// returns `InvalidCandidate` and fails.
///
/// ANTI-FAKE: this fixture's latency/throughput numbers are identical to the
/// within-budget (passing) candidate; ONLY the `valid` flag differs. So a pass
/// here would prove the validity gate is absent. A stub that ignores `valid`
/// returns `WithinBudget` and fails `!is_pass()`.
#[test]
fn invalid_candidate_is_never_certified() {
    let baseline = load("baseline.json");
    let candidate = load("candidate_invalid.json");

    let verdict = drift::diff(Some(&baseline), &candidate);
    let report = verdict.report();

    assert!(
        !verdict.is_pass(),
        "a valid:false candidate must never pass the gate: {report}"
    );
    assert!(
        matches!(verdict, DriftVerdict::InvalidCandidate),
        "expected InvalidCandidate for valid:false: {report}"
    );
}

/// PROVES (pre-S0): with no baseline recorded, `diff(None, candidate)` is a defined
/// pass (`NoBaseline`) — this is exactly why `just ci` is green today.
///
/// ANTI-FAKE: the pass must be the *specific* `NoBaseline` verdict, not a generic
/// `WithinBudget`, so an implementation cannot conflate "nothing to compare" with
/// "compared and within budget". A stub that errors on a missing baseline fails.
#[test]
fn no_baseline_is_a_defined_pass() {
    let candidate = load("candidate_within_budget.json");

    let verdict = drift::diff(None, &candidate);
    let report = verdict.report();

    assert!(verdict.is_pass(), "no baseline (pre-S0) must be a pass: {report}");
    assert!(
        matches!(verdict, DriftVerdict::NoBaseline),
        "expected NoBaseline when baseline is absent: {report}"
    );
}

/// PROVES (schema stability): a schema-conformant JSON fixture round-trips through
/// `load` -> `RunArtifact` -> serialize with (a) no field or value lost and (b)
/// byte-identical re-serialization — the S0 emitter and the differ share one
/// stable encoding.
///
/// ANTI-FAKE: a `RunArtifact` that silently drops the `curve`, `provenance`, or
/// `valid` field would deserialize but produce a semantically-different JSON,
/// failing the value-equality check. A non-deterministic serializer fails the
/// byte-stability check.
#[test]
fn schema_round_trips_without_losing_data_and_byte_stably() {
    let path = fixture("baseline.json");
    let original_text = std::fs::read_to_string(&path).expect("read fixture text");

    let artifact = drift::load(&path).expect("load must accept a schema-valid artifact");

    // (a) No data lost: re-serialized JSON is semantically equal to the fixture
    //     (order- and whitespace-independent, so it does not over-constrain the
    //     implementer's field declaration order).
    let reserialized = serde_json::to_string(&artifact).expect("RunArtifact must serialize");
    let original_value: serde_json::Value = serde_json::from_str(&original_text).expect("fixture is valid JSON");
    let reserialized_value: serde_json::Value =
        serde_json::from_str(&reserialized).expect("re-serialized output is valid JSON");
    assert_eq!(
        original_value, reserialized_value,
        "round-trip through RunArtifact must preserve every field and value"
    );

    // (b) Byte-stable: a second full round-trip yields identical bytes.
    let artifact2: drift::RunArtifact =
        serde_json::from_str(&reserialized).expect("re-serialized output must deserialize");
    let reserialized2 = serde_json::to_string(&artifact2).expect("RunArtifact must serialize");
    assert_eq!(
        reserialized, reserialized2,
        "RunArtifact serialization must be byte-identical across a round-trip"
    );
}

/// THE MANDATORY NEGATIVE TEST (the gate's teeth).
///
/// PROVES: a fixture regressed on BOTH D4 axes (p99.9 at 3x AND throughput at 0.5x)
/// fails, and `report()` names both regressions. This test FAILS unless the
/// threshold comparisons in `diff` are real.
///
/// ANTI-FAKE / BYPASS FOR THE WIRING AUDITOR: in `bench/src/drift.rs`, inside
/// `diff`, there are two threshold comparisons that push regressions, roughly:
///   `if 100 * candidate.max_throughput_ops_per_sec < MIN_THROUGHPUT_PERCENT * baseline...ops_per_sec { push Throughput }`
///   `if candidate.p99_9 > P99_9_REGRESSION_MULTIPLE * baseline.p99_9 { push TailP99_9 }`
/// Bypass mutation to try: replace both conditions with `false` (before: the real
/// comparison; after: `false`), or delete the two `regressions.push(...)` calls.
/// With the teeth removed, `diff` returns `WithinBudget` for this known-regressed
/// pair, `is_pass()` becomes `true`, and THIS test fails. That is the proof the
/// gate is not phantom-wired: if deleting the comparison leaves the suite green,
/// the gate has no teeth.
#[test]
fn known_regressed_pair_fails_or_the_gate_has_no_teeth() {
    let baseline = load("baseline.json");
    let candidate = load("candidate_regressed_both.json");

    let verdict = drift::diff(Some(&baseline), &candidate);
    let report = verdict.report();

    assert!(
        !verdict.is_pass(),
        "a pair regressed on BOTH tail and throughput MUST fail; a pass here means \
         the threshold comparison has no teeth: {report}"
    );

    // The tail regression is named.
    assert!(
        report.contains("100000") && report.contains("15300") && report.contains("p99"),
        "report must name the p99.9 tail regression at 100000 Hz (15300 ns): {report}"
    );
    // The throughput regression is named.
    assert!(
        report.contains("240000") && report.contains("480000"),
        "report must name the throughput regression (240000 vs 480000 Hz): {report}"
    );
}
