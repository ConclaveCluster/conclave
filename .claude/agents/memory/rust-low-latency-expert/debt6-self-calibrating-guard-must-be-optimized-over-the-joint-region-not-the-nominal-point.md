# DEBT-6: a SELF-CALIBRATING guard ceiling must be optimised over the JOINT admissible region — the nominal point understates the worst admitted case

DEBT-6 fixed the DEBT-5 A/B differential's guard (`session_liveness_clock_drift.rs::admit_pair`) by bounding the
residual's actual driver, the A/B wall-time skew: `0 ≤ T_A − T_B ≤ 2.5 × [(T_B − paced_B) + PACING_GAP]`, where
`(T_B − paced_B)` is window B's OWN round-trip time measured that run. Self-calibrating ⇒ the multiple stays a
DIMENSIONLESS ratio (no new box-dependent absolute — DEBT-6's own stated risk). Retaining the per-window 1.8×
starvation ceilings alongside it is CORRECT: comparability alone is UNBOUNDED (its ceiling ∝ `round_trip_b`, so a
2000 ms `T_B` would license a 4000 ms skew), and it is provably blind to a symmetric stretch.

**THE ERROR CLASS TO REMEMBER (I caught it; it is subtle and recurs):** because the ceiling is PROPORTIONAL to a
MEASURED quantity (`T_B`), the disturbance can inflate the very expectation the guard calibrates against — each 1 ms
of B-excess buys 2.5 ms of extra skew allowance. So the worst admitted pair is NOT the ceiling evaluated at a
NOMINAL `T_B`. It must be found by optimising over the JOINT region (`T_A ≤ ceiling` ∧ `skew ≤ K·expected`):
  worst skew = **(K/(K+1)) · (ceiling − paced_B + PACING_GAP)** = **228.786 ms** at `T_A`=720 / `T_B`=491.214 —
  NOT the 150.7 ms the nominal point implies. The first-pass fix over-claimed a "2.1× margin" this way — *the very
  error class DEBT-6 exists to fix, committed one level down.* Now pinned by a grid-search assertion (verified to
  bite: widening the ceiling to 2.2× ⇒ it catches a 343 ms worst skew, matching the formula to the ms).

  **DO NOT DROP THE `+ PACING_GAP`.** The crossing is `ceiling − T_B = K·(T_B − paced_B + gap)`, so
  `T_B* = (ceiling + K·(paced_B − gap))/(1+K)`. Omitting the gap yields 228.714 ms — **71 µs LOW, i.e. wrong in
  the UNSAFE direction** (it under-reports a widened admitted region). This memo carried that slip in its first
  version and the Step-4 seat caught it: a closed form in a memory file is exactly what the next seat will use to
  sanity-check someone's grid search, so a lesson whose thesis is *"a small slip in a load-bearing formula is how
  the over-claim got in"* must not itself carry one. Verify in exact rationals, not floats.

**THE BOX'S CADENCE COEFFICIENT (dev macOS, measured live, n=6 isolated — reuse this, don't re-derive):** solve the
two-window system `399.9·r_i + 120.2·r_w = reads_A` / `399.8·r_i + 50.6·r_w = reads_B` ⇒ **r_idle = 2.69 reads/ms,
r_work = 1.91 reads/ms**, so `cycle_cost ≈ 363 ns`, `ρ = RTT/c ≈ 67` (RTT ≈ 24.2 µs). Residual model
`≈ skew/(cycle_cost·1024)` VALIDATED: predicts 130 vs the 89–133 measured. Excess (disturbance) skew accrues at
the IDLE rate — the node idle-polls while the client is descheduled — so 2.69, not the 1.91 marginal rate, is the
coefficient for the worst case. Worst-admitted residual = 228.8 × 2.69 ≈ **615 vs the 1000 ceiling ⇒ 1.63× margin**.

**THE ρ>512 CORNER IS NO LONGER THE BINDING FALSE-FAIL ROUTE.** DEBT-5 recorded it, and the 1.8× ceiling's
`T_A ≤ 720 ms ⇒ 4000·RTT ≤ 320 ms ⇒ RTT ≤ 80 µs` derivation is arithmetically right. But ρ>512 assumes
skew = SYSTEMATIC. An admitted DISTURBED pair carries up to a 228.8 ms skew, which false-FAILs whenever
`cycle_cost < ~223 ns` at **ANY ρ** — a fast box with a FAST RTT (low ρ!) is just as exposed, because the skew is
jitter-driven, not RTT-driven. Do not let "we're 5.6× from the ρ corner" reassure a future reviewer.

**LOAD MEASUREMENTS ARE CONTAMINATED BY CONCURRENT AGENTS — AND DEV-BOX JITTER DATA FAILS THE D10 BAR ANYWAY.**
The lead's "loaded `T_A` ≈ 656 ms" (the sole stated reason for not tightening the ceiling to 1.6×) was taken while
ANOTHER agent's 6 spinners were live — ~12 on 10 cores. Clean 6-spinner load: `T_A` = **492–540 ms, 10/10 strict**.
ALWAYS `pgrep -x yes` / check for foreign load procs BEFORE and AFTER a load measurement, and reap only YOUR OWN
pids (a live parent process means the spinners are someone's in-flight run — killing them corrupts their data).
**The stronger conclusion the lead then drew (better than mine):** their n=8 gave 562–656 ms vs my n=10 at 492–540 ms
— **two NON-OVERLAPPING ranges, same box, same nominal load** ⇒ the dev box's *jitter* data itself fails the D10
reproducibility bar, which is an INDEPENDENT reason never to set a constant from it. Generalise: a contaminated
number is not just wrong, it is evidence the medium can't support the claim.

The real reason to defer the ceiling is its SECOND job — **slow-RTT coverage**: 1.8× admits a clean pair to
RTT ≤ 80 µs, 1.6× only to 60 µs, and gVisor's userspace netstack (L3.C hypothesis (b)) is expected to inflate
loopback RTT into exactly that band ⇒ tightening now risks a PERMANENT skip in the container venue. That is DEBT-7
(RAISED 2026-07-13, take up at/after L3.C; its two ceilings each own one consequence — STARVATION → margin,
COMPARABILITY → fast-box skip-rate). All three of my findings were accepted and fixed; DEBT-6 APPROVED.
See [[debt5-ab-differential-cancels-fixed-gap-term-residual-is-rtt-over-cidle-ratio]].
