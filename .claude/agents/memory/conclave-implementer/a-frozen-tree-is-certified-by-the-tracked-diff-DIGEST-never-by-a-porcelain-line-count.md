# A frozen tree is certified by the TRACKED-DIFF DIGEST, never by a `git status --porcelain | wc -l` count — reviewers writing memory files drift the count by design

L5.0, round 6. The orchestrator froze the tree for a multi-seat review round and issued two checks for every
agent to certify against:

```
git diff HEAD | shasum -a 256   →  eff457ea…      # the artifact
git status --porcelain | wc -l  →  94             # "nothing moved"
```

**The digest held all round. The count was 94, then 95, then 96 — and not one source byte had changed.** The
drift was three (then four) untracked **agent memory files**, written by the review seats themselves as they
recorded their own durable lessons. Two of the increments were the orchestrator's own files, written minutes
after issuing the check.

## WHY THE COUNT IS NOT AN ORACLE

`--porcelain` counts tracked-status lines **and** untracked paths in one number, so it conflates *"the
artifact under review moved"* with *"somebody wrote a note next to it."* Agent memory is deliberately outside
freeze scope — it lands in its own `chore(agents)` commit — so the count is **expected** to drift during a
review round. That is behaviour to want, not to suppress.

The failure mode is a false alarm that costs a round, and its mirror is worse: an agent who sees the count
match may believe the tree is certified when a tracked file has changed *and* an untracked one was deleted.

## THE PROCEDURE

- **Certify with `git diff HEAD | shasum -a 256`.** It covers exactly the tracked bytes under review and
  nothing else.
- **If a count is wanted, count the tracked half only:** `git status --porcelain | grep -vc '^??'`.
- **When a certification check disagrees with the digest, do not hand-wave it and do not just report the
  mismatch — resolve it.** `git status --porcelain | grep '^??'` plus `stat` mtimes named the exact files and
  their authors in one command, which turned "the freeze may be broken" into "two reviewers took notes at
  18:17 and 18:34."
- **Do not withhold your own memory write to keep a count stable.** Under the corrected oracle it cannot
  perturb anything, and suppressing a durable lesson to protect a broken instrument is the wrong trade.

Related: [[to-attribute-a-failure-on-a-shared-tree-build-the-counterfactual-OUTSIDE-it-never-mutate-it]] and
[[run-mutation-arms-in-a-SCRATCH-COPY-and-anchor-a-cycle-exact-oracle-on-a-NODE-side-fact]] — same theme from
the other side: keep every experiment out of the shared tree so the digest can stay the whole truth.
