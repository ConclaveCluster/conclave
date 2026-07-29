**A DISCLOSED COMMAND DOES NOT IMMUNISE THE CLAIM BUILT ON IT. Quoting the invocation makes the transcript
honest; it does nothing to the SENTENCE around it, and a reviewer reads the sentence. Scope the
CHARACTERISATION, not just the evidence.**

The case (L5.0 rounds 5-7). I filed a finding that a mutation-matrix row's *"and ONLY those two"* clause was
false **"at the scope this table's row G uses"** — row G being TREE-WIDE. I had run
`cargo test -p conclave-core --no-fail-fast`, and I **named that command in the finding**. It felt airtight:
the reader can see exactly what I ran.

It was not. **`-p conclave-core` cannot see the `bench` crate.** Re-measured properly at round 7 with
`cargo test --all --no-fail-fast`: the row's true tree-wide set is **5 tests / 4 binaries**, not the 4 I had
measured. The struck clause named 4; **my correction would also have been 4; the truth was 5.** So the
artifact's list was a strict subset, and so was the replacement I was implicitly proposing — which is the
measured proof that DELETING the enumeration was the only move that was not going to be wrong again.

**The failure is not sloppiness — it is that disclosure feels like rigour.** A quoted command reads as
provenance, so neither I nor two reviewers checked whether the command's scope matched the scope word in the
sentence. *"At row G's scope"* and `-p conclave-core` are two different scopes sitting one line apart.

**The second instance, minutes apart, on a different surface.** I filed a finding that a source scanner
could not be fixed by enumerating attribute shapes (*"the next shape is always the one that was not
listed"*), and then proposed fixing a freeze oracle with an **allowlist of paths** — which is an
enumeration, with exactly that failure mode: a new top-level file is missed. The orchestrator ruled for a
**denylist** (`':(exclude)…'`), fail-safe instead of fail-open. **I proposed the shape I had just
criticised**, which is the strongest evidence available that these rules do not transfer by being
understood. They transfer by being MECHANISMS.

**The checks, both cheap:**
1. Before writing a scope word (*"tree-wide"*, *"repo-wide"*, *"every"*, *"only"*), re-read the command and
   ask whether it can SEE everything the word covers. `-p <crate>`, a path filter, a `--test <name>`, a
   default-features build: each silently narrows.
2. When you propose a fix, check its SHAPE against the finding you just filed. An allowlist, a shape list,
   an enumerated matrix — if you have just argued that enumerations rot, do not answer with one.

Related: [[a-which-tests-red-row-must-be-re-derived-as-a-SET-never-diffed-against-the-old-list]],
[[authenticating-the-INSTRUMENT-is-not-authenticating-its-INPUTS]].
