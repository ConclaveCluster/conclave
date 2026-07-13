# DEBT-5 RESOLVED: the A/B same-T differential cancels the DOMINANT box term; the residual is a box-STABLE ratio ρ=RTT/c_idle

The paced ping-pong clock-read oracle (`session_liveness_clock_drift.rs::the_measured_ping_pong_regime_incurs_no_per_command_clock_read`)
was DEBT-5 fragile: it asserted a FIXED command-denominated budget `reads_A < 2000` where correct reads ≈
`T_A/(c_idle·1024)` and T_A is FIXED by the 100µs pacing (~box-independent) while c_idle (one non-blocking
recv) SHRINKS on a faster box ⇒ reads scale as 1/c_idle, UNBOUNDED ⇒ false-FAIL on a fast-syscall box
(dev-box margin only ~1.5×; fail threshold c_idle < ~268ns).

THE FIX (genuinely resolves it, not cosmetic): two windows over the SAME paced wall-duration T — A = N=4000
cmds @100µs, B = N/2 @200µs — assert `reads_A − reads_B < N/4 = 1000`. Algebra (VERIFIED live, dev macOS,
5 runs: reads_A≈1350-1397, reads_B≈1225-1240, differential 125-157, T_A≈545ms > T_B≈472ms by ~72ms):
  reads_A − reads_B ≈ (N/2)·RTT/(c_idle·1024) = (N/2)·ρ/1024,  ρ = RTT/c_idle
The FIXED-gap term `N·gap_A` (the box-scaling 1/c_idle piece) CANCELS EXACTLY. The residual's ONLY source is
T_A > T_B (window A's N extra round-trips) ⇒ the systematic ~72ms = (N/2)·RTT. So the fix changes the CLASS
of box-sensitivity from unbounded-absolute (1/c_idle) to a BOUNDED RATIO ρ=RTT/c_idle (both same-box
syscall-dominated ⇒ move together). Fail threshold moves from c_idle<268ns to ρ>512 (≈ c_idle<72ns at
RTT=36µs) — ~5.6× wider fast-box tolerance. Dev box ρ_eff≈72-90, margin ~6.5-8×. REAL improvement.

TEETH (box-independent): a per-command read adds +N to A, +N/2 to B ⇒ differential += N/2 = 2000 (COMMAND-count
driven, box-invariant) ⇒ RED vs 1000 with 2× margin on ANY box. The injected CountingClock.now_nanos is a bare
`fetch_add`+load (~ns, NO syscall) so +N reads add only µs ⇒ cannot dodge the strict path via the starvation
ceiling. Backstop unchanged: `liveness_stale_anchor::a_command_cycle_reads_no_clock…` (Cell clock, 100k cmds,
≤CYCLES/256=390, 256× defect margin, cannot flake) — the always-on box-INDEPENDENT proof.

RESIDUAL CAVEAT (NOTE, safe-direction, backstopped — NOT a blocker): the fix is NOT literally box-independent
for ALL boxes. False-FAIL corner = ρ>512 WHILE RTT ≤ 80µs (the starvation-ceiling cap on a valid window) ⇒
requires c_idle < ~156ns AND loopback RTT in the ~51-80µs band simultaneously (fast syscall + slow-ish
loopback — NUMA-remote socket / contended loopback). gVisor is SAFE: its inflated RTT (>80µs) trips the
environmental SKIP, and its slow interception c_idle (>1µs) keeps ρ low — either way no false-FAIL. The
docstring/ENVELOPE "box-independent BY CONSTRUCTION" is slightly strong (the residual is a box-stable ratio,
not zero) but honestly caveated as a ratio and safe-direction. Comparability guard is per-window ≤1.8×T, NOT
|T_A−T_B| directly — looser than ideal (asymmetric mild starvation of A inflates the differential; observed
up to 262 under N=6 load), but ample margin holds.

ROUND-2 (doc-only, DEBT-5 confirming round, 2026-07-13): the "box-independent BY CONSTRUCTION" overclaim was
softened everywhere (grep: zero "by construction" survives in the test files / ENVELOPE) to "box-independent
to FIRST ORDER — the DOMINANT box-scaling term (1/c_idle) cancels, leaving a box-STABLE ratio residual
ρ=RTT/c_idle, ~5.6× from the ρ>512 corner". The class-change (unbounded-absolute → box-stable-ratio) is stated
correctly and still framed as a genuine fix (dominant term CANCELLED, not merely backstopped) — not
understated. The |T_A−T_B| comparability-bound gap (guard checks each window vs 1.8× ceiling independently,
admits ~320ms asymmetry vs ~72ms systematic) is now DEBT-6 (OPEN, optional hardening) — CORRECT disposition, a
hasty constant K is itself box-dependent (T_A−T_B≈(N/2)·RTT) so it would reintroduce DEBT-5's fragility; safe-
direction + backstopped, do NOT force it now. Cross-file agreement restored: liveness_stale_anchor.rs (module
+ per-test docstrings) and ENVELOPE §1f now call the paced arm "a SECOND box-independent proof since DEBT-5",
no residual "box-conditional CONFIRMATION". Residual range corrected "+86–136"→"+100–260" (live re-run: 113,
strict path fired, ~8.8× margin). Zero executable/src change; session-tcp-rt.json byte-identical. Doc delta CLEAN.
