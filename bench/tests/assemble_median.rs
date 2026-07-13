//! S0.1 follow-up — `drift::assemble_median`: fold N repeated runs into ONE baseline
//! by taking the per-rate MEDIAN, over only the rates every run sustained.
//!
//! Pure function over synthetic artifacts: deterministic, no timing, no env gate.
//! Every assertion is on the observable returned `RunArtifact` (its curve values,
//! its `max_throughput_ops_per_sec`, its `valid` flag) — never an internal proxy.
//!
//! Intended RED until Step 3 adds `pub fn assemble_median(runs: &[RunArtifact]) ->
//! RunArtifact` to `conclave_bench::drift`.

use conclave_bench::drift::{self, CurvePoint, Provenance, RunArtifact};

/// A tail-ordered curve point at `rate` (fixed `n`).
fn point(rate: u64, min: u64, p99: u64, p99_9: u64, p99_99: u64, p99_999: u64, max: u64) -> CurvePoint {
    CurvePoint {
        offered_ops_per_sec: rate,
        n: 100_000,
        min,
        p99,
        p99_9,
        p99_99,
        p99_999,
        max,
    }
}

/// A valid synthetic `inproc-ring-rt` run with the given throughput ceiling and curve.
fn run(max_throughput_ops_per_sec: u64, curve: Vec<CurvePoint>) -> RunArtifact {
    RunArtifact {
        schema_version: 1,
        metric: "inproc-ring-rt".to_string(),
        unit: "ns".to_string(),
        valid: true,
        provenance: Provenance {
            harness: "assemble-median-test".to_string(),
            environment: "synthetic".to_string(),
            run: "synthetic".to_string(),
            env_facts: Default::default(),
            instrument_env_facts: Default::default(),
        },
        max_throughput_ops_per_sec,
        curve,
    }
}

/// Three runs (low / mid / high) over overlapping rates. Run B (mid) is the strict
/// per-field middle at every SHARED rate, so the per-rate median point equals Run B's
/// whole point under either median semantics (whole-point-by-p99.9 or per-field). Rate
/// 300_000 is present only in runs A and B (NOT C), so it is not all-sustained.
///
/// p99.9 across the three runs, per shared rate:
///   100_000 => {1000, 3000, 9000}  (median 3000; min 1000, max 9000, mean 4333)
///   200_000 => {2000, 5000, 9000}  (median 5000; min 2000, max 9000, mean 5333)
/// Throughput ceilings: A=300_000, B=300_000, C=200_000 (top ALL-sustained = 200_000).
fn three_overlapping_runs() -> Vec<RunArtifact> {
    let run_a = run(
        300_000,
        vec![
            point(100_000, 500, 800, 1_000, 1_200, 1_500, 2_000),
            point(200_000, 600, 1_200, 2_000, 2_500, 3_000, 4_000),
            point(300_000, 700, 1_500, 2_500, 3_000, 3_500, 4_500),
        ],
    );
    let run_b = run(
        300_000,
        vec![
            point(100_000, 1_000, 2_500, 3_000, 3_500, 4_000, 5_000),
            point(200_000, 1_200, 3_500, 5_000, 6_000, 7_000, 9_000),
            point(300_000, 1_400, 4_000, 6_000, 7_000, 8_000, 10_000),
        ],
    );
    let run_c = run(
        200_000,
        vec![
            point(100_000, 2_000, 8_000, 9_000, 10_000, 12_000, 15_000),
            point(200_000, 1_800, 7_000, 9_000, 10_000, 11_000, 14_000),
        ],
    );
    vec![run_a, run_b, run_c]
}

/// Finds the assembled curve point at `rate`, or panics.
fn at(assembled: &RunArtifact, rate: u64) -> &CurvePoint {
    assembled
        .curve
        .iter()
        .find(|p| p.offered_ops_per_sec == rate)
        .unwrap_or_else(|| panic!("assembled curve must contain rate {rate}"))
}

/// PROVES: the assembled baseline's p99.9 at each rate is the MEDIAN across runs —
/// not the min, not the max, not the mean.
///
/// ANTI-FAKE: the p99.9 values are chosen so median, min, max, and mean are all
/// DISTINCT at both rates. @100_000 median=3000 (min=1000, max=9000, mean=4333);
/// @200_000 median=5000 (min=2000, max=9000, mean=5333). An impl that folds with
/// min, max, or mean produces a different number at one or both rates and fails.
#[test]
fn assemble_median_takes_the_per_rate_median_p99_9_not_min_max_or_mean() {
    let assembled = drift::assemble_median(&three_overlapping_runs());

    assert_eq!(
        at(&assembled, 100_000).p99_9,
        3000,
        "assembled p99.9 @100000 must be the MEDIAN 3000 — not min 1000 / max 9000 / mean 4333"
    );
    assert_eq!(
        at(&assembled, 200_000).p99_9,
        5000,
        "assembled p99.9 @200000 must be the MEDIAN 5000 — not min 2000 / max 9000 / mean 5333"
    );
}

/// PROVES: a rate present in only SOME runs (not all) is EXCLUDED — the baseline is
/// gated on all-sustained rates only.
///
/// ANTI-FAKE: rate 300_000 is in runs A and B but absent from run C. An impl that
/// unions the rate sets (or takes the median over the runs that DID have 300_000)
/// would emit a 300_000 point and fail; only intersecting the rate sets yields
/// exactly [100_000, 200_000], ascending.
#[test]
fn assemble_median_excludes_rates_not_present_in_every_run() {
    let assembled = drift::assemble_median(&three_overlapping_runs());

    let rates: Vec<u64> = assembled.curve.iter().map(|p| p.offered_ops_per_sec).collect();
    assert_eq!(
        rates,
        vec![100_000, 200_000],
        "only rates sustained by EVERY run may appear (300000 is missing from run C \
         and must be excluded); got {rates:?}"
    );
}

/// PROVES: `max_throughput_ops_per_sec` is the top ALL-sustained rate, and a
/// non-empty assembled curve is `valid:true` with the inputs' metric/unit.
///
/// ANTI-FAKE: the runs' own throughput ceilings are {300_000, 300_000, 200_000}, so
/// their median (300_000) and mean (266_666) both differ from the correct top
/// all-sustained rate (200_000, capped by run C). An impl that medians/means the
/// runs' throughput fields — instead of taking the top rate common to all curves —
/// produces 300_000/266_666 and fails.
#[test]
fn assemble_median_throughput_is_the_top_all_sustained_rate_and_run_is_valid() {
    let assembled = drift::assemble_median(&three_overlapping_runs());

    assert_eq!(
        assembled.max_throughput_ops_per_sec, 200_000,
        "assembled max throughput must be the top ALL-sustained rate (200000; run C \
         did not sustain 300000), not the median/mean of the runs' throughput fields"
    );
    assert!(
        assembled.valid,
        "an assembled baseline with a non-empty curve must be valid:true"
    );
    assert!(
        !assembled.curve.is_empty(),
        "the assembled curve must be non-empty for these overlapping runs"
    );
    assert_eq!(
        assembled.metric, "inproc-ring-rt",
        "assembled metric matches the inputs"
    );
    assert_eq!(assembled.unit, "ns", "assembled unit matches the inputs");
}

/// PROVES: each assembled point is internally consistent — a real run's whole point,
/// so `min <= p99 <= p99.9 <= p99.99 <= p99.999 <= max` holds.
///
/// ANTI-FAKE: an impl that mixes fields from different runs per rate could emit a
/// point whose percentiles are out of order; a correct whole-point selection cannot.
#[test]
fn assembled_points_are_internally_tail_ordered() {
    let assembled = drift::assemble_median(&three_overlapping_runs());

    for p in &assembled.curve {
        assert!(
            p.min <= p.p99 && p.p99 <= p.p99_9 && p.p99_9 <= p.p99_99 && p.p99_99 <= p.p99_999 && p.p99_999 <= p.max,
            "assembled point @{} must be internally ordered: min={} p99={} p99_9={} \
             p99_99={} p99_999={} max={}",
            p.offered_ops_per_sec,
            p.min,
            p.p99,
            p.p99_9,
            p.p99_99,
            p.p99_999,
            p.max
        );
    }
}
