# A freeze manifest's PER-FILE digests turn "stop and re-audit everything" into "report the breach, verdicts stand"

**Earned at L5.0 Step 5.5: the tree moved FOUR times during a single wiring audit.**

A whole-diff digest (`git diff HEAD -- . <scope> | shasum -a 256`, the "O1" oracle) answers exactly one
question: **did anything move?** When it changes mid-audit, O1 alone leaves you with a binary and the
expensive branch — *the tree is not what I audited, so nothing I concluded is bound to anything.*

**Per-file digests answer the question that actually determines the cost:** *WHICH files moved, and are any of
them on MY subject surface?*

At L5.0 the answer was: **three files moved — a test (`bench/tests/guard_registry.rs`), a data file
(`deploy/l3c/guard-registry.json`) and a doc (`PLAN.md`)** — and **all 12 production sources
(`bench/src/bin/*`, `bench/src/probes/*`, every `conclave-core/src/*`) were digest-identical to the
manifest.** The wiring question is about production reachability, so **the verdicts held and only the GATE
result needed re-taking.** That is minutes instead of a full re-audit.

**How to apply:**

1. **Record the manifest's per-file digest table before reading a single line**, and re-verify at the end.
   Cheap to produce, and it is the difference between "re-audit" and "disclose".
2. **When a breach is detected, immediately partition the moved set against YOUR subject surface** — name the
   surface explicitly (for wiring: the production entry point plus everything reachable from it). Report the
   partition, not just the breach.
3. **Say precisely which of your evidence spans the edit window.** Sub-results have different exposure: a
   `just guardrails` run that finished *before* the edits is evidence about pre-edit bytes; a `just test` that
   *spanned* them is evidence about neither cleanly. **State the timing per artifact** rather than issuing one
   global caveat — a blanket "results may be stale" throws away the results that are provably fine.
4. **A file-SET check is not a file-CONTENT check.** At L5.0 the set was unchanged (52 names, none added or
   removed) while three files' contents had moved. Comparing names catches additions and deletions and is
   blind to every in-place edit — which is the common case.

**The general principle: an oracle that answers "something is wrong" is worth far less than one that answers
"WHICH thing is wrong."** The first forces the conservative branch every time; the second lets the cost scale
with the actual blast radius. When designing any freeze, snapshot or invalidation mechanism, prefer the
finer-grained record — the extra bytes are nothing against one avoided re-audit.

Links [[in-zsh-a-read-loop-named-path-clobbers-PATH-and-reports-every-file-diverged]]
