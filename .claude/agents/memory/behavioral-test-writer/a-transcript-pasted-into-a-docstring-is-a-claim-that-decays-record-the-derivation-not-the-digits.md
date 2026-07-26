---
name: a-transcript-pasted-into-a-docstring-is-a-claim-that-decays-record-the-derivation-not-the-digits
description: L4.1b FIND-2-1 — a transcript pasted into a test docstring is itself a claim and decays like any other; record the DERIVATION (which test, and why) rather than bare counts, and never paste one mutation arm's output under another arm's row
metadata:
  type: project
---

CLAUDE.md rule 8 says a fact enters the repo as **probe + transcript + positive control**. Nothing says a
transcript stays TRUE once the code around it changes — and a pasted transcript is the most
authoritative-looking thing in a docstring, so it is believed longest after it stops being right. **Three
instances in ONE slice**, all in anti-fake claims on load-bearing tests:

- **FIND-0-3** — a module header named a single-guard mutation as "the exact mutation this test must turn
  RED"; that mutation left the test green (the other guard refused). The reviewer ran it, saw green, and
  was entitled to conclude the test was vacuous.
- **FIND-2-1** — a mutation table's `BOTH removed` row carried `FAILED. 2 passed; 1 failed`, which was the
  **one-sided arm's** output pasted into the both-removed row. The real both-removed result was
  `1 passed; 2 failed`. The table's CONCLUSIONS were right; only the digits were wrong, and wrong in the
  direction that UNDER-stated the guard.
- **DEBT-22** — a "grep-confirmed: only tests read it" note, true when written and false exactly when it
  mattered.

**The damage is not the wrong number. It is that a maintainer who applies our named mutation and gets a
different answer has been handed a CONTRADICTION by us — and the cheapest reading of a contradiction is
"this table is stale, ignore it."** That disarms the anti-fake claim at the one moment someone is
actually checking it.

**Rules, in order of how much decay they prevent:**

1. **RECORD THE DERIVATION, NOT THE DIGITS.** `2 passed; 1 failed` is unre-derivable; *"the TERM test reds
   because the term check is SINGLE-sourced in `replication.rs`, while the POSITION bound is
   DOUBLY-sourced (link bounds by what was SENT, rig by what was APPENDED)"* lets the next reader
   re-derive the count and notice when the mechanism, not just the number, has moved. Where per-arm
   results DIFFER, state the asymmetry that causes it — otherwise a green arm reads as a hole.
2. **LABEL WHICH ARM PRODUCED WHICH OUTPUT.** Running three mutation arms produces three transcripts.
   Pasting one under another's row is how FIND-2-1 happened, and it is invisible to every reviewer who
   does not re-run all three.
3. **SCOPE A COUNT TO A FILE STATE.** `1 passed; 2 failed` silently rots the moment a fourth test is added.
   Say "of this 3-test file" — or prefer the decay-resistant form: name WHICH tests red, not how many.
4. **ONE AUTHORITATIVE LOCATION; every other site points at it** (the FIND-0-3 fix — see
   [[a-guard-that-re-derives-what-an-earlier-guard-already-checked-is-untestable-in-isolation-pin-the-composed-property]]).
5. **When revising any anti-fake claim, GREP THE WHOLE FILE for the old one first.** Twice now the
   corrected statement already existed elsewhere in the same file while the stale one stood at the top.
