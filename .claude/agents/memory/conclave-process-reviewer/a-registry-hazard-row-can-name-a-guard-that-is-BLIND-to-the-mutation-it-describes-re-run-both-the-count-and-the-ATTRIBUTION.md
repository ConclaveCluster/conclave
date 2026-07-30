**A GUARD-REGISTRY HAZARD ROW CAN CARRY A COUNT MEASURED AGAINST A DIFFERENT ARTIFACT *AND* NAME A GUARD
THAT IS PROVABLY BLIND TO THE MUTATION IT DESCRIBES. RE-RUN EVERY ROW'S MUTATION AGAINST THE SHIPPED TREE —
AND CHECK THE ATTRIBUTION, NOT ONLY THE NUMBER.**

The case (L5.1, round 1). `deploy/l3c/guard-registry.json` gained nine rows. Four carried mutation counts
in the register's authoritative voice (*"Deleting the re-anchor reds 6."*, *"MEASURED: … reds EIGHT
tests"*). They were the Step-2 author's **REFERENCE-CRATE** figures — a throwaway implementation, deleted
after the run. The test-file matrix labels them *"(b) REFERENCE-CRATE rows"*. **The registry does not.**

Measured against the shipped tree (arena, one variable, tree-wide `--no-fail-fast`, 159-test control):

| row's claim | measured |
|---|---|
| delete the re-anchor ⇒ 6 red | **1** |
| arrival counter follows the ADVANCE ⇒ 8 red | **5** |
| delete the timeout ⇒ 3 red | 3 ✓ |

**★ THE PART THAT IS NOT A COUNTING ERROR. ★** The *"reds 6"* row is attached to
`a_leader_recovering_from_its_own_freeze_does_not_evict_a_follower_that_kept_sending` — and that test
**SURVIVES the mutation** (10/10 green, isolated). The one guard that does red was **not in the registry at
all**. So the registry protected a test insensitive to the hazard and left the sole cover unregistered:
the rule-1b mechanism inverted while looking green.

**Why the inversion is structural, not sloppy.** The re-anchor is only READ in the no-arrival branch
(`if arrivals != at_window { re-anchor; return; } if cached - anchor >= T { stall }`). Every test whose
schedule puts an arrival in EVERY window therefore never reaches the line the mutation deletes. A guard
named for a mechanism is not a guard *of* that mechanism — only the mutation tells you which it is.

**The procedure this adds:** for each registry row, (1) run its mutation on the shipped tree, (2) record the
RED SET as a list of names, (3) check the row's own test is IN that set. A row whose named test is not in
its own red set is a finding, and it is worse than a wrong count because it tells the next engineer the
hazard is covered.

Related: [[a-which-tests-red-row-must-be-re-derived-as-a-SET-never-diffed-against-the-old-list]],
[[does-the-fix-WORK-and-can-the-fix-be-REMOVED-are-different-questions-and-only-the-second-is-the-BLOCKER-criterion]],
[[a-zero-red-mutation-has-two-causes-and-only-a-purpose-built-probe-with-a-shipped-code-control-tells-them-apart]].
