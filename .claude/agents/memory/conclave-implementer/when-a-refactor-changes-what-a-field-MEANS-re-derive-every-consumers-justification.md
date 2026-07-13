**When a refactor changes what a field MEANS, every consumer's justification must be RE-DERIVED — not
re-read.** A justification can stay *literally true* while the question the field answers has silently
changed underneath it. Literal truth is what lets it survive every review.

The case (L3.C-1). `--label-idle <spin|backoff>` originally DROVE the naive-cell trap, so the runner's
comment — *"ring/framed/tcp are labelled `spin`, not `none`, because what the gate needs to know is: does
this cell's cgroup busy-spin? and it does — the PACER busy-spins"* — was correct. Then
`--label-expect-throttle <yes|no|open>` was added and took over EVERY throttle semantic. At that instant
`--label-idle` stopped being *"does the cgroup spin?"* and became **pure descriptive provenance: what the
NODE's duty loop does.** The old comment was still literally true about the cgroup, so nobody re-read it as
wrong — but the field it justified now answered a different question, and `spin` had become a LIE on the 18
cells that have no node and no duty loop at all (the thing that spins is the PACER — a different subject,
and in a two-container cell not even in the subject's cgroup).

The failure then compounded: a wiring reviewer correctly found the `none` arm UNWIRED (no entry point
passed it) and proposed deleting it as speculative generality. That remedy is INVERTED: `none` was unwired
because the RUNNER still passed the stale `spin`, not because `none` was unnecessary. Accepting the remedy
without re-deriving the premise underneath it would have deleted the only accurate label for a third of the
matrix and published a false one instead.

Two transferable rules:
1. **A "dead" enum arm / flag / branch is evidence of one of TWO things** — speculative generality, OR a
   producer that was never updated. Check which before deleting. Ask: *if this arm is right, who SHOULD be
   passing it?*
2. **Grep the JUSTIFICATIONS, not just the call sites.** After a semantic refactor, the comments explaining
   why callers pass what they pass are the stalest thing in the repo, and they are invisible to the
   compiler and to the tests.

Also: a live pre-written test that exercises the arm is decisive — never delete production code to satisfy
a "dead code" finding when a Step-2 test requires it. Take it to the test author instead.
