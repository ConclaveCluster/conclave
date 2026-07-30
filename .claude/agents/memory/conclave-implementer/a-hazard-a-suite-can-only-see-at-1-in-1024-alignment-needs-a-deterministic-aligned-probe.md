# A hazard a suite can only see at one cadence alignment in 1024 is NOT covered by that suite — align the window deliberately and measure the differential

L5.1's AC4 arm exists to catch a leader that, recovering from its own freeze, evicts peers whose frames
are sitting unread in its own receive buffer. The suite's own disclosure was honest: it catches that
"only because the leader's cadence gives it ~1024 cycles of slack."

Measured, and the disclosure is exactly right. Moving the liveness tick from AFTER ack consumption to
BEFORE it — the real ordering defect — **red NOTHING in the whole L5.1 suite**: the sample that closes the
post-resume window lands on cycle *j* of 1024, and any *j > 1* has already consumed a buffered frame
earlier in the same window, so the arrival is credited either way. The defect is reachable only when the
sample fires on the very FIRST cycle after the resume.

**The probe that does see it (arena-only, ~40 lines):** drive the real rig until the injected
read-counting clock's `reads()` increments (a sample just fired ⇒ a KNOWN window boundary), then settle
exactly `CLOCK_REFRESH_CYCLES - 1` cycles with the peer silent, then write ONE heartbeat, leap the clock,
and drive exactly the cycle whose sample closes the window. Result: **1 quorum backtrack with the tick
before consumption, 0 with it after** — a clean one-variable differential where the suite showed nothing.

Two details that cost a run each:
- **Drive TWO cycles, not one.** A verdict reached at the END of a cycle (`progress_stalled`) is only
  observable through the NEXT cycle's commit recompute. One cycle showed 0 backtracks under the defect —
  a false pass.
- The heartbeat needs to be IN the socket buffer before that cycle; a short `sleep` is a legitimate
  DELIVERY aid here because a delivery miss makes both arms behave identically (no differential), never a
  false pass. Say so in the probe.

Seen at L5.1 (2026-07-29). Related:
[[a-mutation-matrix-measured-against-a-REFERENCE-is-not-a-measurement-of-YOUR-implementation]],
[[to-reproduce-a-scheduling-race-INJECT-ITS-EFFECT-never-try-to-win-it-and-WHERE-you-inject-is-the-experiment]].
