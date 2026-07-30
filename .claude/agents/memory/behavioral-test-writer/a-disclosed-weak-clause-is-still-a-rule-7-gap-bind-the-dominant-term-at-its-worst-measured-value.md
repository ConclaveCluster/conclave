---
name: a-disclosed-weak-clause-is-still-a-rule-7-gap-bind-the-dominant-term-at-its-worst-measured-value
description: L5.1 FIND-1-3 — an AC5 derivation test admitted a T that broke the rung, because its dominant term used the SHORTEST derived value where the hazard needs the LONGEST measured one; the docstring disclosed the weakness honestly and that is not a substitute for the clause
metadata:
  type: project
---

An executable-derivation oracle (rule 7: *a ratified parameter must be asserted by an executable oracle*)
gated `T >= cadence + RTO` and honestly disclosed in its docstring that this was **"a floor under the
floor"**, weaker than the real design derivation. An auditor then measured that `T = 1.5 s` passed **every**
clause while falsely excluding **every healthy idle member** on the container venue — at n ≥ 3 a total commit
stall on a healthy cluster, the exact failure the same suite's headline arm forbids.

**★ A DISCLOSURE IS NOT A CLAUSE. ★** AC5's deliverable is *the BINDING*, not the constant. A test that
accepts a parameter which breaks the design has not delivered it, however candidly it says so — and *"the
prose says X, the clause checks Y"* is precisely the two-different-facts split rule 7 exists to close. If you
find yourself writing "read this as a floor under the floor", you have found a defect, not documented one.

**The root cause was WHICH VALUE, not which multiplier.** The term carried the **derived 985 ms** refresh
window — the *shortest* of three known values (985 derived / 1.05–1.08 s container / 1.29–1.32 s dev box) —
where a bound must take the *longest*. **The asymmetry is the whole argument: over-stating this term only
DELAYS a verdict; under-stating it EVICTS A HEALTHY MEMBER.**

**Work the proposed fix's arithmetic before accepting it.** The offered repair (keep the derived value, raise
the multiplier to `2×`) *refuses the reported 1.5 s and still admits `T ∈ [2615, 2640) ms`* — below the dev
box's own healthy beat gap, a residual instance of the same defect 25 ms wide. Rebasing onto the worst
measured value is what actually closes it. **A fix that refuses the reported instance is not the same as a
fix that closes the class.**

**Two multipliers, both derivable, neither to be copied:**
- **`2 × window`** — a sender notices its interval only at ITS cadence sample and the detector evaluates only
  at ITS OWN; the two are INDEPENDENTLY PHASED, so a healthy idle peer's observed gap runs to two windows.
- **`3 × RTO` for two consecutive losses** — because RTO backoff **DOUBLES**: `RTO + 2·RTO`, not `2 × RTO`.
  Writing `2 ×` under-counts by a whole base interval and forgets the ladder the same suite asserts. *(The
  shipped derivation had exactly this error; the constant still cleared, so it was reported as information.)*

Guard the root shape structurally afterwards: `const _: () = assert!(WORST_MEASURED > SHORTEST_DERIVED)` so
re-basing the bound onto the derived figure cannot be BUILT.

**★ THE ROOT WAS BIGGER THAN THE FINDING: THE MEASURED TERM AND THE PARAMETER NEVER MET IN AN ASSERTION. ★**
A second seat found the same root on the other axis — the file that MEASURES the term capped it with a loose
"liveness guard" (10 s) while the file that GATES the parameter used 4 s, and **neither file referenced the
other's quantity.** So a *measured* window 2.5× larger than the timeout judging it passed everything. When a
derivation spans two files, the two files must share one assertion, or the derivation is prose however good
it is. Concretely: gate `measured < PARAMETER` (physics, wide margin), and DISCLOSE — never gate — the
design's tighter `f(measured) <= PARAMETER`, computed in the test and carried in the failure message so the
day it inverts is visible.

**Measure what the guard you are replacing actually admitted.** Mutating the private ladder constant 8×
produced a 9.749 s window that **the old 10 s ceiling would have passed**. That number is what turns "a
loose bound" into a defect report; without it, the fix reads as a tidy-up.

**And check the proposed mutation's own margin before believing its red.** The suggested 4 ms park cap gives
a *pure* window of 3 932 ms — BELOW the 4 s gate. It red only because macOS `sleep` overshot ~25%, so on a
tighter-timer box it would pass a correct guard. Run a decisive variant (8 ms → 7 856 ms pure, 2× margin)
and label the marginal one venue-dependent rather than quoting it as proof.

Related: [[bind-a-test-schedule-to-a-measured-floor-not-to-the-constant-under-test]],
[[re-run-clippy-on-the-arena-after-every-edit-a-strengthening-can-make-a-neighbouring-check-tautological]],
[[an-unverified-row-that-gets-resolved-needs-a-successor-not-a-deletion]].
