//! The append-only, position-indexed, RETAINED log (SPEC §12 L2-AC1/AC2/AC5, §9).
//!
//! The log is the retained artifact the correctness spine rests on: a single-thread-owned byte
//! region into which the node thread APPENDS position-indexed frames (the L1 frame FORMAT,
//! [`crate::frame`]) and from which the SAME node thread APPLIES committed frames to the register
//! file, responding on a ring. Unlike the wrapping L1 ring, the log **never wraps** and **never
//! zeroes a consumed frame** — so the whole log [`replay`](Log::replay)s byte-for-byte from
//! `Position 0` forever (SPEC §1: "forever re-auditable").
//!
//! # Single-thread ownership (design §13, the get-out-the-way choice)
//!
//! At L2 both the append cursor and the apply cursor are owned by ONE thread (the node duty loop —
//! [`crate::node`]), so the log needs no atomics, no lock/CAS, and no `unsafe`: a safe `Vec<u8>`
//! with plain little-endian header codec ([`crate::frame`]) suffices, and commit visibility is
//! single-thread program order. It adds ZERO new cross-core cache lines vs L1 (only the two rings'
//! latches cross cores — the FIND-1-9 lesson generalized). The frame BYTES are identical to the
//! ring's (LE `i32` length word), so when a cross-thread reader arrives (an L4 replica / an L6
//! recorder reading a `[P1, P2)` range) it adds the atomic Release/Acquire the ring already has —
//! the atomic is the reader's, not the format's. Building it now would be speculative (SPEC §11).
//!
//! # "Designed for" truncate / extend / replicate-range (§9, format freeze — build nothing extra)
//!
//! Positions are frame-boundary byte offsets; the region beyond [`append_position`](Log) is all
//! zero (0 = empty, maintained because the log starts zeroed and never zeroes-on-consume); no
//! derived side-index exists. So the three future operations are possible BY CONSTRUCTION, no code:
//!  * **Extend** = [`append`](Log::append) (built + exercised here).
//!  * **Truncate**: `truncate(P) ≡ zero[P, append_position) ; append_position = P` — a one-liner
//!    when L8 needs it; nothing to repair, since no side-index exists.
//!  * **Replicate-range**: any `[P1, P2)` at frame boundaries is a self-parsing, length-prefixed,
//!    versioned byte range (L4/L6 read it as-is).
//!
//! # Determinism (SPEC §1/§5/§6)
//!
//! [`poll_apply`](Log::poll_apply) (the live cursor) and [`replay`](Log::replay) share ONE private
//! [`decode_apply_one`] helper — so "the same apply code" (hence byte-identical replay) holds by
//! construction. No clock/RNG/`HashMap`/float touches the apply path.

use crate::command::{Command, RESPONSE_LEN, State};
use crate::frame::{self, FRAME_ALIGNMENT, FRAME_HEADER_LEN, FRAME_VERSION, TYP_DATA, align_up};
use crate::framing::FrameWriter;

/// Page size used to pre-touch the log region at construction (Aeron `preTouch`), so the first
/// append never surfaces a first-touch page fault as a hidden syscall on the measured path.
const PRE_TOUCH_PAGE_BYTES: usize = 4096;

/// A byte offset into the retained log — SPEC §9 "positions-as-`u64`". Every frame starts at a
/// monotonically increasing, 8-aligned `Position`; the log never reuses one (it never wraps).
pub type Position = u64;

/// The append-only log is full: an append would exceed the log's capacity. TERMINAL and
/// fail-closed — the log never wraps, so a full log is a lost sample (never a silent overwrite of an
/// earlier frame). At L2 the floor sizes the log to the whole workload, so this signals a genuine
/// bug/misconfig; unbounded production operation is served by L8 snapshot + truncation.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LogFull;

impl std::fmt::Display for LogFull {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "the append-only log is full (terminal — the log never wraps)")
    }
}

impl std::error::Error for LogFull {}

/// The outcome of one bounded [`Log::poll_apply`] (controlledPoll-shaped: at most one frame). Tests
/// assert on the OBSERVABLE effect (responses, serialized state), not this shape; the node runner
/// uses [`work_count`](ApplyPoll::work_count) to drive the idle strategy.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ApplyPoll {
    /// Nothing committed ahead of the apply cursor: a no-op (no response, no state mutation).
    Idle,
    /// Exactly one committed DATA frame was decoded, applied, and responded; the cursor advanced.
    Applied,
    /// The response ring back-pressured: the frame is ABORTED (nothing applied, cursor NOT
    /// advanced) and redelivers next poll — exactly-once apply across the ABORT/redeliver cycle (§5).
    Backpressured,
    /// The committed frame's `version`/`typ`/length is malformed: fail-closed, cursor NOT advanced
    /// (the apply cursor halts). Decode-halt RECOVERY (skip past a poison frame) is deferred to
    /// L4/L6, where the log producer becomes untrusted.
    DecodeError,
}

impl ApplyPoll {
    /// The work this poll did (0 or 1), for the duty loop's idle strategy: `1` only when a frame was
    /// [`Applied`](ApplyPoll::Applied) (real forward progress); `0` for [`Idle`](ApplyPoll::Idle),
    /// [`Backpressured`](ApplyPoll::Backpressured), or [`DecodeError`](ApplyPoll::DecodeError).
    pub fn work_count(&self) -> usize {
        matches!(self, ApplyPoll::Applied) as usize
    }
}

/// The internal result of decoding+applying one frame at a fixed offset. Private — [`Log::poll_apply`]
/// and [`Log::replay`] map it to their public outcomes, so both traversals run the SAME apply code.
enum Step {
    /// A frame was applied; advance the cursor by this aligned length.
    Applied {
        /// The aligned length of the applied frame (how far to advance).
        aligned_len: usize,
    },
    /// The response ring back-pressured: nothing applied, do not advance (ABORT).
    Backpressured,
    /// The frame is malformed: fail-closed, do not advance.
    DecodeError,
}

/// The append-only, position-indexed, retained log (design §3).
pub struct Log {
    /// The retained byte region, `capacity` bytes, zeroed + pre-touched at construction. Never
    /// wraps, never zeroes a consumed frame.
    region: Vec<u8>,
    /// The region length in bytes (constructor parameter — obligation (vi): configurable against a
    /// container's `memory.max`, never a baked constant).
    capacity: usize,
    /// The writer cursor: the next free byte offset. Monotonic; only [`append`](Log::append) advances it.
    append_position: u64,
    /// The apply cursor: the offset of the next frame to apply. Only [`poll_apply`](Log::poll_apply)
    /// advances it; [`replay`](Log::replay) does NOT touch it.
    applied_position: u64,
}

impl Log {
    /// Create a log with a `capacity`-byte retained region, zeroed and PRE-TOUCHED (every page
    /// faulted in now, off the measured path — Aeron `preTouch`).
    ///
    /// # Panics
    /// Panics if `capacity < FRAME_HEADER_LEN` (cannot hold even a header) or `capacity > i32::MAX`
    /// (a frame's length word is an `i32`). Documented constructor preconditions (infallible return).
    pub fn with_capacity(capacity: usize) -> Log {
        assert!(
            capacity >= FRAME_HEADER_LEN,
            "log capacity must hold at least a frame header ({FRAME_HEADER_LEN}), got {capacity}"
        );
        assert!(
            capacity <= i32::MAX as usize,
            "log capacity must fit the i32 frame length word, got {capacity}"
        );
        let mut region = vec![0u8; capacity];
        pre_touch(&mut region);
        Log {
            region,
            capacity,
            append_position: 0,
            applied_position: 0,
        }
    }

    /// Append `payload` as a committed DATA frame at the current [`append_position`](Log) and return
    /// the frame's start [`Position`]. `Err(LogFull)` (terminal) if the frame would exceed capacity —
    /// the log never wraps. Zero per-op heap allocation (the region is pre-allocated). The layer's
    /// essential cost is the payload copy (Aeron append = one log write), not an avoidable one.
    pub fn append(&mut self, payload: &[u8]) -> Result<Position, LogFull> {
        self.append_with_header(payload, FRAME_VERSION, TYP_DATA)
    }

    /// TEST SEAM (a real `pub fn`, the direct analogue of `FrameWriter::try_claim_with_header`):
    /// append a frame stamping a CHOSEN `version`/`typ`, so the fail-closed apply decode (AC2) can be
    /// exercised. The clean [`append`](Log::append) always stamps the valid `version = FRAME_VERSION`
    /// / `typ = DATA`, so a corrupt log frame cannot otherwise arise (the L2 producer is the trusted
    /// node thread); production appends MUST use [`append`](Log::append).
    pub fn append_with_header(&mut self, payload: &[u8], version: u8, typ: u8) -> Result<Position, LogFull> {
        // Bound `payload.len()` BEFORE the `FRAME_HEADER_LEN + payload.len()` add (fail-closed,
        // overflow-safe): `capacity >= FRAME_HEADER_LEN` (constructor), so this never underflows and
        // rejects any payload that can never fit even an empty log.
        if payload.len() > self.capacity - FRAME_HEADER_LEN {
            return Err(LogFull);
        }
        let frame_len = FRAME_HEADER_LEN + payload.len();
        let aligned_len = align_up(frame_len, FRAME_ALIGNMENT);
        let offset = self.append_position as usize;
        // The log NEVER wraps: a frame that would exceed capacity is terminal (a lost sample), never
        // an overwrite of an earlier retained frame.
        if offset + aligned_len > self.capacity {
            return Err(LogFull);
        }

        // Write the header (version/typ) + copy the payload, THEN publish the length word LAST — the
        // ring's commit-store discipline, so a future cross-thread range reader (L4/L6) never sees a
        // torn frame. `written == claimed` at this encode site: exactly `payload.len()` payload bytes.
        {
            let frame = &mut self.region[offset..offset + frame_len];
            frame::write_frame_header(frame, version, typ);
            frame[FRAME_HEADER_LEN..].copy_from_slice(payload);
            frame::write_len(frame, frame_len as i32); // publish the positive (committed) length word
        }

        let position = self.append_position;
        self.append_position += aligned_len as u64;
        Ok(position)
    }

    /// Apply AT MOST ONE committed frame at the live apply cursor (controlledPoll-shaped, §5): decode
    /// the command, claim the 8-byte response frame FIRST (ABORT on back-pressure — nothing mutated,
    /// cursor NOT advanced, so the frame redelivers), apply to `state`, encode + commit the response,
    /// then advance the cursor by the aligned frame length. A malformed frame is fail-closed
    /// ([`ApplyPoll::DecodeError`], no advance). Nothing committed ⇒ [`ApplyPoll::Idle`].
    pub fn poll_apply(&mut self, state: &mut State, response_writer: &mut FrameWriter) -> ApplyPoll {
        // Frontier check (single-thread program order gives commit visibility at L2): the committed
        // frames are exactly `[applied_position, append_position)`, so nothing to apply here means
        // the length word ahead is 0 (empty). This also keeps the header read below in bounds.
        if self.applied_position >= self.append_position {
            return ApplyPoll::Idle;
        }
        let offset = self.applied_position as usize;
        match decode_apply_one(&self.region, offset, self.capacity, state, response_writer) {
            Step::Applied { aligned_len } => {
                self.applied_position += aligned_len as u64;
                ApplyPoll::Applied
            }
            Step::Backpressured => ApplyPoll::Backpressured,
            Step::DecodeError => ApplyPoll::DecodeError,
        }
    }

    /// Replay the RETAINED log from `Position 0` into a FRESH `state`, applying every frame through
    /// the SAME [`decode_apply_one`] helper `poll_apply` uses (determinism by construction) and
    /// responding on `response_writer`. Takes `&self`: a read-only traversal that does NOT disturb
    /// the live apply cursor. This is the AC4 determinism / auditability primitive (SPEC §1 "forever
    /// re-auditable") — the retained log's defining capability the L1 ring lacks; its recovery /
    /// catch-up USE is L8, its determinism-verification use is here (of this slice, not ahead of one).
    pub fn replay(&self, state: &mut State, response_writer: &mut FrameWriter) {
        let end = self.append_position as usize;
        let mut offset = 0usize;
        while offset < end {
            match decode_apply_one(&self.region, offset, self.capacity, state, response_writer) {
                Step::Applied { aligned_len } => offset += aligned_len,
                // A malformed frame or a full response ring halts replay (the same fail-closed
                // discipline as the live cursor); at L2 replay is over the node's own valid frames.
                Step::Backpressured | Step::DecodeError => break,
            }
        }
    }
}

/// Decode + apply the frame at `offset` in `region` (shared by [`Log::poll_apply`] and
/// [`Log::replay`], so both run identical apply code — determinism by construction). Fail-closed on a
/// malformed length/version/typ or an undecodable command; ABORTs (nothing mutated) if the response
/// ring is full. The §5 ordering — decode (fallible) BEFORE the claim, then only infallible apply +
/// encode after it — is what makes ABORT sound (no state mutation on back-pressure) and makes the
/// L3 `Claim`-`Drop`-abort deferral safe (no code path drops an uncommitted claim).
fn decode_apply_one(
    region: &[u8],
    offset: usize,
    capacity: usize,
    state: &mut State,
    response_writer: &mut FrameWriter,
) -> Step {
    // Fail-closed header-read bound: need 8 bytes to read the length word + version/typ.
    if offset + FRAME_HEADER_LEN > capacity {
        return Step::DecodeError;
    }
    let header = &region[offset..offset + FRAME_HEADER_LEN];
    let raw_len = frame::read_len(header);
    if raw_len <= 0 {
        // No committed frame here (empty / not-yet-written). The callers only reach this with a
        // committed frame ahead, so this is defensive fail-closed.
        return Step::DecodeError;
    }
    let frame_len = raw_len as usize;
    let aligned_len = align_up(frame_len, FRAME_ALIGNMENT);
    // Fail-closed length bound BEFORE trusting the payload extent (untrusted-producer readiness for
    // L4/L6; the L1 ring lesson applied to the log). `raw_len <= i32::MAX` ⇒ no `align_up`/`+` overflow.
    if frame_len < FRAME_HEADER_LEN || offset + aligned_len > capacity {
        return Step::DecodeError;
    }
    // Validate the frame header fail-closed (the log never writes PADDING, so any non-DATA typ, or a
    // bad version, halts the cursor — AC2). Cursor NOT advanced on rejection.
    if frame::read_version(header) != FRAME_VERSION || frame::read_typ(header) != TYP_DATA {
        return Step::DecodeError;
    }

    // §5 step 1 — decode the command (FALLIBLE, no claim held yet). A malformed command is
    // fail-closed (no advance); at L2 the producer is trusted, so this does not arise.
    let payload = &region[offset + FRAME_HEADER_LEN..offset + frame_len];
    let Ok(command) = Command::decode(payload) else {
        return Step::DecodeError;
    };

    // §5 step 2 — claim the response frame BEFORE mutating state. On back-pressure ABORT: return
    // having touched NOTHING (no apply, no advance), so the frame redelivers exactly once next poll.
    // The only reachable error is Backpressured — the fixed 8-byte response always fits the >= 1 KiB
    // response rings L2 constructs, so FrameTooLarge is structurally unreachable; a claim failure is
    // therefore always a non-advancing ABORT.
    let mut claim = match response_writer.try_claim(RESPONSE_LEN) {
        Ok(claim) => claim,
        Err(_) => return Step::Backpressured,
    };

    // §5 steps 3–5 — INFALLIBLE from here (the invariant that makes ABORT sound and the L3
    // Drop-abort deferral safe: no `?`, no fallible call, no out-of-bounds index between claim and
    // commit). `apply` cannot panic (key < 8 validated at decode); the response is exactly the 8
    // claimed bytes (`written == claimed`, stale-byte hygiene).
    let value = state.apply(command);
    claim.payload_mut().copy_from_slice(&value.to_le_bytes());
    claim.commit();
    Step::Applied { aligned_len }
}

/// Fault in every page of `region` NOW (Aeron `preTouch`) so the first append never pays a hidden
/// first-touch page-fault syscall on the measured path. The `black_box(0)` store defeats the
/// optimizer's dead-store elimination — writing `0` into a known-zero `Vec` would otherwise be
/// removed, leaving the pages un-faulted. Safe (no `unsafe`): plain bounds-checked stores, off the
/// measured path.
fn pre_touch(region: &mut [u8]) {
    let mut index = 0;
    while index < region.len() {
        region[index] = std::hint::black_box(0);
        index += PRE_TOUCH_PAGE_BYTES;
    }
}
