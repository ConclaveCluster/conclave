**When you ADD a stronger validation clause, the older clause beside it may become REDUNDANT — and the
older clause's registered MUTATION-PROOF silently becomes FALSE. Measure it by deleting the old clause and
running its guard; then keep the clause and record the measurement.**

Adding a check is normally additive and safe. What is not safe is the *rationale* attached to the checks
that were already there: a guard registry row, or a test's mutation table, that says *"delete clause X and
this test goes RED"* is an empirical claim about a code shape you just changed. Nothing recomputes it.

The case (L5.0, DEBT-22). `FollowerLink::ack_poll` shipped with three O(1) ack clauses; L5 added a fourth,
a forward-only frame-boundary walk from a per-link `validated_boundary` cursor SEEDED at the JOIN position.
`validated_boundary >= follower_durable` always holds — they are set together on every accepted ack, and
the cursor starts at the JOIN position while the durable frontier starts at 0 — so the walk now refuses
every rewind *before* the monotonicity clause `position >= follower_durable` is ever reached.

That clause had a registry row (`an_ack_that_rewinds_below_the_observed_durable_frontier_fails_the_link_closed`)
whose hazard text said, in words, *"deleting that clause leaves the WHOLE suite green"* — i.e. this test is
the one thing that reds. **Measured, not reasoned:** delete the clause, run both suites → `l41b_ack_validation`
4/4 green, `l5_ack_contract` 5/5 green. The registered mutation-proof no longer exists. CLAUDE.md rule 1:
a false rationale is worse than no check, because the team then trusts a number nothing is guarding.

Three transferable rules:

1. **After adding a clause to a fail-closed chain, run the DELETION experiment on every clause already
   there whose guard is registered or whose test claims a mutation-proof.** It is one edit and one test
   run. Reasoning about implication order is exactly where you will be wrong; the ordering that makes one
   clause unreachable is usually an invariant relating two *different* fields' seeds.
2. **KEEP the redundant clause (rule 1b).** Redundant is not dead. It is O(1), it keeps the refusal
   attributable to the right cause instead of to a geometric accident, and it survives a future change to
   the new check's seeding — which is precisely the change that would silently re-open the hole. Delete
   the RATIONALE's falsity, never the guard.
3. **Record the measurement AT the clause**, naming the suites that stayed green. A comment saying *"this
   is now redundant, deleting it was tried and left X and Y green, it is kept because…"* is the only thing
   that stops the next reader from either believing the stale mutation-proof or deleting the clause as
   dead code.

Corollary: the STALE PROSE lives in prior-slice files (a guard registry row, a test's module header, the
design's claim register). Those are not yours to rewrite mid-slice — report them with the transcript and
let the orchestrator route the edit. See
[[when-a-refactor-changes-what-a-field-MEANS-re-derive-every-consumers-justification]] for the sibling
failure mode (the field's MEANING changes while its justification stays literally true).
