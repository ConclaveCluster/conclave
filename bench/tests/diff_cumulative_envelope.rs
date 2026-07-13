//! L2-AC8 (the co-equal drift oracle, library half) — `conclave_bench::drift::diff_cumulative`,
//! the NEW D12-GATING cumulative differ, tested in ISOLATION where each envelope axis can be
//! separated (the binary composed-floor e2e in `drift_gate_composed_floor.rs` cannot isolate the
//! D12 throughput axis, because with equal floor throughputs D4's 80% is the binding constraint —
//! see the note in that file). Here the composed floor is built inline, so p99, p99.9, and
//! throughput are each breached independently.
//!
//! The verdict is asserted through `CumulativeVerdict::is_pass()` — the repo-idiom boolean the
//! binary's exit code derives from (both shipped verdict enums, `DriftVerdict` and
//! `CrossLayerVerdict`, expose `is_pass()`; the drift-gate exit code IS `verdict.is_pass()`). Per
//! "assert the invariant, not a mechanism", this pins the pass/fail contract the gate enforces
//! WITHOUT over-pinning the (design-open) variant shapes. `is_pass()` is a coordination point with
//! the implementer; the SEMANTICS (within the D12 envelope ⇒ pass; a p99/p99.9 > 3x floor OR
//! throughput < 1/2 floor ⇒ fail; invalid/disjoint ⇒ fail-closed) are design-mandated (§9).
//!
//! COMPILE-RED until Step 3 lands `conclave_bench::drift::{diff_cumulative, CumulativeVerdict}`.
//! Split from the binary-spawn `drift_gate_composed_floor.rs` (which compiles today) so the binary
//! teeth keep their compile-today property (the shm file-split lesson).

use conclave_bench::drift::{CurvePoint, Provenance, RunArtifact, diff_cumulative};

/// The composed L0 floor metric (ring). Design-pinned literal.
const RING_METRIC: &str = "inproc-ring-rt";
/// The candidate (L2 layer) metric. Design-pinned literal.
const LOG_METRIC: &str = "log-apply-rt";

/// Build one tail-ordered curve point from its gated percentiles (p99, p99.9); the extreme
/// percentiles are derived to keep `min <= p99 <= p99.9 <= p99.99 <= p99.999 <= max`.
fn point(rate: u64, p99: u64, p99_9: u64) -> CurvePoint {
    CurvePoint {
        offered_ops_per_sec: rate,
        n: 1_000_000,
        min: 250,
        p99,
        p99_9,
        p99_99: p99_9 + 2_000,
        p99_999: p99_9 + 5_000,
        max: p99_9 + 7_000,
    }
}

/// Build a run artifact from a metric, validity, max throughput, and curve.
fn artifact(metric: &str, valid: bool, max_throughput: u64, curve: Vec<CurvePoint>) -> RunArtifact {
    RunArtifact {
        schema_version: 1,
        metric: metric.to_string(),
        unit: "ns".to_string(),
        valid,
        provenance: Provenance {
            harness: "L2-fixture".to_string(),
            environment: "L2-fixture / c7g.xlarge / linux aarch64".to_string(),
            run: "L2-diff-cumulative-fixture".to_string(),
            env_facts: Default::default(),
            instrument_env_facts: Default::default(),
        },
        max_throughput_ops_per_sec: max_throughput,
        curve,
    }
}

/// The composed L0 floor (the ring), matching the committed `inproc-ring-rt` shape: p99
/// 450/450/480, p99.9 1000/1500/2000, throughput 2M. The D12 envelope is therefore p99 <=
/// 1350/1350/1440, p99.9 <= 3000/4500/6000, throughput >= 1_000_000 (half of 2M).
fn ring_floor() -> RunArtifact {
    artifact(
        RING_METRIC,
        true,
        2_000_000,
        vec![
            point(500_000, 450, 1_000),
            point(1_000_000, 450, 1_500),
            point(2_000_000, 480, 2_000),
        ],
    )
}

/// PROVES (AC8): a log candidate within the D12 cumulative envelope on every axis PASSES.
///
/// ANTI-FAKE: every gated percentile sits below 3x the ring floor (p99 900/900/950 <=
/// 1350/1350/1440; p99.9 2500/3500/5000 <= 3000/4500/6000) and throughput (2M) is above half the
/// floor — the exact within-envelope case. A `diff_cumulative` that (wrongly) gated on the
/// prior-layer's numbers, or inverted the comparison, fails this positive control.
#[test]
fn diff_cumulative_passes_a_candidate_within_the_d12_envelope() {
    let candidate = artifact(
        LOG_METRIC,
        true,
        2_000_000,
        vec![
            point(500_000, 900, 2_500),
            point(1_000_000, 900, 3_500),
            point(2_000_000, 950, 5_000),
        ],
    );
    assert!(
        diff_cumulative(&ring_floor(), &candidate).is_pass(),
        "a candidate within the D12 envelope on every axis (p99/p99.9 <= 3x floor, throughput >= \
         1/2 floor) must PASS diff_cumulative"
    );
}

/// PROVES (AC8, p99 gating — the axis D4 ignores): a candidate whose cumulative p99 exceeds 3x the
/// floor's FAILS, even with every p99.9 within budget.
///
/// ANTI-FAKE: only the 500k p99 breaches (1400 > 3x 450 = 1350); all p99.9 values stay within the
/// envelope. A `diff_cumulative` that gated only p99.9 (mirroring D4, forgetting D12 gates BOTH
/// p99 and p99.9) would PASS this and fail the assertion — this is the isolated p99-axis teeth.
#[test]
fn diff_cumulative_fails_a_candidate_whose_p99_exceeds_3x_the_floor() {
    let candidate = artifact(
        LOG_METRIC,
        true,
        2_000_000,
        vec![
            point(500_000, 1_400, 2_500),
            point(1_000_000, 900, 3_500),
            point(2_000_000, 950, 5_000),
        ],
    );
    assert!(
        !diff_cumulative(&ring_floor(), &candidate).is_pass(),
        "a candidate whose cumulative p99 (1400 ns) exceeds 3x the ring floor's (1350 ns) must FAIL \
         — D12 gates p99 (not just p99.9)"
    );
}

/// PROVES (AC8, p99.9 gating): a candidate whose cumulative p99.9 exceeds 3x the floor's FAILS.
///
/// ANTI-FAKE: only the 1M p99.9 breaches (5000 > 3x 1500 = 4500); p99 and throughput are within
/// budget. Isolates the p99.9-axis gate.
#[test]
fn diff_cumulative_fails_a_candidate_whose_p99_9_exceeds_3x_the_floor() {
    let candidate = artifact(
        LOG_METRIC,
        true,
        2_000_000,
        vec![
            point(500_000, 900, 2_500),
            point(1_000_000, 900, 5_000),
            point(2_000_000, 950, 5_000),
        ],
    );
    assert!(
        !diff_cumulative(&ring_floor(), &candidate).is_pass(),
        "a candidate whose cumulative p99.9 (5000 ns) exceeds 3x the ring floor's (4500 ns) must FAIL"
    );
}

/// PROVES (AC8, throughput gating — the axis the binary e2e cannot isolate): a candidate whose max
/// throughput is below half the floor's FAILS.
///
/// ANTI-FAKE: throughput 900_000 is below half the floor's 2_000_000 (< 1_000_000), while every
/// tail is within the envelope — the isolated throughput-axis teeth. A `diff_cumulative` that
/// omitted the throughput half passes this and fails.
#[test]
fn diff_cumulative_fails_a_candidate_below_half_the_floor_throughput() {
    let candidate = artifact(
        LOG_METRIC,
        true,
        900_000, // below 1/2 of the floor's 2_000_000
        vec![point(500_000, 900, 2_500), point(1_000_000, 900, 3_500)],
    );
    assert!(
        !diff_cumulative(&ring_floor(), &candidate).is_pass(),
        "a candidate whose max throughput (900_000) is below half the ring floor's (1_000_000) must FAIL"
    );
}

/// PROVES (AC8, fail-closed on a disjoint grid): a candidate that shares zero offered rates with
/// the floor FAILS — never a silent pass over an empty tail set.
///
/// ANTI-FAKE: the candidate's throughput matches the floor's (the throughput half would pass) and
/// it shares no rate with the floor (no tail comparison can fire), so a naive shared-rate loop
/// would return a silent pass. Only a fail-closed diff rejects it.
#[test]
fn diff_cumulative_fails_closed_on_a_disjoint_grid() {
    let candidate = artifact(
        LOG_METRIC,
        true,
        2_000_000,
        vec![
            point(700_000, 900, 2_500),
            point(1_100_000, 900, 3_500),
            point(2_100_000, 950, 5_000),
        ],
    );
    assert!(
        !diff_cumulative(&ring_floor(), &candidate).is_pass(),
        "a candidate sharing zero offered rates with the composed floor must FAIL closed, not pass \
         silently over an empty tail set"
    );
}

/// PROVES (AC8, validity gate — both sides): a `valid:false` candidate, and a `valid:false`
/// composed floor, each make `diff_cumulative` FAIL — an unusable input can never certify a pass.
///
/// ANTI-FAKE: the candidate's numbers are identical to the within-envelope pass; ONLY `valid`
/// differs. And a floor with `valid:false` is a corrupt baseline no candidate can pass against.
/// Both fail-closed directions are asserted.
#[test]
fn diff_cumulative_fails_closed_on_invalid_candidate_or_invalid_floor() {
    let within = vec![
        point(500_000, 900, 2_500),
        point(1_000_000, 900, 3_500),
        point(2_000_000, 950, 5_000),
    ];

    let invalid_candidate = artifact(LOG_METRIC, false, 2_000_000, within.clone());
    assert!(
        !diff_cumulative(&ring_floor(), &invalid_candidate).is_pass(),
        "a valid:false candidate must FAIL closed"
    );

    let valid_candidate = artifact(LOG_METRIC, true, 2_000_000, within);
    let invalid_floor = artifact(
        RING_METRIC,
        false,
        2_000_000,
        vec![
            point(500_000, 450, 1_000),
            point(1_000_000, 450, 1_500),
            point(2_000_000, 480, 2_000),
        ],
    );
    assert!(
        !diff_cumulative(&invalid_floor, &valid_candidate).is_pass(),
        "a valid:false composed floor must FAIL closed (an unusable baseline certifies nothing)"
    );
}
