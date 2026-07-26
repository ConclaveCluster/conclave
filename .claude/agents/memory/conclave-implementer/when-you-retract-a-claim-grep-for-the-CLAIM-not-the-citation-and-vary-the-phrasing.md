# ★ When you RETRACT a claim, grep for the CLAIM — not the cited line — and vary the PHRASING until the sweep is empty ★

L4.1b retracted two statements (SPEC D21/D22's wording, and "the D4 delta is attributable to replication
machinery ALONE"). Each retraction was corrected **four times**, and each fix was locally right and
globally incomplete, because **a review finding names a LOCATION while the claim lives in N places**:

1. corrected in SPEC §8 → survived in SPEC §10, D20, `PLAN.md`;
2. corrected there → survived in §10's L4.1a paragraph and §12's ladder note;
3. corrected there → survived as design §F1's headline bullet vs the register row that retracts it;
4. corrected there → survived in **five `conclave-core` production doc comments**.

**The rule that actually ends it:** before reporting a doc fix done, grep for the *distinctive phrase of
the thing you just retracted* across `deploy/ SPEC.md PLAN.md bench/ conclave-core/`, fix every hit, and
**re-run the grep until it returns only legitimate uses**. Report the grep output, not the patch.

**The refinement that matters most, learned at step 4: ONE grep is not the sweep.** A claim survives in
paraphrase. `grep "observed.not.consumed"` missed *"its first real consumer is L5's quorum"* — the same
falsehood, five times, in the runtime crate — and `grep "machinery ALONE"` missed *"two variables under a
one-variable label"*. So run **2–4 greps per claim**, each on a different distinctive fragment, and stop
only when a fragment you have not yet used returns nothing new.

**Audit the hits; do not blind-rewrite.** Three classes, and they need different treatment:
* **ASSERTS the retracted form** → fix (keep the struck original inline so the retraction trail survives);
* **WEAKENED but not retracted** (an adjacent claim the correction narrows, e.g. "one variable" where a
  residual is now disclosed) → qualify with a pointer, keep the argument;
* **LEGITIMATE** (the retraction row's own strikethrough; a *different* slice's true claim — L4.0's floor
  really did change one variable; unrelated senses like "a differential over one variable" in a test) →
  leave, and SAY SO in the report so the sweep is auditable rather than silently partial.

**Code comments are where the stragglers hide.** Prose lives in `.md` and gets reviewed; a `///` on a
product getter does not, and a docstring–code divergence on a load-bearing path is a CORRECTNESS finding
(SPEC §5 FP-10), not a tidiness one. Always include `conclave-core/src` and `bench/src` in the sweep.

**Grep the CONCEPT, and sweep the PARENT and SIBLING design docs — not just the one the finding named**
(added at round 8, FIND-5-9, after two more D22 sites surfaced that every prescribed phrase-grep had
missed). The two survivors were `L4.0-FLOOR-DESIGN.md`'s **forward-obligation register** — a *prediction*
of the seam, written before the code existed, in a doc nobody re-reads once the slice closes — and a
present-tense sentence sitting three lines BELOW its own strikethrough in the parent design. Neither
contained any phrase from the retraction. So: (a) enumerate the *concept's* vocabulary (`provider`,
`seam`, `discovery`, `injected`, `static impl`) and grep the union, not one phrase; (b) a closed slice's
design doc is NOT inert — its forward-obligation / open-question registers are read at the next rung, so
a prediction it records is a live premise; (c) after striking a claim, **read the whole surrounding
block**: a retraction that stops at the paragraph break leaves the next sentence asserting what was just
withdrawn; (d) a **crew memory file** recording a forward RECOMMENDATION (as opposed to fix history) is
also a live premise — append a dated correction rather than leaving the next agent to inherit it.

Related: [[when-a-refactor-changes-what-a-field-MEANS-re-derive-every-consumers-justification]].
