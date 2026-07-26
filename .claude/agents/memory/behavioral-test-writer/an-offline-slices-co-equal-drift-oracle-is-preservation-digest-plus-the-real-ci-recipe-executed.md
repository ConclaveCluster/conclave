---
name: an-offline-slices-co-equal-drift-oracle-is-preservation-digest-plus-the-real-ci-recipe-executed
description: L4.1b AC10 — for a slice that adds measurement CAPABILITY and records nothing, the co-equal drift oracle is PRESERVATION: pinned whole-file digests of every committed baseline + the real `ci:` recipe's gate invocations EXECUTED + a doctored-candidate tooth
metadata:
  type: project
---

An OFFLINE commit on a measured path still owes §6's co-equal drift oracle, but it has no new curve to
diff. The honest form is **preservation**, and it needs three parts — the third is the one that is easy to
forget and is what makes the other two mean something.

**1. A whole-file CONTENT DIGEST per committed baseline, pinned as `(name, len, FNV-1a-64)`.** Numbers-only
spot-checks are NOT "byte-untouched": a re-serialization that preserved the gated percentiles while
dropping provenance, renaming a metric, or reordering the curve passes a numbers check and silently changes
what every future diff and every D10 re-record means. FNV-1a-64 is five dependency-free lines (D9: no crate
for a checksum whose only job is noticing a byte moved). Pin BY NAME from a table, and do NOT fail on files
that are absent from the table — the very next commit legitimately adds new baselines, and a
directory-scan pin would red on its own successor. Frame it in the file as a **TRIPWIRE, not a lock**: the
right response to a red is "why did a harness commit touch a recorded measurement?", and updating the
constant is a reviewable one-line diff (rule 1b's property).

**2. Execute the gate invocations the `justfile`'s `ci:` recipe NAMES, extracted from the REAL recipe.**
Parse the recipe (join `\` continuations, keep the indented body after the `ci:` line, split each command on
`" -- "`), then run `CARGO_BIN_EXE_drift-gate` directly with those args from the repo root — never `cargo
run` (nested cargo contends with the test runner) and never a hand-written mirror of the invocations. The
payoff is rule-7 shaped: a gate line the implementer ADDS is executed automatically, and one silently
deleted shows up as a drop in the extracted count. Guard vacuity with a minimum count and by asserting the
slice's load-bearing baseline filenames appear in the extraction.

**3. ★ THE TOOTH. ★** Parts 1+2 pass identically against a gate that exits 0 for everything — *"a false
rationale is WORSE than no check"*. Re-run every COMPARING invocation (`--baseline` / `--prior-layer` /
`--recomposed-transport`) with `--candidate` swapped for a copy whose `p99_9` is 5x and whose
`max_throughput` is a quarter; each must FAIL. Exclude the `NoBaseline` invocations BY CONSTRUCTION and say
so — they ignore the numbers, and claiming they have D4 teeth would itself be the false rationale.

MEASURED: all four assertions of this shape are GREEN at HEAD and run in 0.2 s, so this file is the one
member of a Step-2 suite that must be green BEFORE the implementer starts and still green after — a
baseline the process reviewer can run at any point in the loop.

See also [[decouple-floor-diffable-via-drift-gate-biconditional-and-split-the-physics-tooth]] (the
NoBaseline + C' self-diff biconditional, for the arms that DO consume a freshly measured artifact).
