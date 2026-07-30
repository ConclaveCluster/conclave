# A rule-7 oracle must gate the DOMINANT term — an honestly-disclosed weaker bound is still an oracle that green-lights a broken value

**Earned at L5.1, FIND-1-3 — upgraded from WARNING to BLOCKER by the orchestrator, because the acceptance
criterion's deliverable was the BINDING, not the constant.**

A ratified timeout `T = 4 s` was derived as `2 × window(1.32 s measured) + RTO(215 ms) + 2×RTO(430 ms)
= 3.285 s`, plus headroom. Its executable oracle gated four clauses — and **`T = 1.5 s` passes every one**:

```
T >  RTO_FLOOR       1.500s >  0.215s   PASS
T >= CADENCE + RTO   1.500s >= 1.200s   PASS
T >= I + RTO         1.500s >= 0.715s   PASS
T <  300 s                              PASS
```

**And `T = 1.5 s` breaks the design on the target venue.** A healthy idle member's OBSERVED gap is
`sender_window + detector_window ≈ 1.05 + 1.05 = 2.1 s` on the measured container figures — so every healthy
idle member is falsely excluded *simultaneously*, and at n ≥ 3 the estimate falls below `k` ⇒ total commit
stall on a perfectly healthy cluster. The exact failure the rung existed to prevent, admitted by the rung's
own guard.

**The asymmetry, stated as a ratio (rule 1): the oracle gates 1× the SHORTEST (derived, 985 ms) window where
the design uses 2× the LONGEST MEASURED (1.32 s) one — 2.68×, on the single largest term of the sum.**

## The trap: the disclosure that reads like diligence

The file *honestly disclosed* the weakness — *"read the AC5 clause as a floor under the floor."* That
disclosure is what made it survive review: it looks like rigour, and it converts a defect into a known
limitation. **But CLAUDE.md rule 7 is precisely that this split does not hold** — *"the plan says X"* and
*"the code does X"* are two different facts until something checks them against each other. A disclosure
binds a reader; only an assertion binds an editor.

## How to apply

1. **Compute the RATIO between what the test gates and what the doc derives.** If it is not ~1, the oracle
   is not binding the parameter — it is binding a weaker relative. Write the ratio down (rule 1).
2. **Identify the DOMINANT term of the derivation and check it is the one gated.** Here the `2 × window` term
   was 80% of the sum and was the term the oracle did not bind.
3. **Test the oracle with a BREAKING value, not with the shipped one.** *"The shipped constant passes"* proves
   nothing about the guard. Pick the largest wrong value you can and see if it is refused — that is the
   measurement, and it takes one arithmetic check.
4. **A test that passes a value has FAILED TO REFUSE it, not agreed with it.** Never cite a passing oracle as
   ratification of a number derived elsewhere.
5. **When the derivation uses a MEASURED term the oracle lacks, add it as an input row with its status** —
   do not approximate it with a term you happen to already have.
