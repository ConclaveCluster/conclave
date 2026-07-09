//! S0.1 PROC-2-1 — CLI/e2e test for the `assemble-baseline` binary.
//!
//! Follows the repo pattern (drift_gate_binary.rs / floor_ring_probe.rs): invoke the
//! REAL binary via `CARGO_BIN_EXE_assemble-baseline`, over synthetic `RunArtifact`
//! JSONs written to temp files, and assert on the OUTSIDE-observable process results —
//! the exit status and the `--out` artifact parsed back through the public
//! `drift::load`. The CLI mirrors `just record-baseline`: `--out <path>` then the input
//! run-artifact paths positionally.
//!
//! Deterministic: a pure fold over synthetic inputs — no timing, no env gate.

use std::path::PathBuf;
use std::process::Command;

use conclave_bench::drift::{self, CurvePoint, Provenance, RunArtifact};

/// A unique temp path keyed by test pid + tag so parallel tests never collide.
fn tmp(tag: &str) -> PathBuf {
    std::env::temp_dir().join(format!("conclave-assemble-{}-{tag}.json", std::process::id()))
}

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
            harness: "assemble-baseline-binary-test".to_string(),
            environment: "synthetic".to_string(),
            run: "synthetic".to_string(),
        },
        max_throughput_ops_per_sec,
        curve,
    }
}

/// Serializes an artifact to a temp file and returns the path.
fn write_run(tag: &str, artifact: &RunArtifact) -> PathBuf {
    let path = tmp(tag);
    let json = serde_json::to_string(artifact).expect("RunArtifact must serialize");
    std::fs::write(&path, json).expect("must write synthetic run artifact");
    path
}

/// Invokes the real `assemble-baseline` binary and returns its process `Output`.
fn assemble(args: &[&str]) -> std::process::Output {
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_assemble-baseline"));
    for a in args {
        cmd.arg(a);
    }
    cmd.output().expect("assemble-baseline binary must be invocable")
}

/// Low / mid / high runs over the SAME two rates. Run "mid" is the strict per-field
/// middle at each shared rate, so the assembled per-rate point equals mid's whole
/// point under either median semantics. p99.9 across runs:
///   100_000 => {1000, 3000, 9000} (median 3000; min 1000, max 9000, mean 4333)
///   200_000 => {2000, 5000, 9000} (median 5000; min 2000, max 9000, mean 5333)
fn low() -> RunArtifact {
    run(
        200_000,
        vec![
            point(100_000, 500, 800, 1_000, 1_200, 1_500, 2_000),
            point(200_000, 600, 1_200, 2_000, 2_500, 3_000, 4_000),
        ],
    )
}

fn mid() -> RunArtifact {
    run(
        200_000,
        vec![
            point(100_000, 1_000, 2_500, 3_000, 3_500, 4_000, 5_000),
            point(200_000, 1_200, 3_500, 5_000, 6_000, 7_000, 9_000),
        ],
    )
}

fn high() -> RunArtifact {
    run(
        200_000,
        vec![
            point(100_000, 2_000, 8_000, 9_000, 10_000, 12_000, 15_000),
            point(200_000, 1_800, 7_000, 9_000, 10_000, 11_000, 14_000),
        ],
    )
}

/// A single-rate run — used to build a zero-overlap (disjoint) set.
fn single_rate(rate: u64) -> RunArtifact {
    run(rate, vec![point(rate, 1_000, 2_000, 3_000, 4_000, 5_000, 6_000)])
}

/// PROVES (PROC-2-1, happy path): the real `assemble-baseline` binary reduces a valid
/// multi-run set to a median baseline — exits 0, writes a loadable `--out` artifact
/// whose per-rate p99.9 is the MEDIAN across runs (not min/max/mean).
///
/// ANTI-FAKE: the p99.9 values are chosen so median, min, max, and mean are all
/// DISTINCT at both rates (@100000 median 3000 vs min 1000 / max 9000 / mean 4333;
/// @200000 median 5000 vs min 2000 / max 9000 / mean 5333). A binary that folds with
/// min, max, or mean produces a different number and fails; a binary that never writes
/// `--out`, writes garbage, or exits non-zero fails too. This runs the WHOLE process,
/// not `assemble_median` in isolation.
#[test]
fn assemble_baseline_binary_writes_median_baseline_and_exits_zero() {
    let r1 = write_run("in-low", &low());
    let r2 = write_run("in-mid", &mid());
    let r3 = write_run("in-high", &high());
    let out = tmp("out-median");

    let output = assemble(&[
        "--out",
        out.to_str().unwrap(),
        r1.to_str().unwrap(),
        r2.to_str().unwrap(),
        r3.to_str().unwrap(),
    ]);
    let printed = format!(
        "{}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(
        output.status.success(),
        "assemble-baseline must exit 0 on a valid multi-run set; printed: {printed}"
    );

    let assembled: RunArtifact =
        drift::load(&out).unwrap_or_else(|e| panic!("--out artifact must load via drift::load: {e:?}"));

    let at = |rate: u64| {
        assembled
            .curve
            .iter()
            .find(|p| p.offered_ops_per_sec == rate)
            .unwrap_or_else(|| panic!("assembled curve must contain rate {rate}"))
    };
    assert_eq!(
        at(100_000).p99_9,
        3000,
        "assembled p99.9 @100000 must be the MEDIAN 3000 — not min 1000 / max 9000 / mean 4333"
    );
    assert_eq!(
        at(200_000).p99_9,
        5000,
        "assembled p99.9 @200000 must be the MEDIAN 5000 — not min 2000 / max 9000 / mean 5333"
    );
    assert!(assembled.valid, "a non-empty assembled baseline must be valid:true");

    for path in [&r1, &r2, &r3, &out] {
        let _ = std::fs::remove_file(path);
    }
}

/// PROVES (PROC-2-1, negative — empty/invalid result): runs sharing ZERO rates assemble
/// to an empty curve (`valid:false`), and the binary EXITS NON-ZERO rather than emit an
/// unusable baseline.
///
/// ANTI-FAKE: both inputs are valid runs; only their rate sets are disjoint (100000 vs
/// 999000), so the intersection is empty. A binary that silently writes a `valid:false`
/// artifact and exits 0 fails the status assertion — the "unusable baseline is never
/// silently accepted" invariant, at the process boundary.
#[test]
fn assemble_baseline_binary_exits_nonzero_on_empty_disjoint_result() {
    let a = write_run("disjoint-a", &single_rate(100_000));
    let b = write_run("disjoint-b", &single_rate(999_000));
    let out = tmp("out-empty");

    let output = assemble(&["--out", out.to_str().unwrap(), a.to_str().unwrap(), b.to_str().unwrap()]);
    let printed = format!(
        "{}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(
        !output.status.success(),
        "runs sharing zero rates => empty curve => valid:false => the binary must exit \
         non-zero (never silently accept an unusable baseline); printed: {printed}"
    );

    for path in [&a, &b, &out] {
        let _ = std::fs::remove_file(path);
    }
}

/// PROVES (PROC-2-1, negative — load error): a missing/bad input path makes the binary
/// EXIT NON-ZERO rather than fabricate a baseline from nothing.
///
/// ANTI-FAKE: the input path does not exist, so the binary's load must fail; one that
/// swallows the error (unwrap_or_default / ignores it) and exits 0 fails here. The
/// output path is never written for a failed run.
#[test]
fn assemble_baseline_binary_exits_nonzero_on_bad_input_path() {
    let out = tmp("out-badinput");
    let missing = std::env::temp_dir().join(format!("conclave-assemble-nonexistent-{}.json", std::process::id()));

    let output = assemble(&["--out", out.to_str().unwrap(), missing.to_str().unwrap()]);
    let printed = format!(
        "{}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(
        !output.status.success(),
        "a missing input path must make assemble-baseline exit non-zero (the load-error \
         path); printed: {printed}"
    );

    let _ = std::fs::remove_file(&out);
}
