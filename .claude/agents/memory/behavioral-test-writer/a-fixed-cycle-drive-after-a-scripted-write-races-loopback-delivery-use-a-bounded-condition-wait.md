---
name: a-fixed-cycle-drive-after-a-scripted-write-races-loopback-delivery-use-a-bounded-condition-wait
description: L5.0 — driving a fixed small number of duty cycles after a scripted peer writes a control frame is a flake generator; loopback delivery is not instant. Wait on the OBSERVABLE the frame produces, bounded by an iteration count
metadata:
  type: project
---

Single-thread-driving both ends of a loopback pair feels deterministic — no threads, no sleeps — so it is
tempting to write "peer writes an ack, drive 4 cycles, assert". **MEASURED: it races.** A 512-ack run
failed at frame 3 with the observed frontier exactly one boundary behind, because the bytes were not yet
readable when those four `read`s executed. Frames 1 and 2 had worked, which is the signature of jitter
rather than of a wrong expectation.

**The fix is not "drive more cycles"** — that is the same bug with a bigger constant. Wait on the
OBSERVABLE the frame is supposed to produce, bounded by an ITERATION count (never wall-clock):

```rust
fn await_reaction(&mut self, position: u64, stream: bool) {
    for _ in 0..ACK_DRIVE_CYCLES {          // 50_000 — generous; normally exits in a handful
        if stream { self.link.replicate_poll(&self.log); }
        self.link.ack_poll(&self.log);
        self.peer.pump();
        if self.link.is_closed() || self.link.follower_durable() == position { return; }
    }
}
```

Two design points that make this shape work for REFUSAL arms as well as acceptance arms:

- **The wait covers BOTH outcomes** (`is_closed() || frontier == position`), so an accepted ack and a
  refused one each exit promptly. When neither happens the wait simply RETURNS — the caller's assertion
  reports it, and its message is the one a reader needs ("an ack that neither advanced the frontier nor
  closed the link has been silently SKIPPED"). Do not panic inside the wait; you would replace a good
  message with a bad one.
- **A duplicate ack satisfies the condition on entry** and so is not observed to be consumed. That is
  fine if the test follows it with a further DISTINCT ack whose acceptance is asserted — the duplicate's
  refusal would then show up as a link that closed. Prove consumption by consequence, not by waiting for
  an event you cannot see.

Generalises to any test that scripts one end of a socket and drives the other: `write` returning `Ok(n)`
does not mean the peer's next `read` will see the bytes.

Related: [[an-off-by-one-in-the-probe-not-the-engine-needs-a-scripted-peer-acking-one-chosen-frontier]],
[[socket-kill-peer-resilience-test-drives-loopback-deterministically-and-uses-a-post-death-batch-so-a-stall-is-a-clean-assert]].
