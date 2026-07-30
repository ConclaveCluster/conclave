---
name: bind-a-test-schedule-to-a-measured-floor-not-to-the-constant-under-test
description: L5.1 — a behavioural arm that must exercise a not-yet-ratified timeout cannot reference it (that file would be compile-RED); derive the schedule's STEP from a MEASURED floor the constant is bound to exceed, and state the span bound the arm therefore proves
metadata:
  type: project
---

Writing the behavioural existence proof for a TIMEOUT you must not name (naming it makes the file
compile-RED and a compile error proves nothing about behaviour) looks impossible: how long do you advance
the clock, and how often may a "still alive" peer send?

**Do not guess a schedule; derive it from a term the SPEC already records as MEASURED.**

- **The heartbeat STEP** in the *"a live-but-throttled member stays in the bag"* arm was set at 100 ms
  because SPEC records a MEASURED 213–215 ms TCP retransmit floor and binds every admissible `T` to exceed
  it. 100 ms is strictly below that floor, hence strictly below **every** timeout the slice may legitimately
  ratify — so the arm can never silently degenerate into a test of whichever number the implementer picked.
- **The cycles per step** were set against the DETECTOR's own granularity, not wall-clock: the leader samples
  its real clock once per `CLOCK_REFRESH_CYCLES`, so 64 cycles/step makes the leader's view of time advance
  in 1.6 s jumps — which has to stay well below any admissible `T` or the detector's coarseness, rather than
  the peer's silence, is what fires the timeout.
- **The total span is a stated BOUND, not a hidden assumption.** 3 000 × 100 ms = 300 s proves exclusion for
  any ratified `T < 300 s`. Say so in the file, and say that a larger `T` reds *deliberately* and is a
  FINDING rather than a number to widen. Then close the loop with a rule-7 arm in the compile-RED derivation
  file: `assert!(T < SILENCE_STEPS * HEARTBEAT_STEP)` — otherwise every other bound on `T` is a LOWER bound
  and a `T` of an hour satisfies them all while no oracle in the suite can ever watch it fire.

The same trick works for the paired arm: run the SAME schedule with `heartbeating: true/false` as the only
variable, so the two arms differ in exactly one fact and neither depends on the constant's value.

**Cost, measured:** 192 000 in-process duty cycles over real loopback sockets ran in ~1.1 s on the dev
laptop — two orders of magnitude cheaper than feared, so a "logical time" schedule this long is affordable.

Related: [[a-monotone-watermark-makes-membership-exclusion-invisible-in-commit-assert-the-backtrack-counter]],
[[a-fixed-cycle-drive-after-a-scripted-write-races-loopback-delivery-use-a-bounded-condition-wait]],
[[gate-on-physics-never-on-the-hypothesis-a-guard-can-delete-the-finding]].
