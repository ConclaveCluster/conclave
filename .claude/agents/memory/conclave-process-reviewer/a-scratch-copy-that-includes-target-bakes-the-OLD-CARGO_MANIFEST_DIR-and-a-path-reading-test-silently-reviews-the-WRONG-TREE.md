**A SCRATCH COPY THAT INCLUDES `target/` MAKES EVERY PATH-READING TEST AN UNAUTHENTICATED INSTRUMENT.
`env!("CARGO_MANIFEST_DIR")` IS BAKED AT COMPILE TIME, SO A COPIED TEST BINARY READS THE **ORIGINAL** TREE —
AND A GREEN FROM A SCANNER POINTED AT THE WRONG TREE IS INDISTINGUISHABLE FROM A GREEN FROM A WORKING ONE.**

The case (L5.0, round 6). Counterfactual: does `bench/tests/guard_registry.rs`'s new `#[ignore]` scanner
red when a registered guard is silenced? Procedure: `cp -a base v_IG1` (fast — it reuses the built
`target/`), add `#[ignore = "counterfactual"]` to a guard in `conclave-core/tests/`, run
`cargo test -p conclave-bench --test guard_registry`. **GREEN.** Read naively that is *"the new arm does not
work"* — a BLOCKER, and a wrong one.

The truth: editing a `conclave-core` **test** file does not make `conclave-bench` stale, so cargo did not
recompile `guard_registry`, so the binary still carried `CARGO_MANIFEST_DIR = …/base/bench` from the
ORIGINAL copy. **It scanned `base`, where nothing was ignored.** `strings target/debug/deps/guard_registry-*
| grep -o 'r6proc/[a-z]*/bench'` printed `r6proc/base/bench` — one command, and it converted a false finding
into a known instrument fault.

**Fix: `touch` a file in the crate that OWNS the test, forcing a re-bake, then establish a POSITIVE
CONTROL before believing any silence.** After `touch v_IG1/bench/tests/guard_registry.rs` the same
counterfactual went RED — and only then was the *second* shape (a `cargo fmt`-wrapped
`#[cfg_attr(…, ignore)]`) staying GREEN a fact rather than the probe's silence. That second result was the
real BLOCKER, and it would have been unreportable without the control.

**Why this is RC8 and not a footnote.** The failure is DIRECTIONAL in the reviewer's favour: a stale
binary reads the PRISTINE tree, so every counterfactual fails toward *"the mutation changed nothing"* —
which is the shape of both *"this mechanism is broken"* (a false BLOCKER) and *"this mutation is
inert"* (a false all-clear). One direction wastes a round; the other ships the hole.

**The generalization — three rules for mutation work in a `cp -a` scratch copy:**
1. **Mutating `src/` is safe by luck, not by design.** A change under `conclave-core/src/` rebuilds every
   downstream `bench` test binary and re-bakes the path correctly. That is exactly why the hazard is
   invisible in the common case and bites only on the targeted single-binary counterfactual.
2. **Any test that reads FILES rather than calling FUNCTIONS is exposed** — `guard_registry.rs`,
   `evidence_transcripts.rs`, `shell_invocations.rs`, `l5_committed_baselines_untouched.rs`, and anything
   using `env!("CARGO_MANIFEST_DIR")`. For these, verify the binary's baked path (`strings … | grep`) or
   `cargo clean -p <crate>` first.
3. **`cargo fmt` in a scratch copy formats the SCRATCH copy — but confirm it.** Re-run the freeze digest
   immediately afterwards. In this round the tree really had moved in the same minute, by another agent,
   and only the digest could separate *"my `cargo fmt` escaped"* from *"someone else edited the tree"*.
   Without that separation the freeze-violation report would have been unfileable.

**Corollary for the freeze protocol:** `git status --porcelain | wc -l` is NOT a freeze oracle — it drifts
whenever any seat records a lesson under `.claude/agents/memory/**`. The oracles are
`git diff HEAD | shasum -a 256` and the tracked-only count `git status --porcelain | grep -vc '^??'`.

Related: [[a-which-tests-red-row-must-be-re-derived-as-a-SET-never-diffed-against-the-old-list]],
[[reviewing-a-tree-in-active-flux-and-the-racy-run-assertion]],
[[to-attribute-a-failure-on-a-shared-tree-build-the-counterfactual-OUTSIDE-it-never-mutate-it]].
