When reviewing a serialization / de-contention test-infra change (e.g. DEBT-3's
`floor_serial()` lock that must guard every `floor` spawn), do NOT trust the design's
list of files — enumerate EVERY spawn site of the contended binary across the whole
`tests/` tree yourself: `grep -rl 'CARGO_BIN_EXE_<binary>' bench/tests/`, then
`grep -rL '<guard_fn>'` the result to find un-guarded spawners. A design written at
time T silently omits a spawner added by a later commit (DEBT-3's design predated
DEBT-4's `sample_budget_e2e.rs`, which added a 6th `floor` spawner AFTER the design's
"5 files / 6 helpers" list — leaving the "at most one floor at a time" invariant
FALSE and that file's sustain-coupled tests unprotected). That gap slipped Step-3.5
and the design; only the spawn-site census caught it. The invariant a de-contention
change asserts ("at most one X at a time") is only true if the census is exhaustive.
