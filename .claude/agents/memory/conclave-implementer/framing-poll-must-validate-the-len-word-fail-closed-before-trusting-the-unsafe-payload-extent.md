# A length-word-latch ring reader must fail-close on the len word BEFORE it drives the unsafe payload extent; and the negative CLAIM latch store is Relaxed at L1

The L1 framing ring (`bench/src/framing.rs`) reads the per-frame `AtomicI32` latch FIRST, and
that same value drives `payload_len = frame_len - HEADER_LEN` and the `unsafe from_raw_parts`
extent. Validating `version`/`typ` (fail-closed) but TRUSTING the len word is an ASYMMETRIC
fail-closed posture and a memory-safety break the moment the producer is untrusted (an L2 persisted
record / an L4 peer frame — the exact substrate L2/L4 flows through):
  * `frame_len < HEADER_LEN` underflows `payload_len` to ~2^64 (a ~16 EB slice).
  * an oversized `frame_len` reads past the allocation (~GB OOB).
FIX (round-2 FIND-1-6): right after `let frame_len = latch as usize;` (and `aligned_len =
align_up(frame_len, ALIGNMENT)`), BEFORE any header/payload access:
```rust
if frame_len < FRAME_HEADER_LEN || offset + aligned_len > self.shared.capacity {
    return PollOutcome::DecodeError; // fail-closed: malformed length word
}
```
Sound because `frame_len <= i32::MAX` (the i32 latch) ⇒ `align_up` can't overflow and `offset +
aligned_len` can't overflow usize. Legit frames always pass (never-wrap guarantees a committed frame
fits `[offset, offset+aligned_len) ⊆ [0,capacity)`; a padding frame's `remaining_to_end == capacity
- offset` so `offset+aligned_len == capacity`, not `>`). Predicted branches ⇒ the drift gate reads
it as ≈0. This is the S0.3 `O_EXCL` / S0.4 `O_NOFOLLOW` "establish fail-closed AT the substrate
slice" discipline applied to in-memory framing.

SAME BUG SHAPE on the WRITE side (FIND-1-7): `frame_len = HEADER_LEN + payload_len` overflows if a
caller passes `payload_len` near `usize::MAX`, and a size guard on the POST-overflow value passes ⇒
`payload_mut()` hands out a ~2^64 slice (OOB write). Bound `payload_len` BEFORE the add:
`if payload_len > capacity - HEADER_LEN { return FrameTooLarge }`. For a power-of-two capacity this
is EXACTLY equivalent to the old `aligned_len > capacity` (so remove that now-dead check), minus the
overflow. `capacity >= ALIGNMENT == HEADER_LEN` (constructor) ⇒ the subtraction never underflows.

RELAXED CLAIM STORE (FIND-1-10): the NEGATIVE (claimed, `-frame_len`) latch store can be
`Ordering::Relaxed`, NOT Release — at L1 no reader ACTS on a claimed latch (`poll` returns Idle at
`<= 0`, reading nothing) and the COMMIT's positive Release republishes header+payload. So the claim
store publishes no bytes a reader consumes; a Release there is an avoidable ARM `STLR` per claim. KEEP
the padding-frame store and the commit store Release (those genuinely publish visible bytes). The bare
ring's one ordered store is the COMMIT; the claim marker is bookkeeping carried for L2's scanning
consumer / L4 rebuild (which DO read the `<0` state — revisit the ordering then). Seen at L1 (2026-07-11).
