# A docstring that DISCLOSES a weakness becomes false the moment the weakness is repaired — and re-checking it is how you find what your own derivation was resting on

Two coupled lessons from one L5.1 correction, both about a doc that was TRUE when written.

## 1. A disclosure has a lifetime

`LINK_PROGRESS_TIMEOUT`'s docstring said: *"the AC5 clause gates `T >= cadence + RTO`, weaker than this
derivation by 2.7× — read it as a floor under the floor."* Honest, and it is what made the gap visible
enough for two review seats to find and repair. **After the repair the clause gated exactly the shipped
derivation, and the sentence understated a load-bearing test** — doc-vs-code divergence in the direction
nobody looks, because it disparages your own code rather than flattering it.

**Trigger:** any sentence of the form *"X is weaker/looser/not yet Y"*. It is a dated claim about another
artifact. When that artifact changes, the sentence is a defect. Keep it **struck with its reason** rather
than deleting it, so the retirement is auditable.

## 2. Re-deriving to fix a stale citation is when you find your OWN unsourced term

Re-reading the repaired test to correct the sentence showed the test had **re-based its window term** from
a dev-box figure onto committed container measurements — because the dev box is **D10-excluded as a venue
and D3-unrecorded as a number**. My table's dominant term was `2 × 1.32 s` **from that same dev box**.

**A shipped constant's derivation was parameterised on an anecdote**, and the identical defect had just
been repaired ten metres away in the test that gates it. The direction was conservative, so it was never a
correctness risk — **the LABEL was the defect**, which is precisely the finding the suite had made about
itself.

**How to apply.** When a review finding sends you back into a derivation, do not patch the flagged
sentence and leave. **Walk every term and ask where its number is RECORDED** — an ENVELOPE row, a committed
baseline, a transcript — and demote anything else to a D3 `OBSERVATION (magnitude only)` that parameterises
nothing. The dominant term is the one to check first, because it is the one carrying the constant.

Seen at L5.1 (2026-07-30). Related:
[[a-CEILING-clause-can-refute-the-FLOOR-clause-in-the-same-comment-check-a-constants-two-halves-against-each-other]],
[[a-number-in-a-code-comment-is-not-an-artifact-the-word-measured-in-prose-is-not-provenance]],
[[a-count-in-a-durable-artifact-must-be-RE-MEASURED-by-whoever-restates-it-never-copied-forward]].
