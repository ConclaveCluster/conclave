The L3.1a drift oracle diffs a TRANSPORT-DOMINATED layer (~14 µs TCP) against a RECOMPOSED prior:
`compose_prior(transport, software) -> RunArtifact` sums each transport curve point with the
software floor's LOWEST-rate point per field and keeps `max_throughput = transport.max_throughput`
(the bottleneck), then feeds the existing D4 `diff_cross_layer` and D12 `diff_cumulative`. Unit-test
the composition in isolation with inline fixtures (like `diff_cumulative_envelope.rs`): assert the
EXACT additive offset per field (transport rate + software LOWEST point) so a "match-by-disjoint-rate
⇒ zero offset" or "use software's highest point" impl is caught, and assert `max_throughput ==
transport's` (NOT the software's higher one, NOT a sum) — the bottleneck teeth.

GOTCHA for the D12-p99-GATING isolation fixture (the shape that separates D12's ≤3×-on-p99 from D4's
≤2×-on-p99.9, the way L2's `l2_candidate_d12_p99_gating.json` did): when the TRANSPORT dominates and
`p99 ≈ p99.9` in the composed prior, a pure-D12-p99 breach is IMPOSSIBLE. You need
`3×floor_p99 < candidate_p99 ≤ candidate_p99.9 ≤ 2×composed_p99.9`, but tail ordering forces
`candidate_p99.9 ≥ candidate_p99`, so it collapses to `3×floor_p99 < 2×composed_p99.9`; with
`p99 ≈ p99.9 ≈ T` that is `3T < 2T` — false. Craft the SYNTHETIC transport fixture with a FAT TAIL
(`p99` FAR below `p99.9`, e.g. transport 10k p99=1000 / p99.9=14000) so `3×floor_p99` (~4350) sits
well below `2×composed_p99.9` (~29400) and a candidate p99=5000 / p99.9=15500 breaches D12's p99
while passing D4's p99.9. Document the fixture as a gate-LOGIC fixture (synthetic, not measured), and
verify each candidate trips exactly ONE axis by hand-computing the composed prior AND composed floor
(software.lowest and ring.lowest each add their per-field offset). Same NoBaseline/exit-code +
`DISCLOSE D12` process-boundary assertions as the L1/L2 cross-layer gate; the recomposition CLI flag
names are a coordination point (assert exit code + report substring, not a verdict enum).

The committed drift oracle test (data-dependent, intended-RED until the D10 recording) PANICS if the
new baseline is missing — never skip-if-missing — so the co-equal oracle is a real asserted diff.
