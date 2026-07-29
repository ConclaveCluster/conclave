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

use std::io::{self, Read};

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
    /// Nothing to apply within the frontier: a no-op (no response, no state mutation). Either the cursor
    /// is at `limit` (nothing committed ahead), OR the next frame is not WHOLLY within `limit` yet — the
    /// L4 follower's partial-frame WAIT (its length word or payload has not all been received). A WAIT is
    /// [`Idle`](ApplyPoll::Idle), NOT a [`DecodeError`](ApplyPoll::DecodeError): the frame applies once the
    /// rest arrives (design §D21, the partial-frame apply trap).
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
    /// The frame at the cursor is not WHOLLY within `limit` (its header or payload has not all been
    /// received): a no-op WAIT — nothing applied, do not advance; it applies once the rest arrives. This
    /// is the L4 follower's partial-frame protection (design §D21); for a leader (`limit ==
    /// append_position`, a frame boundary) it never arises, since frames tile the log to that boundary.
    Incomplete,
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

    /// Apply AT MOST ONE committed frame at the live apply cursor (controlledPoll-shaped, §5), bounded by
    /// an explicit `limit` [`Position`] — the frame is applied ONLY when it is WHOLLY within
    /// `[applied_position, limit)`. Decode the command, claim the 8-byte response frame FIRST (ABORT on
    /// back-pressure — nothing mutated, cursor NOT advanced, so the frame redelivers), apply to `state`,
    /// encode + commit the response, then advance the cursor by the aligned frame length. A malformed
    /// frame is fail-closed ([`ApplyPoll::DecodeError`], no advance). Nothing within `limit` — the cursor
    /// is at `limit`, OR the next frame is only PARTIALLY within it — is a no-op WAIT ([`ApplyPoll::Idle`],
    /// design §D21).
    ///
    /// `limit` is the apply frontier, and it is only ever a BOUND ON WHEN a frame applies — never an input
    /// to WHAT applies or in what order, which is what keeps the applied state a pure function of the log
    /// bytes (SPEC §1). A configured SINGLE-member node passes its own [`append_position`](
    /// Log::append_position) (unchanged L2 behavior, since frames tile the log to that boundary so no
    /// frame is ever partial); an **L5 LEADER passes its majority-acked commit watermark**
    /// ([`crate::repl_node::LeaderNode::commit_position`]) — the VALUE of `limit` changed at L5, exactly as
    /// this comment anticipated, and the code shape did not; the L4 FOLLOWER passes its received frontier
    /// ([`append_position`](Log::append_position) after [`receive`](Log::receive)), so a frame whose
    /// payload has not all arrived is a WAIT rather than a trap-applied zero-payload command (design §D21,
    /// claim 2 — the partial-frame apply trap).
    pub fn poll_apply(&mut self, state: &mut State, response_writer: &mut FrameWriter, limit: Position) -> ApplyPoll {
        // Bounded frontier check: apply only within `[applied_position, limit)`. At `>= limit` there is
        // nothing to apply here (the cursor reached the frontier).
        if self.applied_position >= limit {
            return ApplyPoll::Idle;
        }
        let offset = self.applied_position as usize;
        match decode_apply_one(
            &self.region,
            offset,
            limit as usize,
            self.capacity,
            state,
            response_writer,
        ) {
            Step::Applied { aligned_len } => {
                self.applied_position += aligned_len as u64;
                ApplyPoll::Applied
            }
            // The next frame is not WHOLLY within `limit` (not all received): a no-op WAIT — the cursor
            // holds and it applies once the rest arrives. Surfaced as Idle (no work), never a DecodeError.
            Step::Incomplete => ApplyPoll::Idle,
            Step::Backpressured => ApplyPoll::Backpressured,
            Step::DecodeError => ApplyPoll::DecodeError,
        }
    }

    /// The writer cursor: the next free byte offset (the total bytes in the log). For a node it is the
    /// APPENDED frontier — which for a configured single-member cluster is also its apply frontier, and for
    /// an L5 leader is the upper bound its commit watermark chases; for the L4 follower it is the RECEIVED
    /// frontier (raw bytes spliced by [`receive`](Log::receive), which may land mid-frame). A getter for
    /// the `poll_apply` limit and the replication byte range (SPEC §9).
    pub fn append_position(&self) -> Position {
        self.append_position
    }

    /// The apply cursor: the offset of the next frame to apply. For the L4 follower this is the
    /// complete-frame frontier it has applied and may ACK — always a frame BOUNDARY (a mid-frame position
    /// is meaningless to L5 quorum/truncation), since [`poll_apply`](Log::poll_apply) only advances it by
    /// whole aligned frames.
    pub fn applied_position(&self) -> Position {
        self.applied_position
    }

    /// The retained committed byte range `&region[0, append_position)` — the verbatim wire the L4 leader
    /// streams to a follower with ZERO re-encode (SPEC §9 "the log IS the wire"): each frame is a
    /// self-parsing, length-prefixed, versioned byte range, so any `[P1, P2)` at frame boundaries is
    /// replicated as-is. The retained log IS the retransmit buffer; a lagging follower holds no extra
    /// leader resource (design §D20, D17-L4). Reading this cannot perturb the apply cursor (it is `&self`).
    pub fn committed_bytes(&self) -> &[u8] {
        &self.region[..self.append_position as usize]
    }

    /// SPLICE an already-framed byte SLICE from a leader's log (SPEC §9 "the log IS the wire") verbatim
    /// into the region at [`append_position`](Log::append_position), advancing it by the number of bytes
    /// copied. This is the IN-PROCESS receive for a caller that already HOLDS the bytes (a slice) — the
    /// copy is then unavoidable; the SOCKET follower path uses [`read_into_tail`](Log::read_into_tail),
    /// which reads directly into the region (the true single socket→region copy, no bounce buffer). Unlike
    /// [`append`](Log::append) this writes NO header and does NOT re-frame — the bytes already carry the
    /// leader's own frame headers. Returns the number of bytes spliced, which is `< bytes.len()` ONLY when
    /// the region is full; the caller then fails closed (the D17 bounded-memory posture — the follower's
    /// region is pre-sized to the workload, never grown unbounded). A partial mid-frame tail is fine: it
    /// reads back through [`poll_apply`](Log::poll_apply)'s `limit` frontier as a WAIT until the rest is
    /// spliced.
    pub fn receive(&mut self, bytes: &[u8]) -> usize {
        let offset = self.append_position as usize;
        let take = bytes.len().min(self.capacity - offset);
        self.region[offset..offset + take].copy_from_slice(&bytes[..take]);
        self.append_position += take as u64;
        take
    }

    /// Read bytes DIRECTLY from `reader` into the FREE TAIL of the region (`region[append_position..
    /// capacity]`), advancing the received frontier by the count read — the L4 follower's TRUE zero-copy
    /// receive: the log region IS the receive buffer, so the ONE unavoidable copy is socket→region ("no
    /// copy a borrow avoids", SPEC §5) — no bounce buffer. The region tail is the read bound (bounded
    /// memory, D17). Returns `Ok(0)` when the reader is at EOF; propagates `WouldBlock`/socket errors as
    /// `Err` (the follower runtime interprets them). The caller MUST guarantee a non-empty free tail
    /// ([`is_full`](Log::is_full) is `false`) so a full region does not masquerade as EOF (`read` into an
    /// empty buffer returns `Ok(0)` — a full region is fail-closed `Overflow`, distinguished by the caller).
    pub fn read_into_tail(&mut self, reader: &mut impl Read) -> io::Result<usize> {
        let offset = self.append_position as usize;
        let read = reader.read(&mut self.region[offset..self.capacity])?;
        self.append_position += read as u64;
        Ok(read)
    }

    /// Whether the region has NO free tail (`append_position == capacity`) for [`receive`](Log::receive) /
    /// [`read_into_tail`](Log::read_into_tail). A full region ⇒ the follower fails closed (Overflow, the
    /// D17 bounded-memory posture — the region is pre-sized to the workload, never grown unbounded).
    pub fn is_full(&self) -> bool {
        self.append_position as usize >= self.capacity
    }

    /// Rewind the RECEIVED frontier ([`append_position`](Log::append_position)) back to `boundary` for the
    /// L4 follower's reconnect (design §D21/§D20 "restart-at-JOIN-position"): a mid-frame drop leaves a
    /// partially-received tail beyond the last complete boundary, and the resumed stream re-sends from
    /// `boundary` and overwrites it in place. The apply cursor ([`applied_position`](Log::applied_position))
    /// is deliberately LEFT UNCHANGED — a range already applied is never re-applied (idempotence by
    /// restart-at-position); the resumed bytes are byte-identical (the deterministic leader stream) and
    /// `poll_apply` is Idle for anything already applied. No zeroing is needed: `poll_apply` never reads
    /// past the (re-advancing) received frontier.
    ///
    /// # Panics
    /// Panics if `boundary > append_position` (a rewind can only move the received frontier BACKWARD to a
    /// boundary the follower already holds) — a documented precondition, like the other cursor invariants.
    ///
    /// There is deliberately NO lower bound against [`applied_position`](Log::applied_position), and a
    /// `boundary` BELOW the apply cursor is a supported, exercised case (`replication_resilience.rs`).
    /// Work it: with `applied = A` and a rewind to `B < A`, `poll_apply(limit = B)` returns
    /// [`Idle`](ApplyPoll::Idle) at its first check (`applied_position >= limit`), so nothing in `[B, A)`
    /// is re-applied; the resumed stream is byte-identical (one deterministic leader log), so overwriting
    /// `[B, A)` in place changes no byte; and once the received frontier grows back past `A` the cursor
    /// resumes exactly where it stopped. That IS idempotence by restart-at-position, and it is what the
    /// [`crate::replication::Follower::rejoin_at`] contract promises in words.
    ///
    /// ★ An L5.0 draft added `applied_position <= boundary` and it was REVERTED — because **DEBT-22's
    /// TRIGGER CONDITION IS UNMET**, not because the tightening is wrong. ★ DEBT-22 asks for exactly that
    /// precondition *"WHEN L5 WIRES A REAL SOCKET RECONNECT"*. L5.0 wires none: it builds quorum commit,
    /// and `rejoin_at` still has NO production caller (only tests). Landing the obligation early bought
    /// nothing and broke a ratified L4 oracle. The hazard it guards is REAL and is recorded here so
    /// whoever lands it inherits the reasoning rather than re-deriving it: while `B < A` the follower's
    /// [`applied_position`](Log::applied_position) exceeds its received frontier, which contradicts
    /// [`crate::replication::Follower::acked_position`]'s documented *"always `<= received_position`"* and
    /// makes `replay_serialized()` transiently disagree with `state_serialized()` — the forever-
    /// re-auditable half of SPEC §1. Unreachable under D20 today (a real follower JOINs at its own
    /// `acked_position`, i.e. `B == A` exactly), and a leader would refuse an ack from that window anyway
    /// (`position <= follower_sent`). It becomes live the moment a reconnect path exists.
    pub fn rewind_received_to(&mut self, boundary: Position) {
        assert!(
            boundary <= self.append_position,
            "rewind_received_to({boundary}) must not exceed the received frontier {}",
            self.append_position
        );
        self.append_position = boundary;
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
            match decode_apply_one(&self.region, offset, end, self.capacity, state, response_writer) {
                Step::Applied { aligned_len } => offset += aligned_len,
                // A partial tail (the L4 follower's not-yet-complete last frame), a malformed frame, or a
                // full response ring halts replay at the last complete boundary (the same fail-closed
                // discipline as the live cursor) — so a follower's replay reproduces exactly its applied
                // frontier, never a partial frame. At L2 replay is over the node's own valid frames.
                Step::Incomplete | Step::Backpressured | Step::DecodeError => break,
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
    limit: usize,
    capacity: usize,
    state: &mut State,
    response_writer: &mut FrameWriter,
) -> Step {
    // The length word + version/typ live in the 8-byte header; it must be WHOLLY within `limit`
    // (received) before it can be TRUSTED — a partial header reads pre-zeroed/stale region bytes as a
    // bogus length. Not-yet-received ⇒ WAIT (Incomplete), never DecodeError: the L4 partial-frame trap
    // fix (design §D21). `limit <= capacity` at every caller (leader/follower/replay), so this also keeps
    // the header read in bounds.
    if offset + FRAME_HEADER_LEN > limit {
        return Step::Incomplete;
    }
    let header = &region[offset..offset + FRAME_HEADER_LEN];
    let raw_len = frame::read_len(header);
    if raw_len <= 0 {
        // A committed header (wholly within `limit`) whose length word is <= 0: malformed, fail-closed.
        // For a leader/replay the frames tile to `limit`, so this is defensive; for a follower a wholly-
        // received frame with a non-positive length is a corrupt wire frame (close, never skip).
        return Step::DecodeError;
    }
    let frame_len = raw_len as usize;
    let aligned_len = align_up(frame_len, FRAME_ALIGNMENT);
    // Fail-closed length bound: a frame whose declared length cannot fit the region is MALFORMED
    // (DecodeError), never a WAIT that could never resolve — checked BEFORE the `limit` extent below, and
    // before trusting the payload extent (untrusted-producer readiness for L4/L6). `raw_len <= i32::MAX`
    // ⇒ no `align_up`/`+` overflow.
    if frame_len < FRAME_HEADER_LEN || offset + aligned_len > capacity {
        return Step::DecodeError;
    }
    // The WHOLE frame must be within `limit` (received) before it is applied — the partial-frame apply
    // trap fix (design §D21, claim 2): a positive length word whose payload has NOT all arrived is a WAIT
    // (Incomplete), never a zero-payload command applied and forking byte-identity.
    if offset + aligned_len > limit {
        return Step::Incomplete;
    }
    // Validate the frame header fail-closed (the log never writes PADDING, so any non-DATA typ, or a
    // bad version, halts the cursor — AC2; for a follower a wholly-received malformed frame closes, never
    // a skip). Cursor NOT advanced on rejection.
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
