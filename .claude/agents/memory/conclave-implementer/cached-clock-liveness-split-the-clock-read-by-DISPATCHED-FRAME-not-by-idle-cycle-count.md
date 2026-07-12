# Cached-clock liveness on a single duty loop: split the clock read by WHAT WAS DISPATCHED (keepalive vs command), NEVER by an idle-CYCLE-COUNT proxy

L3.1b keeps the node's only clock read OFF the measured command path (the reused
`session-tcp-rt` baseline + the structural counting-clock oracle both forbid a
per-command clock read). Two mechanisms were tried:

- **PURE CADENCE** (sample the real clock only every `CLOCK_REFRESH_CYCLES`=1024
  duty cycles; a keep-alive refreshes `last_activity` from the CACHED value) —
  FAILS the keep-alive liveness test: under BusySpin a ManualClock jumps half a
  timeout per round instantly, then the keep-alive arrives ~10µs later, before the
  next cadence sample, so it anchors to a stale cache → false timeout two rounds on.
- **QUIET-TRANSITION FRESH READ** (round-1 defect: track `consecutive_idle_cycles`;
  the first client frame after `>= QUIET_IDLE_CYCLES`=128 idle cycles reads the
  clock FRESH) — DOUBLY broken, caught by two reviewers:
  * At the MEASURED 10k/50k rates the node idles ~20–100µs (> 128 duty cycles)
    between commands, so `was_quiet` is TRUE when each COMMAND arrives ⇒ ~1.0 clock
    reads/command ON THE MEASURED PATH — falsifies the reused baseline (drift BLOCKER).
  * An iteration-count is a bad proxy for elapsed time: under CPU contention the
    keep-alive is processed with < 128 idle cycles ⇒ `was_quiet` false ⇒
    `last_activity` anchors to a stale ≈0 cache ⇒ false timeout ⇒ 20–33% flake under
    parallel `cargo test` (process BLOCKER).

RESOLUTION — **keepalive-only fresh read, keyed on the DISPATCHED FRAME**: thread an
`IngressActivity{None,Command,Keepalive}` from `ingress_poll` (mirror `log::ApplyPoll`
— the producer defines the poll-result type with a `work_count()`; make it `pub` so
the `pub` `ingress_poll`/`on_cycle` need no visibility churn). `on_cycle(ingress, clock)`:
  - `Keepalive` (OFF the measured path — the probe sends none) → read clock FRESH,
    reset the cadence counter, `last_activity = fresh`. UNCONDITIONAL (not gated on
    any cycle count) ⇒ never flakes under contention; costs the reused baseline
    nothing (no keep-alive is ever measured). The ONLY per-frame clock read.
  - `Command`/CONNECT (the MEASURED path) → `last_activity = cached`, NO clock read.
    The ≤1024-cycle cache lag is immaterial to a 10s timeout and conservative.
  - `None` → nothing. Keep the `CLOCK_REFRESH_CYCLES`=1024 cadence (advances the cache
    busy OR idle so an idle timeout is still detected).
DELETE `was_quiet`/`consecutive_idle_cycles`/`QUIET_IDLE_CYCLES` entirely. `on_cycle`
no longer needs `total_work` — idle still uses `ingress.work_count()` in the duty loop.

Why it works: a COMMAND never reads the clock (fixes the measured-regime drift oracle —
reads scale with duty-CYCLES/1024, not commands, ~390 vs a 2000 budget at 4000 cmds /
100µs gap on macOS); the keep-alive fresh read is unconditional so the deadline is exact
regardless of cadence lag OR scheduler starvation (fixes the contention flake — verified
6/6 green under 20 spinners on 10 cores). The lesson: distinguish the measured path from
the off-path work by the FRAME TYPE the ingress dispatched, never by an inferred
idle-duration proxy — a proxy is both wrong at the measured idle rates and non-robust
under CFS throttling.
