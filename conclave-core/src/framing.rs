//! The Aeron-lineage commit-latch framing ring (SPEC §12 rung L1, §9 the-log-is-one-artifact).
//!
//! This is the FIRST product-code primitive (lifted verbatim into `conclave-core` at L2, its
//! first runtime consumer — obligation (i)): a single-writer / single-reader byte ring whose
//! per-frame first word is an `AtomicI32` **commit latch** — the entire producer↔consumer
//! visibility protocol (Aeron `LogBufferDescriptor` length-word lineage). A writer
//! [`try_claim`](FrameWriter::try_claim)s an 8-aligned frame (release-storing a NEGATIVE
//! latch), writes the payload into the borrowed [`Claim`] slice, and [`commit`](Claim::commit)s
//! it (release-storing the POSITIVE frame length). A reader [`poll`](FrameReader::poll)s: it
//! acquire-loads the latch at its read cursor, stops at `<= 0` (empty or claimed-in-flight),
//! and delivers a zero-copy payload borrow for a committed DATA frame.
//!
//! The shared frame FORMAT (header layout, constants, alignment) lives in [`crate::frame`]; this
//! module is the ring's realization of it (the log is the other, over a single-thread buffer).
//!
//! # Why L1 measures this
//!
//! S0.1 measured a raw same-host hand-off (`rtrb` SPSC `u64` round-trip = `inproc-ring-rt`).
//! L1 builds the framing + commit-latch ring and measures a framed round-trip through it
//! (`framed-ring-rt`), then diffs it against the ring floor under D4. Aeron's hypothesis
//! (Log-Buffer §3): the ordered COMMIT store IS the one Release store the bare ring needed
//! anyway, so framing adds ≈0 ordered-store overhead over it. The three-state protocol also
//! writes a NEGATIVE claim marker per frame, but at L1 that store is Relaxed (no L1 reader acts
//! on a claimed latch — see below), so it is not an added ordered store; the ≈0-overhead claim is
//! a hypothesis the drift gate validates, not an assumption. (The claim marker is carried for
//! L2's scanning consumer / L4's replica rebuild, which do distinguish the `< 0` claimed state.)
//!
//! # The three-state length-word latch (design §2.2)
//!
//! The frame's first word `len: i32`, an [`AtomicI32`] at the frame's 8-aligned offset:
//!  * **`0`** — empty. The ring is zeroed at construction, and the reader returns a consumed
//!    frame's latch to `0` (see below), so a reader at a zero word stops.
//!  * **`< 0`** — claimed, uncommitted: [`try_claim`](FrameWriter::try_claim) release-stores
//!    `-(frame_len)`. A reader seeing `< 0` stops (the body is in flight, not yet visible).
//!    In L1's single-writer/single-reader in-order cadence only `0`-vs-positive is behaviorally
//!    observable (the reader stops at `<= 0` regardless), but the `< 0` claimed state is carried
//!    for L2's scanning consumer and L4's replica rebuild.
//!  * **`> 0`** — committed: [`commit`](Claim::commit) release-stores `+(frame_len)`. The
//!    release/acquire pair on THIS word makes the header fields + payload visible race-free.
//!
//! `len` stores the EXACT (unaligned) frame length `HEADER_LEN + payload_len` (Aeron frame-length
//! lineage): the reader delivers `len - HEADER_LEN` payload bytes and advances by
//! `align_up(len, FRAME_ALIGNMENT)`, so a sub-8 payload never leaks its alignment padding.
//!
//! # Returning a consumed latch to 0 (the wrapping-ring completion of the protocol)
//!
//! The ring WRAPS and reuses offsets, so a positive latch left behind by a prior lap would be
//! falsely re-delivered once the read cursor laps back to it. So the reader stores `0` at a
//! frame's latch as it consumes it (a DATA delivery or a PADDING skip), returning that offset to
//! the `0` empty state until the writer re-commits there. This keeps the pure length-latch
//! protocol (no second shared "tail" counter — YAGNI) correct across wrap: a reused offset reads
//! empty until fresh. The zero store is ordered before the reader's `read_position` publish
//! (Release), and the writer only re-claims an offset once back-pressure has observed that
//! advanced `read_position` (Acquire), so the reader's zero happens-before any writer re-store —
//! never a concurrent write to one latch.
//!
//! # Shared-buffer safety contract (design §2.4, the unsafe)
//!
//! The byte region is shared between the writer thread and the reader thread and accessed via
//! raw pointers (Aeron `UnsafeBuffer` analogue; the same cross-region mmap + atomics pattern the
//! `conclave-bench` `probes::shm` floor uses cross-process). The safety argument, discharged at
//! each `unsafe` site:
//!  * Exactly one writer ([`FrameWriter`], `&mut`) and one reader ([`FrameReader`], `&mut`) — the
//!    split handles enforce it; [`Shared`]'s `unsafe impl Send + Sync` is justified by that
//!    contract plus the latch protocol.
//!  * The per-frame [`AtomicI32`] latch's Release (commit) / Acquire (poll) establishes the
//!    happens-before that makes the plain header/payload stores visible with no data race. The
//!    reader never reads payload bytes for a frame whose latch it has not acquire-read as `> 0`.
//!  * Frame offsets are 8-aligned, so the [`AtomicI32`] accesses are 4-aligned (sound), and the
//!    allocation base is 8-aligned by [`Layout`].
//!
//! # Invariants (design §2.3; §5 forbidden-patterns bind)
//!
//!  * INV-SW single-writer/single-reader; no lock/CAS on the data path (a plain release store,
//!    never an RMW — forbidden-pattern-4).
//!  * INV-ZALLOC zero per-op heap allocation: the ring is allocated once; claim/commit/poll and
//!    the payload memcpy allocate nothing (forbidden-pattern-1).
//!  * INV-NOWRAPFRAME a frame never straddles the ring end (a PADDING frame fills the remainder).
//!  * INV-FAILCLOSED an unknown `version` or `typ` is rejected, never delivered as valid DATA.
//!  * INV-NONBLOCK back-pressure is a return code ([`ClaimError::Backpressured`]), never a block.
//!  * INV-CLOCKFREE the framing path reads NO clock/RNG (the harness engine owns timing) —
//!    determinism setup for the L2 apply path.

use std::alloc::{Layout, alloc_zeroed, dealloc};
use std::sync::Arc;
use std::sync::atomic::{AtomicI32, AtomicU64, Ordering};

use crate::frame::{
    FRAME_ALIGNMENT, FRAME_HEADER_LEN, FRAME_VERSION, TYP_DATA, TYP_OFFSET, TYP_PADDING, VERSION_OFFSET, align_up,
};

/// Why a [`FrameWriter::try_claim`] could not reserve a frame.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ClaimError {
    /// The reservation would lap the unread reader — non-blocking back-pressure (INV-NONBLOCK,
    /// AC3). The caller retries later; the ring never overwrites unread committed data.
    Backpressured,
    /// The requested frame can NEVER fit in this ring (a frame larger than the whole ring). A
    /// distinct, terminal error so a caller retrying on [`Backpressured`](ClaimError::Backpressured)
    /// does not spin forever on an impossible claim.
    FrameTooLarge {
        /// The (unaligned) requested frame length (HEADER_LEN + payload_len), saturating.
        frame_len: usize,
        /// The ring's total capacity in bytes.
        capacity: usize,
    },
}

impl std::fmt::Display for ClaimError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            ClaimError::Backpressured => write!(f, "back-pressured: reserving would lap the unread reader"),
            ClaimError::FrameTooLarge { frame_len, capacity } => {
                write!(f, "frame of {frame_len} bytes cannot fit a {capacity}-byte ring")
            }
        }
    }
}

impl std::error::Error for ClaimError {}

/// A fail-closed decode error surfaced by a [`FrameReader::poll`] handler (design §2.3). The
/// handler returns this when a delivered payload is malformed for its own codec; `poll` returns
/// [`PollOutcome::HandlerError`] and does NOT advance (fail-closed, no silent skip).
#[derive(Debug, Clone)]
pub struct DecodeError {
    message: String,
}

impl DecodeError {
    /// Construct a decode error with a diagnostic message.
    pub fn new(message: &str) -> DecodeError {
        DecodeError {
            message: message.to_string(),
        }
    }
}

impl std::fmt::Display for DecodeError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}", self.message)
    }
}

impl std::error::Error for DecodeError {}

/// The outcome of one bounded [`FrameReader::poll`] (controlledPoll-lineage: at most one frame per
/// call). The tests assert on the OBSERVABLE effect (what the handler received), not this shape;
/// the probe uses [`Delivered`](PollOutcome::Delivered) to end its response-wait spin.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PollOutcome {
    /// Nothing committed at the read cursor (latch `<= 0`): empty or claimed-in-flight.
    Idle,
    /// A committed DATA frame was validated and delivered to the handler; the cursor advanced.
    Delivered,
    /// A committed PADDING frame was skipped (cursor advanced); the handler was NOT called.
    Skipped,
    /// The frame's `version`/`typ` failed validation (AC4) — fail-closed, not delivered, cursor
    /// NOT advanced (a corrupt frame halts the reader rather than desyncing).
    DecodeError,
    /// The handler rejected the delivered payload; fail-closed, cursor NOT advanced.
    HandlerError,
}

/// The reader-published `read_position` isolated onto its OWN cache line so the reader's per-poll
/// Release store to it does NOT invalidate the writer's per-claim reads of the adjacent immutable
/// [`Shared`] fields (`ptr`/`capacity`/`mask`) — false-sharing elimination (FIND-1-9). Before this
/// wrapper `read_position` shared a 64-byte line with those immutable fields (8+8+8+16+8 = 48 bytes),
/// so every reader poll invalidated the writer's immutable-field line — a per-round-trip coherence
/// miss the D10 recording measured as the 1M framed p99.9 breaching D4 (2.11×).
///
/// Aligned to 128 bytes — the spatial-prefetch pair granularity of the aarch64 (Graviton3 D10 box /
/// Apple-Silicon dev box) and x86_64 targets Conclave measures on, matching the hardened
/// `crossbeam` / `rtrb` `CachePadded` convention (a 64-byte align would leave `read_position` in the
/// same 128-byte prefetched pair as the immutable fields on exactly those cores). Over-alignment on a
/// smaller-line arch (e.g. x86_64's 64-byte line) only pads a once-per-ring allocation by a few bytes;
/// conversely a LARGER-cache-line arch (e.g. s390x, 256-byte line) would be UNDER-aligned by the fixed
/// 128 and could still false-share — a non-concern because D11 restricts the product runtime to
/// x86_64/aarch64 managed containers, the only arches Conclave ships to. `Deref` is intentionally not
/// implemented — the two call sites (`try_claim` reload, `consume` publish) reach `.0` directly.
#[repr(align(128))]
struct CachePadded(AtomicU64);

/// The heap-allocated, zeroed byte region shared by the split [`FrameWriter`] / [`FrameReader`],
/// plus the reader-published `read_position` the writer's back-pressure reads. One allocation for
/// the ring's lifetime (INV-ZALLOC).
///
/// # Safety
///
/// See the module-level safety contract. `Send + Sync` is sound ONLY because the split handles
/// guarantee exactly one writer and one reader, and the per-frame latch's Release/Acquire orders
/// every plain header/payload access.
struct Shared {
    /// Base of the `capacity`-byte zeroed allocation. 8-aligned by `layout`.
    ptr: *mut u8,
    /// Ring capacity in bytes (a power of two).
    capacity: usize,
    /// `capacity - 1`, the offset mask.
    mask: u64,
    /// The allocation layout, retained for `dealloc`.
    layout: Layout,
    /// Total bytes the reader has consumed (absolute, monotonic). Published Release by the reader,
    /// Acquire-read by the writer's back-pressure check ONLY on a cache-miss reload (the writer
    /// otherwise tests its writer-local `cached_read_position`). The writer never writes it. On its
    /// own cache line ([`CachePadded`]) so the reader's store never false-shares the immutable fields.
    read_position: CachePadded,
}

// SAFETY: the raw `ptr` is only ever accessed through the single-writer / single-reader protocol
// (module contract): one thread holds `&mut FrameWriter`, one holds `&mut FrameReader`, and every
// cross-thread visibility is carried by the per-frame `AtomicI32` latch (Release/Acquire) and the
// `read_position` atomic. No two threads ever access the same byte non-atomically without an
// intervening happens-before, so sharing `Shared` across the writer and reader threads is race-free.
unsafe impl Send for Shared {}
unsafe impl Sync for Shared {}

impl Shared {
    /// The [`AtomicI32`] latch at byte `offset` (8-aligned ⇒ 4-aligned ⇒ sound).
    fn latch(&self, offset: usize) -> &AtomicI32 {
        // SAFETY: `offset` is a frame offset (a multiple of `FRAME_ALIGNMENT` = 8) within the
        // `capacity`-byte mapping, and the base is 8-aligned, so the pointer is 4-aligned — the
        // alignment `AtomicI32` requires. The 4 bytes lie within the allocation. Only atomic ops
        // ever go through this reference (from the writer and the reader threads), so
        // `from_ptr`'s no-non-atomic-access requirement holds for the latch word.
        unsafe { AtomicI32::from_ptr(self.ptr.add(offset) as *mut i32) }
    }

    /// Read the plain `u8` header field at `offset` (valid only after acquire-loading a `> 0` latch
    /// for the enclosing frame — the latch's Acquire orders this read after the writer's stores).
    ///
    /// # Safety
    /// `offset` must lie within `[0, capacity)` and the caller must have acquire-observed the
    /// enclosing frame's committed latch, establishing happens-before with the writer's store.
    unsafe fn read_u8(&self, offset: usize) -> u8 {
        unsafe { self.ptr.add(offset).read() }
    }
}

impl Drop for Shared {
    fn drop(&mut self) {
        // SAFETY: `ptr`/`layout` are the exact pointer/layout returned by `alloc_zeroed` in
        // `FrameRing::with_capacity` and are freed exactly once (the `Arc<Shared>` owns them).
        unsafe { dealloc(self.ptr, self.layout) }
    }
}

/// Constructs a commit-latch framing ring, splitting it into its single writer and single reader.
pub struct FrameRing;

impl FrameRing {
    /// Allocate a `cap_pow2`-byte zeroed ring and return its single [`FrameWriter`] and single
    /// [`FrameReader`] (design §2.3). ONE heap allocation (INV-ZALLOC); `cap_pow2` becomes the
    /// offset mask.
    ///
    /// # Panics
    /// Panics if `cap_pow2` is not a power of two, is smaller than [`FRAME_ALIGNMENT`], or exceeds
    /// `i32::MAX` (the latch is an `i32`). These are documented constructor preconditions (the
    /// return is an infallible tuple), analogous to a fixed-capacity queue's power-of-two contract.
    pub fn with_capacity(cap_pow2: usize) -> (FrameWriter, FrameReader) {
        assert!(
            cap_pow2.is_power_of_two(),
            "ring capacity must be a power of two, got {cap_pow2}"
        );
        assert!(
            cap_pow2 >= FRAME_ALIGNMENT,
            "ring capacity must be at least one frame alignment ({FRAME_ALIGNMENT}), got {cap_pow2}"
        );
        assert!(
            cap_pow2 <= i32::MAX as usize,
            "ring capacity must fit the i32 latch, got {cap_pow2}"
        );

        let layout = Layout::from_size_align(cap_pow2, FRAME_ALIGNMENT).expect("valid ring layout");
        // SAFETY: `layout` has a non-zero size (>= FRAME_ALIGNMENT) and a valid power-of-two
        // alignment. `alloc_zeroed` gives a `cap_pow2`-byte zeroed region (every latch starts at 0,
        // the empty state) or null on OOM, which we check.
        let ptr = unsafe { alloc_zeroed(layout) };
        assert!(!ptr.is_null(), "ring allocation of {cap_pow2} bytes failed");

        let shared = Arc::new(Shared {
            ptr,
            capacity: cap_pow2,
            mask: (cap_pow2 - 1) as u64,
            layout,
            read_position: CachePadded(AtomicU64::new(0)),
        });

        (
            FrameWriter {
                shared: Arc::clone(&shared),
                write_position: 0,
                // 0 is the true initial `read_position` (a correct lower bound — the reader
                // only advances it forward), so the first claims admit off the cache without a
                // cross-core read; see the back-pressure comment in `try_claim_with_header`.
                cached_read_position: 0,
            },
            FrameReader {
                shared,
                read_position: 0,
            },
        )
    }
}

/// The single writer of a [`FrameRing`]. `&mut` methods enforce single-writer ownership (INV-SW):
/// only one [`Claim`] can be outstanding at a time.
pub struct FrameWriter {
    shared: Arc<Shared>,
    /// Total bytes claimed (absolute, monotonic). Writer-local; the reader never reads it.
    write_position: u64,
    /// Writer-local cache of the reader-published `read_position` — a stale LOWER BOUND on its true
    /// value (the reader only advances it forward). The back-pressure check tests this first and
    /// touches the shared `read_position` atomic only on a cache-miss reload, so a one-in-flight
    /// round-trip pays ZERO cross-core reads per claim in steady state (rtrb `cached_head` lineage,
    /// FIND-1-9). Plain `u64`: no alloc, no clock, no lock/CAS, no shared write (INV-ZALLOC/SW).
    cached_read_position: u64,
}

impl FrameWriter {
    /// Reserve an 8-aligned DATA frame for `payload_len` payload bytes, writing a valid
    /// `version = FRAME_VERSION`, `typ = DATA` header and release-storing the NEGATIVE (claimed)
    /// latch (design §2.3, AC1). On a wrap a PADDING frame is written over the remainder first so
    /// the DATA frame never straddles the ring end (AC2). Returns [`ClaimError::Backpressured`]
    /// (never blocks) when the reservation would lap the unread reader (AC3), or
    /// [`ClaimError::FrameTooLarge`] for a frame that can never fit.
    pub fn try_claim(&mut self, payload_len: usize) -> Result<Claim<'_>, ClaimError> {
        self.try_claim_with_header(payload_len, FRAME_VERSION, TYP_DATA)
    }

    /// TEST SEAM (a real `pub fn`, analogous to `conclave-bench`'s `RingProbe::with_echo_transform`):
    /// reserve a DATA-shaped frame stamping a CHOSEN `version`/`typ` into the header, so the
    /// fail-closed decode (AC4) can be exercised through the real [`FrameReader::poll`] path. The
    /// clean [`try_claim`](FrameWriter::try_claim) always writes the valid `version = FRAME_VERSION`
    /// / `typ = DATA`, so a corrupt frame cannot otherwise reach the reader. Production framing must
    /// use [`try_claim`](FrameWriter::try_claim); this exists only to inject a corrupt header in tests.
    pub fn try_claim_with_header(&mut self, payload_len: usize, version: u8, typ: u8) -> Result<Claim<'_>, ClaimError> {
        let capacity = self.shared.capacity;
        // Bound `payload_len` BEFORE the `FRAME_HEADER_LEN + payload_len` add (fail-closed): a
        // caller passing `payload_len` near `usize::MAX` would overflow `frame_len` to a tiny value
        // that slips a post-add size guard and hand out a ~2^64-byte `payload_mut()` slice — an
        // out-of-bounds write. `capacity >= FRAME_ALIGNMENT == FRAME_HEADER_LEN` (constructor), so
        // `capacity - FRAME_HEADER_LEN` never underflows. This is the exact "can never fit"
        // condition — for a power-of-two `capacity`, `frame_len > capacity` iff `aligned_len >
        // capacity` — now computed without the overflow. Substrate fail-closed discipline (S0.3
        // `O_EXCL` / S0.4 `O_NOFOLLOW`).
        //
        // L3 obligation: when frame sizes become data-derived (a variable-length L3 client frame),
        // keep a max-frame bound here (Aeron termLength/8 lineage) so a frame that cannot fit even
        // after a fresh wrap returns this terminal `FrameTooLarge`, never an eternal `Backpressured`
        // livelock on an impossible claim. (L2 frames are fixed 16/8-byte constants that always fit.)
        if payload_len > capacity - FRAME_HEADER_LEN {
            return Err(ClaimError::FrameTooLarge {
                frame_len: payload_len.saturating_add(FRAME_HEADER_LEN),
                capacity,
            });
        }
        let frame_len = FRAME_HEADER_LEN + payload_len; // exact, unaligned (stored in the latch)
        let aligned_len = align_up(frame_len, FRAME_ALIGNMENT);

        let offset = (self.write_position & self.shared.mask) as usize;
        let remaining_to_end = capacity - offset;

        // A DATA frame never straddles the ring end (INV-NOWRAPFRAME): if it would, fill the
        // remainder with a PADDING frame and place the DATA frame at offset 0. `remaining_to_end`
        // is a multiple of 8 in `(0, capacity]`, so it always fits at least a padding header.
        let wraps = aligned_len > remaining_to_end;
        let total_advance = if wraps {
            remaining_to_end as u64 + aligned_len as u64
        } else {
            aligned_len as u64
        };

        // Back-pressure (AC3): reserving must not lap the unread reader. Test the writer-local
        // CACHED read position FIRST — a stale LOWER BOUND on the reader's true `read_position` (the
        // reader only advances it forward), so if the cache shows room the true value is >= the cache
        // ⇒ at least that much room ⇒ admitting never overwrites unread committed data (fail-closed
        // preserved). Only when the cache indicates back-pressure do we pay the cross-core
        // `read_position.load(Acquire)`, refresh the cache, and re-check; still lapped ⇒ Backpressured.
        //
        // This is the rtrb `cached_head` SPSC optimization (FIND-1-9): in the one-in-flight round-trip
        // the ring stays near-empty, so the cache goes stale by a full ring only ~once per
        // capacity-of-writes, making the cross-core reload fire ~1 per ring-of-claims instead of every
        // claim — matching the bare `rtrb` ring floor's cross-core cadence (the pre-fix unconditional
        // load was the extra per-round-trip cross-core read that inflated the 1M framed p99.9 past D4).
        //
        // Ordering: the Acquire that refreshes the cache still orders the reader's consume/zero before
        // any store this claim makes to a reused offset. A cache-HIT admit uses a value obtained by an
        // EARLIER such Acquire (happens-before is durable and transitive), and the admit condition is
        // numerically identical to the fresh check but evaluated against a value <= the true
        // `read_position` — so caching only ever NARROWS what is admitted (a strict subset of the
        // fresh-load admits), never widens it, preserving every safety property of the original check.
        let end_position = self.write_position + total_advance;
        if end_position.wrapping_sub(self.cached_read_position) > capacity as u64 {
            self.cached_read_position = self.shared.read_position.0.load(Ordering::Acquire);
            if end_position.wrapping_sub(self.cached_read_position) > capacity as u64 {
                return Err(ClaimError::Backpressured);
            }
        }

        let data_offset = if wraps {
            // Write and immediately COMMIT the padding frame (it carries no body, so it is visible
            // the moment its positive latch is published). It spans the whole remainder.
            self.write_header(offset, FRAME_VERSION, TYP_PADDING);
            self.shared
                .latch(offset)
                .store(remaining_to_end as i32, Ordering::Release);
            self.write_position += remaining_to_end as u64;
            0
        } else {
            offset
        };

        // Write the DATA frame header, then store the NEGATIVE (claimed) latch. The payload is
        // written through the returned Claim; `commit` publishes the positive latch.
        // Relaxed at L1: no reader acts on a claimed (<0) latch; `poll` returns Idle at `<= 0`,
        // reading nothing, and the commit's positive Release republishes the header+payload — so
        // this claim store publishes no bytes a reader consumes, and a Release here would be an
        // avoidable ARM STLR per claim. L2 revisits if a scanning consumer reads the claimed state.
        self.write_header(data_offset, version, typ);
        self.shared
            .latch(data_offset)
            .store(-(frame_len as i32), Ordering::Relaxed);
        self.write_position += aligned_len as u64;

        // SAFETY: `data_offset + FRAME_HEADER_LEN + payload_len <= data_offset + aligned_len <=
        // capacity`, so the payload lies within the allocation; this writer exclusively owns these
        // bytes until `commit` (no reader reads them before the commit Release publishes the frame).
        let payload_ptr = unsafe { self.shared.ptr.add(data_offset + FRAME_HEADER_LEN) };

        Ok(Claim {
            shared: &self.shared,
            latch_offset: data_offset,
            frame_len: frame_len as i32,
            payload_ptr,
            payload_len,
        })
    }

    /// Plain-store the `version`/`typ` header bytes of the frame at `offset`. Ordered before the
    /// enclosing latch store (program order in the single writer), so the reader's Acquire on a
    /// committed latch observes them.
    fn write_header(&mut self, offset: usize, version: u8, typ: u8) {
        // SAFETY: `offset + TYP_OFFSET < offset + FRAME_HEADER_LEN <= capacity`, within the
        // allocation; the writer exclusively owns the header bytes until commit.
        unsafe {
            self.shared.ptr.add(offset + VERSION_OFFSET).write(version);
            self.shared.ptr.add(offset + TYP_OFFSET).write(typ);
        }
    }
}

/// An outstanding frame reservation borrowing the ring's payload bytes (design §2.3). The `&mut`
/// borrow on the [`FrameWriter`] keeps at most one claim in flight (INV-SW). Writing the payload
/// then [`commit`](Claim::commit)ting publishes the frame.
///
/// Drop-abort (design §5.3, discharged at L3.1a): dropping a [`Claim`] WITHOUT committing ABORTs
/// the reservation — its [`Drop`] rewrites the frame header to `TYP_PADDING` and release-stores the
/// positive (aligned) length, so a reader SKIPS exactly this frame's span instead of wedging forever
/// at a permanently-claimed (`< 0`) latch (an Aeron `TermUnblocker`-style repair). [`commit`] DEFEATS
/// the Drop ([`std::mem::ManuallyDrop`] — commit already published the positive DATA latch, so the
/// Drop must not overwrite it with PADDING). L1 AND L2 hold NO fallible/panic-prone work between
/// `try_claim` and `commit` (the apply loop decodes BEFORE the claim and does only infallible
/// apply/encode after it, [`crate::log`] §5), so they never drop an uncommitted claim; the Drop-abort
/// is belt-and-suspenders that also readies the ring for an L3 fallible/variable-length client encode
/// held across a claim.
pub struct Claim<'a> {
    shared: &'a Shared,
    latch_offset: usize,
    /// The EXACT (unaligned) frame length, positive, released by `commit`.
    frame_len: i32,
    payload_ptr: *mut u8,
    payload_len: usize,
}

impl Claim<'_> {
    /// The reserved payload region — exactly `payload_len` bytes borrowed from the ring (zero-copy;
    /// the caller memcpy's its payload here, no allocation — INV-ZALLOC).
    ///
    /// L3 obligation: the reservation is NOT zeroed, so a caller that under-fills it before
    /// [`commit`](Claim::commit) publishes stale ring bytes (a prior lap's payload) in the tail. At
    /// L1/L2 the writers always fill the EXACT claimed length (fixed 8-byte token / 16-byte command /
    /// 8-byte response — `written == claimed` at every encode site), so no stale bytes leak; once
    /// payloads carry caller-variable length across a confidentiality boundary (L3 clients), either
    /// zero-on-claim or commit-the-written-length so no stale bytes leak to the reader.
    pub fn payload_mut(&mut self) -> &mut [u8] {
        // SAFETY: `payload_ptr` points at `payload_len` bytes inside the allocation (bounds proved
        // at claim time), exclusively owned by this writer until `commit`. No reader reads them
        // before the commit Release publishes the positive latch, so this `&mut` is unaliased.
        unsafe { std::slice::from_raw_parts_mut(self.payload_ptr, self.payload_len) }
    }

    /// Publish the frame: release-store the POSITIVE frame length into the latch (design §2.2, AC1).
    /// The Release synchronizes with the reader's Acquire in [`FrameReader::poll`], making the
    /// header + payload written before it visible race-free. Consumes the claim, ending the writer
    /// borrow so the next frame can be claimed.
    ///
    /// [`ManuallyDrop`](std::mem::ManuallyDrop) DEFEATS the [`Claim`]'s Drop-abort: commit has already
    /// published the positive DATA latch, so the Drop must NOT run and overwrite it with a PADDING
    /// frame. (`commit` and the Drop are the only two exits of a claim; exactly one fires.)
    pub fn commit(self) {
        // Publish, then suppress the Drop-abort — the frame is DATA, not aborted-to-PADDING.
        let claim = std::mem::ManuallyDrop::new(self);
        claim
            .shared
            .latch(claim.latch_offset)
            .store(claim.frame_len, Ordering::Release);
    }
}

impl Drop for Claim<'_> {
    /// Abort an uncommitted claim (design §5.3): rewrite the reservation as a PADDING frame the
    /// reader SKIPS, releasing the ring instead of wedging the reader at a permanently-claimed
    /// (`< 0`) offset. `commit` suppresses this via [`ManuallyDrop`](std::mem::ManuallyDrop); a
    /// dropped-without-commit claim (a bailed/panicked fallible encode) reaches here.
    fn drop(&mut self) {
        // SAFETY: the writer exclusively owns this reservation's header bytes until the latch is
        // published (no reader reads them before a `> 0` latch is acquire-observed), so writing the
        // PADDING `version`/`typ` here is unaliased. `latch_offset + TYP_OFFSET < latch_offset +
        // FRAME_HEADER_LEN <= capacity` (bounds proved at claim time). The positive-length Release
        // store below is the SAME publish discipline `commit` uses, so the reader either stops at the
        // still-`<= 0` latch or acquire-observes this PADDING frame and skips its `align_up(frame_len)`
        // span — never a torn read.
        unsafe {
            self.shared
                .ptr
                .add(self.latch_offset + VERSION_OFFSET)
                .write(FRAME_VERSION);
            self.shared.ptr.add(self.latch_offset + TYP_OFFSET).write(TYP_PADDING);
        }
        // Positive length ⇒ the reader treats it as a committed PADDING frame (`align_up(frame_len)`
        // is exactly the aligned span this claim reserved and advanced the writer past), skips it, and
        // returns its latch to 0 — the ring is released, never wedged.
        self.shared
            .latch(self.latch_offset)
            .store(self.frame_len, Ordering::Release);
    }
}

/// The single reader of a [`FrameRing`]. `&mut` methods enforce single-reader ownership (INV-SW).
pub struct FrameReader {
    shared: Arc<Shared>,
    /// Total bytes consumed (absolute, monotonic). Mirrors the published `read_position`.
    read_position: u64,
}

impl FrameReader {
    /// Bounded poll (controlledPoll-lineage): acquire-load the latch at the read cursor; at `<= 0`
    /// return [`PollOutcome::Idle`] (nothing committed). For a committed frame: a PADDING frame is
    /// skipped (cursor advanced, handler NOT called); a DATA frame is validated (`version`/`typ`,
    /// fail-closed on either — AC4) and delivered to `handler` with a zero-copy payload borrow, then
    /// the cursor advances and the new `read_position` is published (Release) so the writer's
    /// back-pressure sees progress. A consumed frame's latch is returned to `0` (see the module doc)
    /// so a reused offset reads empty.
    pub fn poll(&mut self, mut handler: impl FnMut(u8, u8, &[u8]) -> Result<(), DecodeError>) -> PollOutcome {
        let offset = (self.read_position & self.shared.mask) as usize;
        let latch = self.shared.latch(offset).load(Ordering::Acquire);
        if latch <= 0 {
            // 0 empty, or < 0 claimed-in-flight: the reader stops (design §2.2).
            return PollOutcome::Idle;
        }

        let frame_len = latch as usize; // exact (header + payload_len)
        let aligned_len = align_up(frame_len, FRAME_ALIGNMENT);
        // Fail-closed length bound (symmetric with the version/typ validation below), applied
        // BEFORE any header/payload access: the latch is the value that drives the unsafe payload
        // extent, so a malformed `frame_len` must be rejected before it is trusted. `frame_len <
        // FRAME_HEADER_LEN` would underflow `payload_len = frame_len - FRAME_HEADER_LEN` to ~2^64
        // (a ~16 EB slice); an oversized `frame_len` would read past the allocation. `frame_len <=
        // i32::MAX` (the i32 latch) ⇒ `align_up` cannot overflow, and `offset + aligned_len` cannot
        // overflow usize. Sound today (the L1 writer only stores valid lengths), but this makes the
        // fail-closed posture symmetric for L2/L4, where the producer (a persisted record / a peer
        // frame) is untrusted.
        if frame_len < FRAME_HEADER_LEN || offset + aligned_len > self.shared.capacity {
            return PollOutcome::DecodeError; // fail-closed: malformed length word
        }
        // SAFETY: the latch acquire-load above (> 0) established happens-before with the writer's
        // commit Release, so the header bytes written before it are visible; `offset + TYP_OFFSET`
        // lies within the allocation.
        let typ = unsafe { self.shared.read_u8(offset + TYP_OFFSET) };

        if typ == TYP_PADDING {
            self.consume(offset, aligned_len);
            return PollOutcome::Skipped;
        }
        if typ != TYP_DATA {
            // Unknown typ: fail-closed (AC4). Do NOT deliver, do NOT advance — a corrupt frame
            // halts the reader rather than desyncing.
            //
            // L2/L4 obligation: at L1 AND L2 the ring producer is trusted (a single in-process
            // writer — the driver / the node thread), so a permanent halt on a corrupt frame is
            // correct. Once the producer is untrusted (an L2 persisted record re-read at L6 / an L4
            // peer frame), this DecodeError / HandlerError no-advance halt becomes a DoS vector — a
            // single malformed frame stalls the reader forever. It then needs a skip/recovery policy
            // (advance past the poison frame), not an eternal stall. Owner rung: L4/L6.
            return PollOutcome::DecodeError;
        }

        // SAFETY: as above — visible after the acquire load; within the allocation.
        let version = unsafe { self.shared.read_u8(offset + VERSION_OFFSET) };
        if version != FRAME_VERSION {
            // Unknown version: fail-closed (AC4).
            return PollOutcome::DecodeError;
        }

        let payload_len = frame_len - FRAME_HEADER_LEN;
        // SAFETY: the payload's `payload_len` bytes lie within the allocation (the frame fit at
        // claim time), and the acquire-observed committed latch orders these reads after the
        // writer's payload stores, so the borrow is valid and race-free for the handler call.
        let payload =
            unsafe { std::slice::from_raw_parts(self.shared.ptr.add(offset + FRAME_HEADER_LEN), payload_len) };

        match handler(version, typ, payload) {
            Ok(()) => {
                self.consume(offset, aligned_len);
                PollOutcome::Delivered
            }
            // Handler rejected the payload: fail-closed, cursor NOT advanced.
            Err(_) => PollOutcome::HandlerError,
        }
    }

    /// Finish consuming the frame at `offset` (spanning `aligned_len` bytes): return its latch to
    /// `0` (so a reused offset reads empty across wrap), advance the read cursor, and publish the
    /// new `read_position` (Release) for the writer's back-pressure.
    fn consume(&mut self, offset: usize, aligned_len: usize) {
        // The zero store is Relaxed: its visibility to the writer is carried by the `read_position`
        // Release below (program-order-before it), and the writer only re-claims this offset after
        // Acquire-observing that advanced `read_position` — so this store happens-before any writer
        // re-store to the same latch (never a concurrent write).
        self.shared.latch(offset).store(0, Ordering::Relaxed);
        self.read_position += aligned_len as u64;
        self.shared.read_position.0.store(self.read_position, Ordering::Release);
    }
}
