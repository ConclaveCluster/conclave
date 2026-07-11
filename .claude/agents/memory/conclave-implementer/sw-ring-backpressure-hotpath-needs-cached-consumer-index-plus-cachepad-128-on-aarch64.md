# A single-writer ring's back-pressure hot path must CACHE the consumer index and CACHE-PAD it (align 128 on aarch64) — an unconditional shared load + false-shared line is a measured D4 tail defect

The L1 framing ring (`bench/src/framing.rs`) originally did TWO cross-core things on EVERY
`try_claim` that the bare `rtrb` ring floor does not, and the D10 recording flagged them as a REAL
D4 breach (FIND-1-9): 1M framed p99.9 = 2615ns vs the ring's 1241ns = 2.11× (> D4's 2×), with the
1M across-box spread ballooning to 30× (vs the ring's tight 1.96×) — the signature of framing's
extra per-round-trip cross-core coherence traffic under the shared-mask CFS lottery.

ROOT CAUSE (two complementary costs, both per-claim, cheap uncontended so `min`≈ring but they stall
the tail):
1. **Unconditional `read_position.load(Acquire)`** of the reader-owned shared atomic EVERY claim.
   rtrb reads the consumer index only when its cached copy says "full", so a one-in-flight round-trip
   pays ZERO cross-core reads/claim; the framed writer paid one.
2. **False sharing:** `read_position` sat on the SAME 64-byte line as the immutable
   `ptr`/`capacity`/`mask`/`layout` (8+8+8+16+8=48 bytes). The writer reads ptr/capacity/mask every
   claim; the reader WRITES read_position every poll → the reader's store invalidates the writer's
   immutable-field line every round-trip (a coherence miss).

THE FIX (rtrb `cached_head` + crossbeam/rtrb `CachePadded` lineage — the hardened standard, D9):
- **Cache the consumer index:** add a PLAIN writer-local `cached_read_position: u64` (no atomic, no
  alloc, no lock/CAS, no clock — INV-ZALLOC/SW/CLOCKFREE preserved). Back-pressure tests the CACHED
  value first; only on a cache-miss does it RELOAD `read_position.load(Acquire)`, refresh the cache,
  and re-check → still lapped ⇒ Backpressured. Reload rate ≈ 1 per ring-capacity-of-writes (~1/64 for
  a 1 KiB probe ring), matching rtrb.
- **De-false-share:** wrap the atomic in `#[repr(align(128))] struct CachePadded(AtomicU64)` so it
  occupies its OWN cache line. USE 128, NOT the design-doc's example 64: the D10 box is Graviton3
  (aarch64) and the dev/smoke box is Apple Silicon (aarch64), both with 128-byte spatial-prefetch
  PAIRS — 64 would leave read_position in the same prefetched pair as the immutable fields on exactly
  those cores. This mirrors crossbeam/rtrb `CachePadded`'s per-arch table (128 on x86_64/aarch64,
  vendored privately in rtrb 0.3.4 `src/cache_padded.rs`, not re-exported ⇒ hand-roll the newtype).
  Over-aligning a once-per-ring struct wastes only a few bytes.

CORRECTNESS (the argument a security re-reviewer will demand): the cache is a stale LOWER BOUND on the
true `read_position` (the reader only advances it forward). So the cached admit condition is
NUMERICALLY IDENTICAL to the fresh check but evaluated against a value ≤ the true position ⇒ it only
ever NARROWS what is admitted (a strict subset of the fresh-load admits) ⇒ fail-closed preserved (never
overwrites unread committed data). HAPPENS-BEFORE: a cache-HIT admit relies on the Acquire that SET the
cache (happens-before is durable + transitive), which already ordered the reader's consume/zero of the
reused offset's latch before that Release publish — so no fresh Acquire per admit is needed. The
pre-existing back-pressure test passes UNCHANGED: fill-without-reading, cache init 0, reader never
advances → cache says back-pressure at the same point → reload confirms read_position still 0 →
Backpressured, no overwrite; same OBSERVABLE behavior.

METHOD LESSON: this class of hot-path overhead is INVISIBLE to unit tests (behavior is identical) and to
a loaded dev box (noisy tails swamp it) — only the D10 pinned-Graviton tail-vs-rate curve + drift gate
surfaces it, and it presents as a tail/spread blowup at the throughput knee (here 1M), NOT at `min`
(the uncontended min stayed ~41-83ns throughout). "Measure the floor, then defend it" is why FIND-1-9
was deferred-to-measurement in review and CONFIRMED by the recording. Seen at L1 (2026-07-11).
