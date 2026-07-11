# Wall-clock timing tests: widen the upper-bound ceiling, never lower the jitter-monotone floor

A timing test that proves "Backoff actually PARKS" has two kinds of bound:
- a LOWER bound on the escalate burst (`ESCALATE_FLOOR_MS`) — jitter-MONOTONE
  (park/sleep can only INFLATE elapsed), so it cannot flake low; it is the
  load-bearing teeth ("a never-parking impl finishes in µs and fails").
- an UPPER bound / ceiling on the no-park bursts (`NO_PARK_CEILING_MS`) — the
  FLAKE-PRONE direction: scheduler preemption on a loaded box can push elapsed
  UP and trip it.

Fix for the flake (FIND-4-1, L2 `conclave-core/tests/idle_strategy.rs`): WIDEN
the ceiling substantially (5 → 30 ms) so preemption can't trip it, but keep it
STRICTLY BELOW the floor. Buy the separation by raising `ESCALATE_CALLS` so the
guaranteed park grows huge (80 → 240 calls ⇒ ~201 ms guaranteed park), then
raise the floor into the new gap (10 → 100 ms, still ≤ guaranteed sum, ~2×
margin). Teeth preserved: floor met by real escalate & failed by never-park;
ceiling < floor so a never-RESETTING impl (escalates into park ≥ floor) still
exceeds the ceiling. Relative teeth (escalate > spin, reset < escalate) are the
robust primary guard — a ~200 ms gap vs µs.

Ladder math for `IdleStrategy::backoff()` (10 spin, 20 yield, park 1µs→1ms
doubling): N zero-work calls ⇒ (N-30) parks = ~1 ms ramp (idle_count 30..39) +
(N-40) × 1 ms sustained. So N=240 ⇒ ~201 ms guaranteed lower bound on elapsed.

NEVER lower `ESCALATE_FLOOR_MS` to dodge a flake — that erases the "actually
parks" teeth. Only widen the ceiling and grow the guaranteed park.
