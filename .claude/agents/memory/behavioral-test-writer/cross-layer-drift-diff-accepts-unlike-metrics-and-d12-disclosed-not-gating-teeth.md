The FIRST real cross-layer drift verdict (L1: framing-vs-ring) needs a SEPARATE differ
path (`diff_cross_layer` / `drift-gate --prior-layer`) from the same-metric `diff` — because
adjacent layers carry DIFFERENT metrics (prior `inproc-ring-rt` vs candidate `framed-ring-rt`),
which the same-metric `diff` answers `MetricMismatch`. Peer floors (UDP/fsync/shm) took the
honest NoBaseline pass; L1 is the first `WithinBudget`/`Regressed`.

Assert at the PROCESS boundary (`drift-gate --prior-layer <prior> --candidate <cand>` exit
code + printed line), NOT a `CrossLayerVerdict` enum variant — the design leaves the enum
shape open and explicitly says "assert exit code + the DISCLOSE line, not a library variant"
(the assert-invariant-not-mechanism lesson). The binary+fixture tests ARE the "fixture-level
test of the diff logic that runs on the dev box" — no fragile library-API pin needed; drop
the library-level `diff_cross_layer` test rather than guess `.is_pass()`/`.report()`.

THE UN-FAKEABLE TEETH: a WITHIN-BUDGET PASS (exit 0) across two fixtures with DIFFERENT
metrics (ring prior vs framed candidate). A stub that wired `--prior-layer` to the existing
same-metric `diff` gets `MetricMismatch` → exit non-zero → fails the pass. So the pass proves
a genuinely NEW cross-layer path was built, not a rename of `diff`. Reuse the SAME D4 integer
constants (p99.9 ≤ 2×, throughput ≥ 80%); fixtures mirror the F7 drift_diff shape.

D12 DISCLOSED-NOT-GATING at L1 is testable with EXACTLY ONE percentile shape: a candidate
whose p99.9 stays within D4's 2× (so D4 passes → exit 0) but whose UN-GATED p99 exceeds the
D12 ≤3× envelope. This is the only shape that separates D12-gating from D4-gating, because D4
caps p99.9 at 2× so only p99 can exceed 3× while the run still passes D4 (percentile ordering
still holds: prior p99=450/p99_9=1000, candidate p99=1600(3.56×)/p99_9=1900(1.9×) is valid).
Assert exit 0 (proves not gating) AND `DISCLOSE D12` present (proves it IS disclosed) — an
implementer who wrongly made D12 gate at L1 exits non-zero and fails.

FIXTURE ISOLATION (each negative trips ONE axis): tail-regress = one shared rate's p99.9 >2×,
throughput 100%; throughput-regress = throughput <80%, all shared tails ≤2× (candidate top
rate ≠ any prior rate so no tail at it); disjoint = zero shared offered rates BUT
`max_throughput` matched to the prior so ONLY the disjoint rule can fail (a fixture may set
`max_throughput` independent of its curve's top rate — the existing candidate_disjoint_grid
does). invalid = valid:false, numbers identical to the within-budget pass.

WHEN-RED CALENDAR: the exit-ZERO positive tests are RED today for the right reason (drift-gate
rejects the unknown `--prior-layer` flag). The exit-NON-ZERO negatives PASS today for the
WRONG reason (unknown flag) — real D4 teeth engage once the flag exists, and only bite if the
regressed fixtures are GENUINELY over budget (make them so). Document this in the module doc.

THE CO-EQUAL COMMITTED ORACLE: the committed `framed-ring-rt` baseline diffed vs the committed
`inproc-ring-rt` via `drift-gate --prior-layer` must exit 0 + emit DISCLOSE D12 — the exact
`just ci` line. The framed baseline is recorded on D10 AFTER implementation, so make the oracle
test PANIC-IF-MISSING (intended-RED, forcing the recording), NOT a skip-if-missing gate: the
co-equal oracle must be a REAL asserted diff, never a silently-skipped check (the design said
"gated when both exist"; strengthen it to intended-RED per the shm/udp committed-baseline
precedent, and FLAG the deliberate strengthening to the orchestrator).
