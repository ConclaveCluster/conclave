**A COUNT THAT DOES NOT RECONCILE IS A DETECTOR THAT WORKS WHILE EVERY ORACLE IS GREEN — AND IT NEEDS NO
PROTOCOL. When a measurement surprises you, the first question is "my instrument or the world?", and a
recorded content digest answers it in one command. That disambiguation is worth more than the certification
the digest was built for.**

The case (L5.0 round 8). A four-oracle freeze protocol was in force. The tree moved mid-round anyway. **The
oracles did not tell me** — I was not looking at them. What told me was arithmetic that would not close:
`grep -c '^#\[test\]'` on a file said **8**; the harness printed **`running 7 tests`**. A declared-vs-executed
mismatch is a fact about the world that no protocol has to be running to produce.

Only THEN did I check the oracles, and their value was not certification — it was **attribution in one
command**: the content digest had changed, so the surprise was the tree and not my arena. **Without it the
default hypothesis is a stale binary in your own scratch copy** (a real, documented failure mode), and that
is an hour of hunting a fault that does not exist.

**Why the arithmetic route matters independently:** the same protocol's count oracles — "how many tracked
entries", "how many stray untracked" — were **green throughout the violation**, because they are
structurally blind to an IN-PLACE edit. They cover a file ARRIVING or LEAVING. *"All oracles green"* was
true while the tree was moving under a dispatched reviewer.

**The honest arithmetic of that oracle set, worth restating whenever one is proposed:**
* a content digest of the whole scoped surface — **persistent** detector of an in-place edit;
* its per-file refinement — **persistent**, and it names WHICH file;
* count oracles — **structurally blind** to an in-place edit;
* index-vs-worktree — **time-limited**: it compares a different pair than the freeze question, correlates
  only during the unstaged window, and **goes quiet the moment an edit is staged**, i.e. when it is closest
  to shipping.

Four numbered oracles; **one persistent detector plus its refinement** for the failure mode that actually
occurred. Numbering asserts peerhood that the failure modes do not have.

**Practice:**
1. Keep a cheap invariant that must close — declared vs executed, rows vs names, sum of parts vs total.
   Check it every round. It costs one command and it is the only detector that does not depend on anyone
   else's discipline.
2. On a surprise, reach for the digest FIRST, to answer *instrument or world*, before debugging either.
3. When someone proposes trimming an oracle "for redundancy", ask which FAILURE MODE each one detects. The
   blind ones are not weak digests — they cover a different failure and are silent by construction on this one.

Related: [[authenticating-the-INSTRUMENT-is-not-authenticating-its-INPUTS]],
[[a-disclosed-command-does-not-immunise-the-claim-built-on-it]],
[[reviewing-a-tree-in-active-flux-and-the-racy-run-assertion]].
