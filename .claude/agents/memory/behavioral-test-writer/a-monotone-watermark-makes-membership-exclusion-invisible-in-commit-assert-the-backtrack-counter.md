---
name: a-monotone-watermark-makes-membership-exclusion-invisible-in-commit-assert-the-backtrack-counter
description: L5.1 — excluding a member can NEVER move a monotone commit watermark, so "the timeout excluded the link" is unassertable through commit_position(); the observable is quorum_backtracks(), and proving the timeout is PER-LINK needs two links at DIFFERENT frontiers
metadata:
  type: project
---

The obvious oracle for a liveness/membership timeout is *"commit changed"*. **Work the arithmetic before
writing it — it is mathematically invariant to the very thing it is said to catch.**

`commit = max(commit, kth_largest(positions))`. A wedged member contributes a FROZEN position; adding an
element to a bag can only push the k-th largest UP; and the watermark is a running MAX over time. So the
estimate a wedged member contributed **was already absorbed** before any timeout could elapse, and removing
it lowers only the ESTIMATE. `commit_position()` is therefore identical with and without the feature, in
every configuration — n=2, n=3, k=2, k=3. An assertion on it passes at HEAD and passes after.

**What IS observable, at configured n=2 with `k=2`, append 480 and a link frozen at 240:**

| link state | positions | estimate | vs commit 240 |
|---|---|---|---|
| IN the bag | `{480, 240}` | 240 | equal ⇒ no backtrack, ever |
| OUT | `{480}` | fewer than k ⇒ 0 | below ⇒ **one distinct backtrack** |

and it is a BICONDITIONAL, which is what makes it usable: the peer's position is frozen, `ack_poll` refuses
a rewind, the leader's append only rises, and the link is never EOF-closed — so nothing else in the tree can
lower the estimate below the watermark. It is also mechanism-agnostic (close-the-link, a liveness flag, or
contributing 0 all produce it), so it constrains the AC and not the design. Do NOT additionally assert
`closed_follower_links()` in the positive arm: that pins one implementation of exclusion.

**Two arms a single-link rig CANNOT see, both found by asking "which legitimate defect survives this?":**

- **Per-link vs per-cluster.** With ONE link, *"any peer sent"* and *"this peer sent"* are the same quantity,
  so a single cluster-wide deadline passes every single-link arm. It needs n=3 with the two followers at
  **different** frontiers (heartbeating peer BEHIND the silent one, so dropping the silent one lowers the
  k-th largest), plus a second assertion — the heartbeating peer resumes and the client is served — because
  the backtrack alone is equally satisfied by dropping BOTH.
- **Retention buying recovery.** *"The member stayed in the bag"* is worth nothing unless it can still act;
  the client-visible form is a resumed ack that commits the backlog. That arm is GREEN at HEAD and its whole
  value is anti-regression — it is what stops the implementer buying detection by breaking recovery.

**The strongest arm turned out to be the COMPOSED one** (a real follower heartbeating into a real leader
across an idle stretch, then a second client batch): it red under 5 of 12 mutations including BOTH
constant-edit mutations, and it is the only test that catches a badly-derived timeout through BEHAVIOUR
rather than arithmetic. Every other arm scripts one end by hand, so a unit mismatch between the two halves
of a rung only shows up where the two production runtimes face each other.

Related: [[split-the-step2-suite-so-the-existence-proofs-compile-at-head-and-fail-on-an-assertion]],
[[mutation-prove-a-step2-suite-against-a-throwaway-reference-crate-before-step-3-exists]],
[[a-back-pressure-test-passes-for-the-wrong-reason-because-a-full-log-blocks-too-assert-the-ceiling]].
