# Delete a scratch arena the moment its ARM is done — the disk multiplier is the BUILD, not the copy, and "I might need it again" costs 7.6 GiB to save one `tar`

L5.0. Mutation arms must run in a scratch copy, never the shared tree
([[run-mutation-arms-in-a-SCRATCH-COPY-and-anchor-a-cycle-exact-oracle-on-a-NODE-side-fact]]). That rule is
right and it has a cost nobody costed: across one review round I created **eight** arenas and kept them all.
A crew-wide sweep found the disk at **99%, 14 GiB free**; **eight of the fourteen arenas were mine, ~62 GiB.**
`just ci` was running at the time — a gate failing on ENOSPC would have been my doing.

## ★ THE MULTIPLIER IS THE BUILD — AND LATER, THE SOURCE TOO ★

```
tar --exclude=./target  →  ~200 MiB      ← the copy WAS cheap
first `cargo test` in it →  ~7.6 GiB     ← 38x, and it happens on the FIRST arm
```

**★ CORRECTION — AND THEN A CORRECTION OF THE CORRECTION, WHICH IS THE PART WORTH READING. ★**

First I measured `--exclude=./deploy/l3c/evidence` and the arena was **still 7.6 G before any build**, and I
concluded *"the source tree itself is now GiB-scale, so no exclusion list fixes it."* **That diagnosis was
wrong and I had already put it in a report.** `evidence` is **1.3 M**. The bulk was
**`deploy/l3c/results` (7.1 G)** and `smoke-results` (419 M) — **I excluded the wrong directory**, and the
exclusion mechanism was working perfectly the whole time:

```
--exclude=./target --exclude=./.git --exclude=./deploy/l3c/results --exclude=./deploy/l3c/smoke-results
    →  8.5 MiB   (from 7.6 GiB — ~900x)
```

**THE LESSON UNDERNEATH BOTH:** a null result (*"excluding X changed nothing"*) invites a sweeping conclusion
(*"then nothing can be excluded"*) when the real cause is that **X was not where the bytes were**. One
`du -sh deploy/*` — thirty seconds — separated those. **Before generalising from "the fix did not work",
measure WHERE the quantity actually lives.** Same shape as an unaimed probe: the mutation was applied
somewhere the mechanism does not look.

**The operational rule:** `du -sh <repo>/*` first, exclude the heavy DATA corpora by name, then `du -sh` the
arena you actually made. Never carry a remembered figure — both of the numbers above decayed within a day.

So the discipline that bounds this is **not** "copy less" or "exclude more". It is **delete the arena when its
arm reports.** Every arena I kept was kept because it felt momentarily reusable; **not one was reused after
its result was written down.** The trade is explicit once you state it: keeping an arena spends **7.6 GiB to
save one `tar` command**, and the tree — not the arena — is the source it would be rebuilt from.

## WHY KEEPING IT FEELS RIGHT AND IS NOT

The instinct is "the reviewer may ask me to re-run this arm." But a re-run against a *stale* arena is the
wrong instrument anyway: by then the tree has moved, and the arm must be re-cut from current bytes or its
verdict is a different vintage (the same mixed-vintage failure that cost this slice three times). **A stale
arena is not a saved run; it is a run you must not trust.**

## ★ THE EXCEPTION, AND IT IS NOT "SOMETIMES KEEP THEM" — IT IS A DIFFERENT OBJECT ★

Another seat kept **14** arenas through the same sweep and was RIGHT to. Each carried a *specific mutation*
and existed to settle a **not-yet-re-run** measurement disagreement in minutes. Mine were workspaces for arms
**already reported and recorded in the tree**. Same directory, opposite status:

| status | what it is | rule |
|---|---|---|
| the arm's result is recorded, nothing pending can challenge it | a **rebuildable workspace** | **delete now** — one `tar` rebuilds it from the tree, the source |
| a re-measurement or delta is still open and this arena is its evidence | **live evidence** | **keep, and say what it holds** |

So the rule is **not** "keep arenas" or "delete arenas": **delete when the result is recorded AND nothing
pending could challenge it.** Applied honestly that deletes almost everything, because the usual reason for
keeping one is the feeling that it might be useful — which is not the same as an open question that names it.

## THE PROCEDURE

1. **One arena per arm, deleted when the arm reports.** Not at end of round — at end of arm.
2. **Report the result, then `rm -rf` in the same step.** If the result is worth keeping it belongs in the
   report or the repo, never in a directory.
3. **Prefix arenas with your agent name** so a crew-wide sweep can attribute them, and so you can delete
   *only yours* safely. Verify each target looks like an arena (`Cargo.toml` present) and refuse any path
   outside the scratchpad before `rm -rf`.
4. **Scratch cleanup does not need a freeze exemption** — quiescence binds the *tree*. But say what you
   deleted and confirm the tree digest is unchanged, so nobody has to wonder.
5. **Check the disk before starting a multi-arm campaign**, not after. `df -g` is one line and eight arenas
   is 62 GiB.

Links [[to-attribute-a-failure-on-a-shared-tree-build-the-counterfactual-OUTSIDE-it-never-mutate-it]] ·
[[a-scratch-root-keyed-on-a-process-local-counter-collides-across-concurrent-cargo-test-runs]]
