---
name: split-the-step2-suite-so-the-existence-proofs-compile-at-head-and-fail-on-an-assertion
description: L5.0 — partition a Step-2 suite into files that name NO new symbol (behavior-RED at HEAD, the real existence proofs) and files that do (compile-RED); a compile error proves nothing about behaviour
metadata:
  type: project
---

"RED against shipped code" has two grades and they are not close in value.

**Compile-RED** (`error[E0433]: failed to resolve`) proves only that a symbol is missing. It cannot show
that the feature is absent, cannot be run, and cannot be watched fail — so it satisfies neither rule 2 nor
the "a test you didn't watch fail is not proven" standard.

**Behaviour-RED** — the file compiles against the shipped tree and fails on an ASSERTION, e.g.

```
★ THE COMMIT GATE (AC1). ★ ... yet the client received 8 response(s) after 20000 duty cycles
```

— is an existence proof: the observable is measured, the message names the shipped line that produces it,
and the transcript can be recorded in the file header BEFORE the implementer starts.

**So partition the suite by SURFACE, not by AC.** At L5.0 the commit gate (AC1), the two-node negative
(AC3 n=2), the ack contract (AC5) and bend-not-break (AC8/AC9) all reach the new behaviour through the
EXISTING API — a `LeaderNode` with one follower link is a two-member cluster, so `k = 2` and withholding
the ack is the whole test. Only the pure quorum function and the N-link constructor genuinely need new
names. Result: 4 of 8 files compile and fail behaviourally at HEAD; 4 are compile-RED. The shared harness
module must name no new symbol either, or it drags every file into compile-RED with it.

**Then actually RUN them.** `cargo test --all` HALTS at the first failing target, so a RED file blocks
every later one. Build once (`cargo test --all --no-run`) and execute the produced binaries in
`target/debug/deps/<name>-<hash>` directly — that is what the harness does anyway, it needs no `just`
recipe, and it is the only way to capture a per-file transcript while other files are RED by design.

Related: [[an-offline-slices-co-equal-drift-oracle-is-preservation-digest-plus-the-real-ci-recipe-executed]],
[[mutation-prove-a-step2-suite-against-a-throwaway-reference-crate-before-step-3-exists]].
