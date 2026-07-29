**A durable claim is invalidated by ADDING A TEST, not only by changing code — and `stat -f '%Sm'` over the
changed files tells you, before you read a line, WHICH claims cannot possibly have been re-measured.**

The case (L5.0 round 3). The suite's AUTHORITATIVE mutation matrix lived in one file's header (the design's
own single-source rule: every other file points at it). Row G ("no commit gate at all") had been wrong three
times across two rounds and had just been "re-measured". It was wrong a fourth time — and the reason was
visible in one command:

```
02:16 deploy/l5/L5-LAYER-DESIGN.md          02:44 l5_three_node_quorum.rs   <- the matrix
09:25 l5_bend_not_break.rs                  09:25 l5_support/mod.rs         <- the file the row COUNTS
```

The matrix was last touched at 02:44; the file whose arms it enumerates was edited at 09:25, adding a sixth
arm. **A claim about file B written before B's last edit is stale by construction — no reading required.**
Confirm the mechanism cheaply: the new arm's only helper (`encode_keepalive`) appears solely in the new arm
and solely in the unstaged half of the diff.

Measured in a scratch copy: row G reds **11** L5 tests (+3 L4), across FOUR test binaries. The row named 6,
its own "re-measure" note said "4 of 5", and the guard-registry restated it as "FIVE". Three different
numbers, all wrong, in three artifacts the design said must never restate each other.

**Method that made this cheap and total: mutate ONE row at a time in a scratch copy and run the WHOLE crate
with `--no-fail-fast`, not the files the row names.** `cargo test --no-fail-fast -p <crate> 2>&1 | grep -E
'^test .* FAILED$' | sort -u` is the whole harness. Running only the named files can confirm a row but can
never refute its "and ONLY those" clause — which is where five of the six other rows' value lives. Rows A–F
all verified correct that way in ~6 minutes; only G was wrong, so the finding is precise rather than a
blanket "the matrix is unreliable".

**Corollary for scope wording:** a matrix column headed *"which L5 tests go RED"* silently excludes the L4
tests a mutation also reds. State the scope you measured (`l5_*` only vs tree-wide) or the row's "ONLY those
two" reads as false to the next reviewer who runs the whole suite.

Related: [[reviewing-a-tree-in-active-flux-and-the-racy-run-assertion]],
[[to-attribute-a-failure-on-a-shared-tree-build-the-counterfactual-OUTSIDE-it-never-mutate-it]],
[[a-liveness-fix-that-adds-an-activity-signal-must-be-checked-against-the-syscall-that-detects-death]].
