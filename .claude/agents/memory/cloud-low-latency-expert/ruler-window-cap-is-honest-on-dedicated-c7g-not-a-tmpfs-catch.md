DEBT-4 — the per-rate sample budget (`samples_for_rate`, bench/src/harness.rs) — cloud-measurement-honesty facts (2026-07-10):

1. **Capping n at a low rate is NOT a tmpfs-class mislabel.** S0.3 tmpfs was CAUSAL
   (tmpfs→noop_fsync changed the physical op, fabricating a RAM number as durability).
   Capping n changes NOTHING physical: same rate, same per-sample loop, same warmup —
   only the sample COUNT / window length. The `value_at_quantile` estimator is UNBIASED
   in n for a stationary process; fewer samples widens the CI, does not shift the point.
   RULE: a sampling-precision change is honest iff the GATED percentiles' inflators are
   dense+stationary (well-sampled in the short window); a mislabel needs a CAUSAL change
   to what's measured. Judge by "what changed physically," same lens as the tmpfs catch.

2. **Why 30s is honest for the shm 2k / udp 10k gated p99/p99.9.** At a low anchor the
   two cross-proc busy-spinners' tail is dominated by DENSE stationary events (250-1000Hz
   timer/scheduler ticks, RCU/softirq preemptions) — thousands per 30s, so the p99.9
   (60 samples above it in shm's 60k; 300 in udp's 300k) sits on a well-sampled dense
   SHOULDER and is stable. The RARE bursty events (multi-ms host/co-tenancy hiccups) hit
   only p99.99/p99.999/max — DISCLOSED-not-gated (matches the fdatasync n=5000 precedent)
   AND exactly what the two-stage N×M median-of-medians REJECTS. So the short window loses
   CI only on the disclosed extreme tail, never biases the gated floor.

3. **30s is calibrated to the c7g DEDICATED rig — the load-bearing precondition.** c7g.xlarge
   is Nitro dedicated-vCPU Graviton (non-burstable, 1 vCPU = 1 physical core, no oversub,
   near-zero steal, no live-migration). So the classic "short window misses bursty vCPU
   steal" hazard does NOT apply. Residual co-tenancy (L3/mem-bandwidth from host neighbors)
   is quasi-STATIONARY per-box (stable neighbor set over the box's short life) → captured
   in 30s, denoised across boxes by N=7. The 30s cap is COHERENT with the 7×3 structure
   because N=7 denoises placement (a per-box constant, window-independent) and M=3 denoises
   a low-noise dense-shoulder p99.9. CAVEAT to carry: if D10 ever moves to a burstable/
   shared-tenancy box (T-class, oversubscribed m-class), 30s MUST be revisited — bursty
   steal there is undersampled at 30s. Recommend NO cloud-vs-dev split of MAX_MEASURE_SECONDS
   (dev callers use --n ceilings 2000/5000 < the 50k floor → byte-identical, unaffected).

4. **Minor provenance gap (NOTE, not blocker):** committed shm/udp baselines were recorded
   at n=10⁶ (500s/100s windows); a future re-recording measures the same anchors at 30s.
   The window is DERIVABLE from the per-point `n` (n/rate), so it's disclosed-not-hidden,
   but the artifact does not explicitly stamp window-duration or budget-capped-vs-ceiling.
   Recommend a recording-note when shm/udp are next re-baselined so the v1.5 reproducibility
   comparison is apples-labeled-as-apples. [[nitro-ebs-is-nvme-and-container-var-tmp-is-ephemeral]]
