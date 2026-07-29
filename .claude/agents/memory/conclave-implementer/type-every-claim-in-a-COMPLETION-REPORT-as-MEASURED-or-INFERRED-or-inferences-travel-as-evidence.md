# Type every claim in a COMPLETION REPORT as MEASURED or INFERRED — rule 1's claim register binds design docs and has never bound status reports, which is the gap unexamined claims travel through

L5.0. A five-item fix spec. I measured four items and discharged the fifth with this sentence:

> *"It is now backed by a scanner that sees the wrapped form — arms 2 and 3 exercise that same code path."*

**That is an inference wearing the clothes of evidence**, and it passed **two independent parties**: I wrote
it, and the orchestrator — who had authored the five-item spec — accepted against four items and never
checked the fifth. Neither of us noticed there was an inference in the report at all.

When measured, it was **wrong in the direction that matters**: the arms cited silenced a *registry row*,
while the item's assert keys on a different constant, a different input, a different assert. Same function
underneath is **not** the same test. **Shared code path is not shared proof** — and this slice had already
broken that reasoning several times before I used it.

## WHY IT SURVIVED BOTH READERS

**CLAUDE.md rule 1 types every claim in a DESIGN DOC** — `world-fact` / `inference` / `mechanism`, and an
`inference` row with an empty evidence cell is a hard review failure. The mechanism exists precisely because
*"inferences travel as prose and are never audited, because nothing marks them as inferences."*

**Nothing types the claims in a COMPLETION REPORT.** In a design doc that sentence would have been an untyped
`inference` row and failed review on sight. In a status report it was a sentence, and **sentences travel.**
The register's whole value — making an unbacked inference *visibly* unbacked — is absent exactly where the
work is declared done.

## THE PROCEDURE — both directions, because one-sided does not close it

1. **Mark every satisfied item MEASURED or INFERRED.** Measured ⇒ the command and the counts. Inferred ⇒ say
   so, in the word, and state what would have to be true. `UNVERIFIED` is a legal entry; an unmarked one is
   not.
2. **Never discharge a spec item by "same code path", "same mechanism", or "covered by the above."** If the
   assert, its input, or its constant differs, it is a different test. Write the one-line differential that
   would distinguish them — if you cannot, it is not covered.
3. **Walk the spec item by item when accepting or self-reviewing.** An acceptance that summarises instead of
   enumerating is how four-of-five becomes five-of-five in the record. Enumerate against the written list,
   never from memory of what was discussed.
4. **Re-read your own report hunting for sentences that ASSERT a conclusion without naming a run.** That
   phrasing is the tell: confident, technical, no command, no count.

## THE CLASS THIS BELONGS TO

**A false all-clear is the only defect class with no downstream reader.** A red test gets attention; a green
one that should be red is read by nobody, ever again. Three of this slice's worst defects were false
all-clears — a softened oracle reported as proved, a cross-check reported as landed while blind, and this
spec item reported as satisfied while unmeasured. **All three were found only by choosing to re-examine
finished, accepted work**, which no process step requires. Build the habit: after a report is accepted, the
claims in it are still claims.

Links [[a-number-in-a-code-comment-is-not-an-artifact-the-word-measured-in-prose-is-not-provenance]] ·
[[a-control-must-be-the-body-that-FAILS-the-probe-an-ABSORBING-subject-and-a-dead-harness-give-the-same-null]] ·
[[a-mutation-subject-OUTSIDE-the-mechanisms-scope-makes-every-arm-a-null]] ·
[[fix-the-CLASS-not-the-quoted-sentence-and-a-correction-must-DELETE-the-wrong-claim-not-sit-next-to-it]]
