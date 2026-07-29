# In zsh, `while read -r want path` CLOBBERS `$PATH` — and the instrument fails in the ALARMING direction

**Earned at L5.0 Step 5.5, verifying a freeze manifest's per-file digests.**

```zsh
# BROKEN — reports every file DIVERGED, regardless of the tree
while read -r want path; do
    got=$(shasum -a 256 "$path" | awk '{print $1}')
    [ "$got" = "$want" ] || echo "DIVERGED $path"
done < manifest.txt
```

In zsh, **`path` is a tied array bound to `PATH`**. Assigning to it destroys the shell's `PATH` on the first
iteration; every subsequent `shasum` / `awk` / `git` returns `command not found`, `$got` is empty, and the
comparison fails for **every** row. The first run of this check reported **all 52 files DIVERGED** on a tree
that was byte-identical to its manifest.

**Fix:** rename the variable (`fpath` is also tied — use `f`, `want_file`, `subject`), or force a local scalar
with `local path` / `typeset path`. Prefer a name with no chance of collision.

## Why this is an RC8 instance and not a shell-trivia note

This is **the unauthenticated instrument failing in the ALARMING direction.** RC8's classic form fabricates an
absence — *"nothing is there"*, a null shaped exactly like a design conclusion. This one fabricates a
**presence**: *"the whole tree has been tampered with."* Both are the probe's own malfunction reported as a
fact about the subject.

The alarming direction is not the safe direction. It burns a review round, it can trigger a spurious re-freeze
or a re-audit of settled work, and — worst — **once "the tree moved" is in the record, the next real
divergence looks like more of the same noise.** A boy-who-cried-wolf instrument degrades every later true
positive.

**How to apply:**

1. **A divergence result needs a positive control just as much as a null does.** Before believing *"N files
   diverged"*, prove the checker reports **OK** for at least one file you know is unchanged. An all-fail and
   an all-pass are both single-valued outputs, and a single-valued output carries no information.
2. **Two-pass before believing any divergence:** re-run the check; if the *set* of diverged files is unstable
   or implausibly total, suspect the instrument before the subject.
3. **Sanity-check the shape of the answer.** "Exactly 3 of 52 moved" is a measurement. "52 of 52 moved" is
   almost always a broken harness — real edits are sparse.

Links [[project_l3c_rc8_unauthenticated_instrument]] ·
[[feedback_authenticating_the_instrument_is_not_authenticating_its_inputs]] ·
[[a-freeze-manifest-with-per-file-digests-turns-stop-and-re-audit-into-report-the-breach-and-proceed]]
