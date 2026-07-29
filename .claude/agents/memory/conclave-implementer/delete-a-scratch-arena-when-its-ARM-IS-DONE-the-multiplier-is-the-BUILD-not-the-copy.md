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
    du -sk  →  8.47 MiB      ← allocated blocks: WHAT THE VOLUME HOLDS (use this for a disk check)
    tar|wc  →  9.26 MiB      ← stream bytes: 512 B header + padding × 902 files (use this for transfer)
    ~840x reduction, stated tar-to-tar (7.56 GiB → 9.26 MiB) — the ONLY apples-to-apples pair measured
```

**★ AND THE FIRST VERSION OF THIS BLOCK SAID "8.5 MiB … ~900x", WHICH WAS A RATIO BETWEEN TWO DIFFERENT
INSTRUMENTS. ★** A reviewing seat filed it as NON-REPRODUCING (it measured 9.2 MiB by `tar` against my 8.5 by
`du`) and was right to; reconciled on one tree, **both numbers are correct and they measure different
things.** A `du` numerator over a `tar` denominator is not a ratio. **So: A NUMBER IN A DURABLE ARTIFACT
CARRIES THE COMMAND THAT PRODUCED IT** — otherwise the next reader cannot tell a disagreement from a
different question. *(This is the same rule as `df` keying on `Avail`, and it was violated in the same
document that stated it.)*

**★ A BROKEN INSTRUMENT FOUND WHILE RECONCILING — AND ITS FIRST TWO DIAGNOSES WERE BOTH WRONG. ★** A `tar`
run returned **10.15 GiB** with four `--exclude` flags set.

- ~~*"bsdtar silently ignored the exclusion; it returned more than the unexcluded baseline"*~~ — **MINE,
  STRUCK.** The comparison was itself instrument-mixing: a **no-exclude** total against a
  **`target`+`.git`-excluded** total. Same error as the `~900×` ratio three paragraphs up, committed in the
  very edit that withdrew it.
- *"excludes placed AFTER the path operand are silently ignored"* — filed by **`l50-process-r5`** (named,
  because provenance is the evidential weight of the sentence). **TRUE of bsdtar — I reproduced it — and NOT
  the cause here.** Kept as its own caveat.
- **★ THE MEASURED CAUSE IS THE SHELL, NOT THE ARCHIVER. `zsh` DOES NOT WORD-SPLIT UNQUOTED PARAMETER
  EXPANSIONS. ★** `EXC="--exclude=a --exclude=b …"; tar $EXC .` passes bsdtar **ONE** argument — the whole
  string as a single pattern, matching nothing — so **zero** exclusions apply, silently.

```
positive control, zsh 5.9:   V="a b c"
  unquoted $V                 -> argc = 1        (bash/POSIX sh would give 3)
  setopt SH_WORD_SPLIT; $V    -> argc = 3        <- the control that proves the mechanism
  "${arr[@]}"                 -> correct always  <- the idiom to use

measured on the repo:
  no exclude                       10389.18 MiB
  4 excludes, LITERAL                  9.23 MiB
  4 excludes, via unquoted $VAR    10389.18 MiB  <- identical to no-exclude, to two decimals
```

**In `zsh`, build argument lists as ARRAYS and expand them `"${arr[@]}"` — never as a space-joined string.**
Second zsh-specific instrument trap in this slice; the other clobbered `PATH` via a `read` loop whose
variable was named `path`.

**THE DURABLE HALF, WHICH SURVIVED ALL THREE DIAGNOSES:** an exclusion that does not fire produces a
**plausible large number, never an error** — so **verify an exclusion by DIFFERENCING AGAINST THE NO-EXCLUDE
TOTAL**, never by trusting the flag.

**And the meta-lesson, which is why all three are recorded instead of just the right one: three plausible
diagnoses of one observation, and TWO WERE TRUE STATEMENTS ABOUT THE TOOL THAT SIMPLY DID NOT CAUSE IT.** A
mechanism that would explain the symptom is not thereby the mechanism. **Reproduce it with a control that
actually exercises the failing property** — the synthetic control I ran first passed only because it carried
ONE exclude in the variable, so it never exercised word-splitting at all. A control constructed without the
failing property is the same shape as a snapshot fixture that cannot re-derive its own generation
condition.

**★ AND WHAT SURVIVES A WITHDRAWAL IS NOT NOTHING — SEPARATE THE DIGITS FROM THE DIRECTION. ★** The `~900x`
digits died with the instrument mix. The **direction** — *the arena cost was two excludes away, not inherent
to the source* — survives because **it never rested on the ratio**: it is carried by the one VALID
(tar-to-tar) ratio **and independently by `du -sh deploy/*`**, which locates **7.5 G of a 9.3 G tree in two
nameable directories**. That second support is **not a ratio at all** — it is a **locality fact**, which is
precisely why the instrument mix could not touch it. **Restate a withdrawn figure at the WEAKEST LABEL ITS
EVIDENCE STILL SUPPORTS instead of deleting the finding** — the `MAGNITUDE ONLY` move this repo already
makes elsewhere. **Deleting a true, actionable direction because its digits failed loses a real result to a
measurement error.**

**THE LESSON UNDERNEATH BOTH:** a null result (*"excluding X changed nothing"*) invites a sweeping conclusion
(*"then nothing can be excluded"*) when the real cause is that **X was not where the bytes were**. One
`du -sh deploy/*` — thirty seconds — separated those. **Before generalising from "the fix did not work",
measure WHERE the quantity actually lives.** Same shape as an unaimed probe: the mutation was applied
somewhere the mechanism does not look.

**The operational rule:** `du -sh <repo>/*` first to find where the bytes live, ~~exclude the heavy DATA
corpora by name~~ — **STRUCK: naming them is NECESSARY AND NOT SUFFICIENT.** The unquoted-`$VAR` run above
named all four corpora and excluded **nothing**, to two decimals. **Build the exclude list as an ARRAY and
expand `"${arr[@]}"`**, put the flags **before** the path operand, then **`du -sh` the arena you actually
made and difference it against the no-exclude total.** Never carry a remembered figure — both of the numbers
above decayed within a day.

*(★ AND THE SWEEP LESSON, WHICH COST THREE INSTANCES TO LEARN: each correction in this file repaired the
sentence that **stated** the wrong thing and left standing the sentence that **acted** on it. **Correcting a
diagnosis and leaving its prescription standing is the more dangerous half, because the prescription is what
gets followed** — and a reader skims to the bolded imperative, which is what bolding is for. **When you
retract a finding, sweep for its IMPERATIVES, not just its claims.**)*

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
5. **Check the disk before starting a multi-arm campaign, AND again before a full run inside an existing
   arena.** Two arrival times, two checks: an ENOSPC that voided a gate at L5.0 struck during `cargo test`
   **inside an arena that already existed**, so a spawn-time check alone would have passed it through.
   **And probe the PATH YOU ARE WRITING, reading `Avail` — never `df /`, never the percentage:** on macOS
   `/` is the sealed read-only system volume and its `Capacity` read **88%** while the volume actually being
   filled was at **100%**. `Avail` is shared and true across an APFS container; the percentage is per-volume
   and lies by ~29 points at exhaustion.

Links [[to-attribute-a-failure-on-a-shared-tree-build-the-counterfactual-OUTSIDE-it-never-mutate-it]] ·
[[a-scratch-root-keyed-on-a-process-local-counter-collides-across-concurrent-cargo-test-runs]]
