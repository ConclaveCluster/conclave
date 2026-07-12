Testing an idle-timeout / keep-alive-liveness layer that reads an INJECTED `Clock` (trait, impl'd in
the test harness against the PUBLIC trait — never a #[cfg(test)] production seam): inject a
`ManualClock { Arc<AtomicU64> }` the test advances in LOGICAL nanoseconds (no wall-clock, no sleep),
BusySpin idle so the node samples the manual clock every idle cycle and reacts within microseconds.

THE HARD CONSTRAINT (learned by exhaustive case analysis): a `ManualClock.advance()` is INSTANT in
real time, so it can outrun the node's real-time processing of an in-flight frame. The idle-timeout
close only fires in a PURE-IDLE cycle (no ingress work) that samples an advanced clock with a stale
`last_activity`. Therefore:
 * SILENCE-CLOSES is trivially race-free: advance PAST the timeout with NO frame in flight, then
   `assert_closed` (bounded EOF read). Pair with `assert_still_open` (a bounded ~250ms WouldBlock probe,
   NOT a sleep — it treats WouldBlock/TimedOut as "open", EOF as the failure) at 0.9×timeout so a
   CLOSE-ALWAYS impl also fails — the timeout is a real threshold, not close-always.
 * ISOLATING a keep-alive as the SOLE liveness refresh across a >timeout gap is IMPOSSIBLE to do
   race-free with an instant clock + a single connection + a no-ack keep-alive: the keep-alive must be
   the last frame before the idle stretch, and advancing the clock into the timeout zone races with the
   keep-alive still being in the node's recv buffer (a sub-µs false close). Any barrier that confirms
   processing is itself a liveness-refreshing frame (a command round-trip) that MASKS the keep-alive.

THE RESOLUTION — a sub-timeout RATCHET that is BOTH race-free AND isolating: each round `advance(half
timeout)` then `send_keepalive()` then `assert_still_open()`. The bounded still-open probe doubles as a
REAL-TIME barrier (gives the node ~250ms to actually process that round's keep-alive) AND asserts "not
closed". Because every advance is only HALF the timeout from the last refreshed deadline, no idle cycle
can ever legitimately close a session whose keep-alives work — so a correct impl NEVER flakes closed.
But a NO-OP keep-alive handler leaves last_activity pinned at connect time; by round 2 the cumulative
advance reaches a full timeout and the node closes → `assert_still_open` sees EOF → RED. Six rounds =
3× the timeout of silent-but-kept-alive survival, isolating the keep-alive with zero command traffic.

EMERGENT ISOLATION across the suite covers what one test can't: the fail-closed negatives (keep-alive
with a wrong session_id / wrong length / as a pre-auth first frame ⇒ close) force the keep-alive to be
genuinely PARSED+VALIDATED (a no-op handler can't close on a wrong id), and the unlogged test (a
keep-alive burst between two ADDs leaves the running-sum response value unchanged and produces NO frame)
forces no-reply/no-state — so an implementer cannot satisfy all three with a fake keep-alive path. Add a
CORRECT-keepalive counterweight (a valid keep-alive then a command that IS answered) so the negatives
aren't passed by a close-on-ANY-keepalive stub. Prove the D14 default via a harness variant that omits
`.with_timeout` (constructor default in force) and assert the exact `DEFAULT_SESSION_TIMEOUT`.
