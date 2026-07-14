# L3.C-3 R2 / DEBT-7: D3's window bracket removes the `E/I` term for the DEBT-7 coefficient — and the WALL/in-pod-KERNEL numbers never touched the collector window in the first place.

R1 defect (mine, unanimous): `host_cpu_cycle_cost = U_pod/I = c_true + E/I`, U_pod = pod-LIFETIME usage, E = boot CPU
charged to the pod quota (sentry+gofer under gVisor). Additive ns/iter offset INVERSELY ∝ I ⇒ worst on backoff (I~1.9e4).

**R2 fix = D3 window bracketing. WRITE THE RATIO:** the gate now differences `usage(after) − usage(before)`,
before = last collector sample ≤ begin-mark mtime, after = first ≥ end-mark. Residual becomes
`c_true + (CPU during slack_before + CPU during slack_after)/I`, slack ≤ one poll interval (50ms @ 20Hz).

**Why E_slack ≈ 0, not ≤50ms of a core:** boot completes SECONDS before `floor` runs; the begin mark is stamped
at the loop start (sweep: AFTER probe construction; cadence: just before the µs socket setup). The last collector
sample ≤ begin lands ~≤50ms before begin but WELL AFTER boot, so `usage(before)` already contains all of E and E
CANCELS. slack_before CPU = floor's own env-capture (µs); slack_after = the JSON artifact write (~ms). So the
residual is bounded by floor's trivial pre/post work, NOT boot.

**THE COEFFICIENT NEVER USED THE COLLECTOR WINDOW ANYWAY.** DEBT-7's coefficient is the runc/cpumax/spin cadence
cell's WALL `cycle_cost_ns = wall_ns/iterations` (probe's OWN clock over its OWN loop) OR the in-pod kernel
`cpu_cycle_cost_ns` (floor's OWN tight pre/post `cpu.stat` capture) — BOTH immune to the collector bracket. Only
the gate's HOST-derived `pod_cpu_cycle_cost_ns` (host_witness) uses the bracket, and it is the disclosed
second-witness, not the coefficient. Arithmetic: SPIN I=5.5e7 ⇒ residual ≤ ~1e8ns/5.5e7 ≈ 1.8 ns on 364 (0.5%);
BACKOFF I=1.9e4 ⇒ pessimistic ~1e6ns floor-work/1.9e4 ≈ 53 ns, disclosed-not-gated, NOT the coefficient, and the
D13 verdict reads `nr_throttled` over the window, never `pod_cpu_cycle_cost`. **⇒ D3 is a FULL fix, not half.**

**Coefficient cell = `runc-cpumax-cadence-spin`** (matrix.json line 6): unquota'd (cpu=max ⇒ Burstable, `nr_periods=0`
is a FACT — D4's periods tooth is conditioned on `quota.is_some()`, verified [E:local-03]), single-threaded (the
cadence probe runs SessionNode::run in ONE thread + a permanently silent socket; no pacer, no echo thread),
sentry-free (runc). Margin = c_meas/c_crit = 364/223 ≈ **1.63×** (K=CLOCK_REFRESH_CYCLES cancels — see the DEBT-7
K-invariance memo). Gate does NOT refuse it (unquota'd ⇒ no periods tooth, no throttle, no quota mismatch).

**host_witness fires ONLY for cadence artifacts** (`iterations_nonzero() && wall_ns` — sweep RunArtifacts carry
neither), so the D10 residual-vs-amplification split (`runc && spin` ⇒ residual, else `cpu_amplification_x1000`)
only ever sees single-threaded cadence cells. Correct: gVisor cadence (pod slice ~10 runsc threads) and backoff
(park is neither cpu nor throttled) both correctly get amplification, not the −100% residual.

**Two real gaps found (both P2, campaign-safe):** (1) l3c-verify's `Cell` struct has NO `idle` field and no
`deny_unknown_fields`, so the cadence artifact's recorded `idle` is SILENTLY DROPPED — the gate never binds it to
`--label-idle` (rule-7: two facts, nothing checks them; runner ties them so campaign-safe). (2) the matrix
demand-oracle derives ring/framed = 1000mc "a sweep probe wants ~1 core", but BOTH spawn a busy-spinning echo
thread (`std::hint::spin_loop`) ⇒ ~2000mc; safe-direction for the current matrix (all `no` ring controls at
cpu=max, all `yes` at 0.5) but a latent trap for any future bounded ring/framed `no`/cpu2 control, and a false
"derived from the code" physics claim.
