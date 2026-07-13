//! SPEC v1.3 D10 amendment — the committed baseline is a TWO-STAGE median: for each
//! of N=7 boxes, reduce that box's M=3 recorded runs to a per-box median
//! (`assemble_median`), then reduce the 7 per-box medians to the committed per-rate
//! median-of-medians (`assemble_median` again). The design fact under test: because
//! [`drift::assemble_median`] is a general median-of-K reducer, the two-stage
//! reduction the `record-baseline` recipe performs is EXACTLY `assemble_median`
//! applied twice — and that composition yields, per offered rate, the
//! median-of-(per-box-median p99.9), which is DISTINCT from a naive flat median over
//! all 21 runs pooled together.
//!
//! Pure function over synthetic artifacts: deterministic, no timing, no cloud, no
//! binaries, no env gate. Every assertion is on the observable returned
//! [`RunArtifact`] (its curve p99.9 values, `max_throughput_ops_per_sec`, `valid`,
//! provenance) — never an internal proxy. Mirrors `assemble_median.rs` in construction
//! and rigor.

use conclave_bench::drift::{self, CurvePoint, Provenance, RunArtifact};

/// The two shared offered rates every run sustains. The RIGGED rate — where the
/// two-stage result provably differs from a flat pooled median — is the LOW rate.
const RATE_LOW: u64 = 100_000;
const RATE_HIGH: u64 = 200_000;

/// Every run's HIGH-rate p99.9 is its LOW-rate p99.9 plus this constant, so the
/// assembled curve is ascending across rates and each selected point stays internally
/// tail-ordered regardless of which run supplies it.
const HIGH_RATE_P999_OFFSET: u64 = 10_000;

/// A tail-ordered curve point whose p99.9 is exactly `p999` (all other percentiles are
/// fixed offsets around it). Because a point is uniquely identified by its p99.9, the
/// whole-point the reducer selects is pinned by the p99.9 we choose, and every point is
/// internally ordered `min <= p99 <= p99_9 <= p99_99 <= p99_999 <= max` by construction.
fn cp(rate: u64, p999: u64) -> CurvePoint {
    CurvePoint {
        offered_ops_per_sec: rate,
        n: 100_000,
        min: p999 - 40,
        p99: p999 - 10,
        p99_9: p999,
        p99_99: p999 + 10,
        p99_999: p999 + 20,
        max: p999 + 30,
    }
}

/// One raw recorded run (a single box measurement), identified by its LOW-rate p99.9.
/// Its curve carries BOTH shared rates, so both rates are all-sustained through both
/// reduction stages.
fn raw_run(low_rate_p999: u64) -> RunArtifact {
    RunArtifact {
        schema_version: 1,
        metric: "inproc-ring-rt".to_string(),
        unit: "ns".to_string(),
        valid: true,
        provenance: Provenance {
            harness: "conclave-bench floor".to_string(),
            environment: "graviton".to_string(),
            run: "run0".to_string(),
            env_facts: Default::default(),
            instrument_env_facts: Default::default(),
        },
        max_throughput_ops_per_sec: RATE_HIGH,
        curve: vec![
            cp(RATE_LOW, low_rate_p999),
            cp(RATE_HIGH, low_rate_p999 + HIGH_RATE_P999_OFFSET),
        ],
    }
}

/// N=7 boxes × M=3 runs = 21 raw runs, keyed by LOW-rate (100_000) p99.9. Runs within a
/// box are SCRAMBLED to show the reducer sorts by p99.9 (not input order).
///
/// Per-box median (upper-median, index M/2 = 3/2 = 1 of the sorted triple) @RATE_LOW:
///   box0 {900, 1000, 1100}   -> 1000
///   box1 {1900, 2000, 2100}  -> 2000
///   box2 {2900, 3000, 3100}  -> 3000
///   box3 {50, 4000, 8000}    -> 4000   (right-skewed: one very-low run)
///   box4 {60, 5000, 9000}    -> 5000   (right-skewed)
///   box5 {70, 6000, 9500}    -> 6000   (right-skewed)
///   box6 {80, 7000, 9800}    -> 7000   (right-skewed)
///
/// The 7 per-box medians = [1000, 2000, 3000, 4000, 5000, 6000, 7000]; their
/// upper-median (index N/2 = 7/2 = 3) = 4000  =>  TWO-STAGE p99.9 @100_000 = 4000.
///
/// A NAIVE flat median pools all 21 low-rate p99.9, sorts, and takes index 21/2 = 10:
///   50, 60, 70, 80, 900, 1000, 1100, 1900, 2000, 2100, [2900], 3000, 3100, 4000, ...
/// index 10 = 2900  =>  FLAT p99.9 @100_000 = 2900  !=  4000. The four low runs that the
/// high-median boxes contribute pull the pooled median BELOW the median-of-medians — the
/// exact statistical gap the two-stage reduction is designed to preserve.
fn seven_boxes() -> Vec<Vec<RunArtifact>> {
    vec![
        vec![raw_run(1000), raw_run(1100), raw_run(900)],
        vec![raw_run(2100), raw_run(1900), raw_run(2000)],
        vec![raw_run(3000), raw_run(2900), raw_run(3100)],
        vec![raw_run(8000), raw_run(50), raw_run(4000)],
        vec![raw_run(60), raw_run(9000), raw_run(5000)],
        vec![raw_run(6000), raw_run(9500), raw_run(70)],
        vec![raw_run(7000), raw_run(80), raw_run(9800)],
    ]
}

/// The p99.9 of the assembled curve at `rate`, or panics if the rate is absent.
fn p999_at(assembled: &RunArtifact, rate: u64) -> u64 {
    assembled
        .curve
        .iter()
        .find(|p| p.offered_ops_per_sec == rate)
        .unwrap_or_else(|| panic!("assembled curve must contain rate {rate}"))
        .p99_9
}

/// PROVES: applying `drift::assemble_median` twice — once per box over its M=3 runs, then
/// once across the N=7 per-box medians — yields, at each offered rate, the hand-computed
/// median-of-(per-box-median p99.9): 4000 @100_000 and 14000 @200_000. It also proves the
/// composed baseline is a well-formed run: curve ascending in offered rate and internally
/// tail-ordered, `max_throughput_ops_per_sec` tied to the top shared rate, `valid:true`,
/// metric/unit preserved, and provenance recording the TWO nested reduction stages.
///
/// ANTI-FAKE (the teeth): the fixtures are rigged so the two-stage median-of-medians
/// (4000 @100_000) DIFFERS from a naive flat `assemble_median` over all 21 runs pooled
/// (2900 @100_000) — the four low runs the high-median boxes contribute drag the pooled
/// median below the median-of-medians. An implementation that skips the per-box stage and
/// flat-medians all 21 runs therefore produces 2900, not 4000, and this test FAILS. The
/// provenance carries a second, corroborating signal: the two-stage run id is
/// `median-of-7 / median-of-3 / run0` with TWO `p99_9-spread[..]` annotations, whereas a
/// flat median-of-21 records `median-of-21 / run0` with ONE — so a collapsed single-stage
/// impl is caught by the provenance shape as well as the p99.9 value.
#[test]
fn two_stage_median_of_medians_matches_composed_assemble_median_and_differs_from_flat() {
    let boxes = seven_boxes();

    // STAGE 1: reduce each box's 3 runs to its per-box median artifact.
    let per_box: Vec<RunArtifact> = boxes.iter().map(|b| drift::assemble_median(b)).collect();
    assert_eq!(per_box.len(), 7, "one per-box median per box");
    // STAGE 2: reduce the 7 per-box medians to the committed baseline.
    let two_stage = drift::assemble_median(&per_box);

    // The naive alternative the two-stage must NOT collapse into: a flat median over all
    // 21 runs pooled together.
    let flat_runs: Vec<RunArtifact> = boxes.into_iter().flatten().collect();
    assert_eq!(flat_runs.len(), 21, "21 = 7 boxes x 3 runs, pooled flat");
    let flat = drift::assemble_median(&flat_runs);

    // --- Median-of-medians is the hand-computed per-rate value ---
    assert_eq!(
        p999_at(&two_stage, RATE_LOW),
        4000,
        "two-stage p99.9 @{RATE_LOW} must be the median-of-(per-box medians) \
         [1000,2000,3000,4000,5000,6000,7000] => 4000"
    );
    assert_eq!(
        p999_at(&two_stage, RATE_HIGH),
        14000,
        "two-stage p99.9 @{RATE_HIGH} must be the median-of-(per-box medians) \
         [11000,..,17000] => 14000"
    );

    // --- ANTI-FAKE: the two-stage result DIFFERS from the naive flat median ---
    assert_eq!(
        p999_at(&flat, RATE_LOW),
        2900,
        "sanity: the naive flat median-of-21 @{RATE_LOW} is index-10 of the pooled \
         sorted p99.9 = 2900 (this is what a collapsed single-stage impl would emit)"
    );
    assert_ne!(
        p999_at(&two_stage, RATE_LOW),
        p999_at(&flat, RATE_LOW),
        "the two-stage median-of-medians (4000) MUST differ from a flat median-of-21 \
         (2900) @{RATE_LOW}; equal values here mean the per-box stage was skipped"
    );

    // --- The composed baseline is a well-formed, ascending, tail-ordered curve ---
    let rates: Vec<u64> = two_stage.curve.iter().map(|p| p.offered_ops_per_sec).collect();
    assert_eq!(
        rates,
        vec![RATE_LOW, RATE_HIGH],
        "the assembled curve carries both all-sustained rates, ascending"
    );
    assert!(
        p999_at(&two_stage, RATE_LOW) < p999_at(&two_stage, RATE_HIGH),
        "the assembled curve must be tail-ascending across offered rate: \
         p99.9@{RATE_LOW}={} < p99.9@{RATE_HIGH}={}",
        p999_at(&two_stage, RATE_LOW),
        p999_at(&two_stage, RATE_HIGH)
    );
    for p in &two_stage.curve {
        assert!(
            p.min <= p.p99 && p.p99 <= p.p99_9 && p.p99_9 <= p.p99_99 && p.p99_99 <= p.p99_999 && p.p99_999 <= p.max,
            "each assembled point is a real run's whole point, internally ordered: @{} \
             min={} p99={} p99_9={} p99_99={} p99_999={} max={}",
            p.offered_ops_per_sec,
            p.min,
            p.p99,
            p.p99_9,
            p.p99_99,
            p.p99_999,
            p.max
        );
    }

    // --- Throughput ties the top shared rate; the baseline is valid; identity preserved ---
    assert_eq!(
        two_stage.max_throughput_ops_per_sec, RATE_HIGH,
        "max throughput is the top ALL-sustained shared rate ({RATE_HIGH})"
    );
    assert!(two_stage.valid, "a non-empty composed baseline is valid:true");
    assert_eq!(
        two_stage.metric, "inproc-ring-rt",
        "metric preserved through both stages"
    );
    assert_eq!(two_stage.unit, "ns", "unit preserved through both stages");

    // --- Provenance records the two-stage composition (corroborating anti-fake) ---
    assert_eq!(
        two_stage.provenance.run, "median-of-7 / median-of-3 / run0",
        "provenance.run must record BOTH reduction stages nested (7 boxes over 3 runs)"
    );
    assert_eq!(
        two_stage.provenance.environment.matches("p99_9-spread[").count(),
        2,
        "a two-stage reduction records TWO spread annotations (per-box then across-box); \
         a flat single-stage records exactly one"
    );
    assert_ne!(
        two_stage.provenance.run, flat.provenance.run,
        "two-stage provenance (median-of-7 / median-of-3 / ..) must differ from a flat \
         median-of-21 provenance"
    );
}
