# A ratified-config oracle that CONFLICTS with an existing anti-fake guard: escalate, then reconcile with a rule-1b premise record + a compensating tighter bind

## The situation (L3C-4 buckets 2+3 — the matrix.json ratified-parameter oracle)

Binding newly-ratified config values (smoke-calibrated offered-rate anchors) surfaced that they CONTRADICT an
existing anti-fake manifest assertion: a B′ guard forbade any offered rate below the campaign floor (5000) on
a non-`backoff`/`open` cell, but the ratified config deliberately puts low anchors on quota'd `cpu=0.5`
spin/none cells — because a tight quota + the gVisor netstack push the sustainable ceiling BELOW the campaign
floor (measured C≈558 for session), so the low rates are the ONLY sustainable ones, not the parked-node
insurance the guard assumed. The guard was correct when written; a new MEASUREMENT invalidated its premise.

## What to do (and NOT do)

1. **Do NOT silently relax the guard** — especially when the assigner said "don't weaken any existing
   assertion." ESCALATE: state the conflict, the root cause (which measurement invalidated the premise), the
   exact cells that trip it, a one-line reconciliation, and the compensating control. Ask before editing.
2. **Reconcile so the SYSTEM ends up STRICTER, not weaker.** Here: relax the guard for quota'd cells
   (`cpu != "max"`) but ADD two new binds the old guard never had — an offline `2×min(rates) ≤ C` check vs the
   smoke-measured ceilings, and a `require_preflight` venue tooth. The low-anchor domain is now bound HARDER
   than before; the relaxation only removes a premise the data falsified. Keep the part of the old restriction
   the data did NOT touch (an unquota'd high-ceiling cell still can't carry a sub-floor anchor).
3. **RULE 1b — a guard relaxation MUST record what changed, in the guard's own docstring:** (a) the original
   premise, (b) the measurement that invalidated it, (c) the new tighter binding that replaces it, (d) what
   restriction stays. A future reader must see a premise CHANGE, not a silent hole. A relaxation without this
   record is exactly the "delete the guard to fix the bug inside it" hazard.

## Two mechanics that made the oracle real (reusable)

* **Source a `main`-guarded shell runner to unit-test its real function offline (rule 3b).** A runner whose
  bottom is `if [ "${BASH_SOURCE[0]}" = "${0}" ]; then main "$@"; fi` can be `. sourced` from a self-checking
  test script that then calls one internal function (e.g. `require_preflight`) with synthetic inputs
  (`PREFLIGHT`/`MATRIX` env + a synthetic receipt/matrix), driving the REAL function, not a mirror. Wrap it in
  a Rust `#[test]` (`Command::new("bash").arg(script)`, assert exit 0), the `l3c_smoke_windowed_field` pattern.
  A function that `exit`s on refusal (via a `die` helper) must be run in a `( subshell )` and branched on with
  `if`, so the exit doesn't kill the test.
* **The evidence-shell guard forbids `2>/dev/null`, `2>&1`, and `|| true` even in TEST scripts** (stderr is
  evidence; never swallow a failure). To ASSERT on a refusal's stderr, redirect it to a FILE
  (`2>"$errfile"` is allowed) and grep the file — never `err=$(cmd 2>&1 >/dev/null)`. Keep the literal tokens
  out of comments too, so a raw reviewer grep stays clean.

Related: [[shared-predicate-equals-existing-gate-proven-by-real-gate-biconditional-over-curated-samples]],
[[two-stage-median-guard-rig-median-of-medians-ne-flat-pool]].
