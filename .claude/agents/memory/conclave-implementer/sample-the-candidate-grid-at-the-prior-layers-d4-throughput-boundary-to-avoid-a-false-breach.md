# A cross-layer probe grid must SAMPLE at the prior layer's D4-throughput boundary (80% of prior max) or max_throughput quantization manufactures a FALSE D4 breach

D4's throughput half is `candidate.max_throughput >= 80% * prior.max_throughput`, and
`max_throughput_ops_per_sec` is the TOP SUSTAINED offered rate — a value QUANTIZED to the grid. If
the candidate grid has no point between the prior's max and 80% of it, a candidate that genuinely
sustains within budget is RECORDED as sustaining only the next grid point down, which can read as a
false breach.

Concrete L1 case (round-2 grid resolution): the ring floor's max throughput is 2M ⇒ D4 boundary =
1.6M. The framed grid jumped 1M→2M. A framed layer's small fixed framing add likely lands sustainable
throughput ~1.6-1.9M (WITHIN 80%), but with no grid point there it would be recorded as 1M = 50% ⇒ a
FALSE breach on a 1M-vs-2M cliff. FIX: add 1.6M and 1.8M points →
`[500k, 1M, 1.6M, 1.8M, 2M, 4M, 8M]`. This does NOT weaken D4 (the 80% threshold is unchanged) — it
just samples the throughput axis fine enough to land the edge AT the decision boundary so the D10
recording adjudicates honestly.

The extra points need NOT be shared with the prior grid: the cross-layer `diff_cross_layer` tail-diffs
only at SHARED rates, so a candidate-only rate with no matching prior point is simply not tail-compared
— it refines the throughput edge without touching the D4 tail diff. Keep the prior grid's rates
(500k/1M/2M/4M/8M) as the shared set (the emitter side of the disjoint-grid guard) and ADD the
boundary-resolution points. General rule for every future rung: put a grid point just above AND at the
prior's `0.8 * max_throughput` so the sustained edge is measured, not quantized away. Seen at L1 (2026-07-11).
