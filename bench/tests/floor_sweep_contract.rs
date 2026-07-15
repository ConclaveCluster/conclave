#![cfg(unix)]
//! MUTATION-PROOF that `assert_sweep_pipeline`'s clauses BITE — the executable evidence that the shared
//! floor-sweep contract is not vacuous. This is the SECONDARY check on the helper; the PRIMARY
//! real-producer→real-consumer validation (measurement-integrity rule 3) is the eight `floor_*_probe.rs`
//! files, which feed REAL `floor` output to this SAME helper. This test cannot replace those and does not try
//! to: a CORRECT `floor` never violates its own invariants, so proving a clause has teeth needs a hand-built
//! input that DOES — the one thing a real producer cannot give you. It catches the single failure the eight
//! files cannot: a clause hollowed out (commented, made unconditional) that then silently accepts everything.
//! (This is why rule 3 binds the load-bearing producer↔consumer GATE — the eight files — and not this
//! test-of-the-test.)
//!
//! METHOD (fully deterministic, zero floor spawn so it cannot flake under any load): build a clean CONTROL
//! fixture in code — a valid, ascending, tail-ordered, DEBT-4-budget-correct TWO-point curve (rates 10 and 25)
//! plus a stdout whose `RUN VALID` lines are built from the SAME points so the bijection agrees — paired with a
//! synthetic SUCCESS `ExitStatus`. The control PASSES. Each mutation then doctors ONE field — the artifact, the
//! exit status, and where a clause is doubly guarded (the `n` budget is also cross-checked by the bijection)
//! the matching stdout token too — and the helper must PANIC at exactly the clause under test.
//!
//! `#![cfg(unix)]`: the synthetic `ExitStatus` is built with `ExitStatusExt::from_raw`; the workspace's dev
//! (darwin) and D10/CI (linux) venues are both unix, so this always compiles and runs there.

use std::os::unix::process::ExitStatusExt;
use std::panic::{self, AssertUnwindSafe};
use std::path::{Path, PathBuf};
use std::process::{ExitStatus, Output};

use conclave_bench::drift::{CurvePoint, Provenance, RunArtifact};
use conclave_bench::harness::samples_for_rate;

#[path = "common/floor_sweep.rs"]
mod floor_sweep;

const GRID: &[u64] = &[10, 25];
const N: u64 = 5;
const METRIC: &str = "inproc-ring-rt";

fn out_path(tag: &str) -> PathBuf {
    std::env::temp_dir().join(format!(
        "conclave-floor-sweep-contract-{}-{tag}.json",
        std::process::id()
    ))
}

/// A success (`exit 0`) status; `ExitStatus::from_raw(256)` (WEXITSTATUS = 1) is the failure counterpart.
fn success() -> ExitStatus {
    ExitStatus::from_raw(0)
}

/// An `Output` pairing a status with stdout (empty stderr) — the two things the helper reads.
fn output_with(status: ExitStatus, stdout: &str) -> Output {
    Output {
        status,
        stdout: stdout.as_bytes().to_vec(),
        stderr: Vec::new(),
    }
}

/// A tail-ordered curve point at `rate`, carrying the DEBT-4 budget `n` for that rate.
fn point(rate: u64) -> CurvePoint {
    CurvePoint {
        offered_ops_per_sec: rate,
        n: samples_for_rate(rate, N),
        min: 100,
        p99: 200,
        p99_9: 300,
        p99_99: 400,
        p99_999: 500,
        max: 600,
    }
}

/// The clean CONTROL artifact: a valid, ascending, tail-ordered, budget-correct 2-point curve.
fn clean_artifact() -> RunArtifact {
    RunArtifact {
        schema_version: 1,
        metric: METRIC.to_string(),
        unit: "ns".to_string(),
        valid: true,
        provenance: Provenance {
            harness: "sweep-contract".to_string(),
            environment: "sweep-contract".to_string(),
            run: "sweep-contract".to_string(),
            env_facts: None,
            instrument_env_facts: None,
        },
        max_throughput_ops_per_sec: 25,
        curve: vec![point(10), point(25)],
    }
}

/// The `RUN VALID` machine line for a curve point (every field the bijection cross-checks), so a synthetic
/// stdout AGREES with the fixture curve exactly the way `floor`'s own emitter does.
fn run_valid_line(metric: &str, p: &CurvePoint) -> String {
    format!(
        "RUN VALID metric={} offered_ops_per_sec={} n={} min={} p99={} p99_9={} p99_99={} p99_999={} max={}",
        metric, p.offered_ops_per_sec, p.n, p.min, p.p99, p.p99_9, p.p99_99, p.p99_999, p.max
    )
}

/// Serialize a (doctored) artifact to `path` — round-trips through the SAME serde schema `drift::load` reads,
/// so the doctored JSON is well-formed and the helper reaches the clause under test (not a load error).
fn write_artifact(path: &Path, a: &RunArtifact) {
    std::fs::write(path, serde_json::to_string(a).expect("artifact must serialize")).expect("write artifact");
}

/// Rebuild the `RUN VALID` line for `rate` with a doctored `n=` token (all other tokens untouched), so stdout
/// and the doctored artifact AGREE on `n` and only the DEBT-4 budget clause can catch the mutation.
fn doctor_n_on_valid_line(stdout: &str, rate: u64, new_n: u64) -> String {
    let needle = format!("offered_ops_per_sec={rate}");
    stdout
        .lines()
        .map(|line| {
            if line.contains("RUN VALID") && line.split_whitespace().any(|t| t == needle) {
                line.split_whitespace()
                    .map(|t| {
                        if t.starts_with("n=") {
                            format!("n={new_n}")
                        } else {
                            t.to_string()
                        }
                    })
                    .collect::<Vec<_>>()
                    .join(" ")
            } else {
                line.to_string()
            }
        })
        .collect::<Vec<_>>()
        .join("\n")
}

/// Run `assert_sweep_pipeline` under `catch_unwind` (default hook silenced) and return the panic message; fail
/// if it did NOT panic (a vacuous clause).
fn expect_panic(output: &Output, path: &Path) -> String {
    let prev = panic::take_hook();
    panic::set_hook(Box::new(|_| {}));
    let res = panic::catch_unwind(AssertUnwindSafe(|| {
        let _ = floor_sweep::assert_sweep_pipeline(output, path, GRID, N);
    }));
    panic::set_hook(prev);
    match res {
        Ok(_) => panic!(
            "EXPECTED assert_sweep_pipeline to PANIC on the doctored input, but it PASSED — the clause under \
             test is VACUOUS"
        ),
        Err(e) => e
            .downcast_ref::<String>()
            .cloned()
            .or_else(|| e.downcast_ref::<&str>().map(|s| s.to_string()))
            .unwrap_or_else(|| "<non-string panic payload>".to_string()),
    }
}

/// PROVES the shared contract is NOT vacuous: each clause of [`floor_sweep::assert_sweep_pipeline`] (and the
/// AC7 tooth) PANICS on a targeted single-field mutation of the clean control fixture, while the undoctored
/// control PASSES.
///
/// ANTI-FAKE: this is the test-of-the-test. If any clause were commented out or made unconditional, its
/// mutation below would stop panicking and this test would fail — so a future edit that hollows out the
/// contract (the exact failure mode the eight probe files cannot catch on their own, since they only feed
/// VALID producer output) reddens here.
#[test]
fn every_sweep_pipeline_clause_bites_under_a_targeted_mutation() {
    let out = out_path("fixture");
    let orig = clean_artifact();
    let base_stdout = format!(
        "{}\n{}\n",
        run_valid_line(METRIC, &orig.curve[0]),
        run_valid_line(METRIC, &orig.curve[1])
    );
    let ok_output = output_with(success(), &base_stdout);
    write_artifact(&out, &orig);

    // CONTROL: the clean fixture PASSES as a valid 2-point curve (the mutations start from a good base).
    let control = floor_sweep::assert_sweep_pipeline(&ok_output, &out, GRID, N);
    assert!(
        control.valid && control.curve.len() == 2,
        "the control fixture must PASS as a valid 2-point curve; got valid={} points={}",
        control.valid,
        control.curve.len()
    );

    // (a) CLAUSE 1 — EXIT-IFF, forward: exit SUCCESS but artifact valid:false ⇒ success != valid.
    let mut m = orig.clone();
    m.valid = false;
    write_artifact(&out, &m);
    let msg = expect_panic(&ok_output, &out);
    assert!(
        msg.contains("EXIT-IFF"),
        "clause 1 (EXIT-IFF, success-on-invalid) must fire; got: {msg}"
    );

    // (a2) CLAUSE 1 — EXIT-IFF, reverse: exit FAILURE but artifact valid:true ⇒ success != valid. Proves the
    //      biconditional bites BOTH ways, not just one.
    write_artifact(&out, &orig);
    let fail_output = output_with(ExitStatus::from_raw(256), &base_stdout);
    let msg = expect_panic(&fail_output, &out);
    assert!(
        msg.contains("EXIT-IFF"),
        "clause 1 (EXIT-IFF, failure-on-valid) must fire; got: {msg}"
    );

    // (b) CLAUSE 2 — BIJECTION field agreement. Doctor curve[0].p99_9 so it disagrees with the stdout line.
    let mut m = orig.clone();
    m.curve[0].p99_9 = m.curve[0].p99_9.wrapping_add(4242);
    write_artifact(&out, &m);
    let msg = expect_panic(&ok_output, &out);
    assert!(
        msg.contains("BIJECTION"),
        "clause 2 (bijection field agreement) must fire; got: {msg}"
    );

    // (c) CLAUSE 3 — strictly ascending offered order. Reverse the curve so the rates descend.
    let mut m = orig.clone();
    m.curve.reverse();
    write_artifact(&out, &m);
    let msg = expect_panic(&ok_output, &out);
    assert!(
        msg.contains("ascending") || msg.contains("CURVE"),
        "clause 3 (strictly ascending) must fire; got: {msg}"
    );

    // (d) CLAUSE 3 — DEBT-4 per-rate budget. Doctor BOTH the artifact n AND the matching stdout n token to a
    //     consistent-but-wrong value, so the bijection AGREES and only the budget check can catch it.
    let mut m = orig.clone();
    m.curve[0].n = 999;
    write_artifact(&out, &m);
    let out_d = output_with(success(), &doctor_n_on_valid_line(&base_stdout, 10, 999));
    let msg = expect_panic(&out_d, &out);
    assert!(
        msg.contains("DEBT-4"),
        "clause 3 (DEBT-4 n budget) must fire; got: {msg}"
    );

    // (e) CLAUSE 3 — max_throughput ties to the last valid rate. Doctor it to a wrong value.
    let mut m = orig.clone();
    m.max_throughput_ops_per_sec = 123_456;
    write_artifact(&out, &m);
    let msg = expect_panic(&ok_output, &out);
    assert!(
        msg.contains("max_throughput"),
        "clause 3 (max_throughput) must fire; got: {msg}"
    );

    // (f) CLAUSE 4 — valid == !curve.is_empty(). Keep valid:true but empty the curve.
    let mut m = orig.clone();
    m.curve.clear();
    write_artifact(&out, &m);
    let msg = expect_panic(&ok_output, &out);
    assert!(
        msg.contains("IDENTITY"),
        "clause 4 (valid == !empty identity) must fire; got: {msg}"
    );

    // (g) CLAUSE 2 — SET-EQUALITY (the VALID stdout rate set must EQUAL the curve's offered rates). Add a curve
    //     point with NO matching stdout line: field-agreement still passes (its rate is never iterated), so ONLY
    //     the set-equality arm can catch the extra curve rate. A real floor never emits such an artifact, so the
    //     eight producer files cannot guard this arm either — this is the "who guards the guard" for the
    //     bijection's set logic (not just its field logic, which mutation (b) covers).
    let mut m = orig.clone();
    m.curve.push(point(99));
    write_artifact(&out, &m);
    let msg = expect_panic(&ok_output, &out);
    assert!(
        msg.contains("must EQUAL the artifact curve"),
        "clause 2 (VALID set == curve offered rates) must fire; got: {msg}"
    );

    // (h) CLAUSE 2 — NO RUN LINE OUTSIDE THE EXPECTED GRID. Keep the clean artifact but add a stdout RUN line
    //     for a rate NOT in GRID; only the out-of-grid arm can catch it (the exactly-once/field arms pass).
    write_artifact(&out, &orig);
    let extra = format!(
        "{base_stdout}RUN INVALID metric={METRIC} offered_ops_per_sec=77 reason=Unsustainable achieved_ops_per_sec=5\n"
    );
    let out_h = output_with(success(), &extra);
    let msg = expect_panic(&out_h, &out);
    assert!(
        msg.contains("not in the expected grid"),
        "clause 2 (no RUN line outside the expected grid) must fire; got: {msg}"
    );

    let _ = std::fs::remove_file(&out);

    // (i) THE AC7 TOOTH — assert_ac7_unsustainable BITES: naming an anchor that is RUN VALID (rate 10 here),
    //     not RUN INVALID reason=Unsustainable, must panic.
    let prev = panic::take_hook();
    panic::set_hook(Box::new(|_| {}));
    let ac7 = panic::catch_unwind(AssertUnwindSafe(|| {
        floor_sweep::assert_ac7_unsustainable(
            &base_stdout,
            METRIC,
            10,
            "rate 10 is RUN VALID, so the tooth must NOT find it",
        );
    }));
    panic::set_hook(prev);
    assert!(
        ac7.is_err(),
        "the AC7 tooth must PANIC when the named anchor is not RUN INVALID reason=Unsustainable"
    );
}
