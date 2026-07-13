An open-loop busy-spinning pacer (bench/src/harness.rs measure_rate: spin_loop until the
intended send time — required by D3's open-loop method; a sleeping pacer injects its own
latency, and Aeron's own benchmark drivers busy-spin for the same reason, Ping.java:63
BusySpinIdleStrategy) consumes ~1.0 CPU at ANY offered rate. An in-process probe
therefore CANNOT be quota-characterized: the pacer shares the subject's cgroup and there
is no second process to split out (M1's two-container fix cannot reach it).

The critical subtlety (L3.C re-consult, 2026-07-13): such cells fail UNSAFE, not empty.
Because the pacer is open-loop from t0, it fires the throttle-backlog the moment runtime
returns, the AGGREGATE AC7 sustain check (n / last_completion) still passes at low
anchors, and the cell publishes a plausible RUN VALID curve whose CO-corrected tail is
the INSTRUMENT's throttle stalls. Direction of error: a backoff-labelled cell publishes a
FALSE REFUTATION of park-under-quota (the pacer exhausts the quota the parked subject
spared — and a throttled backoff cell passes the naive-cell trap, which inspects spin
labels only); a spin-labelled cell publishes a FALSE CONFIRMATION (the subject would
throttle anyway, so the manufactured result agrees with the hypothesis). Never assume
AC7/an authenticity gate catches this class.

How to apply: any quota'd/containerized measurement must keep the load generator outside
the subject's cgroup (two-container pod on runc; two PODS under gVisor per the
pod-level-cgroups lesson; separate boxes for cross-node — Aeron's AWS benchmark
discipline). In-process probes run only at a genuinely generous tier (limit ≥ busy-thread
count + 1). Related: the gVisor Sentry is a "pacer" no split can evict — its CPU lands in
the pod cgroup and must be disclosed as product-faithful, not subtracted.
