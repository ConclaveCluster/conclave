# The D10 two-stage median-of-medians lives in the `assemble-baseline` binary, not bash

SPEC v1.3 D10 committed baseline = TWO-STAGE median: N=7 boxes × M=3 runs → per-box
median (stage 1) → median across the N per-box medians (stage 2). The composition is the
UNCHANGED general reducer `drift::assemble_median` applied TWICE — do NOT special-case
median-of-medians inside the reducer or the schema. The two-stage is driven by a `--box`
group delimiter in `bench/src/bin/assemble-baseline.rs`:
- FLAT  `--out <p> <run>…`            → one `assemble_median(all)` (backward-compat; the
  standalone/one-box use). Mode is chosen by ABSENCE of `--box`.
- GROUP `--out <p> --box <run>… …`    → `assemble_median` per group, then over the group
  medians. `groups.last_mut()` routing means NO `in_grouped` bool + no `.expect()`: a
  positional with a last group joins it, else it is a pre-box positional.
- Fail-closed parse (a hard error → stderr + non-zero exit, never a silent mis-group):
  a run BEFORE the first `--box` (pre_box non-empty while groups non-empty), or ANY empty
  group (bare/trailing `--box`). The final artifact's provenance NESTS the two stages
  ("median-of-7 / median-of-3 / run0", TWO `p99_9-spread[..]` annotations) — the anti-fake
  teeth check that shape AND the value (median-of-medians 4000 ≠ flat pooled 2900).

Tooling wiring (reused by every future floor slice S0.3 fsync / S0.4 ipc):
- `measure-cloud.sh --runs M` (default 1): ONE warmup then M measured runs on the SAME box
  (ids "${RUN}-r1".."-rM"). `--runs 1` MUST stay BYTE-IDENTICAL to pre-`--runs` behaviour —
  single `/tmp/measure.json` floor invocation with id `$RUN`, single `scp` to the `$OUT`
  FILE — so the standalone `just measure-cloud <file>` never regresses. `--runs >1` switches
  `--out` to a DIRECTORY holding run-1.json..run-M.json. Keep the printf %q remote-exec and
  the teardown trap intact; %q-quote the new `$RUNS` arg too.
- `just record-baseline` defaults N=7 (boxes) × M=3 (runs/box): N parallel
  `measure-cloud --runs {{m}}` into `$workdir/box-$i/`, then ONE
  `assemble-baseline --out {{out}} --box $workdir/box-$i/*.json …` (built as a bash
  `box_args` array in a loop — `just --dry-run` shows the loop, not the unrolled `--box`).
  Keep the clobber guard (probe↔path stem) + fail-if-any-box-failed. Add `m` as the LAST
  positional param so the cited `record-baseline udp <path>` positional usage is unchanged.

Do NOT touch `assemble_median`/`drift.rs`/the schema/the drift-gate — reused unchanged.
Seen at the D10 v1.3 two-stage tooling change (2026-07-09).
