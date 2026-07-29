# A positive control must be the body that FAILS the probe. An ABSORBING subject and a DEAD harness produce the same null — and the usual decision rule then discards the good result.

L5.0, round 6. Sibling to [[to-reproduce-a-scheduling-race-INJECT-ITS-EFFECT-never-try-to-win-it-and-WHERE-you-inject-is-the-experiment]]:
that file says **where** to inject; this one says **what to inject into** when you later re-authenticate the
harness. Both had to be learned, a round apart, from the same injection.

## THE SETUP

A delivery-race injection had reproduced a flake deterministically. Rounds later the test body had been
rebuilt, and the question was whether the injection still reproduced. The orchestrator specified, correctly,
that a treatment-only re-run would be worthless — *"the rebuilt body absorbs a blind cycle by construction,
so it passes no matter what; that is rule 8 pointed at my own instrument"* — and asked for a positive
control: **the SUPERSEDED body, same injection, expected to red.**

**The superseded body was the wrong subject, and it passed 10/10.**

## WHY — AND THIS IS THE GENERALISABLE PART

There were **three** bodies, not two, and only one of them reds:

| body | under the injection | under the mutation |
|---|---|---|
| **pre-fix** — fixed cycle count from cycle 1 | **REDS 8/8** | — |
| **superseded** — a `phase 0` bounded condition wait, then the schedule | **absorbs it, 10/10 green** | weak: **1 RED / 14 false-PASS at n=15** |
| **shipped** — every command anchored on a node-side fact | passes 10/10 | reds 12/12 |

**`phase 0` was itself a bounded condition wait — it was the REPAIR FOR THIS EXACT INJECTION.** A blind first
cycle costs it one extra iteration. Its real defect lived on the other axis entirely: it barely discriminated
the mutation. So it is race-**robust** and discrimination-**weak**, and choosing it as the control selects a
subject that *cannot* red.

★ **THE LETHAL PART IS THE DECISION RULE, NOT THE ARM.** ★ The stated rule was the right instinct —
*"if the control does not red, the harness has stopped reproducing; discard the treatment, do not report a
pass."* Applied to an absorbing control it **fails toward discarding a valid result**. A mis-specified
control is worse than no control, because it launders a design error into a confident-looking verdict. The
null it produces is byte-identical to the null a genuinely dead harness produces, and nothing downstream can
tell them apart.

## THE PROCEDURE

1. **Choose the control by the property "this body FAILS the probe", never by "this body is older."**
   *Superseded* and *fails the probe* are different predicates. Ask which specific defect each historical
   formulation had, on which axis — they usually differ.
2. **When the instruction names a subject that cannot fail, run BOTH.** The arm asked for *and* the arm that
   reproduces. That is what makes the decision rule evaluable rather than ambiguous, and it costs one extra
   binary. Do not silently substitute — report both, and say why the specified one could not have red.
3. **Add a control ON the control.** Rebuilding an old body from memory and watching it fail proves nothing:
   the failure could be your reconstruction. Run *the same reconstructed body with the probe removed* — if it
   is green, the red is attributable to the probe. (Here: pre-fix + injection = 8/8 RED, pre-fix alone = 8/8
   GREEN.)
4. **Recover the old body from the repo, not from memory.** A file staged but never committed still has its
   earlier snapshot in the index: `git show :path/to/file`. That turned a reconstruction into a recovery.
5. **Two probes on one test answer two INDEPENDENT questions.** An injection differential asks *"is it flaky
   under the race?"*; a mutation differential asks *"does it discriminate at all?"* Passing one is not
   evidence about the other, and the absorbing body is the standing proof. Fill the whole 2×2 before writing
   any row that implies a body "works".

Related: [[a-FLAKY-entry-in-a-mutation-matrix-looks-like-a-correct-entry-and-like-a-wrong-one-depending-on-the-sample]] ·
[[rc8-applies-to-your-own-investigation-shell-a-positive-control-before-any-null-or-identical-result]] ·
[[a-count-in-a-durable-artifact-must-be-RE-MEASURED-by-whoever-restates-it-never-copied-forward]] — the same
episode also caught a committed *"1 RED in 3 runs"* that was an n=3 sample; re-measured at n=15 it is **6.7%,
optimistic by ~5×**, and the corrected rate is a far better explanation of how the weak oracle shipped green.
