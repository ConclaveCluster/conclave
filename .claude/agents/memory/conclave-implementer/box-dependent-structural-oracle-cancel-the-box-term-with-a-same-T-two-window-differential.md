# A structural drift oracle with an ABSOLUTE budget that is secretly box-denominated: cancel the box term with a same-`T` two-window DIFFERENTIAL, never raise/calibrate the budget

DEBT-5: the paced measured-regime clock-read oracle
(`session_liveness_clock_drift.rs::the_measured_ping_pong_regime_incurs_no_per_command_clock_read`)
asserted a FIXED, COMMAND-denominated budget (`reads < PINGPONG_COMMANDS/2 = 2000`)
while the correct read count is CADENCE/CYCLE-denominated (the node samples the real
clock once per `CLOCK_REFRESH_CYCLES` duty cycles, so reads ≈ `T / (cycle_cost · 1024)`
scale with the box's per-cycle speed). ⇒ a materially-faster-per-cycle box could carry a
REPRESENTATIVE-length window past the budget and false-FAIL a CORRECT node. A latent flake
(safe-direction, but the zero-flake standard makes it a real defect once the fleet changes).

THE FIX — an algebraic DIFFERENTIAL that cancels the box term (NOT a raised budget, NOT a
per-box calibration; both weaken/complicate the oracle):
- Run TWO windows over the SAME paced wall-duration `T`: window A = `N` commands one
  `PACING_GAP` apart; window B = `N/2` commands at DOUBLE the gap (so B spans the same `T`).
- The wall-time-driven cadence reads — the ONLY box-dependent quantity — appear in BOTH
  windows and SUBTRACT OUT. What survives `reads_A − reads_B` is purely the per-command term
  the oracle tests for.
- Assert `reads_A − reads_B < N/4`: a per-command clock read adds `N` to A and `N/2` to B ⇒
  `≈ +N/2` (RED); correct code gives a small box-STABLE residual ≪ N/4 (measured ≈ +86–136 vs
  the 1000 ceiling on the dev box) ⇒ GREEN. Box-independent BY CONSTRUCTION — no absolute
  budget remains to scale with box speed. `DIFFERENTIAL_CLOCK_READ_CEILING` REPLACES the old
  fixed budget; do not keep both.

Subtleties that matter for the drift reviewer:
- The design predicted `reads_A − reads_B ≤ 0`; reality is a small POSITIVE residual, because
  window A has 2× the commands ⇒ more command-processing wall-time ⇒ `T_A > T_B` ⇒ a few more
  total cadence reads (this outweighs window B's higher idle-spin read RATE). The residual is
  `≈ (N/2)·ρ/1024` with `ρ` = duty-loop iterations per round-trip — a WORK RATIO, box-stable
  (R and cycle_cost scale together), ≪ N/4. STATE THIS HONESTLY in the docstring (Forbidden
  Pattern 10 — the "≤ 0" claim is false; describe the small box-stable residual).
- Keep the AC7 starvation guard, now as the CROSS-WINDOW COMPARABILITY bound: the cancellation
  holds only when BOTH windows hit their shared paced `T` (`T_A ≈ T_B`). A starved window
  (client descheduled ⇒ wall-time balloons, reads don't) breaks the cancellation ⇒
  retry/environmental-skip (RUN INVALID), never a FAIL. BOTH windows must be within the ceiling.
- Thread `seq`/`running` A→B and across retries (the node fail-closes non-monotonic `seq`, so
  each window/retry EXTENDS the stream, never resets to seq=1); check every response = the
  order-sensitive running register sum (a low read count must not be buyable by dropping work).
- ZERO product-code change: this is a test-oracle change; `conclave-core/src/*` and the reused
  `session-tcp-rt.json` baseline stay byte-identical. Verify: differential passes with the
  strict path printed, AND under 16 CPU / 12 `yes` spinners it environmental-skips cleanly
  (reap EVERY spinner by PID — build the test binary first so the spinner window covers only
  the run; confirm none orphan to PPID 1; a prior round leaked spinners and faked a bench fail).
