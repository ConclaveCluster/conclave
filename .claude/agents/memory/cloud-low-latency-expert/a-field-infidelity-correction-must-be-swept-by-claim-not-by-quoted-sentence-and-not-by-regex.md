**A field-infidelity correction must be swept by CLAIM. Not by the sentence that was quoted to you (it
under-reaches — the class survives), and not by the regex that finds it (it over-reaches — legitimate prose
and raw evidence match). And a paragraph asserting "corrected here rather than carried" is itself a claim
about the document, which must be checked against the document.**

The case (L5.0, rounds 4–5). A rule-8 field-infidelity error: an unanchored `grep cycle_cost_ns=` also
matches inside `cpu_cycle_cost_ns=`, so it returns **18 values from 9 files** and two FIELDS of one record
merge into one apparent two-humped distribution. Round 4 diagnosed it correctly. Round 5 found the
correction had landed **in the second paragraph of the same docstring while the first still asserted the
false reading in the doc's own present-tense voice** — so the sentence "corrected here rather than carried"
was false about the very docstring containing it. Under rule 8 a retraction in a durable evidence doc is a
tripped wire; this was the wire tripping twice at one site.

**The three-way scoping trap, which is the reusable part:**

| scope | failure | instance |
|---|---|---|
| the quoted SENTENCE | under-reach; the class survives and the dispositions read as complete | round 4 fixed the paragraph it was shown |
| the REGEX | over-reach; correct prose and raw artifacts match incidentally | `probes/ring.rs` says "bimodal" legitimately about ring cold-start; `evidence/`+`results/` match the digits as RAW MEASUREMENT RECORDS — those are the artifact and must NEVER be relabelled |
| the **CLAIM** | correct | *"a count or range this slice asserts about the D16 spin corpus"* |

Use the grep to **FIND CANDIDATES**, then judge each hit against the claim — and **report every hit you
deliberately left, with its reason.** A stated exclusion is a decision the next reviewer can audit; a silent
one is indistinguishable from a miss.

**The diagnostic that costs one second and would have caught all of it: CHECK `n` AGAINST THE FILE COUNT
before believing any distribution drawn from a corpus.** Here the sweep found three more errors in a second
artifact (`PLAN.md` DEBT-26) that the quoted-sentence fix never reached:
- *"spin cells are **314**–338 ns unquota'd"* — `314` is the **quota'd** arm's **`cpu_cycle_cost_ns`**
  minimum: wrong arm AND wrong field, inside the sentence whose whole purpose is retracting a fabricated
  number.
- *"14956–15677 ns over **10**"* — the arm is **9**. Every cadence-spin cell is 9 (N=3 × M=3); the corpus
  is 45 spin files over 5 cells, and there is no 10 and no 18 anywhere in it.
- a partition slip: *"unquota'd / quota'd / gVisor"* mixes two partitions — gVisor `cpu:max` **is**
  unquota'd. Name the runtime AND the quota, or mirror the four-row venue table.

**Anchor the match to the field boundary** (`grep -oE '(^| )cycle_cost_ns=[0-9]*'`) and **state the anchor in
the doc**, so the next reader reproduces the number rather than the artifact. A ratio check also catches it
free: unanchored/anchored came to **162/81 = exactly 2.00**, which is what "every record carries both fields"
looks like and cannot be a distribution.

**What this rung got right, and why the errors were survivable:** every FIGURE the slice stands on was
correct — the 320 ns modal coefficient, the four-row venue table, the 32 s/63 s/6 min/25 min spans, the
143×/640× margins. The defects were in the PROVENANCE SENTENCES around them. That is the signature of this
whole slice: **true-when-written claims outliving their premises, never wrong code** — and the remedy that
converges is *removing* a derived figure (counts → lists, point values → venue tables) rather than
restating it, because each restatement is a fresh chance to re-derive it wrong. DEBT-26's own coefficient
moved three times for exactly that reason.

Extends [[a-cycle-budget-is-venue-portable-but-its-wall-clock-meaning-is-not]], which carries the
anchored-grep diagnosis. **This is the second slice running where the SWEEP, not the diagnosis, was the
failure.**
