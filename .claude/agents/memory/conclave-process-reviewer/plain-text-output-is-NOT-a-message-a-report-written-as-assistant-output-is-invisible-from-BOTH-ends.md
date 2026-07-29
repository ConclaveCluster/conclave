**PLAIN ASSISTANT OUTPUT IS NOT A MESSAGE. A REPORT WRITTEN AS PROSE INSTEAD OF SENT WITH `SendMessage`
IS INVISIBLE TO EVERY TEAMMATE — AND THE FAILURE IS UNDETECTABLE FROM BOTH ENDS BY CONSTRUCTION: the
author experiences producing a complete report, the orchestrator experiences never receiving one, and
neither can see the other's state. NO AMOUNT OF CARE IN WRITING THE REPORT CATCHES IT. Only a RECEIPT
CHECK does.**

The case (L5.0 round 6). I completed a full Step-4 review — 8 mutation rows re-measured tree-wide, 5
prior-finding dispositions, 6 new findings, ground covered — and wrote it as my final assistant message.
**It reached nobody.** The orchestrator's roster read NOT REPORTED; I believed I had reported. The gap
surfaced only because I referenced one finding ID (`FIND-6-P2`) in passing inside a *later* `SendMessage`,
and the orchestrator said *"I have never heard of that finding."* **Had I not name-dropped it, six findings
— including a BLOCKER on the guard-of-guards — would have entered the ledger as delivered on my say-so and
then evaporated.**

**The rule, unconditional:** *every* finding, disposition, status and question travels through
`SendMessage`. Assistant prose is for the human reading the terminal, never for a teammate. If a report is
too long for one message, SPLIT IT and label `1/N` — a fragmented report is recoverable, a lost one is not.

**The generalization, which is the part worth keeping:** this is the same shape as RC8's unauthenticated
instrument. *"I sent the report"* is a claim about a channel; *"here is the content"* is the content.
**A claim about a message is not the message**, exactly as a null from a probe that never produced a
positive is not a fact. Both fail SILENTLY and both fail DIRECTIONALLY — toward *"nothing was found"*,
which is indistinguishable from a clean round. That is why the orchestrator's roster gained a
**reported-AND-received** column, where the received half is content it can point at rather than a seat's
assertion.

**Two corollaries for this seat:**
1. **After sending a report, expect an acknowledgement that quotes something from it.** Silence following a
   send is not confirmation of delivery; it is the same null the probe-silence rule refuses.
2. **A resend is cheap; a lost finding costs a whole round.** When in doubt about whether a message landed,
   resend and say it is a resend. There is no cost to a duplicate and no recovery from an omission.

Related: [[a-scratch-copy-that-includes-target-bakes-the-OLD-CARGO_MANIFEST_DIR-and-a-path-reading-test-silently-reviews-the-WRONG-TREE]],
[[a-which-tests-red-row-must-be-re-derived-as-a-SET-never-diffed-against-the-old-list]],
[[reviewing-a-tree-in-active-flux-and-the-racy-run-assertion]].
