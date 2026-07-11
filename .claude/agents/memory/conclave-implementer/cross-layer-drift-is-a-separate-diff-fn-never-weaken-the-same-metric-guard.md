# Cross-layer drift (adjacent rungs, UNLIKE metrics) is a SEPARATE `diff_cross_layer` fn — never weaken the same-metric `diff`

From L1 on, each rung diffs its layer against the PRIOR layer, whose metric DIFFERS
(`framed-ring-rt` vs `inproc-ring-rt`). The existing `drift::diff` refuses unlike metrics
(`MetricMismatch`) — that guard is LOAD-BEARING for peer floors (ring vs udp must never diff), so
DO NOT relax it to admit cross-layer pairs. Instead add a parallel `drift::diff_cross_layer(prior,
candidate) -> CrossLayerVerdict` with the SAME fail-closed precedence MINUS the metric-mismatch
step: `InvalidPriorLayer → InvalidCandidate → DisjointGrid → D4 checks → WithinBudget`. Reuse the
EXACT D4 integer constants/arithmetic (`P99_9_REGRESSION_MULTIPLE=2`, `MIN_THROUGHPUT_PERCENT=80`,
u128 products) — do not re-derive thresholds. The pre-written `drift_gate_prior_layer.rs` fixtures
carry DIFFERENT metrics precisely to prove a genuinely separate path was built (a stub wiring
`--prior-layer` to `diff` would answer MetricMismatch and fail the exit-zero within-budget test).

D4 vs D12 split at L1 (SPEC §8 D12 "disclosed at L1, gating from L2"): D4 GATES the exit code
(p99.9 ≤ 2× prior at each shared rate; throughput ≥ 80%). D12 is DISCLOSED, NOT gating — the
cumulative factor vs the composed L0 floor (== the prior layer at L1) per gated percentile (p99,
p99.9) + throughput, against the `<=3x` / `>=50%` envelope, printed as `DISCLOSE D12 cumulative …`
lines whose `within_envelope=false` NEVER affects exit. The one fixture that separates D12-gating
from D4-gating (`cross_candidate_d12_over_envelope`: p99 factor >3× but p99.9 within 2×) must still
exit ZERO. When L2 arrives, D12 STARTS GATING — that is a real threshold change (a new gating axis),
so it will need its own fixtures + a §8/PLAN annotation, not a silent flip.

Binary wiring: `drift-gate` gets a `--prior-layer <path>` flag MUTUALLY EXCLUSIVE with `--baseline`
(reject both — ambiguous, not a silent precedence). Cross-layer mode prints `verdict.report()` (D4)
then the `disclosure_lines()` (D12), exits 0 iff `is_pass()` (WithinBudget only). Assert at the
PROCESS boundary (exit code + `DISCLOSE D12` substring), never a verdict-enum variant name (the
test-writer "assert-invariant-at-the-outermost-boundary" rule — the enum shape is the implementer's
choice). The `just ci` L1 diff line + the committed `framed-ring-rt.json` are added by the
ORCHESTRATOR after the D10 recording — the implementer must NOT create the baseline (the two
committed-baseline tests stay intended-RED at Step 3, exactly like S0.1–S0.4). Seen at L1 (2026-07-10).
