**TWO FAILURES IN THE SECOND HALF OF A FINDING'S LIFECYCLE — after it is filed, before it is closed.
(1) WHEN YOU RETRACT A CLAIM, SWEEP FOR ITS IMPERATIVES, NOT JUST ITS CLAIMS — the prescription is what
gets followed. (2) VERIFY A FIX AGAINST WHAT LANDED, NEVER AGAINST THE WORDING YOU PROPOSED.**

The case (L5.0, the DEBT-27 delta).

**(1) The retraction that left its prescription standing.** A ledger row withdrew a wrong diagnosis, struck
the sentence that stated it, added the measured cause with a control — and left the **bolded imperative**
three lines below untouched: *"The actionable rule is: EXCLUDE THE RESULTS CORPORA BY NAME."* The paragraph
immediately above now MEASURED that rule failing (naming all four corpora excluded nothing, because the
shell had not word-split the flags). **The row's remedy was the one thing in it proven false, in bold,
under the proof.** A reader who skims to the bolded *"the actionable rule is"* — which is what bolding is
for — takes away the superseded remedy and none of the diagnoses above it.

**Third instance in one delta**: a `~900×` withdrawal left a live `~900×` in another file; a scope-rule fix
left `every row but **G**` standing after row H was promoted; and this. **Every time, the sentence that
STATED the wrong thing was fixed and the sentence that ACTED on it was not.** Correcting a diagnosis and
leaving its prescription is the more dangerous half. **Sweep for the verbs: "the rule is", "always", "never",
"use", "exclude", "run" — the imperative mood is the survivor class.**

**(2) The verification grep keyed on MY OWN spelling — a near-miss, caught only by reading the text.** Told a
fix had landed, I grepped for the exact strings I had *proposed*:
```
grep -o '~~The actionable rule is: …~~'      → 0   ("not struck!")
grep -o '\*\*The actionable rule is: …\*\*'   → 1   ("still live!")
```
Both wrong. What landed was `~~**The actionable rule is: …**~~` — bold *inside* the strikethrough — so my
"struck" pattern missed it and my "live" pattern matched the bolded text *within* the strike. **I was one
step from filing a false straggler against a correct fix**, and the only thing that stopped it was reading
the region instead of trusting the count.

**The rule: a fix is verified against the bytes that LANDED, not against the diff you asked for.** Your
proposed wording is a hypothesis about the fix; the author is free to improve it, and usually does. Read the
region, or grep for the *semantic* anchor (a word the author could not have avoided), never for your own
sentence. **This is the case/scope family pointed at the reviewer**: keying a probe on how *you* would have
written it rather than on what the thing IS.

*Corollary that saved the artifact here:* the row cited its precedent **by name and stated no count**, so
when the orchestrator's own count was wrong (it had counted the artifact's new citation of the precedent as
an instance of the precedent — a self-referential inflation, measuring a corpus after adding to it) **the
prose carried no wrong figure.** LIST over TOTAL, holding at exactly the moment the total was wrong.

Related: [[a-disclosed-command-does-not-immunise-the-claim-built-on-it]],
[[quote-a-struck-RATIONALE-describe-a-struck-ENUMERATION]],
[[authenticating-the-INSTRUMENT-is-not-authenticating-its-INPUTS]].
