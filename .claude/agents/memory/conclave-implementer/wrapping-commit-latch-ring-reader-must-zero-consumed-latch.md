# A WRAPPING single commit-latch ring: the reader MUST return a consumed latch to 0 (the 3-state latch alone is incomplete)

The L1 framing ring (`bench/src/framing.rs`, SPEC §12 rung 1) is a single-writer/single-reader
BYTE ring whose per-frame first word is an `AtomicI32` commit latch: `0` empty / `<0` claimed
(`-frame_len`, release-stored by `try_claim`) / `>0` committed (`+frame_len`, release-stored by
`commit`); the reader acquire-loads and stops at `<=0`, delivers only `>0`. The design doc framed
that 3-state latch as "the ENTIRE producer↔consumer visibility protocol" — but for a ring that
WRAPS and REUSES offsets that description is INCOMPLETE and, taken literally, is a bug.

THE TRAP (the back-pressure pre-written test exposes it): after the reader consumes N frames and
catches up (`read_position == write_position`), `read_position & mask` laps back to an offset whose
latch still holds a POSITIVE value from the PREVIOUS lap. A reader that trusts "latch > 0 ⇒ fresh
committed frame" then re-delivers a STALE frame (e.g. delivers frame 0 again at the wrap point),
failing the ordered-identity read-back. The pure 0/<0/>0 latch cannot distinguish "fresh commit"
from "stale positive from last lap".

THE FIX (keeps the pure-latch design, no second shared counter — YAGNI over a "tail" position):
the READER returns a consumed frame's latch to `0` (Relaxed store) as it consumes it — on a DATA
delivery AND a PADDING skip — BEFORE publishing the advanced `read_position` (Release). So a reused
offset reads `0` (empty) until the writer re-commits there. Soundness: the writer only re-claims an
offset once its back-pressure Acquire-observes the advanced `read_position`, and the reader's zero
is program-order-before that Release publish, so the zero happens-before any writer re-store — never
a concurrent write to one latch. The zero can be Relaxed (visibility carried by the read_position
Release/Acquire); the commit/claim latch stores stay Release, the poll load stays Acquire.

Frame-length subtlety (Aeron lineage): store the EXACT unaligned `frame_len = HEADER_LEN +
payload_len` in the latch; deliver `frame_len - HEADER_LEN` payload bytes; advance the cursor by
`align_up(frame_len, ALIGNMENT)`. That way a sub-8 payload never leaks its alignment padding, and
the wrap PADDING frame's latch is the full remainder span (a multiple of 8). NEVER-WRAP: if
`aligned_len > remaining_to_end`, write a committed PADDING frame over the remainder and place DATA
at offset 0 — check back-pressure on the WHOLE reservation (`remaining + aligned_len`) up front so a
wrap+data either fully fits or returns Backpressured atomically. `HEADER_LEN == ALIGNMENT == 8`
guarantees the remainder always fits a padding header.

Expect this to RECUR at L2 (the log/apply loop consumes this ring — a scanning consumer that reads
`<0` claimed vs `0` empty distinctly) and L4 (replica rebuild scans committed frames). The `unsafe`
shared-buffer contract (split `&mut` writer/reader handles + per-frame latch Release/Acquire ⇒
`unsafe impl Send+Sync`) mirrors `probes/shm.rs`'s mmap+atomics pattern. Seen at L1 (2026-07-10).
