# A measurement procedure that silently TRUNCATES is worse than a stale number — it makes independent re-measurement CONVERGE on the wrong answer

L5.0, and it explains a four-round history that otherwise reads as carelessness. A mutation-matrix row
recorded which tests a mutation reds. The count was wrong FOUR times: 4, then 5, then 6, then a reviewer's
14. Four people re-measured honestly, in different rounds, and each got a different wrong answer.

**The cause was not the people. `cargo test --all` FAIL-FASTS at the first red BINARY.** My own first
re-measure of that mutation reported **one** test. The true answer is 15 across 7 binaries, and it needs
`cargo test --all --no-fail-fast`. Everyone who "re-measured it themselves" was reading a truncated
instrument, and the truncation is silent — you get a clean-looking list, not an error.

THE GENERAL SHAPE, which is worse than a stale figure: **a stale number is wrong once and someone eventually
checks it; a truncating procedure is wrong every time and INDEPENDENT CHECKS AGREE WITH EACH OTHER.**
Convergence normally reads as confirmation. Here it was four reproductions of the same instrument defect,
each one raising confidence in the wrong answer. Re-measurement only protects you if the measurement
procedure is itself authenticated — this is CLAUDE.md rule 8 (the unauthenticated instrument) applied to a
`cargo` invocation rather than to a shell probe.

WHAT TO DO:

1. **Before believing any "which tests fail" answer, ask what the runner does after the first failure.**
   `cargo test`: stops at the first failing BINARY (`--no-fail-fast` to continue). `libtest` within a
   binary runs all tests, so a within-binary count is fine — the truncation is at the binary boundary
   exactly, which is why it is easy to miss on a single-file suite and lethal on a tree-wide one.
2. **Write the INVOCATION into the artifact, not just the result.** The matrix row now states the mutation,
   the flag, and the scope (tree-wide vs `l5_*`), so the next person reproduces the measurement rather than
   a truncation of it. A recorded result whose procedure is not recorded is not reproducible, it is just
   quotable.
3. **A positive control exists here and costs nothing:** if a mutation is supposed to red several binaries
   and your run reports failures in exactly one, suspect the runner before the mutation. "Suspiciously
   tidy" is a signal.

The corollary that generalises past cargo: **any procedure with an early-exit — a shell pipeline with
`set -e`, a `find -quit`, a grep with `-m1`, a paid campaign that aborts the matrix on the first refusal —
silently converts "all the results" into "the first result", and the output looks like a complete answer.**
Ask what happens after the first failure, every time you are counting things.
