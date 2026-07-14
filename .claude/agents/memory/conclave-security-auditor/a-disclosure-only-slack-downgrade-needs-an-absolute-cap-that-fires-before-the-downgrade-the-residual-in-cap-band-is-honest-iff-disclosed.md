# A disclosure-only SLACK-AMBIGUOUS downgrade (nr_throttled <= slack_periods) is only fail-closed once slack_periods carries an ABSOLUTE cap that REFUSES *before* the downgrade — but the cap does NOT close the residual masking band (nr_throttled, K]; that band is acceptable ONLY because the ambiguity is epistemically inherent (nr_throttled <= slack cannot prove window-internal throttle) AND both numbers are disclosed. A ratio bound adds no epistemic power.

DEBT-10a / FIND-3-1 (2026-07-13/14), l3c-verify.rs check_throttling `ExpectThrottle::Open if throttled`.
FIND-R2-1 had taught the gate to DOWNGRADE a D13-refutation NOTE to SLACK-AMBIGUOUS when the whole
windowed throttle count could sit in the bracketing slack (`nr_throttled <= slack_periods`). But
`slack_periods` was UN-CAPPED, so a P1-3 self-throttling collector inflates slack without bound and
LAUNDERS a GENUINE window-internal refutation of any magnitude as a published SLACK-AMBIGUOUS note. FIX
(GENUINELY_FIXED): a `SLACK_CAP_PERIODS = 100` refusal, checked FIRST in the branch:
  if slack > K { REFUSE "window-slack" } else if nr_throttled <= slack { SLACK-AMBIGUOUS } else { REFUTATION }

WHY IT IS A REAL FIX (verified, all CONFIRMED):
- Cap fires BEFORE the downgrade (`if` precedes the `else if`), so slack>K can never reach SLACK-AMBIGUOUS.
  Empirically pinned: debt10 LOOSE arm (slack=2000, thr=5) REFUSES; r2_fixes 20-period arm (slack=20,thr=5)
  still SLACK-AMBIGUOUS-publishes; (slack=1,thr=5)/(slack=20,thr=214) still print the refutation.
- Refusal is fail-CLOSED (declines to publish an un-authenticatable number) and scoped to the `open`
  DISCLOSURE arm only — the gated `yes`/`no` arms read the raw `nr_throttled>0` bool, UNTOUCHED. So no gated
  arm weakened and rule 6 is honored: the cap gates on BRACKET VALIDITY (a measurement-quality fact,
  like check_physics / check_instrument_facts), NOT on the D13 hypothesis — it refuses a refutation AND a
  non-refutation equally, so it deletes no refutation.
- `slack_periods` reads ONLY host-set values: mark MTIMES (host kernel via gofer), collector sample
  timestamps (instrument runs OUTSIDE the subject cgroup, CLAUDE rule 4), kubelet cpu.max period. The
  SUBJECT can influence NONE of them, so it can neither force a spurious refuse (DoS the campaign) nor
  inflate slack to self-mask its own refutation. Collector degradation (P1-3) is an instrument-provisioning
  fault, not attacker-reachable.

THE RESIDUAL I COULD force (P2 NOTE, disclosed — NOT a reopening of FIND-3-1): a MODERATE window-internal
refutation of magnitude M is still classified SLACK-AMBIGUOUS when a degraded-but-under-cap collector puts
slack in [M, K=100]. This is ACCEPTABLE because: (1) when nr_throttled<=slack the gate GENUINELY cannot
prove the throttle is window-internal (it could all sit in the slack) — headlining a refutation there would
be the FABRICATED refutation FIND-R2-1 exists to prevent; (2) the note DISCLOSES both nr_throttled AND
slack (not silent); (3) the P1-3 negative-cache fix keeps healthy slack ~1-2 so the band rarely bites;
(4) a ratio bound (throttle-to-slack) adds NO epistemic power — the ambiguity is inherent, only a tighter
BRACKET (healthy collector) resolves it. Marginal improvement (DEBT, not a blocker): a lower K nearer the
un-editable must-survive floor (the r2_fixes 20-period arm forces K>=20) shrinks the masking band and biases
the gate further toward refuse-and-re-run; K=100 favors permissiveness (5x margin over the 20-period
degraded-acceptable case, well below the 200-period shortest window). And/or grade the disclosure so
slack>>2 reads as a RE-RUN signal, not the same note as a genuinely-ambiguous slack<=2.

REUSABLE: for any "downgrade a gated finding to a disclosed note when quantity Q could be explained by
slack S" heuristic — (a) S MUST be absolutely capped, and the cap MUST be checked BEFORE the downgrade,
else an unbounded S launders any-magnitude Q; (b) confirm S is computed only from values the SUBJECT cannot
influence; (c) the residual (Q,K] band is only sound if the downgrade is epistemically forced (Q<=S truly
cannot prove the window claim) AND both Q and S are printed; a cap does not make a silent downgrade honest,
only disclosure does.
