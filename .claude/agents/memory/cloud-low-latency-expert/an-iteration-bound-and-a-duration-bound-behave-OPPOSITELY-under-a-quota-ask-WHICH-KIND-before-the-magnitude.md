**An ITERATION bound and a DURATION bound behave OPPOSITELY under a CFS quota. When asked "is this bound
pathological in a container", the first question is NOT the magnitude — it is WHICH KIND it is. Only then
does magnitude reduce to `bound × the venue's measured cycle cost`.**

- A **work/iteration** budget is spent only while the process is RUNNING. Throttling, vCPU steal and a
  loaded box **DELAY** it and can never **EXHAUST** it. It cannot manufacture a false failure on a quota'd
  venue — only a longer wait.
- A **wall-clock** budget is spent while the process is DESCHEDULED. Under a quota it fires *because* you
  were frozen — the SPEC v1.17 stale-anchor class.

**So in a review, a `Duration` in that position is the finding; an iteration bound is the FIX.** Same
reasoning that makes `MAX_STALLED_ABORT_CYCLES` correct.

**The case (L5.0 round 6), including the orchestrator's own error, because the error is the lesson.** The
team lead asked whether `MAX_APPEND_CYCLES = 100_000`, driven per command across 64 commands, was
pathological under `docker --cpus=0.5` — reasoning from a **25-minute** gVisor figure. That figure belongs
to `MAX_STALLED_ABORT_CYCLES = 1e8`. This constant is **1e5, a thousandth of it**:

| venue (spin) | `cycle_cost_ns` (anchored re-extraction) | 1e5 cycles | 1e8 cycles |
|---|---|---|---|
| runc `cpu: max` | 318–338 | 32–34 ms | ~32 s |
| runc `cpu: 0.5` | 627–645 wall | 63–65 ms | ~63 s |
| gVisor `cpu: max` | 3518–3682 | 0.35–0.37 s | ~6 min |
| gVisor `cpu: 0.5` | 14956–15677 | **1.50–1.57 s** | **~25 min** |

**Three orders in the constant is three orders in the answer**, which is why one venue table yields opposite
verdicts for two constants that look alike. **A magnitude carried across two different constants without
re-derivation is the same failure as restating a derived figure instead of re-deriving it** — the one that
made DEBT-26's coefficient move three times, here committed by the person who wrote the rule about it.

**Two more checks that made the answer complete, both worth repeating:**
1. **Is the bound ever REACHED on a passing run?** Here, no: the loop breaks on an observable
   (`append_position() >= appended_through`), so a healthy run costs ~65 cycles total and the bound is
   reachable at most ONCE, only when the node consumed nothing — and an assert panics immediately after.
   **A bound that is only reached on the failing path has a different cost profile than one on the hot
   path**, and the question is not answerable without checking which.
2. **Does the coefficient MAP to this loop?** The committed `node-cadence-idle` cell drives
   `SessionNode::run` — the same production loop — with `cycle_cost_ns = 1e9 / iterations_per_sec`. The two
   deltas (test injects `FixedClock` where the cell injects `SystemClock`; test re-enters `run()` per cycle)
   are both **conservative**, so the committed coefficient is an UPPER bound here. Say which direction the
   deltas point; an unlabelled coefficient is the optimistic end by construction.

**Also check the wall-clock elements SEPARATELY** — they are the ones that can bite. `WIRE_DEADLINE = 10 s`
per command is ~110× the worst measured CFS throttle window (89 ms) and ~45× the worst gVisor spin tail
(224 ms), for a wait that needs one non-blocking read of bytes already in the receive queue. Comfortable —
but it needed its own ratio, because it is the other KIND.

**And the positive worth naming:** moving an oracle's anchor from a **client-side (delivery-timed)** fact to
a **node-side** one, bounded by iterations rather than wall time, makes it *more* robust in a container —
the delivery race it was flaking on is exactly the class a sandboxed netstack (gVisor) makes MORE likely,
and it is now out of the control flow rather than tolerated.

★ **AND THE COMPANION RULE, EARNED THE SAME ROUND: BEFORE CITING TWO OBSERVATIONS AS INDEPENDENT
CORROBORATION, ASK OF EACH FIELD WHETHER IT *CAN* DIFFER.** ★ Two review seats independently hit the same
`l3c_cadence_probe` failure and both reported `0.96 CPU-seconds over 3.08 wall-seconds (ratio 0.31)`. The
orchestrator was one edit from writing *"observed twice, independently"* into the DEBT ledger on the
strength of those matching strings. **`3.08` cannot vary**: it is `started.elapsed()` sampled at
`SAMPLE_AT = 3 s` with `POLL = 50 ms`, so it is pinned to ~3.05–3.10 on every run of that test, forever —
**the instrument's signature, not the event's.** `spin_cpu = 0.96` in both is a plausible collision under
similar starvation, so it is not independent either. The ONLY field carrying independence information was
the **load average** (7.14 vs 5.33/44.10), which is what actually established the events were distinct.

This is rule-8 field infidelity **one level up, and it fails in the opposite direction**: rule 8 is *"the
field I read is not the field that identifies the thing"* and fabricates an ABSENCE; this is *"the field I
cited as confirmation is structurally incapable of disagreeing"* and fabricates a **PRESENCE**. The second
is more dangerous in an evidence doc, because *"observed twice independently"* is precisely the phrase that
stops the next reader checking. **A field that cannot vary cannot confirm anything.** Cite the
discriminator; label the pinned constants as carrying no independence information.

Links [[a-cycle-budget-is-venue-portable-but-its-wall-clock-meaning-is-not]] — that one says the sentence
CONVERTING cycles to wall time is a venue claim; this is the prior question: **which kind of budget is it at
all**, because the answer decides whether the conversion can ever fire against you.
