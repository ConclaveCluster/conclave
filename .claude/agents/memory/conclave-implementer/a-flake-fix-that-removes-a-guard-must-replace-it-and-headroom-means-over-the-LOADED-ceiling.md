Lessons from fixing an intermittent `RUN INVALID … Unsustainable` in the floor E2E tests. **Lesson 2 was
WRONG and is corrected below — it was written from a plausible model, not from the algebra, and it would
have re-introduced the very flake it claimed to fix.**

**1. A FLAKE FIX CAN SILENTLY DELETE A GUARD. Ask what the flaky test was ALSO proving.**
The framed E2E swept the COMMITTED grid, so it was doing two jobs at once: (a) "the pipeline produces a
valid artifact" — its actual purpose — and (b) "the committed grid is unchanged" — the additivity oracle
protecting the D10 baseline, which it proved only *incidentally*, and only when the box happened to
sustain. Re-pointing it at a low anchor via `--rates` fixes (a) and **silently destroys (b)**. So a flake
fix must be TWO changes: re-point the timing-sensitive test, AND add a LOAD-INDEPENDENT lock for whatever
the old test was incidentally guarding. (The lock: assert on the printed `RUN VALID`/`RUN INVALID` rate list
— `run_probe` emits one line per grid rate *whether or not it sustained* — and on nothing timing-related,
not even the exit code. **Verified: a REFUSED invocation prints ZERO machine lines, so the rate list comes
back `[]` and the lock still goes red** — which is what makes it safe to drop a redundant `assert!(success)`
at a grid-subject site.) Before deleting/altering ANY guard, ask "which legitimate thing does this stop
checking?" — and CHECK whether a sibling lock actually covers it (I *claimed* one did; it pinned the RING
grid, not the framed one). At L3.C-flakes the LOG grid turned out to be pinned by nothing at all.

**2. ★ CORRECTED — THE "PER-OP BUDGET" MODEL IS WRONG. WRITE THE SUSTAIN RATIO INSTEAD. ★**
This file used to say *"10k gives a 100 µs budget per round-trip against ~1–2 µs of real work, so it
survives a loaded box — it is the loaded-box low anchor the udp/tcp/session grids use. Reuse it."*
**MEASURED FALSE.** Under 12 CPU spinners on 10 cores, `--rates 10000` was admitted only **9/12** (ring),
**8/12** (log), **4/12** (log `--idle backoff`). The per-op budget is not the binding quantity. This is:

> A rate is SUSTAINED iff `achieved >= 0.98 × offered`, i.e. iff the sweep's last completion overran the
> nominal window `n/R` by ≤ 2.04%. Against the last INTENDED send at `(n-1)/R`, the absorbable overrun is
> **`slack = (0.0204·n + 1)/R`** — ≈2% of the sweep's WALL TIME, plus ONE INTER-SAMPLE GAP.

Consequences, all measured:
* **The pacer BUSY-SPINS to each intended send time and never sleeps** (`harness::measure_rate`), so after a
  late response it fires the backlog at the probe's ceiling and the schedule RECOVERS. **Only a stall
  overlapping the END of the window costs anything.** Mid-window stalls are absorbed.
* **The failure curve is U-SHAPED, not monotonic.** As R falls the slack grows — but so does the response
  tail, because the echo peer (and under `--idle backoff` the whole node) goes COLD between widely-spaced
  requests and must be RESCHEDULED under load (CO-corrected p99: 216 µs at 100k, 7.7 ms at 10k, 54 ms at
  1k). Failures live in the MIDDLE, and **10k sits squarely in it.**
* **The cheap HIGH anchor is a trap.** 100k passed 12/12 for ring/log-spin *in isolation* on only 0.4 ms of
  slack — it survives because the peer stays hot, which is a property of the box's spare cores, not a
  margin. It failed **12/12** for a PARKED node (backoff achieved 35_612 of 100_000: a parked node's loaded
  ceiling is far below it), and it failed inside the real test binary too.
* **`--n` cannot buy slack at a fixed rate**: `samples_for_rate(R, n≤50_000) = n`, so the window is exactly
  `n/R`. But **lowering n AND R together, at a fixed sweep length, DOES**: the `1/R` term is one whole gap,
  so `--n 5 --rates 10` carries **110 ms** of slack in a **0.5 s** sweep, where reaching a mere 41.8 ms the
  long way (`--n 2000 --rates 1000`) costs **2 s**. Where nothing reads the curve (gate scaffolding), the
  5-sample sweep is the right answer — 4× the slack at ¼ the cost.

**3. AN ISOLATED PROBE IS NOT AUTHORITATIVE FOR THE IN-BINARY CONDITION.** `--rates 100000` measured 0/12
running `floor` alone under the same spinners, then FAILED inside the test binary (achieved 80_772 of the
98_000 bar). The subject's real context is `cargo test`'s parallel test threads, not a lone process. **Run
the reproduction through the REAL test binary, ≥12×, and count.** And ALWAYS regression-test the fix against
the reproduction, never against a clean suite. Seen at L3.C-1 and again at the L3.C flake-class fix.
