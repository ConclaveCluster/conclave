Two lessons from fixing an intermittent `RUN INVALID … Unsustainable` in a floor E2E test.

**1. A FLAKE FIX CAN SILENTLY DELETE A GUARD. Ask what the flaky test was ALSO proving.**
The framed E2E swept the COMMITTED grid, so it was doing two jobs at once: (a) "the pipeline produces a
valid artifact" — its actual purpose — and (b) "the committed grid is unchanged" — the additivity oracle
protecting the D10 baseline, which it proved only *incidentally*, and only when the box happened to
sustain. Re-pointing it at a low anchor via `--rates` fixes (a) and **silently destroys (b)**: the framed
grid would have become the one committed grid nothing pins. So a flake fix must be TWO changes: re-point
the timing-sensitive test, AND add a LOAD-INDEPENDENT lock for whatever the old test was incidentally
guarding. (The lock: assert on the printed `RUN VALID`/`RUN INVALID` rate list — `run_probe` emits one line
per grid rate *whether or not it sustained* — and assert on nothing timing-related, not even the exit code.
Load cannot flip it.) Before deleting/altering ANY guard, ask "which legitimate thing does this stop
checking?" — and check whether a sibling lock actually covers it (I *claimed* one did; it pinned the RING
grid, not the framed one, and the reviewer caught me).

**2. HEADROOM MEANS HEADROOM OVER THE *LOADED* CEILING, NOT THE IDLE ONE.**
A 100k anchor looked like 15–20× headroom against an idle framed ceiling of ~1.5–2M. It still failed ~1 run
in 6 under load, because 100k budgets only **10 µs per round-trip**, and a **SPIN-based echo/peer thread can
lose its core for longer than that** on an oversubscribed box. **10k** (a 100 µs budget against ~1–2 µs of
real work) survives 8 sustained spinners, 8/8 runs. That is not a magic number: it is the **LOADED-BOX low
anchor the udp/tcp/session committed grids already use** for exactly this reason. Reuse it.

**And ALWAYS regression-test the fix against the reproduction**, not just against a green suite: run the
failing test under the load that produced the failure (`for i in $(seq 1 8); do python3 -c 'while True:
pass' & done`), several times. My first fix passed a clean suite and would have shipped a still-flaky test.
Seen at L3.C-1.
