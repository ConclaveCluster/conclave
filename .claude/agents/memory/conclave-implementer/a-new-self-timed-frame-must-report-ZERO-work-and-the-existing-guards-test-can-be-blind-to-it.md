# Adding a SELF-TIMED frame to a duty loop: report ZERO work — and check whether the existing guard's own test can even see the difference

L5.1 gave the follower a heartbeat arm: with no advance for `HEARTBEAT_INTERVAL` it re-sends its latest
boundary. The tempting shape is to report that write as work, like every other write in the loop. It is
wrong twice over, and the second one is a guard you would silently disarm:

1. **Work is FORWARD PROGRESS.** A frame this node emitted because its own timer fired is not evidence
   the loop is keeping up with anything; counting it resets the D13 backoff ladder once per interval
   forever, on a link where nothing is happening.
2. **The bench box-B peer fails a connection CLOSED when NEITHER duty does work for `idle_timeout`** —
   the guard that stops a wedged/half-open leader connection from holding the measurement peer open until
   TCP keepalive notices ~2 h later. With the heartbeat counted as work, `last_work` is re-armed every
   interval and that deadline **can never fire again**.

MEASURED, one variable, in a throwaway copy: at a 1.5 s deadline the shipped (`0` work) build returned
`TimedOut` after **1.500 s**; with the flush reporting `1` the same call **did not return within 8 s**.

★ AND THE GUARD'S OWN UNIT TEST WAS BLIND TO IT. ★ Its `TEST_IDLE_TIMEOUT` was 300 ms — BELOW the new
500 ms interval — so it fires before the first heartbeat is even due and passes either way, while the
SHIPPED `CONNECTION_IDLE_TIMEOUT` (120 s) sits on the other side of that relation. **When you add a
periodic emitter, re-read every existing deadline test for whether its constant still straddles the new
period**, and add the arm at the shipped relation (bounded by a thread + `recv_timeout`, so the defect is
a LOUD failure rather than a hung suite).

Seen at L5.1 (2026-07-29). Related:
[[work-count-is-FORWARD-PROGRESS-not-a-frame-handled-or-a-peer-owns-your-duty-cycle-rate]],
[[an-activity-signal-is-only-as-good-as-the-syscall-that-would-have-CONTRADICTED-it]].
