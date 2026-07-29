**Authenticating the INSTRUMENT is not authenticating its INPUTS. A probe that fires, a control that
passes, and a mutation arm that reds all establish that the machinery works — none of them establishes that
what you fed it came from the REAL PRODUCER. Generate the inputs from the producer; never hand-write them.**

Three instances in one slice (L5.0 rounds 5-6), three different surfaces, one root.

**1. A source scanner, mutation-proved with hand-typed shapes (MINE, and I signed off on it).** `guard_registry.rs`
gained an arm detecting an `#[ignore]`d registered guard. I proved it in three shapes — `#[ignore]` above
`#[test]`, below `#[test]`, and `#[cfg_attr(all(), ignore)]` — all RED, and reported the mechanism sound.
**All three were short enough to stay on one line, because I TYPED them.** `preamble_attrs` walks the
preamble in reverse and breaks on any line that is not empty / `#[`-prefixed / `//`-prefixed — and a WRAPPED
attribute's continuation lines (`    all(`, `)]`) are none of those. Measured afterwards: write the attribute
as ONE long line, run `cargo fmt --all`, and **the formatter produces the wrap itself**; on that form the
registry arm is GREEN (2 passed) while the guard is REALLY ignored (1 ignored). A silent hole, reached
through the formatter the project's own `just check` mandates. *(Second placement, worth its own arm: wrapped
`cfg_attr` BETWEEN `#[test]` and `fn` fails CLOSED but emits "a guard was deleted" for a guard that exists and
is merely ignored — a guard-of-guards that lies about WHY it fired. A bracket-balance fix that only rescues
`ignore` detection still leaves that, and looks fixed.)*

**2. An attribution, drawn from a probe that had a positive control (the orchestrator's).** Scratch-dir
activity was probed WITH a positive control, found, and attributed to the wrong seats by reading a FILENAME
PREFIX — which is not the field that identifies an author. The probe was authenticated; the inference from
its output was not. **A positive control proves the probe FIRED; it says nothing about WHO produced what it
found.**

**★ THE FAMILY'S ONE-LINE FORM (named at L5.0 round 7): THE INSTRUMENT WAS AUTHENTICATED; THE THING IT
STOOD IN FOR WAS NOT. ★** "Inputs" is one member; the campaign produced at least five, across every seat,
and it is the DOMINANT defect class of the slice rather than a footnote:

| the probe fired correctly | what it stood in for, unauthenticated |
|---|---|
| activity probe with a positive control found recent files | **WHO wrote them** — attributed from a filename prefix |
| a scanner mutation-proved in three shapes, all RED | **WHERE THE INPUTS CAME FROM** — hand-typed, so never the wrapped form `cargo fmt` emits |
| a revert verified by SOURCE hash | **THE ARTEFACT THAT PRODUCED THE VERDICT** — an mtime-preserving restore left a stale binary |
| a five-arm harness produced verdicts | **WHETHER THE SUBJECT IS IN THE MECHANISM'S SCOPE** — the mutated test was not one of the watched rows |
| a freeze manifest hashed 92 files, all matching | **WHICH TREE THE COMMIT SHIPS** — the manifest certified the WORKING TREE; the commit ships the INDEX |

The last one is mine and it scopes my own campaign honestly: **rounds 1-7 certified the working tree only.**
Every instrument I used — scratch copies, `just test`, twenty-plus mutation arms — reads the worktree, so
*"the reviewed bytes are the bytes"* was narrower than it sounded. The remedy (an index-vs-worktree oracle)
is content-comparing and so immune to the stale-binary hazard, **but it does not extend that immunity to the
GATE**, whose rebuild decision cargo still makes on mtime.

**3. CLAUDE.md rule 3, which is the same statement one level up:** a fail-closed gate validated only against
hand-written fixtures is not validated — the load-bearing test feeds the REAL PRODUCER's output to the REAL
CONSUMER.

**★ AND THE SHARPENING THAT COST A ROUND: A SNAPSHOT OF THE PRODUCER'S OUTPUT IS NOT THE PRODUCER. ★**
"Generate the inputs by running the real producer" gets applied once, at authoring time, and then the
output is pasted into a `const` fixture — at which point it is a hand-written input again, wearing the
producer's clothes. L5.0 shipped `FMT_WRAPPED_IGNORE`, a four-line array holding what `cargo fmt` emitted.
**Flatten it to one line and every arm that draws its shape from it stays green while the BLOCKER it
guards is reopened** — six arms defeated by one edit, because nothing asserted the fixture still had the
property it was created to have.

**A snapshot cannot re-derive its own generation condition.** The companion tripwire in that file guards
the CONFIG (`max_width = 120`) and not the fixture's SHAPE — those are two different failure modes, and
config-drift coverage reads exactly like shape coverage. **If you snapshot producer output, assert the
property you snapshotted it FOR** (here: that the fixture spans more than one line), or generate it at run
time and skip the fixture.

*Corollary for a reviewer's own arms:* asserting the EFFECT is not asserting the SHAPE. My round-8
re-verification checked `1 ignored` + registry-REDs and never re-checked that `cargo fmt` had wrapped the
attribute — and a single-line form reds identically, so the arm could have exercised the wrong path
undetected. Measured afterwards (146 chars vs `max_width` 120 ⇒ rustfmt wraps it), so the conclusion held —
but it was an inference for a round, and inferences of that shape are how the fixture gap got in.

**The operational rule for this seat:**
* Mutation-proving a scanner/parser/linter ⇒ **run the formatter (or the real emitter) to generate the input**,
  then mutate. `cargo fmt --all` is one command and it found a class three hand-written arms missed.
* Any evidence whose meaning depends on its author ⇒ **authorship is a separate fact needing its own probe.**
  (Hence: seat-prefix your scratch artifacts so authorship is a FIELD rather than an inference.)
* An arm that reds is not enough where the message is load-bearing ⇒ **assert WHICH message fires.**

**And the meta-lesson, which is why this file exists at all:** the error above was a FALSE ALL-CLEAR on a
mechanism I had personally signed off. That is the one error no downstream reviewer looks for — everyone
after you reads *"mutation-proved in three shapes"* and stops. **Retract your own all-clears out loud, and
MEASURE the retraction rather than conceding it**; a conceded retraction leaves the next reader unable to
tell how big the hole was.

Related: [[an-ANTI-FAKE-counterfactual-is-a-claim-mutate-the-contract-it-names]],
[[when-a-fix-is-REBUILT-re-run-the-original-reproduction-against-the-SHIPPED-formulation]],
[[a-which-tests-red-row-must-be-re-derived-as-a-SET-never-diffed-against-the-old-list]].
