A structural counting-clock drift oracle (prove added liveness work is O(idle-gaps), not O(commands),
when REUSING a committed tail baseline) needs an arm IN THE REGIME THE BASELINE WAS RECORDED — a
saturated arm alone is not enough and can be GREEN while the measured regime is RED.

WHY (L3.1b-002, a drift reviewer caught what the Step-2 saturated arm missed): a per-command clock read
that fires ONLY on the idle→command transition (a "quiet-transition" defect) is INVISIBLE to a saturated
pipelined burst (~0 inter-command gap ⇒ ~0.001 reads/command, GREEN) but present at ~1.0 reads/command
in the committed `session-tcp-rt` regime, which is a SYNCHRONOUS ping-pong under `BusySpin` at open-loop
10k/50k rates (a genuine ~20-100µs idle gap between commands). Reuse-of-baseline honesty must be proven
in the regime the baseline was recorded in, not just a convenient saturated one.

THE SECOND ARM: drive a synchronous ping-pong under the RULER idle strategy (`BusySpin`, not backoff)
with a read-`CountingClock`; each iteration send ONE command, blocking-`read_exact` its response (THAT
read is the synchronization), then a precise inter-command PACE ~= the 10k period (~100µs). Snapshot
`read_count()` at the first response and after the last (brackets the paced window, excludes pre/post
idle sampling). Assert reads_during_window < N/2 AND every response == the order-sensitive running sum
(so a low read count can't be bought by dropping/reordering apply work) AND reads>=1 (clock is wired).

TWO calibration keys, both confirmed empirically on the dev box:
 * PACE with a spin-wait (`Instant::now()` loop + `spin_loop()`), NOT `thread::sleep`: a coarse OS timer
   can overshoot a 100µs sleep to ~1ms, which inflates the node's per-gap cadence reads (cadence =
   total_cycles/CLOCK_REFRESH_CYCLES) and can push the CORRECT code over the budget = a FALSE RED. This
   is PACING to reproduce an open-loop offered rate, NOT sleep-as-synchronization (design-sanctioned).
 * Budget = N/2 ("< one clock read per two commands") directly refutes a per-command read. It centers
   ~2x above cadence-only (~0.2/command on a fast box, less on macOS) and ~2x below the per-command
   defect. Measured: round-1 quiet-transition code read the clock 3999× across 4000 ping-pong commands
   (exactly ~1.0/command) ⇒ FAILS budget 2000; the fix (COMMAND uses cached value, real read only on the
   KEEPALIVE path / cadence) is cadence-only ⇒ PASSES. Keep the saturated arm too — it stays valid; the
   two are complementary (saturated = busy cadence, ping-pong = idle-gap regime).
