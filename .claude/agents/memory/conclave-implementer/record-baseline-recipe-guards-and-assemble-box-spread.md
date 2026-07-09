# The `record-baseline` recipe validates every interpolated operator value; assemble surfaces per-box spreads

The `record-baseline` just recipe (reused by every future floor slice — S0.3 fsync, S0.4 ipc)
interpolates operator values directly into shell (`$(seq 1 {{n}})`, `--n {{samples}}`,
`--runs {{m}}`, `--out {{out}}`) WITHOUT measure-cloud.sh's allowlist, so it now mirrors the
house injection-safe pattern up front (before mktemp/zigbuild):
- `[[ "{{n}}"/"{{samples}}"/"{{m}}" =~ ^[1-9][0-9]*$ ]]` positive-int shape checks; `[[ "{{out}}"
  =~ ^[A-Za-z0-9._/-]+$ ]]` path-shape check — each `|| { echo …; exit 2; }`.
- Validate `{{m}}` numeric with `[[ =~ ]]` BEFORE the `[ "{{m}}" -ge 2 ]` D10-v1.3 M>=2 guard,
  so a non-numeric `m` hits the clean "must be a positive integer" message, not bash's noisy
  `integer expression expected` from `[ -ge ]`. The M>=2 guard exists because `measure-cloud
  --runs 1` writes `--out` as a FILE (not the DIRECTORY the recipe globs `box-$i/*.json`), so
  an `m=1` override would otherwise fail later with a cryptic load error — M=1 is the superseded
  pre-v1.3 N×1 method.
- Verify guards with `just --dry-run record-baseline <probe> <out> <n> <samples> <m>` (shows the
  substituted guard text) AND a real invocation of each fail case (exits 2 before any build,
  since guards precede mktemp/zigbuild). just 1.55 = POSITIONAL args only.

`assemble-baseline` grouped (two-stage) mode now prints one `BOX-SPREAD box=<i> <env>` line per
box (the stage-1 per-box artifact's `provenance.environment`, which carries that box's within-box
`p99_9-spread[…]`) BEFORE the final across-box `SPREAD` line — so BOTH σ_within and σ_between are
visible for re-tuning N/M. box=0's within-box spread also equals the first nested spread in the
final `SPREAD` line (assemble_median keys env off `first.provenance`). Done by making `reduce()`
return a `Reduced { baseline, per_box }` struct (per_box empty in flat mode ⇒ flat output
unchanged; the loop is a no-op). The `assemble_two_stage*` tests only assert on the `--out`
artifact + exit status, never exact stdout, so extra stdout lines are additive/safe.
Seen at the D10 v1.3 fix round (2026-07-09).
