When measuring a duty loop's ITERATION COST (`floor --probe cadence`, DEBT-7's `cycle_cost`), do not end
the run with the node's own liveness timeout (`with_timeout(duration)` and let it close its own silent
connection). That is CIRCULAR: timeout detection carries up to one `CLOCK_REFRESH_CYCLES` window of
slack, and the cadence IS the quantity being measured — the window boundary would be fuzzed by the
measurand, and under `--idle backoff` (≈1 ms/park ⇒ a ~1 s cadence window) the overshoot is enormous.

Instead inject a COUNTING CLOCK that doubles as the stopwatch: the liveness duty already calls it on the
cadence, so it can count reads (`iterations = clock_reads × CLOCK_REFRESH_CYCLES`, EXACT for a
client-free run — no keep-alive, so cadence reads are the only reads) AND flip the `stop: &AtomicBool`
that `SessionNode::run` already polls every cycle. No stopper thread, no timer thread — which matters,
because the structural anti-M1 test pins EXACTLY ONE OS THREAD (a merely-SLEEPING stopper thread hides
from a CPU check but not from `ps -o nlwp=`). Set `with_timeout` ≫ duration so the liveness duty runs
(its per-cycle cost is part of `cycle_cost`) but never FIRES: `DEFAULT_SESSION_TIMEOUT` is 10 s and the
probe's connection is silent by design, so a node left at the default TRUNCATES a `--duration 20` cell
to 10 s — and a truncated run's `cycle_cost` is IDENTICAL to a healthy one's (the rate divides by real
elapsed time), so only an explicit `valid = iterations > 0 && wall_ns >= duration_ns` catches it.

Also: take the external `Instant::now()` BEFORE constructing the clock, so the measured `wall_ns` can
never come out a few hundred ns SHORT of the requested window and mark a healthy run truncated.

"Client-free" (the anti-M1 property) means no client THREAD, no client TRAFFIC, no child process — NOT
"no socket". The real duty cycle's `ingress_poll` does a non-blocking recv EVERY iteration and that
syscall DOMINATES `cycle_cost` (~363 ns of it; a socketless loop measures ~10–20 ns) and is exactly what
gVisor's netstack inflates. A socketless imitation measures a loop that does not exist. Seen at L3.C-1.
