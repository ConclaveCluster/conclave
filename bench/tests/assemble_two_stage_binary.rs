//! SPEC v1.3 D10 amendment — BINARY/e2e proof that the `--box` group delimiter moves the
//! TWO-STAGE median-of-medians reduction INTO the real `assemble-baseline` binary (so the
//! wiring is end-to-end testable, not untestable bash).
//!
//! Companion to the pure-unit semantics guard `assemble_two_stage.rs`: that test proves
//! `drift::assemble_median` applied twice yields the median-of-(per-box median) and that
//! the value differs from a flat pooled median — but it does NOT prove the SHIPPING binary
//! actually performs two stages. This file closes that phantom-wiring gap by driving the
//! REAL `assemble-baseline` process (via `CARGO_BIN_EXE_assemble-baseline`) over the SAME
//! rigged fixture and asserting only on OUTSIDE-observable process results: the exit status
//! and the `--out` artifact loaded back through the public `drift::load`.
//!
//! FIXTURE VALUES are kept identical to `assemble_two_stage.rs` (same `cp`/`raw_run`, same
//! seven boxes) so a reader sees the unit property (median-of-medians = 4000 @100_000,
//! 14_000 @200_000; flat pooled median = 2900 @100_000) and the binary wiring AGREE.
//!
//! Contract under test (design):
//!   * FLAT  `--out <p> <run>...`                 → SINGLE-stage `assemble_median(all)`
//!     (the single-stage ad-hoc / one-box mode; `assemble_baseline_binary.rs` still covers it — untouched).
//!   * GROUP `--out <p> --box <run>... --box ...` → TWO-stage: per-box median, then the
//!     median across the per-box medians.
//!   * A run path BEFORE the first `--box`, or a `--box` with zero runs following it, is a
//!     HARD parse error → the binary exits NON-ZERO (never silently mis-groups).
//!
//! Deterministic: a pure fold over synthetic inputs — no timing, no cloud, no env gate.

use std::path::{Path, PathBuf};
use std::process::{Command, Output};

use conclave_bench::drift::{self, CurvePoint, Provenance, RunArtifact};

/// The two shared offered rates every synthetic run sustains. The RIGGED rate — where the
/// two-stage median-of-medians provably differs from the flat pooled median — is the LOW rate.
const RATE_LOW: u64 = 100_000;
const RATE_HIGH: u64 = 200_000;

/// Every run's HIGH-rate p99.9 is its LOW-rate p99.9 plus this constant, so the assembled
/// curve is ascending across rates and each selected point stays internally tail-ordered.
const HIGH_RATE_P999_OFFSET: u64 = 10_000;

/// The two-stage median-of-(per-box median) p99.9 the binary must emit, per rate. Hand-computed
/// (and independently locked by `assemble_two_stage.rs`): per-box medians @LOW are
/// [1000,2000,3000,4000,5000,6000,7000] → upper-median (index 3) = 4000; @HIGH each +10_000.
const TWO_STAGE_P999_LOW: u64 = 4_000;
const TWO_STAGE_P999_HIGH: u64 = 14_000;

/// The p99.9 a naive FLAT single-stage fold over all 21 pooled runs produces @LOW: the four
/// very-low runs the high-median boxes contribute drag the index-10 pooled median down to 2900.
/// This is what a binary whose `--box` is a no-op (flat-folds regardless) would emit — so it
/// is the value the anti-fake test asserts the grouped run must NOT equal.
const FLAT_POOLED_P999_LOW: u64 = 2_900;

/// A unique temp path keyed by test pid + tag so parallel tests never collide.
fn tmp(tag: &str) -> PathBuf {
    std::env::temp_dir().join(format!("conclave-assemble2s-{}-{tag}.json", std::process::id()))
}

/// A tail-ordered curve point whose p99.9 is exactly `p999` (all other percentiles are fixed
/// offsets around it), so the whole point the reducer selects is pinned by the p99.9 we choose
/// and every point is internally ordered `min <= p99 <= p99_9 <= p99_99 <= p99_999 <= max`.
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

/// One raw recorded run (a single box measurement), identified by its LOW-rate p99.9. Mirrors
/// `assemble_two_stage.rs::raw_run` exactly so the binary reduces the identical fixture.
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

/// N=7 boxes × M=3 runs, keyed by LOW-rate p99.9, SCRAMBLED within each box (the reducer sorts
/// by p99.9, not input order). Identical to `assemble_two_stage.rs::seven_boxes` fixture values.
/// Per-box upper-medians @LOW = [1000,2000,3000,4000,5000,6000,7000]; the high-median boxes 3–6
/// each carry one very-low run (50/60/70/80) that only pulls the FLAT pooled median down.
fn seven_boxes_p999() -> Vec<Vec<u64>> {
    vec![
        vec![1000, 1100, 900],
        vec![2100, 1900, 2000],
        vec![3000, 2900, 3100],
        vec![8000, 50, 4000],
        vec![60, 9000, 5000],
        vec![6000, 9500, 70],
        vec![7000, 80, 9800],
    ]
}

/// Serializes an artifact to a temp file (unique `tag`) and returns the path.
fn write_run(tag: &str, artifact: &RunArtifact) -> PathBuf {
    let path = tmp(tag);
    let json = serde_json::to_string(artifact).expect("RunArtifact must serialize");
    std::fs::write(&path, json).expect("must write synthetic run artifact");
    path
}

/// Writes the 7×3 rigged fixture to temp files under a per-test `prefix`, returning one path
/// group per box. The `prefix` keeps concurrently-running tests from sharing temp files.
fn write_seven_boxes(prefix: &str) -> Vec<Vec<PathBuf>> {
    seven_boxes_p999()
        .iter()
        .enumerate()
        .map(|(b, group)| {
            group
                .iter()
                .enumerate()
                .map(|(r, &p999)| write_run(&format!("{prefix}-b{b}r{r}"), &raw_run(p999)))
                .collect()
        })
        .collect()
}

/// Invokes the real `assemble-baseline` binary and returns its process `Output`.
fn assemble(args: &[&str]) -> Output {
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_assemble-baseline"));
    for a in args {
        cmd.arg(a);
    }
    cmd.output().expect("assemble-baseline binary must be invocable")
}

/// stdout+stderr combined, for robust failure messages regardless of which stream the binary uses.
fn printed(o: &Output) -> String {
    format!(
        "{}{}",
        String::from_utf8_lossy(&o.stdout),
        String::from_utf8_lossy(&o.stderr)
    )
}

/// Invokes the binary in GROUPED mode: `--out <out> --box <box0..> --box <box1..> ...`.
fn run_grouped(out: &Path, boxes: &[Vec<PathBuf>]) -> Output {
    let mut args: Vec<String> = vec!["--out".to_string(), out.to_str().unwrap().to_string()];
    for group in boxes {
        args.push("--box".to_string());
        for p in group {
            args.push(p.to_str().unwrap().to_string());
        }
    }
    let refs: Vec<&str> = args.iter().map(String::as_str).collect();
    assemble(&refs)
}

/// Invokes the binary in FLAT mode: `--out <out> <run>...` (every run positional, no `--box`).
fn run_flat(out: &Path, files: &[PathBuf]) -> Output {
    let mut args: Vec<String> = vec!["--out".to_string(), out.to_str().unwrap().to_string()];
    for p in files {
        args.push(p.to_str().unwrap().to_string());
    }
    let refs: Vec<&str> = args.iter().map(String::as_str).collect();
    assemble(&refs)
}

/// The p99.9 of an assembled curve at `rate`, or panics if the rate is absent.
fn p999_at(assembled: &RunArtifact, rate: u64) -> u64 {
    assembled
        .curve
        .iter()
        .find(|p| p.offered_ops_per_sec == rate)
        .unwrap_or_else(|| panic!("assembled curve must contain rate {rate}"))
        .p99_9
}

/// Removes a batch of temp paths, ignoring absent files.
fn cleanup(paths: &[PathBuf]) {
    for p in paths {
        let _ = std::fs::remove_file(p);
    }
}

/// PROVES (the pipeline proof): the REAL `assemble-baseline` binary, given seven `--box`
/// groups of three synthetic runs each, exits 0 and writes an `--out` artifact whose per-rate
/// p99.9 is the hand-computed median-of-(per-box median) — 4000 @100_000 and 14_000 @200_000 —
/// i.e. the two-stage reduction actually runs end-to-end inside the process, not just in a
/// library helper. The loaded artifact is also a well-formed baseline: `valid:true`, curve
/// ascending in offered rate and internally tail-ordered, throughput tied to the top shared rate.
///
/// ANTI-FAKE: an empty stub, or a binary that never writes `--out`, exits non-zero, or emits
/// garbage, fails the exit-0 + `drift::load` assertions. A binary that reduces with the wrong
/// aggregate (min/max/mean instead of median) misses 4000/14_000. And — the load-bearing teeth —
/// 4000 is only reachable by a genuine TWO-stage fold: any single-stage flat fold over the same
/// 21 runs produces 2900 (see the anti-fake test), so a phantom `--box` that just flat-folds
/// cannot reach 4000 here. Nothing internal is inspected; only the process exit and the parsed
/// output artifact.
#[test]
fn grouped_box_flags_drive_the_binary_to_emit_the_two_stage_median_of_medians() {
    let boxes = write_seven_boxes("happy");
    let out = tmp("happy-out");

    let output = run_grouped(&out, &boxes);
    assert!(
        output.status.success(),
        "assemble-baseline --box (7 groups × 3 runs) must exit 0; printed: {}",
        printed(&output)
    );

    let assembled: RunArtifact =
        drift::load(&out).unwrap_or_else(|e| panic!("--out artifact must load via drift::load: {e:?}"));

    assert_eq!(
        p999_at(&assembled, RATE_LOW),
        TWO_STAGE_P999_LOW,
        "grouped `--box` p99.9 @{RATE_LOW} must be the median-of-(per-box medians) \
         [1000,2000,3000,4000,5000,6000,7000] => {TWO_STAGE_P999_LOW} — proving two stages ran"
    );
    assert_eq!(
        p999_at(&assembled, RATE_HIGH),
        TWO_STAGE_P999_HIGH,
        "grouped `--box` p99.9 @{RATE_HIGH} must be the median-of-(per-box medians) \
         [11000,..,17000] => {TWO_STAGE_P999_HIGH}"
    );

    // The emitted baseline is a well-formed, ascending, internally tail-ordered run.
    assert!(assembled.valid, "a non-empty two-stage baseline must be valid:true");
    assert_eq!(
        assembled.max_throughput_ops_per_sec, RATE_HIGH,
        "max throughput is the top ALL-sustained shared rate ({RATE_HIGH})"
    );
    let rates: Vec<u64> = assembled.curve.iter().map(|p| p.offered_ops_per_sec).collect();
    assert_eq!(
        rates,
        vec![RATE_LOW, RATE_HIGH],
        "the assembled curve carries both shared rates, ascending"
    );
    for p in &assembled.curve {
        assert!(
            p.min <= p.p99 && p.p99 <= p.p99_9 && p.p99_9 <= p.p99_99 && p.p99_99 <= p.p99_999 && p.p99_999 <= p.max,
            "each assembled point is a real run's whole point, internally tail-ordered: @{} \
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

    let mut all: Vec<PathBuf> = boxes.into_iter().flatten().collect();
    all.push(out);
    cleanup(&all);
}

/// PROVES (the anti-fake — `--box` genuinely changes the reduction): over the EXACT SAME 21
/// synthetic run files, the GROUPED invocation and the FLAT invocation produce DIFFERENT
/// baselines at the rigged rate — grouped p99.9 @100_000 = 4000 (two-stage median-of-medians),
/// flat p99.9 @100_000 = 2900 (single-stage pooled median). The only difference between the two
/// process invocations is the presence of `--box`.
///
/// ANTI-FAKE (the teeth): a binary whose `--box` is a no-op — that flat-folds all runs
/// regardless of grouping — would emit 2900 for BOTH invocations, making grouped == flat and
/// failing both the exact-value assertion (grouped must be 4000) and the `assert_ne!`. Because
/// the two runs share byte-identical input files, the divergence can ONLY come from `--box`
/// actually engaging a per-box first stage. Both invocations are asserted on the process exit
/// status and the `drift::load`-parsed output — never an internal.
#[test]
fn box_grouping_genuinely_two_stages_differing_from_the_flat_fold_over_the_same_files() {
    let boxes = write_seven_boxes("antifake");
    let flat_files: Vec<PathBuf> = boxes.iter().flatten().cloned().collect();
    assert_eq!(flat_files.len(), 21, "fixture is 7 boxes × 3 runs = 21 files");

    let grouped_out = tmp("antifake-grouped-out");
    let flat_out = tmp("antifake-flat-out");

    // GROUPED (two-stage) over the 7 boxes.
    let grouped = run_grouped(&grouped_out, &boxes);
    assert!(
        grouped.status.success(),
        "grouped `--box` run must exit 0; printed: {}",
        printed(&grouped)
    );
    let grouped_art: RunArtifact =
        drift::load(&grouped_out).unwrap_or_else(|e| panic!("grouped --out artifact must load via drift::load: {e:?}"));

    // FLAT (single-stage) over the SAME 21 files — the ad-hoc / one-box mode.
    let flat = run_flat(&flat_out, &flat_files);
    assert!(
        flat.status.success(),
        "flat run over the same 21 files must exit 0; printed: {}",
        printed(&flat)
    );
    let flat_art: RunArtifact =
        drift::load(&flat_out).unwrap_or_else(|e| panic!("flat --out artifact must load via drift::load: {e:?}"));

    let grouped_low = p999_at(&grouped_art, RATE_LOW);
    let flat_low = p999_at(&flat_art, RATE_LOW);

    assert_eq!(
        grouped_low, TWO_STAGE_P999_LOW,
        "grouped `--box` p99.9 @{RATE_LOW} must be the two-stage median-of-medians {TWO_STAGE_P999_LOW}"
    );
    assert_eq!(
        flat_low, FLAT_POOLED_P999_LOW,
        "flat p99.9 @{RATE_LOW} must be the single-stage pooled median {FLAT_POOLED_P999_LOW} \
         (the value a no-op `--box` would wrongly emit for the grouped run too)"
    );
    assert_ne!(
        grouped_low, flat_low,
        "grouped ({grouped_low}) and flat ({flat_low}) @{RATE_LOW} MUST differ over the same 21 \
         files; equality means `--box` did NOT engage a per-box first stage (phantom grouping)"
    );

    let mut all = flat_files;
    all.push(grouped_out);
    all.push(flat_out);
    cleanup(&all);
}

/// PROVES (fail-closed grouping): each malformed `--box` argument shape the design names as a
/// HARD parse error makes the binary exit NON-ZERO — a `--box` with zero runs after it (both a
/// lone trailing `--box` and a bare `--box` with no inputs at all), and a run path positioned
/// BEFORE the first `--box`. The binary never silently mis-groups a malformed invocation.
///
/// ANTI-FAKE: the input files in the two teeth-bearing forms are VALID, mutually rate-compatible
/// runs — so a lenient binary that ignored the parse rule and just assembled whatever runs it
/// found would exit 0, tripping the `!success` assertion. Only a binary that genuinely rejects
/// the malformed grouping (rather than best-effort mis-grouping) passes. Assertions are purely on
/// the process exit status; no `--out` artifact is required to exist for a rejected invocation.
#[test]
fn malformed_box_grouping_fails_closed_with_a_nonzero_exit() {
    let out = tmp("neg-out");

    // Teeth form 1: a valid group followed by a trailing EMPTY `--box` (zero runs after it).
    // A lenient binary would assemble the first group alone and exit 0.
    let trailing_a = write_run("neg-trailing-a", &raw_run(3_000));
    let trailing = assemble(&[
        "--out",
        out.to_str().unwrap(),
        "--box",
        trailing_a.to_str().unwrap(),
        "--box",
    ]);
    assert!(
        !trailing.status.success(),
        "`--box <run> --box` (trailing empty group) must exit non-zero — a `--box` with zero \
         runs is a hard parse error, never a silently-dropped group; printed: {}",
        printed(&trailing)
    );

    // Teeth form 2: a run path BEFORE the first `--box`. Both files are valid and share rates,
    // so a lenient binary that assembled them anyway would exit 0.
    let before_a = write_run("neg-before-a", &raw_run(3_000));
    let before_b = write_run("neg-before-b", &raw_run(5_000));
    let before = assemble(&[
        "--out",
        out.to_str().unwrap(),
        before_a.to_str().unwrap(),
        "--box",
        before_b.to_str().unwrap(),
    ]);
    assert!(
        !before.status.success(),
        "a run path before the first `--box` (`<run> --box <run>`) must exit non-zero — an \
         ungrouped run in grouped mode is a hard parse error; printed: {}",
        printed(&before)
    );

    // Minimal form the design names explicitly: a bare `--box` with no runs at all.
    let bare = assemble(&["--out", out.to_str().unwrap(), "--box"]);
    assert!(
        !bare.status.success(),
        "a bare `--box` with zero runs must exit non-zero (never emit a baseline from an empty \
         group); printed: {}",
        printed(&bare)
    );

    cleanup(&[trailing_a, before_a, before_b, out]);
}
