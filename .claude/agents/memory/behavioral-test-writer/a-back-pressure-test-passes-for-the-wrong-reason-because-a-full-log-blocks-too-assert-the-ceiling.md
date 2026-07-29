---
name: a-back-pressure-test-passes-for-the-wrong-reason-because-a-full-log-blocks-too-assert-the-ceiling
description: L5.0 AC8 — "the client's socket write blocks" is NOT a discriminator for a commit-gate stall; a full log blocks identically. The load-bearing assertion is WHERE it blocked (the in-flight ceiling), measured against the shipped tree
metadata:
  type: project
---

A D17 bend-not-break AC asks for "TCP back-pressures the client". The natural test — write commands until
`WouldBlock` — is vacuous unless you find out what ELSE blocks.

**MEASURED against the shipped (leader-local) tree: the probe DID reach `blocked`,** at
`append_position = 1_048_560` — the 1 MiB log FULL at 43 690 frames, `Log::append` returning `LogFull`,
ingress ABORTing, buffers filling. Back-pressure for a reason with nothing to do with a majority. Had the
test asserted only `blocked`, it would have been GREEN at HEAD and green after, proving nothing, while its
docstring claimed it was the discriminator — the false rationale rule 1 forbids.

**The discriminating assertion is WHERE it blocked**, and it needs a public getter to be observable:
`append_position() <= MAX_IN_FLIGHT * FRAME_BYTES` (256 × 24 = 6 144) — three orders of magnitude below
where a full log stops it. Keep `blocked` as the necessary PRECONDITION (back-pressure must actually reach
the sender) and say in the docstring that it is not the discriminator.

**Two construction rules the probe still needs, or it is vacuous a second way:**
1. **Drive a leader duty cycle for every command written** — a client writing at a node nobody is driving
   blocks under any implementation.
2. **Drain every response while writing** — a client that never reads fills the node's egress, then the
   response ring, then apply ABORTs, then ingress ABORTs, and it blocks under any implementation too.

**Derive the byte cap, do not guess it.** Loopback buffering between the write and the node's bounded
receive buffer is the client sndbuf + node rcvbuf; Linux autotunes those to `tcp_wmem`/`tcp_rmem` maxima
(4 MiB / 6 MiB stock), macOS far lower. A 32 MiB cap is >3x the worst stock total, so never blocking is a
LOUD finding about the environment rather than a silent pass. Write the derivation next to the constant.

Related: [[decouple-sustain-fragile-e2e-from-throughput-not-by-weakening]],
[[split-the-step2-suite-so-the-existence-proofs-compile-at-head-and-fail-on-an-assertion]].
