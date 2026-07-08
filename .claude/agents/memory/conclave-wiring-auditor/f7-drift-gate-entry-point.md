# F7 drift-gate production entry point (verified 2026-07-08)

The drift gate's production surface is: `just ci` recipe -> `cargo run -p conclave-bench
--bin drift-gate -- --candidate <artifact>` -> `bench/src/bin/drift-gate.rs:main` ->
`drift::load` -> `drift::diff` -> `is_pass()` -> ExitCode. Pre-S0 `just ci` passes via
the genuine `NoBaseline` verdict (baseline arg omitted, candidate valid=true), NOT an
echo/skip. Teeth proven by `bench/tests/drift_diff.rs::known_regressed_pair_fails_or_the_gate_has_no_teeth`
(deleting either `regressions.push` in diff -> WithinBudget -> that test fails). Each of
the two D4 constants is independently defended by a single-axis fixture
(candidate_tail_regressed / candidate_throughput_regressed). All six DriftVerdict variants
are produced by `diff` and exercised.
