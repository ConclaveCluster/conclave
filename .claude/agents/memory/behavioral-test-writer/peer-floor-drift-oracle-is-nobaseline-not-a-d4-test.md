A PEER floor probe (UDP/fsync/IPC — a "speed of light" measured alongside the ring,
NOT a layer stacked above it) has NO prior baseline to diff, so its co-equal drift
oracle is the honest NoBaseline PASS, proven behaviorally two ways: (1) the real
`floor --probe X` output is accepted by the `drift-gate` binary (exit 0), and (2) the
committed `bench/baselines/<metric>.json` is drift-gate-accepted. Do NOT re-derive the
D4 regression teeth (p99.9 >2× / throughput down >20%) per floor — they are proven
ONCE, metric-agnostically, in the differ's own tests (F7 drift_diff.rs). Re-deriving
D4 for each peer floor is wasted coupling. Different floors carry different metric ids,
so cross-floor comparison is a MetricMismatch by construction, not a drift diff. The
first real layer-vs-floor D4 comparison starts at L1 (framing through a ring).
