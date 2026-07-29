---
name: mutation-prove-a-step2-suite-against-a-throwaway-reference-crate-before-step-3-exists
description: L5.0 — copy the crate to the scratchpad, write a minimal reference impl of the proposed surface, and run the Step-2 suite GREEN, then mutate; it proves the tests are SATISFIABLE and records WHICH test each defect reds, before the implementer exists
metadata:
  type: project
---

A Step-2 suite that names a surface which does not exist yet carries two unverified risks: the tests may
be **unsatisfiable** (over-constrained, contradictory, or requiring an impossible signature), and their
anti-fake claims are **predictions**. Both die in about an hour of work.

**The construction.** `cp -R crate/src crate/tests` into the session scratchpad, replace the workspace
`Cargo.toml` inheritance with literal `edition`/`rust-version`, delete every test except the new slice's,
and write the smallest reference implementation of the proposed surface that could work. Then
`cargo test --no-run` and execute the binaries in `target/debug/deps/` directly.

**What it bought at L5.0, concretely:**
- All 22 tests passed against a correct reference ⇒ the proposed surface is coherent and no assertion is
  over-constrained. (Two AC5 arms stayed red until the reference gained the boundary cursor — which is
  exactly how you learn that an AC needs a mechanism the rest of the design does not force.)
- **`cargo clippy --all-targets -- -D warnings` ran on the compile-RED test files for the first time**,
  and found a real lint (`x % 2 == 0` ⇒ `is_multiple_of`) that the repo's own `just check` can never see
  while those files do not compile. Ship the fix back to the repo.
- Each mutation produced a MEASURED row instead of a predicted one — including a transcript that reads
  `left: 20000, right: 1` for the "counted per cycle instead of per distinct backtrack" defect, which is
  a far better docstring than "a per-cycle counter would read a large number".

**Record it as WHICH TESTS RED, in ONE authoritative header, and label the provenance of each row** —
shipped-tree rows and reference-crate rows are different kinds of evidence and must say so. State the
arms that correctly stay GREEN and why (a differential control agrees under both formulations by
construction); an unexplained green arm reads as a hole to the next reviewer.

**Two cautions.** The reference implementation must never leave the scratchpad, must not be handed to the
Step-3 implementer, and must not be described as a design — its only outputs are "the tests are
satisfiable" and the mutation matrix. And a test whose fixture lives in the repo (a guard-registry
membership check) will fail in the scratch copy; that is a copy artifact, so say so rather than
"fixing" it.

Related: [[split-the-step2-suite-so-the-existence-proofs-compile-at-head-and-fail-on-an-assertion]],
[[a-transcript-pasted-into-a-docstring-is-a-claim-that-decays-record-the-derivation-not-the-digits]].
