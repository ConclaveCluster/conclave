//! L1-AC6 — the cross-layer drift verdict at the process boundary `just ci` gates on:
//! `drift-gate --prior-layer <prior> --candidate <candidate>`.
//!
//! These invoke the real `drift-gate` binary the way `just ci` will at L1 and assert on the
//! OUTSIDE-observable process results: the exit status (0 iff the candidate is within the D4
//! budget of the PRIOR LAYER) and the printed report. Per the design §4 and the test-writer
//! memory ("assert the invariant at the outermost observable boundary rather than a library
//! return variant the API may not have"), these deliberately do NOT name a `CrossLayerVerdict`
//! enum variant — the invariant pinned is "within budget ⇒ exit 0 (+ a D12 disclosure line);
//! a D4 regression ⇒ exit non-zero", which is unambiguous at the exit code regardless of the
//! verdict shape the implementer chooses.
//!
//! Every artifact is a committed JSON fixture under `tests/fixtures/`, so these are
//! fixture-level tests of the cross-layer diff LOGIC that run on the dev box the moment the
//! flag exists (no D10 recording needed — that is what the committed-baseline oracle in
//! `floor_framed_probe.rs` covers). The prior-layer and candidate fixtures carry DIFFERENT
//! metrics (`inproc-ring-rt` vs `framed-ring-rt`) BY DESIGN: that is the whole reason
//! `diff_cross_layer` must exist separately from the same-metric `diff` (which would answer
//! `MetricMismatch`), and it is the teeth that a genuinely new cross-layer path was built.
//!
//! COMPILES TODAY (spawns the existing `drift-gate` binary). Behaviorally INTENDED-RED until
//! Step 3 adds the `--prior-layer` flag: today `drift-gate` rejects the unknown flag and exits
//! non-zero, so the two exit-ZERO tests (within-budget, D12-disclosed-not-gating) are RED for
//! the right reason. The exit-NON-ZERO negative tests pass today for the WRONG reason (the
//! unknown flag) — their real D4 teeth engage only once `--prior-layer` is implemented, at
//! which point a lenient "parse but always pass" binary would exit zero and trip them, because
//! the regressed fixtures are GENUINELY over the D4 budget.

use std::path::{Path, PathBuf};
use std::process::Command;

/// Absolute path to a committed fixture, independent of the test's CWD.
fn fixture(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures").join(name)
}

/// Runs `drift-gate` with the given args and returns `(success, combined stdout+stderr)`.
/// Combining the streams keeps the report-token assertions robust to which stream the
/// binary prints to.
fn run(args: &[&str]) -> (bool, String) {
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

/// PROVES (AC6, the first real cross-layer PASS): a framed candidate whose p99.9 stays
/// within 2× the ring prior at every shared rate and whose throughput holds 100% exits ZERO,
/// AND the D12 cumulative disclosure line is printed.
///
/// ANTI-FAKE: the prior fixture is metric `inproc-ring-rt`, the candidate is metric
/// `framed-ring-rt` — DIFFERENT layers. A stub that wired `--prior-layer` to the existing
/// same-metric `diff` would answer `MetricMismatch` and exit non-zero, failing this. A binary
/// trivially hard-wired to `exit(1)` (to pass the regression tests) also fails here. Together
/// with the negative tests this pins the D4 threshold on a genuinely cross-layer comparison.
/// The `DISCLOSE D12` check proves the cumulative disclosure (AC7) is emitted.
#[test]
fn prior_layer_within_budget_exits_zero_and_discloses_d12() {
    let prior = fixture("cross_prior_ring.json");
    let candidate = fixture("cross_candidate_within_budget.json");
    let (success, printed) = run(&[
        "--prior-layer",
        prior.to_str().unwrap(),
        "--candidate",
        candidate.to_str().unwrap(),
    ]);

    assert!(
        success,
        "drift-gate --prior-layer must exit ZERO when the framed candidate is within the D4 \
         budget of the ring prior (p99.9 <= 2x, throughput >= 80%) — even though prior and \
         candidate are DIFFERENT metrics (that is the cross-layer path, not a MetricMismatch); \
         printed: {printed}"
    );
    assert!(
        printed.contains("DISCLOSE D12"),
        "a cross-layer verdict must surface the D12 cumulative disclosure line (AC7); printed: {printed}"
    );
}

/// PROVES (AC6, D12 disclosed-NOT-gating at L1): a framed candidate whose p99.9 stays within
/// D4's 2× but whose p99 cumulative factor exceeds the D12 ≤3× envelope still exits ZERO —
/// D12 is DISCLOSED, not gating, at L1 (design §4; gating begins at L2). The disclosure line
/// is still emitted.
///
/// ANTI-FAKE: this is the only percentile shape that separates D12-gating from D4-gating at
/// L1 (D4 caps p99.9 at 2×, so only the un-gated p99 can exceed 3× while the run still passes
/// D4). An implementer who wrongly made D12 GATE at L1 would exit non-zero here and fail. The
/// `DISCLOSE D12` check ensures the over-envelope factor is actually disclosed, not silently
/// dropped — so the exit-zero is "disclosed and not gating", not "D12 absent".
#[test]
fn prior_layer_d12_over_envelope_but_d4_within_budget_exits_zero_disclosed_not_gating() {
    let prior = fixture("cross_prior_ring.json");
    let candidate = fixture("cross_candidate_d12_over_envelope.json");
    let (success, printed) = run(&[
        "--prior-layer",
        prior.to_str().unwrap(),
        "--candidate",
        candidate.to_str().unwrap(),
    ]);

    assert!(
        success,
        "drift-gate --prior-layer must exit ZERO when p99.9 is within D4's 2x, EVEN IF the p99 \
         cumulative factor exceeds the D12 3x envelope — D12 is disclosed, not gating, at L1. \
         A non-zero exit here means D12 was wrongly made to gate at L1; printed: {printed}"
    );
    assert!(
        printed.contains("DISCLOSE D12"),
        "the D12 cumulative factor must be DISCLOSED even when over the envelope (AC7); printed: {printed}"
    );
}

/// PROVES (AC6, the MANDATORY NEGATIVE — the tail teeth): a framed candidate whose p99.9 at a
/// shared rate exceeds 2× the ring prior's exits NON-ZERO.
///
/// ANTI-FAKE: only the 500000-Hz point regresses (2500 ns vs the ring's 1000 ns = 2.5×); the
/// other shared rates and the throughput are within budget, so the fail can ONLY come from
/// the D4 tail half. Once `--prior-layer` exists, a binary that parsed the flag but skipped
/// the tail comparison (or always exited zero) would pass this pair and fail the exit-non-zero
/// assertion. The primary assertion is the exit code (the invariant `just ci` gates on); the
/// rate name is the design-specified secondary detail.
#[test]
fn prior_layer_tail_regressed_exits_nonzero() {
    let prior = fixture("cross_prior_ring.json");
    let candidate = fixture("cross_candidate_tail_regressed.json");
    let (success, printed) = run(&[
        "--prior-layer",
        prior.to_str().unwrap(),
        "--candidate",
        candidate.to_str().unwrap(),
    ]);

    assert!(
        !success,
        "drift-gate --prior-layer must exit non-zero when the candidate p99.9 exceeds 2x the \
         prior at a shared rate (a D4 tail regression); printed: {printed}"
    );
    assert!(
        printed.contains("500000"),
        "the tail regression report should name the offered rate that breached (500000 Hz); printed: {printed}"
    );
}

/// PROVES (AC6, the MANDATORY NEGATIVE — the throughput teeth): a framed candidate whose max
/// sustainable throughput falls below 80% of the ring prior's exits NON-ZERO.
///
/// ANTI-FAKE: this candidate's tails at every shared rate are within budget (1.8×), so the
/// fail can ONLY come from the D4 throughput half (1_400_000 is 70% of the prior's
/// 2_000_000). A binary implementing only the tail check (or none) exits zero and fails this.
/// The specific numbers cannot be produced by a canned string.
#[test]
fn prior_layer_throughput_regressed_exits_nonzero() {
    let prior = fixture("cross_prior_ring.json");
    let candidate = fixture("cross_candidate_throughput_regressed.json");
    let (success, printed) = run(&[
        "--prior-layer",
        prior.to_str().unwrap(),
        "--candidate",
        candidate.to_str().unwrap(),
    ]);

    assert!(
        !success,
        "drift-gate --prior-layer must exit non-zero when the candidate max throughput is \
         below 80% of the prior (a D4 throughput regression); printed: {printed}"
    );
    assert!(
        printed.contains("1400000") && printed.contains("2000000"),
        "the throughput regression report should name both throughput numbers \
         (1400000 vs 2000000); printed: {printed}"
    );
}

/// PROVES (AC6, fail-closed on a disjoint grid): a valid framed candidate that shares ZERO
/// offered rates with the ring prior exits NON-ZERO — never a silent pass over an empty tail
/// set (the same fail-closed discipline the same-metric `diff` applies).
///
/// ANTI-FAKE: this candidate's throughput (2_000_000) matches the prior's (throughput half
/// passes) and it shares no rate with the prior (so no tail comparison can fire), so under a
/// naive shared-rate loop the verdict would be a silent within-budget pass (exit 0). Only a
/// cross-layer diff that fails closed on zero overlap exits non-zero.
#[test]
fn prior_layer_disjoint_grid_exits_nonzero() {
    let prior = fixture("cross_prior_ring.json");
    let candidate = fixture("cross_candidate_disjoint.json");
    let (success, printed) = run(&[
        "--prior-layer",
        prior.to_str().unwrap(),
        "--candidate",
        candidate.to_str().unwrap(),
    ]);

    assert!(
        !success,
        "drift-gate --prior-layer must exit non-zero when the candidate shares zero offered \
         rates with the prior (a disjoint grid is not a silent pass); printed: {printed}"
    );
}

/// PROVES (AC6, validity gate): a `valid:false` framed candidate can never certify a
/// cross-layer pass — the binary exits NON-ZERO.
///
/// ANTI-FAKE: the candidate's latency/throughput numbers are identical to the within-budget
/// (passing) fixture; ONLY the `valid` flag differs. So an exit-zero here proves the validity
/// gate is not wired through the cross-layer path to the exit code.
#[test]
fn prior_layer_invalid_candidate_exits_nonzero() {
    let prior = fixture("cross_prior_ring.json");
    let candidate = fixture("cross_candidate_invalid.json");
    let (success, printed) = run(&[
        "--prior-layer",
        prior.to_str().unwrap(),
        "--candidate",
        candidate.to_str().unwrap(),
    ]);

    assert!(
        !success,
        "drift-gate --prior-layer must exit non-zero on a valid:false candidate; printed: {printed}"
    );
}
