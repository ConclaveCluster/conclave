# A margin claimed at the NOMINAL point is an over-claim — audit it over the JOINT admissible region

**The review-method lesson (Step-4 seat, earned on the DEBT-6 fix).** When a change adds an admission /
validity guard whose ceiling is **proportional to a MEASURED quantity** (a "self-calibrating" bound — the
right shape, because it avoids a box-dependent absolute), the author will almost always quote the margin
**evaluated at the nominal operating point**. That number is WRONG, and it is wrong in the unsafe direction:

> **The ceiling grows with its own denominator.** A disturbance can inflate the very expectation the guard
> calibrates against, so the widest ADMITTED case is not the ceiling at the nominal point. It must be found by
> optimising over the **whole admissible region** — the conjunction of every condition, not one at a time.

**Concretely (DEBT-6):** `admit_pair` bounds the A/B wall-time skew by `2.5 × [(T_B − paced_B) + PACING_GAP]`,
i.e. ∝ `T_B`. Each 1 ms of window-B excess buys 2.5 ms of extra skew allowance. The lead quoted a "**2.1×**
margin" from the nominal `T_B` = 460 ms. Grid-searching the joint region (`T_A ≤ 720 ms` ∧
`skew ≤ 2.5·expected`) puts the true worst at **`T_A` = 720 / `T_B` = 491.214 ms ⇒ a 228.786 ms skew** —
**1.5× larger** than the nominal point implies ⇒ the real margin is **≈1.4–1.8×** (measured 1.63×), not 2.1×.

Closed form — the max is at the crossing of the decreasing and increasing constraints:
`worst = (K/(K+1)) · (ceiling − paced_B + PACING_GAP)`, at `T_B* = (ceiling + K·(paced_B − gap))/(1+K)`.
**Keep the `+ PACING_GAP`**: dropping it gives 228.714 ms, **71 µs LOW — the UNSAFE direction** (it
under-reports a widened admitted region). Both memos shipped that slip first time round; verify a closed form
in **exact rationals**, never floats, before trusting it to sanity-check someone's grid search.

**Why this one matters more than a normal arithmetic slip:** the fix under review EXISTED to eliminate exactly
this error class (a guard that doesn't bound the quantity it claims to). Committing it one level down inside
the fix is the single most likely failure mode of any "principled bound" change. **Expect it. Grid-search it
yourself — do not re-derive from the author's formula, sweep the region numerically.**

## How to audit this class in 5 minutes

1. **Find every admission condition** and write them as a conjunction. Two conditions that each look safe can
   admit a pair neither would alone.
2. **Ask which one BINDS at the worst case.** Sweep it. If the worst case sits at condition A's boundary for
   every value of condition B's constant, then B is not the lever the author thinks it is — and any comment
   claiming "tightening B buys nothing" is probably a **non-sequitur** (B's *location* at the optimum says
   nothing about the *magnitude* it admits). In DEBT-6 the max sits at `T_A = ceiling` **identically for every
   K**, because the min of a decreasing and an increasing function is maximised at their crossing.
3. **Check the assertion can actually FIRE for the mutation its message names.** An assertion pinning an
   algebraic identity is decorative. (DEBT-6's second grid assertion could never fire on a `K` change — but it
   DOES fire if the ceiling stops being self-calibrating, so it was retitled to claim *that*.)
4. **Is the guard computed from a quantity THE DEFECT CAN MOVE?** If yes → P0. A guard derived from the
   observable under test lets a defective run push its OWN sample out of bounds and be **SKIPPED instead of
   FAILED**. In DEBT-6 the guard reads only WALL-TIMES (a 25 ns vDSO clock read against a 27 µs round-trip
   cannot move one), so it is defect-blind *for that class* — and a per-command cost inflates skew AND
   expectation equally, so the ratio → 1.0 and the guard NEUTRALISES the defect. Verify this property
   explicitly; it is what makes an environmental skip honest rather than a suppression sham-fix.
5. **Measure the SKIP RATE.** A guard that mostly skips has stopped asserting — worse than a thin margin.
   (DEBT-6: 26/26 strict path, zero exclusions, isolated and under load.)

## Two corollaries that also recurred here

- **A doc-heavy fix must be checked against its COMPANION artifacts** (`PLAN.md` ledger, `ENVELOPE.md`) or the
  contradiction is merely RELOCATED, not fixed. Worst offender: a retracted number surviving inside an
  **assertion message** — that text is what a failing test hands the next engineer.
- **A number that cannot be reproduced must never justify a decision (D3).** The lead's "loaded `T_A` ≈ 656 ms"
  — the sole stated reason for not tightening a constant — was contaminated by a concurrent agent's load
  generator, and two clean runs of the same box under the same nominal load gave **non-overlapping** ranges
  (492–540 vs 562–656 ms). That irreproducibility is itself grounds to refuse to set a constant from that data.
  Before ANY load measurement: check for foreign load processes, and reap only your OWN pids.

See [[debt6-self-calibrating-guard-must-be-optimized-over-the-joint-region-not-the-nominal-point]] (the
Step-4.5 drift seat's sibling, carrying the measured cadence coefficient and the ρ-corner correction).
