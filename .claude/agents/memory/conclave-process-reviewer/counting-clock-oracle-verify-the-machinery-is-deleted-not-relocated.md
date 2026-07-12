When a round-1 BLOCKER is an iteration-count/idle-cycle PROXY for elapsed time (e.g. L3.1b's
`was_quiet`/`QUIET_IDLE_CYCLES`/`consecutive_idle_cycles` machinery that flaked under CFS contention),
the fix must DELETE the machinery, not RELOCATE or rename it. VERIFY the deletion is total, not moved:
`grep -rnE 'was_quiet|QUIET_IDLE_CYCLES|consecutive_idle' <crate>/` must return NOTHING (a relocated
proxy under a new name is a SHAM_FIX). At L3.1b the convergent root fix replaced the proxy with a
DISPATCHED-FRAME signal (`IngressActivity{None,Command,Keepalive}` threaded from `ingress_poll` into
`on_cycle`): a valid KEEPALIVE reads the clock FRESH UNCONDITIONALLY (off the measured path, so
contention cannot stale the anchor), a COMMAND uses the CACHED value (no clock read — keeps the reused
baseline honest). The signal-by-dispatched-frame beats the signal-by-idle-cycle-count because the count
is contention-sensitive while the dispatched frame is not.

The co-equal drift oracle for a "no per-command clock read" claim is a COUNTING-CLOCK (injects a
`Clock` impl that `fetch_add`s a shared counter per `now_nanos()`; the count is a wire-EXTERNAL
observable, never a node internal). CRITICAL: a saturated-burst arm (backoff, ~0 inter-command gap)
CANNOT SEE a per-command read that only fires after an idle GAP — you need a SECOND arm in the MEASURED
regime (synchronous ping-pong under BusySpin with a precise spin-wait `pace()` reproducing the recorded
open-loop offered-rate gap, e.g. ~100µs for 10k/s). Budget `< N/2` reads directly refutes a per-command
read (which is >= N). Verify the arm entangles a running-sum value check so a low read count can't be
bought by dropping/reordering apply work. Budget PLACEMENT for the gate environment (cadence reads scale
with duty CYCLES, so ~ window/(cycle_cost·CLOCK_REFRESH_CYCLES) — env-sensitive) is the drift expert's
(Step 4.5) remit; the process reviewer confirms the arm EXISTS, is non-vacuous, asserted-not-printed,
RED-before/GREEN-after, and NOT weakened by the implementer.
