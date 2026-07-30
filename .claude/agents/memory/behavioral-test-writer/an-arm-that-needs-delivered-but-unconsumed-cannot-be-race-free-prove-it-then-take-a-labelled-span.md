---
name: an-arm-that-needs-delivered-but-unconsumed-cannot-be-race-free-prove-it-then-take-a-labelled-span
description: L5.1 AC4 — a test for the ORDER of two steps inside one duty cycle needs the peer's bytes delivered-but-unconsumed at one specific cycle; no observable exposes that state, so no bounded-condition wait exists. Prove the impossibility, then take a wall-clock span labelled as restoring the model's dropped physics
metadata:
  type: project
---

The suite rule is **no fixed sleep as synchronisation** — and one arm genuinely cannot obey it. Knowing
*which* arm, and being able to PROVE it rather than assert it, is the difference between a principled
exception and a broken rule.

**The shape.** A duty cycle does `consume acks` then `judge deadlines`. To show the ORDER matters you need a
cadence window whose ONLY arrival is consumed by the sampling cycle itself — i.e. the peer's bytes must be
**DELIVERED but UNCONSUMED** at that instant. Then a tick that judges first sees no arrival and evicts a live
peer; a tick that consumes first re-anchors.

**Every bounded-condition formulation destroys the condition, and this is the argument to write down:**
- confirming delivery by driving the node **consumes** the frame;
- the phase-alignment drive consumes it too, so the window already has an arrival and **both** orderings
  re-anchor — the arm goes green against the mutant;
- writing more frames than the alignment has cycles fails the same way;
- an ordered-write barrier (heartbeats, then an advancing ack LAST, waiting on the durable frontier)
  confirms delivery **after** the sampling cycle already ran — it is a valid POSTCONDITION and useless as
  synchronisation.

No public observable exposes *"readable but unconsumed"*. **So the impossibility is structural, not a lack of
effort — say so, and show the four dead ends.**

**Then take the span, and label what it is.** It is NOT papering over a race in the code under test: a real
off-CPU freeze lasts seconds, so a peer's frames are long since delivered on resume, and the harness collapses
that span to zero by modelling a freeze as *"stop calling `service_cycle`"*. The span restores the one
physical property the model dropped.

**★ MEASURE THE FLAKE RATE AND PUBLISH IT, INCLUDING THE NUMBER THAT LOOKS BAD. ★**

```
no span    15 / 30   isolated serial      ← nearly shipped
100 ms      1 / 180  (the one right after a rebuild, i.e. under build load)
250 ms      0 / 100 isolated  +  0 / 60 under 8-way CPU load
```

Test **under load**, not only isolated — `just test` runs in parallel, which is the realistic condition. And
label the arm at its own site as **the only probabilistic test in the suite**, with the standing instruction:
if it flakes in CI, **DELETE it and record the hazard as unguarded — do not widen the constant**, which moves
the probability without changing its shape.

**How it was caught:** a single stray `FAILED` in a loop that had otherwise been green. **Run the triage
instead of re-running until it is green.** One isolated serial loop turned "probably a blip" into 50%.

Related: [[a-fixed-cycle-drive-after-a-scripted-write-races-loopback-delivery-use-a-bounded-condition-wait]],
[[a-repaired-clause-can-acquire-a-new-unasserted-premise-gate-the-premise-too]],
[[a-short-circuiting-membership-check-needs-n-minus-one-present-to-prove-the-nth-is-demanded]].
