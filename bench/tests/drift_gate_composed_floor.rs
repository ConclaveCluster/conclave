//! L2-AC8 — the D12-GATING cumulative verdict at the process boundary `just ci` gates on:
//! `drift-gate --prior-layer <framed> --composed-floor <ring> --candidate <log>`.
//!
//! These invoke the real `drift-gate` binary the way `just ci` will at L2 and assert on the
//! OUTSIDE-observable process results: the exit status (0 iff the candidate is within BOTH the D4
//! budget of the prior layer AND the now-GATING D12 cumulative envelope vs the composed floor) and
//! the printed report. Per the design §9 and the memory lesson "assert the invariant at the
//! outermost observable boundary", these deliberately do NOT name a verdict enum variant — the
//! invariant pinned is "within BOTH budgets ⇒ exit 0 (+ a D12 disclosure line); a breach of EITHER
//! ⇒ exit non-zero", unambiguous at the exit code.
//!
//! Every artifact is a committed JSON fixture under `tests/fixtures/`, so these are fixture-level
//! tests of the two-diff gating LOGIC that run on the dev box the moment the flag exists (no D10
//! recording needed — that is what the committed oracle in `floor_log_probe.rs` covers). The
//! candidate fixtures carry the `log-apply-rt` metric; the prior is `framed-ring-rt`; the composed
//! floor is `inproc-ring-rt` — three DIFFERENT metrics, the cross-layer + cumulative shape.
//!
//! THE KEY NEW TEETH (D12 now GATES, where at L1 it only DISCLOSED): a candidate whose cumulative
//! p99 exceeds 3× the ring floor — but whose p99.9 stays within D4's 2× of framed — must now exit
//! NON-ZERO. At L1 the analogous candidate exited ZERO (disclosed, not gating). D4 gates only
//! p99.9, so a p99-only breach is invisible to D4 and can ONLY be caught by the new gating D12
//! diff — the un-fakeable proof this slice's cumulative gate was actually built.
//!
//! COMPILES TODAY (spawns the existing `drift-gate` binary; imports only std). Behaviorally
//! INTENDED-RED until Step 3 adds the `--composed-floor` flag: today `drift-gate` rejects the
//! unknown flag and exits non-zero. Per the L1 `drift_gate_prior_layer.rs` precedent, the RED
//! calendar splits three ways: (a) the exit-ZERO positive (`within_both…`) is RED for the RIGHT
//! reason (unknown flag ⇒ non-zero); (b) the pure exit-NON-ZERO negatives (p99-gating, tail,
//! disjoint, invalid) pass today for the WRONG reason (unknown flag) — their real teeth engage
//! once the flag exists and only bite because the fixtures are GENUINELY over budget; (c) the
//! throughput negative additionally checks the report names `1400000`, so — like its L1 sibling —
//! it is RED until `--composed-floor` runs the real diff and prints the regression. The L1-form
//! regression guard (no `--composed-floor`) is GREEN today for the RIGHT reason (it exercises the
//! shipped `--prior-layer` path) and must STAY green — it validates these fixtures against the
//! real diff logic now.

use std::path::{Path, PathBuf};
use std::process::Command;

/// Absolute path to a committed fixture, independent of the test's CWD.
fn fixture(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures").join(name)
}

/// Run `drift-gate` with the given args; return `(success, combined stdout+stderr)`.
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

/// Run the L2 two-diff invocation: `--prior-layer <framed> --composed-floor <ring> --candidate <c>`.
fn run_l2(candidate: &str) -> (bool, String) {
    let framed = fixture("cross_candidate_within_budget.json"); // metric framed-ring-rt (the prior layer)
    let ring = fixture("cross_prior_ring.json"); // metric inproc-ring-rt (the composed L0 floor)
    let cand = fixture(candidate);
    run(&[
        "--prior-layer",
        framed.to_str().unwrap(),
        "--composed-floor",
        ring.to_str().unwrap(),
        "--candidate",
        cand.to_str().unwrap(),
    ])
}

/// PROVES (AC8, within BOTH budgets): a log candidate within D4 of the framed prior AND within the
/// D12 3× cumulative envelope of the ring floor exits ZERO, and the D12 disclosure line is printed.
///
/// ANTI-FAKE: the three artifacts carry three DIFFERENT metrics, so an impl that mis-wired either
/// diff to the same-metric `diff` (MetricMismatch) exits non-zero and fails. A binary hard-wired
/// to `exit(1)` also fails. The `DISCLOSE D12` check proves the cumulative disclosure is emitted.
#[test]
fn within_both_d4_and_d12_budgets_exits_zero_and_discloses_d12() {
    let (success, printed) = run_l2("l2_candidate_within.json");
    assert!(
        success,
        "drift-gate --prior-layer --composed-floor must exit ZERO when the candidate is within \
         BOTH D4 (vs framed) and the D12 cumulative envelope (vs the ring floor); printed: {printed}"
    );
    assert!(
        printed.contains("DISCLOSE D12"),
        "the verdict must surface the D12 cumulative disclosure line (AC8); printed: {printed}"
    );
}

/// PROVES (AC8, THE KEY NEW TEETH — D12 now GATES the p99 that D4 ignores): a log candidate whose
/// cumulative p99 exceeds 3× the ring floor at a shared rate — but whose p99.9 stays within D4's 2×
/// of framed — exits NON-ZERO.
///
/// ANTI-FAKE: this is the ONLY shape that isolates the D12 gate from D4. D4 gates only p99.9 (and
/// throughput), so this candidate PASSES D4 (its p99.9 is within 2× framed). The non-zero exit can
/// therefore come ONLY from the now-GATING D12 cumulative diff catching the p99 breach (1400 ns >
/// 3× the ring's 450 ns = 1350 ns at 500k). At L1 the analogous candidate exited ZERO (D12
/// disclosed-not-gating); an implementer who left D12 non-gating at L2 would exit zero here and
/// fail — proving the cumulative gate was genuinely turned on this slice.
#[test]
fn d12_p99_over_envelope_but_d4_within_budget_now_exits_nonzero() {
    let (success, printed) = run_l2("l2_candidate_d12_p99_gating.json");
    assert!(
        !success,
        "drift-gate must exit NON-ZERO when the candidate's cumulative p99 exceeds 3x the ring \
         floor — EVEN THOUGH its p99.9 is within D4's 2x of framed (D4 ignores p99). D12 GATES at \
         L2; an exit-zero here means D12 was left non-gating (the L1 behavior). printed: {printed}"
    );
}

/// PROVES (AC8, tail gating live): a candidate whose p99.9 breaches the tail budget exits NON-ZERO.
///
/// ANTI-FAKE: this candidate's 1M p99.9 (6000 ns) exceeds BOTH 2× framed (5400 ns) and 3× the ring
/// floor (4500 ns), so both diffs flag it; a binary that ran neither tail check (or always exited
/// zero) passes it and fails this. The exit code is the invariant `just ci` gates on.
#[test]
fn a_tail_regressed_candidate_exits_nonzero() {
    let (success, printed) = run_l2("l2_candidate_tail_regressed.json");
    assert!(
        !success,
        "drift-gate must exit non-zero when the candidate p99.9 breaches the tail budget (> 2x \
         framed AND > 3x the ring floor at a shared rate); printed: {printed}"
    );
}

/// PROVES (AC8, throughput gating live): a candidate whose max throughput falls below 80% of the
/// framed prior exits NON-ZERO.
///
/// ANTI-FAKE: this candidate's tails are within both budgets, so the fail can come ONLY from the
/// throughput half (1_400_000 is 70% of the prior's 2_000_000, below D4's 80%). A binary
/// implementing only tail checks exits zero and fails this.
#[test]
fn a_throughput_regressed_candidate_exits_nonzero() {
    let (success, printed) = run_l2("l2_candidate_throughput_regressed.json");
    assert!(
        !success,
        "drift-gate must exit non-zero when the candidate max throughput is below 80% of the \
         framed prior (a D4 throughput regression); printed: {printed}"
    );
    assert!(
        printed.contains("1400000"),
        "the throughput regression report should name the breaching throughput (1400000); printed: {printed}"
    );
}

/// PROVES (AC8, fail-closed on a disjoint grid): a candidate that shares ZERO offered rates with
/// the priors exits NON-ZERO — never a silent pass over an empty tail set.
///
/// ANTI-FAKE: this candidate's throughput (2_000_000) matches the priors' and it shares no rate
/// with them, so under a naive shared-rate loop the verdict would be a silent within-budget pass.
/// Only a diff that fails closed on zero overlap exits non-zero.
#[test]
fn a_disjoint_grid_candidate_exits_nonzero() {
    let (success, printed) = run_l2("l2_candidate_disjoint.json");
    assert!(
        !success,
        "drift-gate must exit non-zero when the candidate shares zero offered rates with the \
         priors (a disjoint grid is not a silent pass); printed: {printed}"
    );
}

/// PROVES (AC8, validity gate): a `valid:false` candidate can never certify a pass — exit NON-ZERO.
///
/// ANTI-FAKE: this candidate's numbers are identical to the within-budget (passing) fixture; ONLY
/// the `valid` flag differs. An exit-zero here proves the validity gate is not wired through to the
/// exit code.
#[test]
fn an_invalid_candidate_exits_nonzero() {
    let (success, printed) = run_l2("l2_candidate_invalid.json");
    assert!(
        !success,
        "drift-gate must exit non-zero on a valid:false candidate; printed: {printed}"
    );
}

/// PROVES (AC8, the L1 invocation is UNTOUCHED — additive `--composed-floor`): the L1-form
/// invocation `drift-gate --prior-layer <ring> --candidate <framed>` (NO `--composed-floor`) still
/// exits ZERO and discloses D12 — exactly as at L1.
///
/// ANTI-FAKE: this is the byte-identical L1 form (the `prior_layer_within_budget_exits_zero...`
/// test's exact contract). It is GREEN TODAY (the `--prior-layer` flag shipped at L1) and MUST STAY
/// green after `--composed-floor` is added — proving the new flag is additive and did not regress
/// the L1 cross-layer path. An implementer who reworked `--prior-layer` to require
/// `--composed-floor` (or changed the L1 disclosure) breaks this.
#[test]
fn the_l1_form_without_composed_floor_still_exits_zero_and_discloses_d12() {
    let ring = fixture("cross_prior_ring.json");
    let framed = fixture("cross_candidate_within_budget.json");
    let (success, printed) = run(&[
        "--prior-layer",
        ring.to_str().unwrap(),
        "--candidate",
        framed.to_str().unwrap(),
    ]);
    assert!(
        success,
        "the L1-form invocation (--prior-layer, no --composed-floor) must remain a WithinBudget \
         pass — the new --composed-floor flag must be additive and not regress the L1 path; \
         printed: {printed}"
    );
    assert!(
        printed.contains("DISCLOSE D12"),
        "the L1-form invocation must still disclose D12; printed: {printed}"
    );
}
