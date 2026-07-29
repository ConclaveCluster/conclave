# To attribute a lint or a failure on a SHARED tree, build the counterfactual OUTSIDE the tree — never mutate the tree to test it

Earned at L5.0: `just check` was RED on a file I had edited, and I wanted to know whether the failure was
mine. The instinct — MEASURE the attribution instead of assuming — was right. The method was not: I
snapshotted the file with `cp`, reverted my own hunk in place, ran clippy, and copied the snapshot back.
Another agent held unstaged edits in that same file. **A copy-back is a lost-update window with no reflog
and no detection: it silently wins, and afterwards nobody can tell whether anything was lost.** (Nothing was,
this time. "This time" is not a property you get to rely on.)

`git stash` is forbidden on shared uncommitted work; **copy-restore is WORSE than stash, because stash at
least leaves a record.** Use instead, in order of cost:

1. **`git diff -- <file>` and read the hunk headers.** For "is this hunk mine?" that is the whole answer, at
   zero writes. A lint like `clippy::doc_lazy_continuation` is CONTENT-addressed (a `*` list item followed by
   an unindented continuation line), not line-number-addressed, so a hunk elsewhere in the file cannot cause
   it — reading the diff settles it.
2. **`git archive HEAD | tar -x -C <tmpdir>`** for a pristine tree with zero writes to the working copy. Note
   the limit: it does NOT contain other agents' uncommitted work, so it answers "is this at HEAD?" and not
   "did the other writer cause it?".
3. Only if a build is genuinely required: copy the tree OUT to a scratch dir and mutate THAT.

The generalisation beyond git: **an experiment that needs to remove X should construct a world without X, not
delete X from the shared one.** The same instinct that says "never `remove_dir_all` a path another process
might own" (the `CARGO_TARGET_TMPDIR` collision fixed in the same session) says this.

Corollary that actually prevents recurrence: when a file turns out to be contended, **ask for exclusive
ownership of it and get the boundary stated** — at L5.0 the lead assigned me `conclave-core/src/replication.rs`
for the rest of the round and kept `PLAN.md` / `SPEC.md` / the design doc / the guard registry. A written
ownership split beats careful concurrent editing.
