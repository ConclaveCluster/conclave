# Ask WHICH LEGITIMATE EXPERIMENT DOES THIS GUARD FORBID — a guard can delete the very finding it protects

## The rule (now CLAUDE.md rule 6, and it generalizes far past the flag that produced it)

> **A cell may pre-register its expected outcome — but you may only GATE on it where the outcome is
> PHYSICS, never where it is the HYPOTHESIS. Gating on the hypothesis DELETES THE REFUTATION.**

Caught THREE guards in one slice (L3.C-1), each of which would have destroyed the experiment it was
written to protect. Every one looked obviously correct in review:

1. **The naive-cell trap ate the CONTROL.** "A spin cell under a quota that recorded ZERO throttling
   proves nothing — refuse it." Sound. But the `cpu=2.0` cell **is the unthrottled control**, added
   deliberately so it would NOT throttle (it separates VENUE cost from QUOTA cost). Every 2.0 spin cell
   died, and with them the only thing that made the matrix interpretable.
2. **The symmetric fix ate the REFUTATION.** Fix (1) with `--label-expect-throttle yes|no`, refusing a
   contradiction in either direction. Sound for SPIN, where throttling under a tight quota is *physics*
   (a busy loop wants a whole core). **Fatal for BACKOFF, where throttling IS the hypothesis**: D13
   *predicts* a parked loop does not exhaust its quota, so a backoff cell that throttles is **D13 refuted**
   — the single most valuable result available — and the guard would refuse it as a *fault*. The operator
   reads an empty row and concludes "nothing to report", when the runtime's core assumption just broke.
   FIX: a third value `open` = "this is the question; DISCLOSE loudly, never gate". Permitted only where
   the answer is genuinely open; REFUSED for spin cells, where `open` would be a back door re-opening (1).
3. **A residual check would have eaten the gVisor finding.** `wall − cpu − throttled ≈ 0` must hold for a
   spin cell. But under gVisor the Sentry burns CPU on our behalf, so the identity is EXPECTED not to close
   — and that non-closure is itself the hypothesis-(b) evidence we went there for. Disclosed, never gated.

## How to apply it

For EVERY guard you write, ask **"which legitimate experiment does this forbid?"** Then check each cell /
input the system is *designed* to produce:
* Is the property being gated a CONSEQUENCE of the configuration (physics — gate freely), or is it the
  QUESTION the experiment asks (hypothesis — disclose, never gate)?
* Same guard, same wording, can have OPPOSITE epistemic status in two cells. `spin`+quota ⇒ throttling is
  physics. `backoff`+quota ⇒ throttling is the hypothesis. The flag reads identically in both.
* A three-valued pre-registration (`yes` / `no` / `open`) is the shape that makes the distinction
  structural rather than a convention someone must remember.
* **Write the anti-back-door arm too**: `open` must be REFUSED where the expectation is physics, or it
  becomes "label it open and publish anything".

SMELL: a guard whose failure mode is "we publish nothing" feels safe, and is therefore under-reviewed. But
an experiment that refuses its own most interesting result has failed *more* expensively than one that
publishes a bad number — because nobody is looking for the missing row.

Related: [[hand-written-fixtures-validate-nothing-feed-the-real-producers-output]],
[[structural-impossibility-beats-every-runtime-cross-check]].
