---
name: an-off-by-one-in-the-probe-not-the-engine-needs-a-scripted-peer-acking-one-chosen-frontier
description: L4.1b AC1 — when the completion-key off-by-one lives in the PROBE, no engine-level scripted-probe test can catch it; drive the REAL probe against a scripted socket peer that acks exactly ONE chosen frontier and read the bite off the engine's VERDICT
metadata:
  type: project
---

L4.1b (the DEBT-16 pipelined rig) shipped a VERIFIED hazard: the rig keys each pending sample on
`Log::append`'s return, which is the frame **START**; the ack carries the applied **END** boundary. So
`P_i <= A` completes every sample one frame early and, at the zero-loss drain, the FINAL append counts
complete while its frame is un-acked — the D17 zero-loss oracle greens a lost tail frame.

**★ THE TRAP: the engine's predicate is `key <= A` under BOTH keyings. ★** The off-by-one is in what
`offer()` RETURNS, not in how the engine compares. So a test-local scripted probe (the natural instrument
for CO/FIFO/drain properties) is structurally incapable of catching it — you write the keys yourself, so
you cannot mutate them. The AC that says "a mutation to the naive keying must FAIL this test" therefore
forces the test to drive the **REAL probe**.

**The construction that works (deterministic, no threads-with-timing, no sleeps):**
- The test binds loopback and plays BOX B by hand: write the bench-layer preamble with the REAL producers
  (rule 3), send the real `REPL_JOIN{0,0}` with the production codec, read the leader's streamed bytes,
  and write **exactly ONE** `REPL_ACK` at a chosen frontier, then never ack again.
- Pick the frontier that is simultaneously `end(frame_1)` and `start(frame_2)` — the ONE value that
  separates the two keyings. Assert `k1 > 0` (literal-free: the naive first key is the log-start 0),
  `k1 <= frontier`, and `k2 > frontier` (the naive `k2` EQUALS the frontier).
- For the engine-level bite, ack `(n-1) * frame` and run the real engine: correct keying ⇒
  `Invalid(LostSample)` with `point.n == n-1`; naive keying ⇒ the last sample completes and the verdict
  flips to a pass. Put the DIFFERENTIAL CONTROL (ack the full `n * frame` ⇒ NOT LostSample) in the SAME
  test, or "LostSample" proves nothing.

**Generalizes:** whenever the hazard is in a value a component RETURNS rather than in the consumer's
comparison, the test must own the OTHER end of the wire, not the component. A scripted peer that emits ONE
carefully chosen observation beats any number of statistical arms — and it stays deterministic because the
peer is a thread doing blocking reads terminated by the probe's own socket close, never a timed one.

See also [[decouple-sustain-fragile-e2e-from-throughput-not-by-weakening]] (assert the verdict CLASS, not
`Valid`, so host load cannot flip either arm) and
[[socket-kill-peer-resilience-test-drives-loopback-deterministically-and-uses-a-post-death-batch-so-a-stall-is-a-clean-assert]].
