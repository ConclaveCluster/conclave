# A tree in active flux + the racy `run()`-vs-async-peer assertion (L4.1a)

**Step-4 seat, L4.1a.** Two coupled lessons from reviewing the replication LAYER while the loopback wiring
file was being edited underneath me.

## 1. VERIFY THE TREE IS NOT MID-EDIT — re-stat, and pin your verdict to a state
`replication_loopback.rs` mtime moved 21:04 → 21:13 → 21:14 DURING the review. My first `cargo test`
caught a genuinely FAILING test (`assert!(opened)`) + a `cargo fmt --check` RED (3 spots) — while task #96
was already marked "full gate green". A later in-flight edit fixed both before I finished. **Always
`stat -f '%Sm %N'` the changed files at the START and again before the verdict; if mtime moved, RE-RUN the
gate and state explicitly which state your verdict binds to.** A "completed" task marker is NOT evidence the
gate is green — the task was closed on a red tree. Tell the orchestrator to re-run `just ci` on the SETTLED
commit, not the reviewed snapshot.

## 2. REMOVING A RACY ASSERTION IS NOT A SHAM FIX **IFF** the property is proven deterministically elsewhere
The failing test asserted a `LeaderNode::run()` loop had streamed to the follower before it self-terminated
on the CLIENT's EOF — a RACE (follower JOIN + client commands arrive on two different sockets; `run` exits
on `session.is_closed()`, indifferent to follower join timing). The fix DELETED that assertion and renamed
the test to `..._and_self_terminates`. On its face "delete the failing assert to go green" = SHAM_FIX. It is
NOT, here, because the follower-convergence-through-the-composed-node property is proven **deterministically**
by a sibling test that drives `service_cycle()` in a bounded loop until `follower.acked_position() == target`
then asserts byte-identity. **The discriminator: does a DETERMINISTIC sibling still bite the property the
racy assert covered?** If yes → correct zero-flaky root-causing (a `run()` loop that terminates on one peer's
EOF must not assert an async other-peer outcome — that belongs on the manually-driven `service_cycle`). If no
→ SHAM_FIX. Always locate the sibling and confirm the coverage moved, don't just accept the deletion.

## 3. A `run()` wrapper CAN be tested deterministically — pre-buffer the whole input + an EOF
`FollowerNode::run`/`LeaderNode::run` (thin `loop { duties; stop; idle }`) were flagged "untested wrappers".
They are testable flake-free: pre-buffer the entire stream + `shutdown(Write)` so `run` reads all, applies,
then self-terminates on the EOF read — no thread, no sleep, no timing assert. Leaving the THREADED concurrent
run to a separate threaded-AC seat is a sound tradeoff, but the single-cycle `run` wiring itself should be
(and here was) covered. Don't accept "run is trivial, untested is fine" when a pre-buffered-EOF drive exists.

## 4. The leader-side D17 EOF-close branch is the one that hides untested
For a leader/follower duplex duty, the resilience code (`Ok(0) => closed` on peer EOF; `run` deliberately
NOT exiting on `link.is_closed()`) is easy to build and easy to leave with ZERO coverage — the happy-path
wiring test only asserts `!is_closed()` on a VALID stream. When the composition shape is SETTLED in the same
slice, "the socket half of the kill-peer AC is deferred" no longer holds (its stated precondition —
"once the composition shape is confirmed" — is now met). Flag the untested reachable resilience branch.
