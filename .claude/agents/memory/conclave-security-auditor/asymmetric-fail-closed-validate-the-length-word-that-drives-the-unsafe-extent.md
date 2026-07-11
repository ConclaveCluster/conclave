# A framing/decode primitive is only fail-closed if it validates the LENGTH/SIZE word that drives an `unsafe` extent — not just the metadata fields — and it must be done at the slice that BUILDS the decode substrate, not the slice that first makes it untrusted

L1's `FrameReader::poll` (`bench/src/framing.rs`) originally validated `version` and `typ` fail-closed
but TRUSTED the `frame_len` read from the commit latch — the word read FIRST and the one driving
`payload_len = frame_len - HEADER_LEN` and the `unsafe from_raw_parts` payload extent. This is an
**asymmetric fail-closed posture**: sound only while the producer is trusted (same-process at L1), a
memory-safety BLOCKER the moment an untrusted producer appears (L2 persisted record / L4 peer frame):
- `frame_len < HEADER_LEN` ⇒ `payload_len` underflows to ~2^64 ⇒ a ~16 EB slice ⇒ OOB read / UB.
- a large `frame_len` ⇒ the payload slice reads up to ~2 GB past the allocation ⇒ cross-frame/heap
  disclosure.

THE RULE. When a slice first builds the decode substrate (the frame format + the poll/decode path
that L2/L4 untrusted input WILL flow through), the length/size word that governs an `unsafe` extent
must be bounded fail-closed **before any header/payload access**:
```rust
let aligned_len = align_up(frame_len, FRAME_ALIGNMENT);
if frame_len < FRAME_HEADER_LEN || offset + aligned_len > capacity { return DecodeError; }
```
Do it at the substrate slice (L1), not the slice that first makes it untrusted (L4) — the same
"the fix is free and mirrors production" discipline that resolved the S0.3 `O_EXCL` (create side) and
S0.4 `O_NOFOLLOW` (reopen side) lessons. The bound is a couple of predicted branches; the drift gate
reads it as ≈0.

WHY IT ESCAPES REVIEW. version/typ being validated makes the code LOOK fail-closed; the unvalidated
length word is invisible until you ask "what happens when the WRITER is the adversary?" A code trace
that only reads the happy path (a valid frame always has a valid `frame_len`) misses it. Always locate
the value that drives every `unsafe` size/offset and confirm it is bounded independently of the fields
that merely tag the frame. Companion write-side lesson (FIND-1-7): the `FrameTooLarge` guard must bound
`payload_len` BEFORE the `HEADER_LEN + payload_len` add (a post-overflow guard wraps to a tiny value
and admits a ~2^64 `payload_mut()` slice); use `saturating_add` for the reported diagnostic length.
