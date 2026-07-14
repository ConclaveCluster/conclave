# A prompt-suggested tuning constant must be re-derived against the un-editable fixture that pins it

When a task hands you a concrete numeric constant to "just pick" (a cap, a threshold, a K), do NOT type it in
verbatim — the constant is almost always pinned by an EXISTING un-editable oracle's fixture, and the prompt's
suggested value can contradict it. The oracle is the contract; the prompt is not.

DEBT-10a: the invocation prompt said "the oracle constrains `20 < K < 2000`, so a small integer like K=10 or
K=8 is right." Those two clauses contradict each other (8 and 10 are below 20). The real bound came from
reading the un-editable `l3c_gate_r2_fixes.rs`: its slack-ambiguous arm uses `common/hostfacts.rs`'s default
`SAMPLE_SLACK_NS = 1 s` per side ⇒ exactly `2 s / 100 ms = 20` CFS periods, and asserts that bracket PUBLISHES.
So `slack > K` with K=8/10 would REFUSE it and break the must-survive test. I computed the fixture's actual
slack (20 periods), honored `20 < K < 2000`, chose K=100 with a cadence rationale (≥10 Hz ⇒ ≤1–2 periods; a
1-Hz-degraded collector ⇒ ~20 and still legitimately brackets; 100 = 10 s ≫ that yet ≪ the 200-period window),
and flagged the prompt discrepancy in the report rather than silently picking.

Procedure: (1) find EVERY un-editable test that constrains the constant; (2) read its fixture and compute the
exact quantity the constant is compared against (don't trust the prose's "~20"); (3) pick the constant inside
the intersection of all those constraints with a physical rationale; (4) if the prompt's suggested number
falls outside, say so in the report — "the invocation prompt wins on conflict" does not license breaking an
un-editable oracle, because for `just test` to be green BOTH must pass. Earned at L3.C DEBT-10.
