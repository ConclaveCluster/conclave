# D13 gVisor deep-park ceiling ≈ 1/park_max — a runtime-DRIVEN finding (bistability RETRACTED to open hypothesis)

CORRECTED 2026-07-15 after FIND-2-1 authenticated the raw b821849 logs. The original version of this file
asserted "the parked node is BISTABLE — same cell, 45× swing across two smokes" and "runtime-independent."
**Both were built on MY misattribution**: the 4-point shallow curve I credited to the gVisor B′ cell at
f3f2e98 actually belonged to `runc-cpu1-session1pod-backoff` — a different cell. Rule 8: I derived a
headline finding from a conversation-summary attribution without re-reading that cell's artifact.

THE AUTHENTICATED PICTURE (b821849 raw floor.logs, all on the old 500-lowest grid):
- gVisor cpu05 two-pod backoff: DEEP-PARK in BOTH smokes (f3f2e98 + b821849), C ≈ 1070–1072 ≈ 1/park_max
  (park_max = 1 ms). Stable across 2/2 draws, not bistable.
- runc cpu05 two-pod backoff (same quota/geometry/idle, ONLY runtime differs): SHALLOW, C ≈ 38,741.
- runc cpu1 single-pod backoff: SHALLOW, C ≈ 52,644.
⇒ The deep-park pin is gVisor-DRIVEN (36× cross-runtime split on the matched pair). Leading HYPOTHESIS
(unproven — the matrix characterizes it): the sentry's park-wake path costs enough that the loop re-parks
after every op, so each op eats ~park_max wall. D16/D13 significance: under gVisor, backoff idle costs the
FULL park period per op on the wire path — a real "get out the way" violation for that combination, and a
live input to any future D13 default-idle decision for sandboxed runtimes.
- BISTABILITY (can one arm flip attractors across runs?) is now a DISCLOSED OPEN HYPOTHESIS: runc has only
  shallow draws so far; gVisor only deep. No same-cell flip has ever been observed.

Anchor consequences that survive the correction:
- gVisor B′ cell: 250-lowest stands (2×500=1000 vs C=1072 is a 7% margin — no margin).
- The two preflight-gated runc backoff cells keep 250 on TWO honest legs: cross-runtime comparability
  (shared 250+500 with the gVisor twin, for the cpu05 pair) and INSURANCE against the open bistability
  hypothesis (a runc deep-park draw would put 500-lowest back at 7%); NOT "identical deep-park physics" —
  that rationale is retracted.
- Ceiling records stay ACHIEVED-AT-INVALID; ceiling guard keys stay idle-aware. Both survive unchanged.

## Guard-coverage lesson (process-reviewer P1, survives the correction)
"The guard passed" is not a premise until "the guard EVALUATED" is established — the pre-fix ceiling
recorder EXCLUDED backoff cells, so "runc guards passed" meant structurally-silent, not evaluated-and-clear.
Widening a guard's coverage re-opens every "X passed" inference made under the narrower coverage.

## Meta-lesson (two corrections deep on one finding)
A physics narrative that EXPLAINS the data elegantly (1/park_max fit) makes misattributed data feel
authenticated. The 1/park_max ratio was real; the story built on it ("same cell, two attractors") was not.
Cross-check the CELL IDENTITY on every curve cited, not just the numbers.
