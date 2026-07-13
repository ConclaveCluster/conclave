# A wall-clock-window starvation gate for a CYCLE-driven read-budget oracle: the ceiling must sit BELOW budget / max-node-rate, NOT a loose "sane multiple" of intended

L3.1b's measured-regime drift oracle (`session_liveness_clock_drift.rs::the_measured_ping_pong_regime_...`)
asserts `reads_during_window < MAX_CLOCK_READS_PINGPONG` (= N/2 = 2000) over a paced
4000-command BusySpin ping-pong at a ~100µs gap. It FLAKED under CPU oversubscription:
the CLIENT thread is descheduled, the inter-command gap balloons, and the BusySpin node
keeps firing its 1024-cycle cadence across the stretched gaps — so cadence reads (legit,
cycle-proportional) rise ABOVE a budget denominated in COMMANDS. A false FAIL in the SAFE
direction (a stretched window can never HIDE a real per-command read — a defect accrues
its ~4000 reads at a NON-stretched ~intended-length window), but it violates zero-flake.

FIX = AC7 discipline: measure each window's wall-clock duration; apply the STRICT budget
UNCHANGED only when the window is representative (≤ ceiling); else retry up to N attempts;
if all starve, emit a LOUD `RUN INVALID` eprintln and return WITHOUT the strict assertion
(NOT a FAIL — mirrors the floor harness's unsustainable-run exclusion). Do NOT raise the
budget. An always-on deterministic sibling oracle (single-thread `Cell`-clock, 100k Command
cycles, reads ≤ CYCLES/256) still guards the per-command-read invariant on EVERY run, so a
skip never leaves it unproven.

THE TRAP (cost me a wrong first pick of factor 3 = 1.2s ceiling): the read count is
`≈ node_read_rate × window`, and `node_read_rate ≤ its full-CPU (isolated) value`. So the
window at which even a full-rate node reaches the budget is `budget / max_rate` — on the
dev box, 2000 / ~2.5 reads/ms ≈ **790ms**. The isolated window itself is ~560–670ms (400ms
pacing + per-command processing). A loose ceiling (1.2s) FLAKES: at ~6 `yes` spinners on a
10-core box the node stays near full rate while the client is descheduled → window ~890ms
(< 1.2s, so strict FIRES) with ~2100 reads (> 2000) → FAIL. Window duration alone can't
tell "long+low-reads (node also starved, safe)" from "medium+high-reads (node fast, client
starved, dangerous)". The ONLY safe ceiling is BELOW `budget/max_rate`, so a window ≤ ceiling
can't reach the budget at ANY rate ≤ isolated. Chosen `intended × 9/5 = 720ms`: above the
isolated window (strict runs isolated + mild load) yet below the ~790ms budget-reach point
(≤720ms ⇒ ≤ ~1820 reads at full rate, ~180 clear). Verified: isolated 8/8 strict (reads
~1340); N=6 danger regime cleanly excluded; sweep N=4..16 (23 runs) zero FAIL; 16 spinners
4/4 clean environmental-skip.

Lesson: when a starvation guard gates a read/throughput budget by WALL-CLOCK window, derive
the ceiling from `budget / max_resource_rate`, not from a comfortable multiple of the
intended duration — the danger zone is asymmetric starvation (resource fast, driver slow),
which a loose multiple lets through. MEASURE the isolated max rate and the danger boundary
(reproduce the exact flake regime — here `yes` spinners, not zsh busy-loops: `yes` starves
the client asymmetrically and is what actually spikes the reads) before picking the factor.
