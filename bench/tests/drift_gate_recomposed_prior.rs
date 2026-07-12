//! L3.1a-AC — the CO-EQUAL DRIFT ORACLE at the process boundary `just ci` gates on: the session
//! layer diffed against the RECOMPOSED PRIOR (design §9). A raw diff of the ~14 µs TCP-dominated layer
//! against the sub-µs `log-apply-rt` would gate on the socket's hardware floor, not the layer's
//! overhead (D5); so the candidate is diffed against `compose_prior(transport, software)` under D4 and
//! `compose_prior(transport, ring)` under D12. This file spawns the real `drift-gate` binary the way
//! `just ci` will and asserts on the OUTSIDE-observable process results — the exit status and the
//! printed report — never a verdict enum variant (the design leaves the enum shape open; assert the
//! invariant at the outermost boundary, per the L1/L2 cross-layer precedent).
//!
//! THE TEETH (design §9, "a fabricated over-budget candidate must FAIL the gate"): a within-budget
//! candidate exits ZERO + discloses D12; a candidate over the D4 tail, over the D12 p99 envelope, under
//! the D4 throughput, disjoint, or invalid each exits NON-ZERO. Because the gate must COMPOSE the two
//! source artifacts before diffing, an impl that mis-wired the composition (or hard-wired a verdict)
//! fails the fixtures.
//!
//! COMPILES TODAY (spawns the existing `drift-gate`; imports only std + paths). Behaviorally
//! INTENDED-RED until Step 3 adds the recomposition flags: today `drift-gate` rejects the unknown flags
//! and exits non-zero, so the exit-ZERO positive is RED for the RIGHT reason (unknown flag ⇒ non-zero),
//! and the exit-NON-ZERO negatives pass for the WRONG reason (unknown flag) — their real teeth engage
//! once the flags exist and only bite because the fixtures are GENUINELY over budget (mirrors
//! `drift_gate_prior_layer.rs` / `drift_gate_composed_floor.rs`).
//!
//! CLI (a coordination point with the implementer; the SEMANTICS are design-mandated §9): the transport
//! term is shared by the D4 prior and the D12 floor, so three single-value inputs plus the candidate —
//!   `drift-gate --recomposed-transport <tcp> --recomposed-software <log> --recomposed-floor <ring> \
//!               --candidate <session>`
//! where D4 = diff_cross_layer(compose_prior(transport, software), candidate) and
//!       D12 = diff_cumulative(compose_prior(transport, ring), candidate); exit 0 iff BOTH pass.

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

/// Run the L3.1a recomposed-prior invocation for a given candidate fixture.
fn run_recomposed(candidate: &str) -> (bool, String) {
    let transport = fixture("session_transport.json"); // metric tcp-loopback-rt (the shared transport term)
    let software = fixture("session_software.json"); // metric log-apply-rt (the D4 software floor term)
    let ring = fixture("cross_prior_ring.json"); // metric inproc-ring-rt (the D12 composed-floor term)
    let cand = fixture(candidate); // metric session-tcp-rt (the L3.1a candidate)
    run(&[
        "--recomposed-transport",
        transport.to_str().unwrap(),
        "--recomposed-software",
        software.to_str().unwrap(),
        "--recomposed-floor",
        ring.to_str().unwrap(),
        "--candidate",
        cand.to_str().unwrap(),
    ])
}

/// PROVES (design §9, the within-budget PASS): a session candidate within D4 of the recomposed prior
/// (`tcp ⊕ log-apply`) AND within the D12 3× cumulative envelope of the recomposed floor
/// (`tcp ⊕ ring`) exits ZERO, and the D12 cumulative disclosure line is printed.
///
/// ANTI-FAKE: the gate must COMPOSE the transport with the software (for D4) and with the ring (for
/// D12) before diffing — three DIFFERENT source metrics. An impl that mis-wired either compose to a
/// same-metric `diff` (MetricMismatch) exits non-zero and fails; a binary hard-wired to `exit(1)` also
/// fails. The candidate's 10k p99.9 (15500) is within 2× the composed prior's (2×14700 = 29400) and
/// within 3× the composed floor's (3×15000 = 45000); throughput 50000 holds. The `DISCLOSE D12` check
/// proves the cumulative disclosure is emitted.
#[test]
fn within_the_recomposed_d4_and_d12_budgets_exits_zero_and_discloses_d12() {
    let (success, printed) = run_recomposed("session_candidate_within.json");
    assert!(
        success,
        "drift-gate must exit ZERO when the session candidate is within BOTH the D4 recomposed prior \
         (tcp ⊕ log-apply) and the D12 recomposed floor (tcp ⊕ ring); printed: {printed}"
    );
    assert!(
        printed.contains("DISCLOSE D12"),
        "the recomposed-prior verdict must surface the D12 cumulative disclosure line; printed: {printed}"
    );
}

/// PROVES (design §9, THE TEETH — a fabricated over-budget candidate FAILS, D4 tail half): a session
/// candidate whose p99.9 at a shared rate exceeds 2× the recomposed prior's exits NON-ZERO.
///
/// ANTI-FAKE: only the 10k p99.9 (30000) breaches 2× the composed prior's (29400); the 50k tail and
/// the throughput hold, so the fail can ONLY come from the D4 tail half OF THE COMPOSED PRIOR. Once the
/// flags exist, a binary that composed but skipped the tail comparison (or always exited zero) passes
/// this pair and fails the exit-non-zero assertion. The report names the breaching offered rate.
#[test]
fn a_candidate_over_the_recomposed_d4_tail_budget_exits_nonzero() {
    let (success, printed) = run_recomposed("session_candidate_d4_tail_regressed.json");
    assert!(
        !success,
        "drift-gate must exit non-zero when the candidate p99.9 exceeds 2× the recomposed prior at a \
         shared rate (a fabricated over-budget candidate must FAIL the gate); printed: {printed}"
    );
    assert!(
        printed.contains("10000"),
        "the D4 tail regression report should name the breaching offered rate (10000 Hz); printed: {printed}"
    );
}

/// PROVES (design §9, D12 GATES the p99 that D4 ignores — through the COMPOSED floor): a candidate whose
/// cumulative p99 exceeds 3× the recomposed floor at a shared rate — but whose p99.9 stays within D4's
/// 2× of the recomposed prior — exits NON-ZERO.
///
/// ANTI-FAKE: this isolates the D12 gate from D4. D4 gates only p99.9 (and throughput), so this
/// candidate PASSES D4 (its 10k p99.9 = 15500 ≤ 29400). The non-zero exit can come ONLY from the
/// now-GATING D12 cumulative diff catching the p99 breach (10k p99 5000 > 3× the composed floor's 1450
/// = 4350). An impl that left D12 non-gating, or diffed against the wrong (uncomposed) floor, exits
/// zero here and fails — proving D12 is wired through the recomposition.
#[test]
fn a_candidate_over_the_recomposed_d12_p99_envelope_exits_nonzero() {
    let (success, printed) = run_recomposed("session_candidate_d12_p99_gating.json");
    assert!(
        !success,
        "drift-gate must exit NON-ZERO when the candidate's cumulative p99 exceeds 3× the recomposed \
         floor — EVEN THOUGH its p99.9 is within D4's 2× (D4 ignores p99). D12 gates through the \
         composed floor; printed: {printed}"
    );
}

/// PROVES (design §9, D4 throughput half through the composed prior): a candidate whose max throughput
/// falls below 80% of the recomposed prior's (== the transport's 50k bottleneck) exits NON-ZERO.
///
/// ANTI-FAKE: this candidate's tails are within both budgets, so the fail can come ONLY from the
/// throughput half (30000 is 60% of 50000, below D4's 80%). A binary implementing only tail checks
/// exits zero and fails. The report names the breaching throughput.
#[test]
fn a_candidate_under_the_recomposed_throughput_budget_exits_nonzero() {
    let (success, printed) = run_recomposed("session_candidate_throughput_regressed.json");
    assert!(
        !success,
        "drift-gate must exit non-zero when the candidate max throughput is below 80% of the recomposed \
         prior (the transport bottleneck, 50000); printed: {printed}"
    );
    assert!(
        printed.contains("30000"),
        "the throughput regression report should name the breaching throughput (30000); printed: {printed}"
    );
}

/// PROVES (design §9, fail-closed on a disjoint grid): a valid session candidate that shares ZERO
/// offered rates with the recomposed prior exits NON-ZERO — never a silent pass over an empty tail set.
///
/// ANTI-FAKE: this candidate's throughput (50000) matches the recomposed prior's and it shares no rate
/// with it (its curve is at 30k/70k, not 10k/50k), so under a naive shared-rate loop the verdict would
/// be a silent within-budget pass. Only a diff that fails closed on zero overlap exits non-zero.
#[test]
fn a_disjoint_grid_candidate_exits_nonzero() {
    let (success, printed) = run_recomposed("session_candidate_disjoint.json");
    assert!(
        !success,
        "drift-gate must exit non-zero when the candidate shares zero offered rates with the recomposed \
         prior (a disjoint grid is not a silent pass); printed: {printed}"
    );
}

/// PROVES (design §9, validity gate): a `valid:false` session candidate can never certify a pass —
/// exit NON-ZERO.
///
/// ANTI-FAKE: this candidate's numbers are identical to the within-budget (passing) fixture; ONLY the
/// `valid` flag differs. An exit-zero here proves the validity gate is not wired through the recomposed
/// path to the exit code.
#[test]
fn an_invalid_candidate_exits_nonzero() {
    let (success, printed) = run_recomposed("session_candidate_invalid.json");
    assert!(
        !success,
        "drift-gate must exit non-zero on a valid:false candidate; printed: {printed}"
    );
}
