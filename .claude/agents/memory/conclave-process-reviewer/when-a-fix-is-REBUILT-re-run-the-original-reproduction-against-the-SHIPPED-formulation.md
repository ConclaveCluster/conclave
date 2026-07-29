**When a BLOCKER's fix is REBUILT rather than patched, the deterministic reproduction that justified calling
it "root-caused" was measured against the formulation that got DELETED. Re-run it against the SHIPPED one —
and expect the module header to still describe the dead mechanism while the function docstring carries the
new account.**

The case (L5.0 round 6). An intermittently-failing load-bearing guard (`l5_commit_read_order.rs`) was
root-caused by DIFFERENTIAL INJECTION — inject the race's EFFECT, do not try to win it. Repair #1
synchronised on a client-side `opened` flag plus a `base` count and a `.min()` clamp; its injection table
recorded "repaired (phase 0 synchronises first) | injected | passes, 3/3". Repair #1 was then measured
**1 RED in 3** against the mutation — a false FAILURE traded for a false PASS — and was REBUILT (option c):
`base` and the clamp deleted, the anchor moved to a NODE-SIDE fact read once per command.

**Two things survived the rebuild that should not have.** (1) The module header still said, present tense,
"the setup boundary is NOW synchronised by a bounded ITERATION wait (**phase 0 in the test body**)" — and
`grep -n phase` over the file returned only doc lines. (2) The injection TABLE still documented phase 0 as
the repaired shape. The function docstring 100 lines below correctly recorded the whole episode. So the file
carried two accounts and the one a reader hits first was the dead one.

**The measurable gap, which is the part worth the effort:** nobody had run the injection against the shipped
formulation. I did — construct the node, step ONE cycle against an EMPTY socket, THEN write the preload:
clean **5/5 GREEN**, read-order mutant **5/5 RED**. The substance held in both directions. But that was a
fact nobody had, sitting behind prose that claimed to record it.

**Procedure when a fix is rebuilt rather than patched:**
1. Find the reproduction/injection that justified "root-caused". Check WHICH formulation it was run against.
2. Re-run it against the SHIPPED formulation, both arms (clean must pass, mutant must red).
3. `grep` the file for the deleted mechanism's NOUNS (`phase 0`, `base`, the removed helper's name). A
   rebuild deletes code; it rarely deletes the prose that names it.
4. Check the header and the item docstring against EACH OTHER — a rebuild typically updates the one nearest
   the code and leaves the summary at the top stale, which is the one a reader reads first.

Related: [[a-which-tests-red-row-must-be-re-derived-as-a-SET-never-diffed-against-the-old-list]],
[[an-ANTI-FAKE-counterfactual-is-a-claim-mutate-the-contract-it-names]],
[[reviewing-a-tree-in-active-flux-and-the-racy-run-assertion]].
