---
name: a-short-circuiting-membership-check-needs-n-minus-one-present-to-prove-the-nth-is-demanded
description: L5.1 — a guard-registry test loops over required names and reds on the FIRST missing one, so running it against an empty registry proves nothing about the name you just added; and a failed --no-run leaves a STALE binary that runs green-looking against the old list
metadata:
  type: project
---

Adding a name to a `for name in [...] { assert!(text.contains(name)) }` oracle and then running it is a
**non-measurement**. The loop short-circuits on the first absent name, so against an empty registry it reds
on entry #1 and says nothing whatever about entry #9. The red *looks* like confirmation and is not.

**The measurement is a biconditional over the boundary:**

```
n-1 rows present, the nth absent  → RED, and the message must NAME THE nth
nth row added                     → GREEN
restore; verify with cmp + git status in the same command
```

Both halves are needed: the first proves the new name is demanded *individually*, the second proves the
demand is satisfiable and the oracle is not simply broken. Anything less is the same "check X catches
defect Y" claim rule 1 forbids believing without the derivation.

**★ AND THE STALE-BINARY TRAP THAT ALMOST SWALLOWED IT. ★** The first attempt ran a test binary built
BEFORE the edit, because `cargo test --no-run` had failed — another agent's in-flight `src/` change did not
compile — and cargo left the previous binary on disk. It executed happily against the OLD required list and
produced an ordinary-looking result. **A green-shaped answer from a build that never happened.** It was
caught by a cross-check outside the test output (grep said the source required 9 names; the run behaved
like 8), never by the run itself.

**The general form, and it is worth carrying beyond this incident: *"the tests passed" is a claim about A
BINARY.*** Only a SUCCESSFUL BUILD OF THE CURRENT SOURCE connects that claim to the source you edited, and
**a build failure in an UNRELATED target silently severs the link while leaving the old artefact runnable.**

This is a **second, distinct cause** of a trap already in the record. The known one is *mtime-preserving
restore* (`tar -x`, `rsync -a`, `cp -p`) leaving a stale binary that a correct SOURCE hash certifies — see
[[straddle-fixtures-and-postcondition-pins-when-a-fix-verifies-the-gates-exact-bracket-on-runtime-mtimes]].
This one **needs no restore at all**, and its trigger is ordinary rather than exotic: any test run in a tree
where a DIFFERENT target is mid-edit — i.e. every concurrent-agent slice, and every "quick re-run while the
implementer is working."

Two habits follow, and they cost nothing:
- **Treat a build failure ANYWHERE as invalidating every verdict in that run.** `--no-run` failing is silent
  in the subsequent execution; the run does not know it is stale.
- **Cross-check one property of the binary's BEHAVIOUR against the SOURCE that supposedly produced it** — a
  name the old binary could not know, a count, an assertion message that only exists after the edit — before
  believing a per-file execution in a shared tree.

This is RC8's shape at the smallest possible scale: an unauthenticated instrument failing toward *"nothing
changed"*, which is exactly the shape of a passing test.

Related: [[a-mutation-proof-headline-must-carry-its-denominator-and-crate-scope]],
[[cli-flag-failclosed-test-needs-a-positive-control-or-it-passes-at-head]],
[[split-the-step2-suite-so-the-existence-proofs-compile-at-head-and-fail-on-an-assertion]].
