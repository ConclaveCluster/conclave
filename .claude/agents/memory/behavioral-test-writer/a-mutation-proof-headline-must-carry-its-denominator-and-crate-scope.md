---
name: a-mutation-proof-headline-must-carry-its-denominator-and-crate-scope
description: L5.1 — "26/26 GREEN" used the reference ARENA's denominator while the itemisation used the SUITE's; the gap was exactly the bench-side AC6 file, which a conclave-core reference cannot mutate at all. State the scope, then close the gap with a series run against the real artifacts
metadata:
  type: project
---

A Step-2 mutation proof reports two different populations and it is easy to quote the wrong one. The arena
mirrors ONE crate; the suite spans two. **`27/27 GREEN` and `31 tests` are both true and they are not the
same denominator** — and the reviewer noticed before I did.

**Say which population, always.** *"27 of 31, `conclave-core` only, the 4 excluded are the AC6 file in
`bench/`, because…"* is one clause longer and cannot mislead. A headline count and an itemised count that
differ by an unstated exclusion is the same defect family as any ratio whose numerator and denominator come
from different instruments.

**The reason for the exclusion is the useful part, and it also says why the gap cannot be closed the same
way.** A reference implementation of `conclave-core` **cannot move AC6's subjects at all**: committed
baseline BYTES, the real `justfile` recipe, the real `drift-gate` binary. Mutating the reference would have
produced green rows that meant nothing — a complete-looking denominator proving less than the honest short
one. So the preservation file needs its OWN series, run against the SHIPPED tree where its subjects live:
mutate the real file, re-run the real binary, restore and verify byte-identity (`cmp` + `git status`) in the
same command.

**★ THE MUTATION THAT REDS EVERYTHING PROVES NOTHING. ★** First attempt at the digest arm: flip a digit
inside a gated percentile. All four tests red — the digest, the recorded figures, and both drift-gate arms —
and it discriminated nothing beyond *"this file is load-bearing somewhere"*. The version worth keeping
changes **PROVENANCE ONLY** (`…-r1` → `…-r2`), verified field-by-field to leave every gated number
byte-identical: then exactly ONE test reds, the drift gate still PASSES, and the docstring's actual claim —
*a re-serialization that preserves the percentiles is silent to a numbers-only check* — is proven rather
than asserted. Keep the blunt attempt in the record, labelled, so the next author does not redo it.

**Two counting habits this cost:** put a per-file `#[test]` column in the authoritative header with the
arithmetic shown (`4+4+3+2 = 13`), and re-count from the tree rather than from the last message — the AC5
rework moved the total 30 → 31 between two reports, and "seven guards" was six when written and eight later.

Related: [[mutation-prove-a-step2-suite-against-a-throwaway-reference-crate-before-step-3-exists]],
[[an-offline-slices-co-equal-drift-oracle-is-preservation-digest-plus-the-real-ci-recipe-executed]],
[[split-the-step2-suite-so-the-existence-proofs-compile-at-head-and-fail-on-an-assertion]].
