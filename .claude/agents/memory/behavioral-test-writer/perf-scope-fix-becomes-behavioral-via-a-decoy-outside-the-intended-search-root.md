# Make a PERF/SCOPE fix behavioural with a DECOY outside the intended search root (and say what stays code-review-only)

## The problem (DEBT-10b, the L3.C host-facts collector)

The fix was "root the cgroup search at `.../kubepods.slice`, not the cgroup ROOT, and negatively cache a
miss (re-search ≤1 Hz)" — a PERF/robustness property (fewer dirs walked ⇒ the 100m instrument stops
throttling). Neither half is directly observable offline: "does not deep-walk every tick" needs a
call-count the binary does not emit, and I may not add one (production source is out of bounds).

## The trick — turn the SCOPE into an observable via ambiguity

Plant a DECOY that MATCHES the search glob but lives OUTSIDE the intended root:
`system.slice/kubepods-pod<uid_>.slice` (a real pod-slice name in the wrong subtree), with a DISTINCT
`cpu.max`. The over-broad search (rooted at the cgroup root) descends `system.slice`, matches BOTH the
real leaf and the decoy ⇒ `find_unique_*` sees TWO matches ⇒ `LookupFailed` (ambiguous). A correctly
SCOPED search never descends `system.slice` ⇒ one match ⇒ `Present`. So:
- **RED now**: today the real pod slice is `lookup-failed` (ambiguous) — a good cell dies.
- **GREEN after**: rooting makes the decoy unreachable ⇒ `Present` with the REAL leaf's cpu.max.

The distinct decoy cpu.max is a second tooth: a "prefer one match" cheat that still walks the wrong
subtree (doesn't fix the perf) would have to pick the real leaf to pass, and a reviewer then checks the
scope is actually narrowed. State in the doc that the decoy is NOT a production scenario — it is the
minimal input that makes the search SCOPE observable.

## The honesty half (CLAUDE.md rule 8) — write down what CANNOT be tested offline

Do NOT fake a perf assertion. The residual perf claims ("no directory walk on a repeat failure tick",
"re-search at most ~1 Hz / bounded TTL") have NO offline observable, so:
- write the STRONGEST behavioural GUARD (green now and after): an absent target is a STABLE negative
  across ticks, and a target that APPEARS is EVENTUALLY found (a negative cache must never permanently
  mask it — liveness). This catches a BROKEN cache (permanent mask / flap) but is not RED-now.
- name in the report EXACTLY what a reviewer must confirm by eye (the root joined to the narrow path; a
  timestamped negative cache re-searched ≤1 Hz). A guard that catches the regression + a named
  code-review item beats a vacuous green test that pretends to measure CPU.

## Sibling pattern: change the BRACKET WIDTH, hold the DELTA fixed (DEBT-10a slack cap)

To pin a "refuse when the window bracket is too loose" contract without a real cluster: build the series
through the shared type, then a mutator rewrites ONLY each sample's `sampled_at_unix_ns` (via the
existing `write_mutated`) so the computed SLACK changes while the counters/delta are byte-identical
across arms. Three arms force the threshold K into a range and make one shortcut unable to pass all:
LOOSE bracket + moderate internal throttle ⇒ REFUSE (RED now); TIGHT bracket + the SAME throttle ⇒
PUBLISH the genuine refutation (cap must not swallow the healthy case); SMALL-but-tight + slack-only ⇒
PUBLISH the ambiguous NOTE (never collapse every slack case into a refusal — and an un-editable prior
oracle pins the lower bound). Make LOOSE absurdly loose (10× the window) so the oracle does not
over-constrain the implementer's K.

Related: [[structural-impossibility-beats-every-runtime-cross-check]],
[[cli-flag-failclosed-test-needs-a-positive-control-or-it-passes-at-head]],
[[gate-on-physics-never-on-the-hypothesis-a-guard-can-delete-the-finding]].
