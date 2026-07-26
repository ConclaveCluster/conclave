//! The L4 replication layer — leader → one follower log streaming (SPEC §12 rung L4, §9; §8 D20/D21/D22).
//!
//! The FIRST inter-node replication in the project: the leader streams its RETAINED log bytes to ONE
//! follower over a bidirectional connection, the follower records + applies them to BYTE-IDENTICAL state
//! (the §9 determinism spine's first cross-node assertion) and acks a durable frame-boundary [`Position`],
//! and the leader tracks follower-match. **Commit stays LEADER-LOCAL** (quorum is L5): the client-visible
//! commit + response never wait for the follower.
//!
//! # The wire (design §D20)
//!
//! One bidirectional connection; DIRECTION separates the channels (Aeron separates log vs consensus
//! channels — we get it free by direction on one socket). **leader→follower** carries ONLY raw log bytes
//! after the handshake — the log IS the wire (SPEC §9), streamed with ZERO re-encode from
//! [`Log::committed_bytes`]. **follower→leader** carries ONLY control frames: a `REPL_JOIN {term,
//! position}` handshake ("stream to me from here"), then `REPL_ACK {term, position}`s (the latest
//! frame-boundary the follower has durably recorded). Both control frames reuse the L1 8-byte header
//! ([`crate::frame`]) with LITTLE-ENDIAN payload fields and require-zero header pad — ONE codec, no
//! fragmentation, fail-closed by construction (this is an untrusted-peer boundary, §7).
//!
//! # The `term` field — carried, validated `== 0` (design §D20)
//!
//! A positioned ack without a term is ambiguous across leader changes (at L5/L7 a stale pre-truncation
//! ack is indistinguishable from corruption); the term is the ack's *identity*, the same class as the
//! frame header's `version` byte — NOT a feature built ahead. L4 builds NO term logic: a non-zero term is
//! fail-closed ([`JoinRefusal::NonZeroTerm`]); it is the L5 seam.
//!
//! # The partial-frame apply trap (design §D21, claim 2 — VERIFIED)
//!
//! A connection delivers BYTES, not frames; a chunk boundary can leave the follower holding a positive
//! `len` word whose payload has NOT arrived (the pre-zeroed region reads as zeros, and `Command::decode`
//! of zeros is a valid `SET r0=0`). The fix is the [`Log`] `limit` frontier: the follower receives bytes
//! into its log region (the socket runtime reads DIRECTLY into the region tail — [`Log::read_into_tail`],
//! no bounce buffer; an in-process caller holding a slice uses [`Log::receive`]) tracking its RECEIVED
//! frontier ([`Follower::received_position`]), DISTINCT from the complete-frame frontier it applies + acks
//! ([`Follower::acked_position`]), and applies only frames WHOLLY within the received frontier
//! ([`Log::poll_apply`] with `limit = received`). A wholly-received but MALFORMED frame is fail-closed
//! (close-and-rejoin), NEVER a skip (a skip silently forks byte-identity, §9). The follower reads NO clock
//! (its state is a pure function of the bytes).

use std::io::{ErrorKind, Read, Write};
use std::net::TcpStream;
use std::sync::atomic::{AtomicBool, Ordering};

use crate::command::{STATE_SERIALIZED_LEN, State};
use crate::frame::{self, FRAME_ALIGNMENT, FRAME_HEADER_LEN, FRAME_VERSION, align_up};
use crate::framing::{FrameReader, FrameRing, FrameWriter, PollOutcome};
use crate::idle::IdleStrategy;
use crate::log::{ApplyPoll, Log, Position};

/// Wire typ: `REPL_JOIN` (follower→leader) — the replication handshake, `{term, position}` (design §D20).
/// Distinct from the log's DATA=1/PADDING=2 and the session typs 3..=7 (so a JOIN can never be mistaken
/// for a DATA or session frame — the AC3 typ-discriminator).
pub const TYP_REPL_JOIN: u8 = 8;
/// Wire typ: `REPL_ACK` (follower→leader) — the durable-position ack, `{term, position}` (design §D20).
pub const TYP_REPL_ACK: u8 = 9;

/// The control-frame payload length: `term: u64 @0` (LE) + `position: u64 @8` (LE) = 16 bytes.
pub const REPL_CONTROL_PAYLOAD_LEN: usize = 16;
/// A full control frame (header + `{term, position}`) — the fixed size a JOIN / ACK encodes to.
const REPL_CONTROL_FRAME_LEN: usize = FRAME_HEADER_LEN + REPL_CONTROL_PAYLOAD_LEN;
/// A full `REPL_JOIN` frame length (header + `{term, position}` = 24 bytes).
pub const REPL_JOIN_FRAME_LEN: usize = REPL_CONTROL_FRAME_LEN;
/// A full `REPL_ACK` frame length (header + `{term, position}` = 24 bytes).
pub const REPL_ACK_FRAME_LEN: usize = REPL_CONTROL_FRAME_LEN;

/// The maximum bytes the leader's [`FollowerLink::replicate_poll`] streams in ONE duty cycle — the named
/// const that bounds replication's cycle share so it cannot starve the client duties on the shared node
/// thread (Aeron `Sender` ratio-scheduling). The retained log IS the retransmit buffer, so a laggard just
/// leaves the cursor behind and catch-up is the SAME path with a bigger range. Its VALUE is a
/// gate-arbitrated default (the L4.1b `session-tcp-repl-rt` cell measures the client-tail cost of the
/// added duty); a documented default, not a product knob.
pub const MAX_REPL_BURST: usize = 64 * 1024;

/// The follower's discard response ring capacity (bytes, a power of two): the follower has no client, so
/// its apply-path responses (a determinism projection) are drained to a discard sink. Sized well above one
/// response frame; the follower drains it after every applied frame so it never back-pressures.
const FOLLOWER_RESPONSE_RING_BYTES: usize = 4096;

/// A fail-closed replication input error ([`Follower::feed`], the wire decoders): NEVER a silent skip
/// (§9 — a skip forks byte-identity; the L2 decode-halt-recovery obligation lands here as close-and-rejoin).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReplError {
    /// A wholly-received frame failed to decode — a bad `version`/`typ`/`len`/header-pad, an undecodable
    /// command, or input arriving on an already-closed follower. Fail-closed: refuse, never skip or apply.
    Malformed,
    /// The follower's bounded log region is FULL — the stream outran the pre-sized region. Fail-closed
    /// (the D17 bounded-memory posture): a real follower refuses rather than grow unbounded or drop bytes.
    Overflow,
}

impl std::fmt::Display for ReplError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            ReplError::Malformed => write!(f, "malformed replication frame (fail-closed, never skipped)"),
            ReplError::Overflow => write!(f, "the follower's bounded log region is full (fail-closed)"),
        }
    }
}

impl std::error::Error for ReplError {}

/// Why the leader REFUSED a `REPL_JOIN` (design §D20) — the PRECISE fail-closed reason, never a silent
/// accept/default. A refused JOIN closes the follower connection.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum JoinRefusal {
    /// The `term` is non-zero. L4 builds no term logic (it is the L5 seam); a forged future-term ack must
    /// never be honored, so a non-zero term is refused even at an otherwise-valid boundary.
    NonZeroTerm,
    /// The `position` is beyond the leader's `append_position` — it cannot stream from bytes it has not
    /// appended.
    PositionOutOfRange,
    /// The `position` is not a frame BOUNDARY (it lands mid-frame). A non-boundary ack/join position is
    /// meaningless to L5 quorum/truncation and must never be honored.
    NotAFrameBoundary,
}

impl std::fmt::Display for JoinRefusal {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            JoinRefusal::NonZeroTerm => write!(f, "REPL_JOIN refused: non-zero term (the L5 seam)"),
            JoinRefusal::PositionOutOfRange => write!(f, "REPL_JOIN refused: position beyond append_position"),
            JoinRefusal::NotAFrameBoundary => write!(f, "REPL_JOIN refused: position is not a frame boundary"),
        }
    }
}

impl std::error::Error for JoinRefusal {}

// ─── The control-frame wire codec (rule 3: the round-trip feeds the real encoder → real decoder) ─────────

/// Encode a `REPL_JOIN {term, position}` control frame (follower→leader): the 8-byte header (LE `len`,
/// [`FRAME_VERSION`], [`TYP_REPL_JOIN`], require-zero pad) + `term: u64 @0` (LE), `position: u64 @8` (LE).
/// A fixed stack array — no allocation, no clock/RNG.
pub fn encode_repl_join(term: u64, position: u64) -> [u8; REPL_JOIN_FRAME_LEN] {
    encode_control(TYP_REPL_JOIN, term, position)
}

/// Encode a `REPL_ACK {term, position}` control frame (follower→leader): same layout as [`encode_repl_join`]
/// but [`TYP_REPL_ACK`]. `position` is the latest frame-boundary the follower has durably recorded.
pub fn encode_repl_ack(term: u64, position: u64) -> [u8; REPL_ACK_FRAME_LEN] {
    encode_control(TYP_REPL_ACK, term, position)
}

/// Decode a `REPL_JOIN` frame, recovering `(term, position)` — or [`ReplError::Malformed`] fail-closed for
/// a wrong length, `len` word, `version`, `typ`, or non-zero header pad. Typ-EXACT: a `REPL_ACK` frame is
/// refused (the direction-split channel is meaningful only if each decoder refuses the other typ).
pub fn decode_repl_join(frame: &[u8]) -> Result<(u64, u64), ReplError> {
    decode_control(frame, TYP_REPL_JOIN)
}

/// Decode a `REPL_ACK` frame, recovering `(term, position)` — or [`ReplError::Malformed`] fail-closed. Typ-
/// EXACT: a `REPL_JOIN` frame is refused.
pub fn decode_repl_ack(frame: &[u8]) -> Result<(u64, u64), ReplError> {
    decode_control(frame, TYP_REPL_ACK)
}

/// Encode a `{term, position}` control frame stamping `typ` (shared by JOIN/ACK — the ONE codec).
fn encode_control(typ: u8, term: u64, position: u64) -> [u8; REPL_CONTROL_FRAME_LEN] {
    let mut frame = [0u8; REPL_CONTROL_FRAME_LEN];
    // The header pad bytes @6..8 stay zero (the array is zero-initialized) — the canonical wire.
    frame::write_frame_header(&mut frame, FRAME_VERSION, typ);
    frame::write_len(&mut frame, REPL_CONTROL_FRAME_LEN as i32);
    frame[FRAME_HEADER_LEN..FRAME_HEADER_LEN + 8].copy_from_slice(&term.to_le_bytes());
    frame[FRAME_HEADER_LEN + 8..FRAME_HEADER_LEN + 16].copy_from_slice(&position.to_le_bytes());
    frame
}

/// Decode + validate a `{term, position}` control frame fail-closed, requiring `typ == expected_typ`.
/// Every field is checked against the canonical wire (exact length, `len` word, version, typ, zero pad) —
/// a `corrupt`/`absent` field is a refusal, never a default (rule 5 posture at the wire).
fn decode_control(frame: &[u8], expected_typ: u8) -> Result<(u64, u64), ReplError> {
    if frame.len() != REPL_CONTROL_FRAME_LEN {
        return Err(ReplError::Malformed); // wrong length — cannot carry {term, position}
    }
    let header = &frame[..FRAME_HEADER_LEN];
    if frame::read_len(header) != REPL_CONTROL_FRAME_LEN as i32 {
        return Err(ReplError::Malformed); // a len word that disagrees with the frame
    }
    if frame::read_version(header) != FRAME_VERSION {
        return Err(ReplError::Malformed); // unknown wire version
    }
    if frame::read_typ(header) != expected_typ {
        return Err(ReplError::Malformed); // typ-exact: refuse the other control typ / any other frame
    }
    if header[6] != 0 || header[7] != 0 {
        return Err(ReplError::Malformed); // require-zero header pad (canonical wire)
    }
    let term = u64::from_le_bytes(
        frame[FRAME_HEADER_LEN..FRAME_HEADER_LEN + 8]
            .try_into()
            .expect("8-byte term"),
    );
    let position = u64::from_le_bytes(
        frame[FRAME_HEADER_LEN + 8..FRAME_HEADER_LEN + 16]
            .try_into()
            .expect("8-byte position"),
    );
    Ok((term, position))
}

// ─── The leader-side JOIN validation (fail-closed, never a default) ──────────────────────────────────────

/// Validate a `REPL_JOIN {term, position}` against the leader's `log`, returning the accepted start
/// [`Position`] or the PRECISE [`JoinRefusal`] (design §D20). Accepts iff `term == 0` AND `position` is a
/// frame boundary `<= log.append_position()`. The order (term → range → boundary) makes each refusal
/// attributable to one cause. On acceptance the leader streams from `position`; on refusal it closes the
/// follower connection (a refused JOIN admits nothing — fail-closed, §7).
pub fn validate_join(term: u64, position: u64, log: &Log) -> Result<Position, JoinRefusal> {
    if term != 0 {
        return Err(JoinRefusal::NonZeroTerm);
    }
    if position > log.append_position() {
        return Err(JoinRefusal::PositionOutOfRange);
    }
    if !is_frame_boundary(log, position) {
        return Err(JoinRefusal::NotAFrameBoundary);
    }
    Ok(position)
}

/// Whether `position` is a frame BOUNDARY of the leader's committed log — a frame start (or exactly
/// `append_position`). Walks the self-parsing length-prefixed frames from 0; `position` is a boundary iff
/// the walk lands on it exactly. `position <= append_position` is the caller's precondition (checked in
/// [`validate_join`]), so the walk terminates within the committed bytes.
fn is_frame_boundary(log: &Log, position: Position) -> bool {
    let bytes = log.committed_bytes();
    let target = position as usize;
    let mut pos = 0usize;
    while pos < target {
        if pos + FRAME_HEADER_LEN > bytes.len() {
            return false; // a partial header before the target — not a boundary
        }
        let raw_len = frame::read_len(&bytes[pos..pos + FRAME_HEADER_LEN]);
        if raw_len <= 0 {
            return false;
        }
        pos += align_up(raw_len as usize, FRAME_ALIGNMENT);
    }
    pos == target
}

// ─── The follower: record + BOUNDED apply, clock-free (design §D21) ──────────────────────────────────────

/// The result of one SOCKET receive ([`Follower::receive_from`], driven by [`FollowerNode::receive_poll`]).
/// Distinguishes work done from the two no-op cases the follower runtime must act on differently.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ReceiveOutcome {
    /// Bytes were received directly into the region and applied — work done, stay open.
    Received,
    /// No data was ready (`WouldBlock`) — no work, stay open.
    Idle,
    /// The connection ended or the follower failed closed (EOF, a socket error, a malformed wholly-
    /// received frame, or a region overflow) — the runtime closes.
    Closed,
}

/// The L4 follower's receive + apply state machine — NO I/O, NO clock (design §D21). Its log region IS the
/// receive buffer: [`feed`](Follower::feed) splices already-framed leader bytes into it and applies only
/// frames WHOLLY within the received frontier (the partial-frame trap fix), producing BYTE-IDENTICAL state
/// (the §9 cross-node spine). Its applied state is a PURE function of the received bytes — identical bytes
/// under any chunk schedule yield identical state (there is no clock seam to inject; determinism is by
/// construction). The socket runtime that drives it is [`FollowerNode`].
pub struct Follower {
    /// The follower's log — the receive buffer. `append_position` is the RECEIVED frontier (raw bytes
    /// spliced, may land mid-frame); `applied_position` is the complete-frame frontier applied + ackable.
    log: Log,
    /// The applied register file — byte-identical to the leader's at the ack boundary (§9).
    state: State,
    /// The apply path's response-ring writer; the follower has no client, so responses are a determinism
    /// projection drained to the discard sink below.
    response_writer: FrameWriter,
    /// Drains the discard sink after each applied frame so the ring never back-pressures.
    response_reader: FrameReader,
    /// Set once a wholly-received malformed frame (or an overflow) fails the follower closed — it refuses
    /// further input and the runtime closes + rejoins. Cleared by [`rejoin_at`](Follower::rejoin_at).
    closed: bool,
}

impl Follower {
    /// A fresh follower with a `capacity`-byte log region (the receive buffer, pre-sized to the workload —
    /// bounded memory, D17). No clock, no leader connection; drive it with [`feed`](Follower::feed).
    pub fn with_capacity(capacity: usize) -> Follower {
        let (response_writer, response_reader) = FrameRing::with_capacity(FOLLOWER_RESPONSE_RING_BYTES);
        Follower {
            log: Log::with_capacity(capacity),
            state: State::default(),
            response_writer,
            response_reader,
            closed: false,
        }
    }

    /// Feed a chunk of the leader's log byte stream: SPLICE it into the log region ([`Log::receive`]) and
    /// apply every frame now WHOLLY within the received frontier (`limit = received`), so a partially-
    /// received frame is a WAIT, never a trap-applied zero-payload command (design §D21). Returns the
    /// number of bytes spliced. FAIL-CLOSED: a wholly-received malformed frame ([`ReplError::Malformed`])
    /// or a region overflow ([`ReplError::Overflow`]) marks the follower closed and refuses — NEVER a skip.
    pub fn feed(&mut self, bytes: &[u8]) -> Result<usize, ReplError> {
        if self.closed {
            return Err(ReplError::Malformed); // a closed follower refuses further input (fail-closed)
        }
        let spliced = self.log.receive(bytes);
        if spliced < bytes.len() {
            self.closed = true; // the bounded region is full — the stream outran it (D17 fail-closed)
            return Err(ReplError::Overflow);
        }
        self.apply_to_frontier()?;
        Ok(spliced)
    }

    /// Receive DIRECTLY from a socket `reader` into the log region — the TRUE zero-copy path (socket →
    /// region, no bounce buffer; [`Log::read_into_tail`], SPEC §5 "no copy a borrow avoids") — and apply
    /// every frame now wholly within the received frontier. This is the SOCKET receive the [`FollowerNode`]
    /// runtime drives; in-process callers holding a SLICE use [`feed`](Follower::feed) (whose copy is
    /// unavoidable). Fail-closed on a malformed wholly-received frame or a full region (Overflow) — NEVER a
    /// skip. The [`ReceiveOutcome`] tells the runtime whether work was done, no data was ready, or the
    /// connection/follower closed.
    pub(crate) fn receive_from(&mut self, mut reader: impl Read) -> ReceiveOutcome {
        if self.closed {
            return ReceiveOutcome::Closed; // already failed closed
        }
        // A full region has no free tail — `read()` into an empty buffer returns `Ok(0)` and would
        // masquerade as EOF, so guard it explicitly as the D17 bounded-memory fail-close (Overflow).
        if self.log.is_full() {
            self.closed = true;
            return ReceiveOutcome::Closed;
        }
        match self.log.read_into_tail(&mut reader) {
            Ok(0) => ReceiveOutcome::Closed, // EOF — the leader is gone (a connection close, not a fault)
            Ok(_) => match self.apply_to_frontier() {
                Ok(()) => ReceiveOutcome::Received,
                // A wholly-received malformed frame (`self.closed` set inside apply_to_frontier).
                Err(_) => ReceiveOutcome::Closed,
            },
            Err(ref error) if error.kind() == ErrorKind::WouldBlock => ReceiveOutcome::Idle,
            Err(_) => ReceiveOutcome::Closed, // a socket error
        }
    }

    /// Apply every frame now WHOLLY within the received frontier (`limit = append_position` — a mid-frame
    /// tail reads back as a WAIT via [`Log::poll_apply`]), draining the discard sink so the response ring
    /// never back-pressures. Fail-closed ([`ReplError::Malformed`], `self.closed` set) on a wholly-received
    /// malformed frame — NEVER a skip (§9 close-and-rejoin). Shared by [`feed`](Follower::feed) and
    /// [`receive_from`](Follower::receive_from).
    fn apply_to_frontier(&mut self) -> Result<(), ReplError> {
        let limit = self.log.append_position();
        loop {
            match self.log.poll_apply(&mut self.state, &mut self.response_writer, limit) {
                // Drain the discard sink so the follower's response ring never back-pressures.
                ApplyPoll::Applied => self.drain_responses(),
                // Reached the complete-frame frontier (the partial tail waits for more bytes) — done.
                ApplyPoll::Idle => break,
                // The discard ring filled (never, since we drain each frame) — free it and retry.
                ApplyPoll::Backpressured => self.drain_responses(),
                // A wholly-received malformed frame: fail-closed, NEVER a skip (§9 close-and-rejoin).
                ApplyPoll::DecodeError => {
                    self.closed = true;
                    return Err(ReplError::Malformed);
                }
            }
        }
        Ok(())
    }

    /// The applied register file, serialized — BYTE-IDENTICAL to the leader's state at
    /// [`acked_position`](Follower::acked_position) (the §9 cross-node determinism spine).
    pub fn state_serialized(&self) -> [u8; STATE_SERIALIZED_LEN] {
        self.state.serialize()
    }

    /// The complete-frame frontier the follower has applied and may ACK — always a frame BOUNDARY (a
    /// mid-frame position is meaningless to L5 quorum/truncation), and always `<= received_position`.
    pub fn acked_position(&self) -> Position {
        self.log.applied_position()
    }

    /// The RAW received frontier — total bytes spliced, which may land MID-FRAME (distinct from the
    /// complete-frame [`acked_position`](Follower::acked_position)). The partial tail beyond
    /// `acked_position` is held un-applied until the rest arrives.
    pub fn received_position(&self) -> Position {
        self.log.append_position()
    }

    /// Replay the follower's OWN received log from `Position 0` into a FRESH state and serialize it — a
    /// DISTINCT traversal from the live apply cursor (the L2 determinism-by-construction seam) that must
    /// reproduce the SAME byte-identical state, stopping at the complete-frame frontier (a partial tail is
    /// not replayed). The AC4 own-log-replay oracle.
    pub fn replay_serialized(&self) -> [u8; STATE_SERIALIZED_LEN] {
        let mut fresh = State::default();
        // Size the replay ring above the total responses (< the received bytes, since each >= 24-byte
        // frame yields a 16-byte response): `received.next_power_of_two()` holds them all without draining,
        // so replay never back-pressures. `received_position` is small for this correctness oracle.
        let ring_cap =
            (self.log.append_position().max(1).next_power_of_two() as usize).max(FOLLOWER_RESPONSE_RING_BYTES);
        let (mut writer, _reader) = FrameRing::with_capacity(ring_cap);
        self.log.replay(&mut fresh, &mut writer);
        fresh.serialize()
    }

    /// Reconnect at `boundary` (design §D20/§D21 "restart-at-JOIN-position"): rewind the RECEIVED frontier
    /// to `boundary` (dropping any partially-received tail beyond it — the resumed stream re-sends from
    /// there and overwrites it in place) and reopen the follower. The APPLIED frontier is left unchanged —
    /// a range already applied is never re-applied (idempotence by restart-at-position: the resumed bytes
    /// are byte-identical, and `poll_apply` is Idle for anything already applied).
    ///
    /// # Panics
    /// Panics if `boundary > received_position` (a rewind can only move the frontier BACKWARD to a
    /// boundary the follower already holds) — a documented precondition (see [`Log::rewind_received_to`]).
    pub fn rejoin_at(&mut self, boundary: Position) {
        self.log.rewind_received_to(boundary);
        self.closed = false;
    }

    /// Whether the follower has failed closed (a wholly-received malformed frame or a region overflow) —
    /// the D21 close-and-rejoin posture; the runtime then closes the connection and re-JOINs.
    pub fn is_closed(&self) -> bool {
        self.closed
    }

    /// Drain + discard every response the apply path emitted (the follower has no client). Keeps the
    /// discard ring empty so it never back-pressures the apply loop.
    fn drain_responses(&mut self) {
        while self.response_reader.poll(|_version, _typ, _payload| Ok(())) != PollOutcome::Idle {}
    }
}

// ─── The leader-side follower link: replicate + ack duties over one follower connection (design §D20) ────

/// The leader-side replication duty over ONE follower connection — composable into the node loop
/// (design §D20). Holds the follower socket + two plain node-thread cursors: `follower_sent` (bytes
/// streamed) and `follower_durable` (last acked frame-boundary — **OBSERVED, never read on the client
/// path**; its first PRODUCT consumer is L5 quorum, though the L4.1b measurement rig and the bench
/// leader child read it today). It reads the follower's `REPL_JOIN` handshake (validated
/// against the log), streams `[follower_sent, min(append_position, follower_sent + MAX_REPL_BURST))` per
/// cycle, and consumes `REPL_ACK`s. NO clock, no lock/CAS (single-writer `&mut`).
pub struct FollowerLink {
    /// The non-blocking follower connection: leader→follower carries raw log bytes, follower→leader carries
    /// control frames (JOIN then ACKs).
    stream: TcpStream,
    /// Whether the follower's `REPL_JOIN` handshake has been received + validated (streaming only starts
    /// after it, so the leader honors the follower's stated start position).
    joined: bool,
    /// Bytes streamed to the follower — a cursor into [`Log::committed_bytes`]; the retained log IS the
    /// retransmit buffer, so this holds no extra resource for a laggard (D17-L4).
    follower_sent: Position,
    /// The last acked frame-boundary position. OBSERVED (a getter), NEVER read on the client path — the
    /// leader-local commit invariant. Its first PRODUCT consumer is L5's quorum; its first readers of any
    /// kind are the L4.1b measurement rig and the bench leader child, which is why the ack that advances
    /// it is validated fail-closed in [`FollowerLink::ack_poll`] rather than at L5 (DEBT-22, NARROWED).
    follower_durable: Position,
    /// Accumulates ONE inbound control frame (JOIN or ACK) across partial reads — bounded to one frame.
    ctl_buf: [u8; REPL_CONTROL_FRAME_LEN],
    /// Buffered bytes of the in-progress inbound control frame (`0..REPL_CONTROL_FRAME_LEN`).
    ctl_len: usize,
    /// Set once the follower connection failed closed (EOF, a malformed control frame, or a refused JOIN);
    /// the node stops driving this link (and the client keeps serving UNIMPAIRED — D17-L4).
    closed: bool,
}

impl FollowerLink {
    /// Wrap a connected follower `stream`, setting it NON-BLOCKING (the duties never block; the node's idle
    /// strategy owns the wait) and `TCP_NODELAY` (the safe low-latency default, matching the client path).
    ///
    /// # Panics
    /// Panics if the stream cannot be put in non-blocking mode or accept `TCP_NODELAY` (construction
    /// preconditions — for a freshly connected loopback stream neither fails), like the client connection.
    pub fn new(stream: TcpStream) -> FollowerLink {
        stream
            .set_nonblocking(true)
            .expect("the follower stream must accept non-blocking mode");
        stream
            .set_nodelay(true)
            .expect("the follower stream must accept TCP_NODELAY");
        FollowerLink {
            stream,
            joined: false,
            follower_sent: 0,
            follower_durable: 0,
            ctl_buf: [0u8; REPL_CONTROL_FRAME_LEN],
            ctl_len: 0,
            closed: false,
        }
    }

    /// The SEND duty (design §D20): once JOINED, non-blocking `write` of
    /// `&committed_bytes()[follower_sent .. min(append_position, follower_sent + MAX_REPL_BURST)]`,
    /// advancing `follower_sent` by the bytes actually written (a partial write is fine — it is a byte
    /// stream). `WouldBlock` ⇒ the cursor HOLDS (the leader keeps appending — the retained log is the
    /// retransmit buffer). Returns `1` if any bytes were written, `0` otherwise. Before JOIN, or on EOF,
    /// it is a no-op / closes. Reading `committed_bytes` cannot perturb the client apply cursor (`&Log`).
    pub fn replicate_poll(&mut self, log: &Log) -> usize {
        if self.closed || !self.joined {
            return 0;
        }
        let append = log.append_position();
        let end = append.min(self.follower_sent.saturating_add(MAX_REPL_BURST as u64));
        if end <= self.follower_sent {
            return 0; // nothing new to stream (the follower is caught up to the burst bound)
        }
        let bytes = &log.committed_bytes()[self.follower_sent as usize..end as usize];
        match self.stream.write(bytes) {
            Ok(0) => {
                self.closed = true; // the socket will accept no more — the follower is gone
                0
            }
            Ok(written) => {
                self.follower_sent += written as u64;
                1
            }
            Err(ref error) if error.kind() == ErrorKind::WouldBlock => 0, // the cursor holds
            Err(_) => {
                self.closed = true;
                0
            }
        }
    }

    /// The RECEIVE-CONTROL duty (design §D20): non-blocking read of AT MOST ONE control frame from the
    /// follower. The FIRST frame is the `REPL_JOIN` handshake — decoded + [`validate_join`]d against
    /// `log`; on acceptance `follower_sent` is set to the stated start position (idempotence by
    /// restart-at-position) and streaming begins. Every subsequent frame is a `REPL_ACK` advancing
    /// `follower_durable` (the observed durable frontier). A malformed frame, a refused JOIN, or EOF fails
    /// the link closed — NEVER a skip. Returns `1` if a control frame was processed, `0` otherwise.
    pub fn ack_poll(&mut self, log: &Log) -> usize {
        if self.closed {
            return 0;
        }
        // Read into the control-frame accumulator, bounded to ONE frame's remainder (at-most-one per cycle,
        // Aeron on-advance ack cadence — never per-entry).
        match self.stream.read(&mut self.ctl_buf[self.ctl_len..]) {
            Ok(0) => {
                self.closed = true; // EOF — the follower is gone
                return 0;
            }
            Ok(read) => self.ctl_len += read,
            Err(ref error) if error.kind() == ErrorKind::WouldBlock => {}
            Err(_) => {
                self.closed = true;
                return 0;
            }
        }
        if self.ctl_len < REPL_CONTROL_FRAME_LEN {
            return 0; // a partial control frame — wait for the rest
        }
        let frame = self.ctl_buf; // a full 24-byte control frame (Copy array)
        self.ctl_len = 0;
        if !self.joined {
            // The handshake: decode + validate the JOIN, set the start cursor, or close fail-closed.
            let (term, position) = match decode_repl_join(&frame) {
                Ok(fields) => fields,
                Err(_) => {
                    self.closed = true;
                    return 0;
                }
            };
            match validate_join(term, position, log) {
                Ok(start) => {
                    self.follower_sent = start;
                    self.joined = true;
                    1
                }
                Err(_) => {
                    self.closed = true; // a refused JOIN admits nothing (fail-closed, §7)
                    0
                }
            }
        } else {
            // A `REPL_ACK`: advance the observed durable frontier (a frame-boundary position).
            match decode_repl_ack(&frame) {
                Ok((term, position)) => {
                    // ★ VALIDATE THE ACK'S SEMANTICS, not merely its STRUCTURE. ★ `decode_repl_ack`
                    // checks the frame's shape; these three checks are the ack's analogue of
                    // [`validate_join`]'s, and they are load-bearing now that the frontier is CONSUMED
                    // (the L4.1b rig completes samples on it, and the leader child gates a paid cell on
                    // it). A FORWARD ack completes every pending sample instantly and manufactures an
                    // impossibly fast curve — and the drift gate is ONE-SIDED (D4 fails a curve that is
                    // too slow, never one that is too fast), so nothing downstream would refuse it.
                    //
                    //  * `term == 0` — L4 builds no term logic; a non-zero term is the L5 seam and is
                    //    refused here exactly as [`JoinRefusal::NonZeroTerm`] refuses it at the JOIN.
                    //  * `position <= follower_sent` — the follower cannot have recorded a byte the
                    //    leader never wrote. This is TIGHTER than `<= append_position` and it is O(1);
                    //    re-walking the log for a frame boundary on every ack would be O(frames) on the
                    //    single-writer duty cycle, i.e. an unjustified cost on a measured hot path.
                    //  * `position >= follower_durable` — the durable watermark is monotonic by
                    //    definition; a rewind is either corruption or a stale duplicate, never a fact.
                    //
                    // Any of the three ⇒ fail-closed close, NEVER a skip (§9: a skip forks byte-identity).
                    if term != 0 || position > self.follower_sent || position < self.follower_durable {
                        self.closed = true;
                        return 0;
                    }
                    self.follower_durable = position;
                    1
                }
                Err(_) => {
                    self.closed = true; // a malformed ack fails the link closed (never a skip)
                    0
                }
            }
        }
    }

    /// The last acked frame-boundary position — OBSERVED, never read on the client path (leader-local
    /// commit). Its first PRODUCT consumer is L5's quorum; at L4 it is a measurement/observation handle,
    /// and it IS consumed — by the L4.1b rig's completion frontier and the bench leader child's exit
    /// gate — which is why [`FollowerLink::ack_poll`] validates the ack that advances it.
    pub fn follower_durable(&self) -> Position {
        self.follower_durable
    }

    /// Whether the follower's `REPL_JOIN` handshake has been received + validated, so streaming has
    /// begun. An OBSERVATION handle: nothing on the client path reads it (a leader serves its client
    /// with or without a joined follower — D17-L4). It exists because "I was pointed at a follower" and
    /// "the follower joined" are two different facts, and only the second one means replication is
    /// streaming — the bench leader child gates its MEASUREMENT rendezvous on it (L4.1b §4).
    pub fn is_joined(&self) -> bool {
        self.joined
    }

    /// Whether the follower connection has failed closed (EOF, a malformed control frame, or a refused
    /// JOIN). A closed link does NOT impair the client path (D17-L4): the node keeps serving its client.
    pub fn is_closed(&self) -> bool {
        self.closed
    }
}

// ─── The follower runtime: the follower node's duty loop over one leader connection (design §D20) ────────

/// The FOLLOWER node runtime (design §D20): connects to a leader, sends the `REPL_JOIN` handshake, then on
/// each cycle READS leader log bytes into its [`Follower`] and WRITES a `REPL_ACK` for the latest boundary
/// it advanced to (at most one ack per cycle, naturally coalescing). One thread, non-blocking duties, no
/// lock/CAS. Clock-free on the replication path (no heartbeat ack at L4 — a dead follower is TCP EOF, and
/// nothing consumes leader-side liveness yet; heartbeat acks arrive at L5 with leadership liveness).
pub struct FollowerNode {
    /// The non-blocking connection to the leader (leader→follower log bytes, follower→leader acks).
    stream: TcpStream,
    /// The receive + apply state machine (design §D21). The socket reads DIRECTLY into its log region
    /// ([`Follower::receive_from`] → [`Log::read_into_tail`]) — no bounce buffer (SPEC §5).
    follower: Follower,
    /// The pending ACK egress frame (buffered so a partial write is retried, never re-framed mid-stream).
    ack_buf: [u8; REPL_CONTROL_FRAME_LEN],
    /// The flush cursor into `ack_buf`; `== REPL_CONTROL_FRAME_LEN` means "no ack pending" (fully sent).
    ack_send_start: usize,
    /// The last boundary an ACK was FRAMED for — a new ack is framed only when `acked_position` exceeds it.
    last_acked_sent: Position,
    /// How the follower's duty loop waits when there is no work (D13). **FIXED at
    /// `IdleStrategy::backoff()`** — there is no `with_idle`, and that is the point rather than an
    /// omission: a caller that must vary the regime owns the loop via
    /// [`service_cycle`](FollowerNode::service_cycle), as the bench peer does. Stating it as "defaults to"
    /// would imply a knob a deployment could turn, and the L4.1b §7 step-8 ENVELOPE obligation rests on
    /// the STRONGER fact: no configuration a PRODUCT deployment can run reproduces the `--idle spin`
    /// regime both replication baselines are recorded under.
    idle: IdleStrategy,
    /// Set on EOF / a socket error / a follower fail-closed; the run loop then exits.
    closed: bool,
}

impl FollowerNode {
    /// Connect the follower to a leader `stream` and send the `REPL_JOIN {term: 0, position: 0}` handshake
    /// (a fresh follower streams from the start), then set the stream NON-BLOCKING. `capacity` sizes the
    /// follower's log region (the receive buffer, pre-sized to the workload — bounded memory, D17).
    ///
    /// # Errors
    /// Returns the socket error if the handshake write or the non-blocking switch fails.
    pub fn new(mut stream: TcpStream, capacity: usize) -> std::io::Result<FollowerNode> {
        // Send the fixed 24-byte handshake BLOCKING (setup, never the measured path), THEN go non-blocking.
        stream.set_nodelay(true)?;
        stream.write_all(&encode_repl_join(0, 0))?;
        stream.set_nonblocking(true)?;
        Ok(FollowerNode {
            stream,
            follower: Follower::with_capacity(capacity),
            ack_buf: [0u8; REPL_CONTROL_FRAME_LEN],
            ack_send_start: REPL_CONTROL_FRAME_LEN, // nothing pending
            last_acked_sent: 0,
            idle: IdleStrategy::backoff(),
            closed: false,
        })
    }

    /// Run the follower duty loop until `stop` is set (Acquire) OR the connection fails closed (EOF, a
    /// socket error, or a follower fail-closed): each cycle READs leader bytes into the [`Follower`] and
    /// WRITEs at most one ACK, then idles by the work count. Reads no clock on the replication path.
    pub fn run(&mut self, stop: &AtomicBool) {
        loop {
            let work = self.service_cycle();
            if stop.load(Ordering::Acquire) {
                return;
            }
            if self.closed {
                return;
            }
            self.idle.idle(work);
        }
    }

    /// ONE iteration of the follower duty cycle (`receive_poll` + `ack_poll`), returning the work count —
    /// WITHOUT the stop check and WITHOUT the idle wait. This is the exact body [`run`](FollowerNode::run)
    /// loops, factored out so a caller can own the WAIT (the [`crate::repl_node::LeaderNode::service_cycle`]
    /// precedent).
    ///
    /// It exists because the follower's wait regime is a MEASUREMENT variable, not a constant: the L4.1b
    /// box-B peer is diffed against a `tcp-crossnode-rt` floor whose peer BLOCKS in `read_exact` and is
    /// kernel-woken, so a peer that instead parks on an arrival-blind backoff ladder (up to 1 ms) would
    /// add that park to the very percentiles the D4 diff gates — an unfloored second variable under a
    /// one-variable label. A caller that owns the loop injects its own [`crate::idle::IdleStrategy`] and
    /// its own bound. Reads no clock (the follower stays clock-free on the replication path); a caller
    /// that wants a time bound owns that clock, off this path.
    pub fn service_cycle(&mut self) -> usize {
        self.receive_poll() + self.ack_poll()
    }

    /// The RECEIVE duty: read available leader bytes DIRECTLY into the follower's log region (the TRUE
    /// zero-copy path — socket → region, no bounce buffer; [`Follower::receive_from`]) and apply them. EOF
    /// / a socket error / a follower fail-closed (a malformed frame or a region overflow) closes the
    /// runtime. Returns `1` if any bytes were received + applied, `0` otherwise.
    pub fn receive_poll(&mut self) -> usize {
        if self.closed {
            return 0;
        }
        // `&self.stream` is a `Read` (std's `impl Read for &TcpStream`), so the read goes straight into the
        // log region tail — `self.stream` and `self.follower` are disjoint fields, borrow-checkable with no
        // bounce buffer.
        match self.follower.receive_from(&self.stream) {
            ReceiveOutcome::Received => 1,
            ReceiveOutcome::Idle => 0,
            ReceiveOutcome::Closed => {
                self.closed = true; // EOF, a socket error, a malformed frame, or a region overflow
                0
            }
        }
    }

    /// The ACK duty (at most one per cycle): frame a NEW `REPL_ACK` for the latest boundary ONLY when the
    /// previous ack is fully flushed AND [`Follower::acked_position`] has advanced (bounded + naturally
    /// coalescing — Aeron on-advance cadence, never per-entry), then non-blocking `write` as much as the
    /// socket accepts (a partial write retains the tail, retried next cycle). Returns `1` if a byte was
    /// written this cycle, `0` otherwise.
    pub fn ack_poll(&mut self) -> usize {
        if self.closed {
            return 0;
        }
        if self.ack_send_start >= REPL_CONTROL_FRAME_LEN {
            let acked = self.follower.acked_position();
            if acked <= self.last_acked_sent {
                return 0; // no new boundary to ack
            }
            self.ack_buf = encode_repl_ack(0, acked);
            self.ack_send_start = 0;
            self.last_acked_sent = acked;
        }
        match self.stream.write(&self.ack_buf[self.ack_send_start..]) {
            Ok(0) => {
                self.closed = true; // the socket will accept no more — the leader is gone
                0
            }
            Ok(written) => {
                self.ack_send_start += written;
                1
            }
            Err(ref error) if error.kind() == ErrorKind::WouldBlock => 0, // retain the tail
            Err(_) => {
                self.closed = true;
                0
            }
        }
    }

    /// The follower's applied state, serialized — BYTE-IDENTICAL to the leader's at
    /// [`acked_position`](FollowerNode::acked_position) (the §9 cross-node spine). An observation handle.
    pub fn state_serialized(&self) -> [u8; STATE_SERIALIZED_LEN] {
        self.follower.state_serialized()
    }

    /// The complete-frame boundary the follower has applied + acked — an observation handle.
    pub fn acked_position(&self) -> Position {
        self.follower.acked_position()
    }

    /// Whether the follower runtime has closed (EOF, a socket error, or a follower fail-closed).
    pub fn is_closed(&self) -> bool {
        self.closed
    }
}
