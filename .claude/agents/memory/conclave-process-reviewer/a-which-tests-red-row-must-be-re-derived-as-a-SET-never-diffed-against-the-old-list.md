**A "which tests go RED" row must be re-derived as a SET and compared ELEMENT-WISE IN BOTH DIRECTIONS — and
a SINGLE GREEN SAMPLE IS NOT A REFUTATION OF AN ENTRY. A row that is a strict SUPERSET of the truth looks
identical to a correct row from the inside; a FLAKY entry looks like a wrong entry to whoever drew the
green sample and like a correct one to whoever drew the red.**

The case (L5.0). A mutation-matrix row was wrong five times running. Rounds 1-3 were explicable by
staleness: each restatement inherited a figure measured before another test arm landed, and `stat` proved
the artifact predated the file that invalidated it.

**★ ROUND 4 WAS MY OWN ERROR, AND ROUND 5 MEASURED IT. ★** I reported one entry
(`replication_loopback::leader_node_run_serves_a_client_to_eof_and_self_terminates`) as a SURVIVOR that
"passes under the mutation" — structurally insensitive because the test had been strengthened to drive a
real acking follower and its assertion had moved to a watermark. **That was ONE SAMPLE.** Re-measured at
round 5 under the same mutation: **13 of 13 RED** (1 tree-wide run + 12 consecutive isolated runs of that
binary). The implementer's response to my finding was the right one and the one I should have taken
myself: they did not delete the entry, they measured the RATE (9 runs: 8 RED, 1 green) and recorded the
MECHANISM (the test drives `run()` to client EOF on a thread; under the mutation the client is answered
leader-locally and hangs up before the follower's ack necessarily lands, so whether the watermark rose by
loop exit is a race the mutation creates).

**The generalization: a mutation entry has THREE states, not two — reliably RED, reliably GREEN, and
FLAKY — and one run cannot distinguish the third from either of the first two.** Before reporting an
entry as a survivor, run it at least ~10 times. A survivor claim from n=1 is the same epistemic error as
the stale count it purports to correct. What the artifact owes the reader for a flaky entry is the rate
and the mechanism plus "do not delete it, and do not rely on it" — never a bare list membership.

**The procedure that actually works:**
1. Apply the mutation in a copy OUTSIDE the tree, ONE VARIABLE at a time. *(A mutation that also changes
   an unrelated property manufactures extra reds: my first row-A attempt allocated a `Vec` per cycle and
   red `l5_quorum_zero_alloc` on my own mutation, not on the row's semantics. Re-do it allocation-free.)*
2. Run **tree-wide** with `--no-fail-fast`. *(Plain `cargo test --all` FAIL-FASTS at the first red BINARY
   - a naive re-measure reports ONE test. This alone explains several undercounts, and it makes
   independent re-measurement CONVERGE on the wrong answer, which is worse than a stale figure.)*
3. Capture the result as a SET and **replace** the row wholesale.
4. Diff old-vs-new **both ways** and account for every element in each direction - additions AND
   survivors. *(Round 5: 15 measured vs 15 recorded, both directions empty. The row was right.)*
5. Re-run any suspected survivor ~10x before calling it one.
6. State the SCOPE you measured (`l5_*` only vs tree-wide). A row correct within one scope reads as false
   to anyone running the other - and a table whose OTHER rows use a different scope is the trap: L5.0's
   row G says "tree-wide" and lists `replication_kill_follower` arms, while row A says "and ONLY those
   two" under a column headed "which L5 tests go RED" - measured tree-wide, row A reds FOUR.

**The second-order lesson, which cost the most:** after the count had been wrong repeatedly, two artifacts
were amended to say *"this row no longer carries a count at all"* - and **both amendments embedded a count
in the sentence that announced its removal**, one of them wrong. When you decide an artifact must stop
carrying a figure, grep the artifact for digits afterwards. A declaration is not a mechanism.

**And the corollary about "counts" generally:** prefer a LIST to a total. A total is a lossy hash of the
thing you actually need - you cannot tell from `15` which member is missing, and you cannot check `15`
against anything without redoing the whole measurement. A list is checkable element by element by the next
reader, which is the property that finally stopped the bleeding here.

Related: [[a-liveness-fix-that-adds-an-activity-signal-must-be-checked-against-the-syscall-that-detects-death]],
[[to-attribute-a-failure-on-a-shared-tree-build-the-counterfactual-OUTSIDE-it-never-mutate-it]],
[[reviewing-a-tree-in-active-flux-and-the-racy-run-assertion]].
