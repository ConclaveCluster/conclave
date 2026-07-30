//! The L4 replication layer — leader → one follower log streaming (SPEC §12 rung L4, §9; §8 D20/D21/D22).
//!
//! The FIRST inter-node replication in the project: the leader streams its RETAINED log bytes to a
//! follower over a bidirectional connection, the follower records + applies them to BYTE-IDENTICAL state
//! (the §9 determinism spine's first cross-node assertion) and acks a durable frame-boundary [`Position`],
//! and the leader tracks follower-match. From **L5** those acked positions are the quorum bag
//! [`crate::repl_node::LeaderNode`]'s majority-commit watermark is computed from, so an ack is a PRODUCT
//! input and every field of it is validated fail-closed ([`FollowerLink::ack_poll`]).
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
//! (close-and-rejoin), NEVER a skip (a skip silently forks byte-identity, §9). The [`Follower`] STATE
//! MACHINE reads NO clock (its state is a pure function of the bytes) — still true at L5.1, which gives
//! the RUNTIME around it ([`FollowerNode`]) a clock and the state machine none.
//!
//! # L5.1 — leadership liveness: an ARRIVAL observation, a heartbeat arm, a per-link deadline
//!
//! L4 shipped no heartbeat: a dead follower was TCP EOF, and nothing consumed leader-side liveness. L5.0
//! made `follower_durable` a PRODUCT input (the quorum bag), and its security fix made
//! [`FollowerLink::ack_poll`]'s work count follow the STATE CHANGE — which collapsed *"the peer
//! heartbeated at a stale position"* and *"the peer sent nothing"* into the same `0`. L5.1 repairs that
//! collapse and closes the loop, in three pieces:
//!
//!  * [`FollowerLink::frames_arrived`] — the ARRIVAL observation, BUILT rather than inferred (AC1).
//!  * [`FollowerNode`]'s heartbeat arm — with no advance for
//!    [`HEARTBEAT_INTERVAL`](crate::liveness::HEARTBEAT_INTERVAL), re-send the latest boundary, so a
//!    live-but-throttled member keeps proving it exists (AC2). This is the follower's FIRST clock:
//!    injected, and read only on the [`CLOCK_REFRESH_CYCLES`](crate::liveness::CLOCK_REFRESH_CYCLES)
//!    cadence.
//!  * [`FollowerLink::close_progress_window`] — the leader's per-link progress deadline, keyed on the
//!    ARRIVAL and re-anchored by the v1.17 rule, so it measures the PEER's silence and never the
//!    DETECTOR's own unavailability (AC3/AC4). Its consumer is [`crate::repl_node::LeaderNode`].

use std::io::{ErrorKind, Read, Write};
use std::net::TcpStream;
use std::sync::atomic::{AtomicBool, Ordering};

use crate::clock::{Clock, SystemClock};
use crate::command::{STATE_SERIALIZED_LEN, State};
use crate::frame::{self, FRAME_ALIGNMENT, FRAME_HEADER_LEN, FRAME_VERSION, align_up};
use crate::framing::{FrameReader, FrameRing, FrameWriter, PollOutcome};
use crate::idle::IdleStrategy;
use crate::liveness::{CLOCK_REFRESH_CYCLES, HEARTBEAT_INTERVAL_NANOS};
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

/// The maximum bytes ONE [`FollowerLink::replicate_poll`] streams in ONE duty cycle — a **PER-LINK**
/// bound on replication's cycle share, so no single link can monopolize the shared node thread and starve
/// the client duties (Aeron `Sender` ratio-scheduling). The retained log IS the retransmit buffer, so a
/// laggard just leaves the cursor behind and catch-up is the SAME path with a bigger range. Its VALUE is a
/// gate-arbitrated default (the L4.1b `session-tcp-repl-rt` cell measures the client-tail cost of the
/// added duty); a documented default, not a product knob.
///
/// **It is per-link, so the CYCLE's replication share scales with N.**
/// [`crate::repl_node::LeaderNode`] drives every open link each cycle, so a configured cluster of `N`
/// followers can issue up to `N x MAX_REPL_BURST` streamed bytes and `N` control-channel `read`s per
/// cycle (`ack_poll` reads unconditionally on an open link). Read this constant as the per-link ration it
/// is, never as a per-cycle total — the L4.1b `session-tcp-repl-rt` measurement that arbitrated its value
/// was recorded at N=1, where the two coincide, and a wider cluster's client-tail cost is L5.2's to
/// measure. A GLOBAL per-cycle budget is deliberately NOT imposed: it would ration a laggard behind a
/// fast follower, and under quorum commit the laggard is precisely the member whose ack the cluster is
/// waiting for.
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
    walks_to_boundary(log.committed_bytes(), 0, position)
}

/// Whether walking the self-parsing length-prefixed frames of `bytes` FORWARD from `from` lands EXACTLY
/// on `target`. `from` must itself be a known boundary — the JOIN handshake position, or the last position
/// this walk already accepted — which is what lets the leader validate an ack in O(1) AMORTIZED time: each
/// frame is walked at most once per link over the run, instead of `O(frames)` from zero on every ack.
///
/// ★ AMORTIZED IS NOT PER-CYCLE, AND THE ORIGINAL WORDING HERE CONFLATED THEM. ★ *(Step-4.5 finding; the
/// struck claim was "the same order of work the send duty performs" — the send duty is bounded PER CYCLE by
/// [`MAX_REPL_BURST`] (64 KiB/link), and this walk is NOT.)* Its per-call ceiling is
/// `follower_sent − validated_boundary`, i.e. in principle the whole retained log. Scoped honestly:
///  * **At a configured n=2 it is SELF-BOUNDING** — commit is that one follower's `follower_durable`, and
///    ingress caps `append − commit` at `MAX_IN_FLIGHT` frames, so the gap this walk can ever cover is
///    ~256 frames (asserted as an EQUALITY by `conclave-core/tests/l5_bend_not_break.rs`). Sub-µs.
///  * **At n >= 3 the bound DISAPPEARS** — commit is the *fastest* majority, so a LAGGARD's
///    `follower_durable` is not capped by the in-flight window: its gap can grow toward the retained log
///    while the fast follower keeps commit moving, and that laggard's next ack then walks the whole gap in
///    ONE duty cycle, in front of the client's response. Not adversarial-only — a CFS-quota throttle stall
///    (ENVELOPE §1d: ~50–89 ms at `cpu=0.5`) is exactly the mechanism that pauses a follower for many
///    cycles and makes it resume with a large jump.
///
/// ★ "An adversary gets only ONE such walk" — **MEASURED FALSE at the Step-4.6 seat; the claim held only
/// for the REJECTED walk.** ★ A *rejected* walk does close the link ([`FollowerLink::ack_poll`] sets
/// `closed`, and every later poll short-circuits), so that arm is one-shot. But the **ACCEPTED** walk is
/// REPEATABLE with no reconnect and no refusal: with an honest partner keeping commit moving, the laggard's
/// gap re-accumulates as fast as the leader streams. Reproduced three consecutive times on one open link at
/// a configured n=3 — gap ~**469×** the `MAX_IN_FLIGHT` window each time, `closed_follower_links = 0`
/// throughout, slowest single duty cycle ~277 µs; and ~**1.04 ms** in one `ack_poll` for a full 8 MiB
/// default log (~3 ns per walked frame).
///
/// ★ **THOSE FOUR FIGURES ARE AN UNARCHIVED IN-PROCESS OBSERVATION ON THE DEV BOX — MAGNITUDE ONLY.** ★
/// No harness, environment or run artifact is named because none was kept and none exists under `deploy/`
/// (D3 / SPEC §5 forbidden-pattern 8). What this row's obligation needs is the DIRECTION and the ORDER of
/// magnitude, and both survive the weaker label; the digits parameterise nothing shipped. What is NOT
/// merely observed is the per-cycle unboundedness itself — that is structural, and reasoned from
/// [`MAX_REPL_BURST`] bounding the send duty while this walk has no per-cycle bound at all.
///
/// For scale, the one figure here that IS artifact-backed: a COMMITTED 320 ns idle cycle (ENVELOPE §1d;
/// anchored re-measurement of the 9 `runc-cpumax` `cadence-spin` executions in
/// `deploy/l3c/evidence/d16-floorlogs/` gives 318-338, modal 320 — an earlier draft said "~282 ns", which
/// appears nowhere in that corpus).
///
/// Total work stays amortized O(1) per
/// frame — that claim is true — but the **DISTRIBUTION is peer-chosen and there is no per-cycle bound at
/// all.** **The per-cycle CAP (carry a partial cursor + a pending, still-unaccepted ack across cycles — the
/// shape `ctl_len` already uses for a partial control frame, so fail-closed is preserved and an overshoot
/// still closes the link) plus a catch-up measurement cell are owed at L5.3, where n >= 3 first ships**
/// (PLAN, the L5.3 row).
///
/// FAIL-CLOSED in every direction: a `target` BELOW `from` (a frontier below the follower's own stated
/// starting point), a partial header before the target, a length word BELOW a bare `FRAME_HEADER_LEN`
/// (the same lower bound `decode_apply_one` applies — a shorter one would `align_up` to 8 and step the
/// cursor into a real frame's PAYLOAD, after which payload bytes are read as a header), or a walk that
/// steps OVER the target all return `false`. It never reads a length word it has not first bounded
/// against `bytes.len()`, so an untrusted position cannot walk it out of the committed range.
fn walks_to_boundary(bytes: &[u8], from: Position, target: Position) -> bool {
    if target < from {
        return false; // a forward-only walk can never reach a position behind its cursor
    }
    let target = target as usize;
    let mut pos = from as usize;
    while pos < target {
        if pos + FRAME_HEADER_LEN > bytes.len() {
            return false; // a partial header before the target — not a boundary
        }
        let raw_len = frame::read_len(&bytes[pos..pos + FRAME_HEADER_LEN]);
        // The SAME lower bound `decode_apply_one` applies (`log.rs`): a length word below a bare header
        // is MALFORMED, not a short frame. Without it a `raw_len` in `1..=7` passes `> 0`, `align_up`s to
        // 8, and steps the cursor INTO a real frame's PAYLOAD — after which the walk reads payload bytes
        // as a header. That is exactly the field infidelity the claim register rejected the O(1)
        // `read_len(region[P])` sniff for, and it would be reintroduced here by omission. Unreachable
        // today (this walks the LEADER's own log, which only ever writes well-formed frames) — but it
        // goes live the moment L7 points this at bytes a peer produced, and a bound that must be added
        // later under pressure is one that will not be.
        if raw_len < FRAME_HEADER_LEN as i32 {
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
/// (design §D20). Holds the follower socket + three plain node-thread cursors: `follower_sent` (bytes
/// streamed), `follower_durable` (the last acked frame-boundary — a POSITION IN THE L5 QUORUM BAG), and
/// `validated_boundary` (the O(1)-amortized ack-boundary cursor). It reads the follower's `REPL_JOIN`
/// handshake (validated against the log), streams
/// `[follower_sent, min(append_position, follower_sent + MAX_REPL_BURST))` per cycle, and consumes
/// `REPL_ACK`s. No lock/CAS (single-writer `&mut`).
///
/// It READS no clock, at L5.1 as at L4: the link records that a frame ARRIVED
/// ([`frames_arrived`](FollowerLink::frames_arrived)) and the LEADER — which already owns an injected
/// [`Clock`] — hands it a CACHED reading once per closed window
/// ([`close_progress_window`](FollowerLink::close_progress_window)). So the link's behaviour stays a pure
/// function of the bytes plus one number it is given, and the timeout costs the duty cycle no syscall.
///
/// # DISCLOSED: L5.1's four fields took this struct past one cache line (64 → 88 bytes)
///
/// Measured, not estimated — `size_of` at HEAD and on this tree: **64 → 88 bytes**, alignment 8. So a link
/// no longer fits one 64-byte line and `closed` now sits on the second. **Immaterial at the shipped n=1**
/// (one link, single-writer `&mut`, no sharing and no contention — nothing here is read by another core),
/// and it is disclosed rather than fixed because the alternative is packing decisions with no measured
/// need behind them. It is recorded because the REUSED `repl-ack-rt` / `session-tcp-repl-rt` curves were
/// recorded at 64 bytes, and because the arithmetic changes when L7 gives a leader many links to walk per
/// cycle: that is the rung where a layout question earns a measurement.
pub struct FollowerLink {
    /// The non-blocking follower connection: leader→follower carries raw log bytes, follower→leader carries
    /// control frames (JOIN then ACKs).
    stream: TcpStream,
    /// Whether the follower's `REPL_JOIN` handshake has been received + validated (streaming only starts
    /// after it, so the leader honors the follower's stated start position).
    joined: bool,
    /// Bytes streamed to the follower — a cursor into [`Log::committed_bytes`]; the retained log IS the
    /// retransmit buffer, so this holds no extra resource for a laggard (D17 — a retention property, and
    /// one L5's commit rule does not touch).
    follower_sent: Position,
    /// The last acked frame-boundary position — a PRODUCT input from L5 on: it is one of the positions
    /// [`crate::repl_node::LeaderNode`]'s majority-commit watermark is the k-th largest of, so the client's
    /// response now depends on it and every ack that advances it is validated fail-closed in
    /// [`FollowerLink::ack_poll`] (DEBT-22, CLOSED at L5.0). Its other readers are the L4.1b measurement
    /// rig and the bench leader child's exit report.
    follower_durable: Position,
    /// The last position VALIDATED as a frame BOUNDARY of the leader's log — seeded at the JOIN position
    /// (already boundary-checked by [`validate_join`]) and advanced only by an ACCEPTED ack.
    ///
    /// ★ THE ASYMMETRY WITH `follower_durable`, WHICH THE SAME HANDSHAKE LEAVES AT 0 — AND WHAT AN
    /// UNTRUSTED PEER CAN DO WITH IT. ★ A link that JOINs at `J > 0` states on the wire that it already
    /// holds `J` bytes, and this cursor believes it, while `follower_durable` stays 0 until the first ACK.
    ///
    /// **An earlier version of this note called that "CONSERVATIVE (it can only under-commit, never
    /// over-commit) and unreachable today". BOTH HALVES ARE MEASURABLY FALSE, and the struck claim is kept
    /// so the false rationale stays auditable (rule 1).** Measured with the JOIN position as the only
    /// variable: control `join_at = 0` ⇒ commit 0, the peer received 240 bytes, the client got 0
    /// responses. Attack `join_at = 240` (the LIVE `append_position`) ⇒ **commit 240, the peer received
    /// ZERO bytes, and 10 client commands were answered as "held by a majority"**. Cost: two 24-byte
    /// control frames — 48 bytes — with `link_closed = false` throughout. So the seeding OVER-commits, and
    /// it is reachable by any peer that can complete a handshake.
    ///
    /// "Unreachable today" was the wrong KIND of argument: it reasoned from our own [`FollowerNode`]'s
    /// BEHAVIOUR rather than from a check — fail-open reasoning at a boundary D18 itself names
    /// untrusted-in-future. ~~The narrower "no PRODUCTION path composes a non-zero JOIN"~~ **is the SAME
    /// kind of argument and is struck for the same reason** — it is still a statement about what our code
    /// happens to send.
    ///
    /// The defensible form is TOPOLOGICAL, a property of the deployment rather than of a peer's
    /// behaviour: **the leader DIALS its followers and exposes NO INBOUND FOLLOWER PORT**, so reaching
    /// [`FollowerLink::ack_poll`] at all requires occupying the configured `--follower-peer` address or
    /// sitting on-path. That is checkable from the code, not inferred from good manners — and it names
    /// its own expiry: **the property EVAPORATES the moment L7 adds accept-side reconnect.** Recorded as
    /// an L7 obligation (PLAN, (v-b)) with the measured attack attached, rather than narrowed here: L7's
    /// reconnect needs a non-zero JOIN by construction, so refusing one now would be churn against a
    /// hazard the current topology excludes. **It becomes a BLOCKER at the first slice admitting an
    /// untrusted inter-node peer.**
    ///
    /// It is the
    /// cursor [`walks_to_boundary`] starts from, which is what makes the boundary check O(1) AMORTIZED
    /// rather than an `O(frames)` re-walk from zero on every ack — an unjustified cost on the
    /// single-writer duty cycle, and a peer contract with no floor (a walk from zero would accept a
    /// frontier BELOW the position the follower itself said it already held).
    validated_boundary: Position,
    /// Accumulates ONE inbound control frame (JOIN or ACK) across partial reads — bounded to one frame.
    ctl_buf: [u8; REPL_CONTROL_FRAME_LEN],
    /// Buffered bytes of the in-progress inbound control frame (`0..REPL_CONTROL_FRAME_LEN`).
    ctl_len: usize,
    /// ★ THE L5.1 ARRIVAL OBSERVATION (SPEC §10 L5.1-AC1) — how many COMPLETE control frames have arrived
    /// from this follower and been consumed, JOIN or ACK, advancing or NOT. ★
    ///
    /// It exists because L5.0's security fix COLLAPSED two facts: since [`ack_poll`](FollowerLink::ack_poll)'s
    /// work count follows the STATE CHANGE (`advanced as usize`), *"the peer heartbeated at a stale
    /// position"* and *"the peer sent nothing at all"* both report `0`. The first is a live-but-throttled
    /// member that MUST stay in the quorum bag; the second is a candidate for exclusion. `absent` is not
    /// `0` (rule 5), so the observation is BUILT here rather than inferred from a count that cannot carry
    /// it — and it is deliberately a SEPARATE field from the work count, never a restoration of it.
    arrivals: u64,
    /// `arrivals` as it stood when the previous clock window CLOSED. `arrivals != arrivals_at_window` IS
    /// the v1.17 RE-ANCHOR condition, per LINK (the client's analogue is
    /// `SessionLiveness::client_frame_since_sample`).
    ///
    /// It is derived from the SAME counter [`frames_arrived`](FollowerLink::frames_arrived) publishes,
    /// deliberately: a second parallel flag would be a duplicate of the rung's root fact that could drift
    /// from it, and would leave the published observation with no production consumer. The arrival path
    /// therefore carries ONE increment and nothing else — no clock read, no syscall, no allocation, no
    /// lock/CAS.
    arrivals_at_window: u64,
    /// The cached clock reading this link's progress deadline is measured from. Seeded at the leader's
    /// construction sample ([`seed_progress_anchor`](FollowerLink::seed_progress_anchor)) and re-anchored
    /// by every closed window in which a frame ARRIVED — never by a clock this link reads itself.
    progress_anchor_nanos: u64,
    /// Whether no control frame has arrived from this follower for `LINK_PROGRESS_TIMEOUT`, so its
    /// position is EXCLUDED from the quorum bag ([`is_progress_stalled`](FollowerLink::is_progress_stalled)).
    /// REVOCABLE, unlike `closed`: the next arriving frame re-anchors the deadline and returns this link
    /// to the bag at the following sample.
    progress_stalled: bool,
    /// Set once the follower connection failed closed (EOF, a malformed control frame, or a refused JOIN);
    /// the node stops driving this link, and the client CONNECTION is never impaired by it (D17 — it bends,
    /// it does not break). What a close DOES affect from L5.0 on is COMMIT: this link is excluded from the
    /// quorum bag, so if fewer than `k` members remain the watermark stalls and the client's commands are
    /// still accepted and appended but no longer ANSWERED ([`crate::repl_node::LeaderNode`]).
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
            validated_boundary: 0,
            ctl_buf: [0u8; REPL_CONTROL_FRAME_LEN],
            ctl_len: 0,
            arrivals: 0,
            arrivals_at_window: 0,
            progress_anchor_nanos: 0,
            progress_stalled: false,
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
    /// the link closed — NEVER a skip.
    ///
    /// Returns `1` only for FORWARD PROGRESS — a JOIN accepted, or an ack that ADVANCED
    /// `follower_durable`. An accepted-but-non-advancing ack (a repeat, which is what a heartbeat ack is)
    /// returns `0`: the count feeds `idle.idle(work)`, so anything else would let a peer hold this node
    /// off its D13 idle strategy at a rate of its own choosing. See the accepted-ack arm for the observed
    /// acceleration that motivated it, and for why this floor suffices at n=2 and does NOT at n >= 3.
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
        // ★ THE ARRIVAL OBSERVATION (L5.1 AC1), recorded HERE — where a COMPLETE frame is taken off the
        // wire — and NOT where one is validated or where it advances something. ★ One increment is the
        // whole mechanism: the leader's progress deadline keys on THIS counter moving
        // (`close_progress_window`), so the fact `frames_arrived` publishes and the fact the timeout
        // decides on are the same field and cannot drift apart.
        //
        // WHY the last byte and not the read: a peer dribbling bytes produces real successful `read`s
        // forever without ever completing a frame, so an observation keyed on reads (or on bytes, or on
        // "the socket had something") would hand any peer an unreclaimable seat in the quorum bag for one
        // byte per progress timeout. `ctl_len` accumulates one frame across partial reads BY DESIGN, so
        // the completion of that accumulation is the honest event.
        //
        // WHY before the JOIN/ACK validation below: a MALFORMED frame, a refused JOIN and an out-of-
        // contract ack all fail the link CLOSED on the very next lines, and a closed link is excluded from
        // the quorum bag regardless — so counting the arrival first cannot buy a peer a seat, and it keeps
        // this the single site where "a frame arrived" is decided.
        self.arrivals += 1;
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
                    // The JOIN position was just boundary-validated, so it SEEDS the ack cursor: every
                    // later ack is validated by walking FORWARD from here, and a position below it — a
                    // frontier below the follower's own stated starting point — is refused.
                    self.validated_boundary = start;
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
                    // checks the frame's shape; these four checks are the ack's analogue of
                    // [`validate_join`]'s, and they are load-bearing because the frontier is CONSUMED:
                    // from L5 it is a POSITION IN THE QUORUM BAG, so a forged ack does not merely
                    // mis-report a measurement — it commits, and answers a client for, a command no
                    // majority holds. (It also completes every pending L4.1b sample instantly and
                    // manufactures an impossibly fast curve, which the ONE-SIDED drift gate would never
                    // refuse: D4 fails a curve that is too slow, never one that is too fast.)
                    //
                    //  * `term == 0` — L5.0 builds no term logic; a non-zero term is the L7 seam and is
                    //    refused here exactly as [`JoinRefusal::NonZeroTerm`] refuses it at the JOIN.
                    //  * `position <= follower_sent` — the follower cannot have recorded a byte the
                    //    leader never wrote. TIGHTER than `<= append_position`, and O(1).
                    //  * `position >= follower_durable` — the durable watermark is monotonic by
                    //    definition; a rewind is either corruption or a stale duplicate, never a fact.
                    //    ★ MEASURED at L5.0, and recorded because a false rationale is worse than no
                    //    check: this clause is now REDUNDANT. `validated_boundary >= follower_durable`
                    //    always (they are set together on every accepted ack, and the cursor starts at
                    //    the JOIN position while the frontier starts at 0), so the forward-only walk below
                    //    already refuses every rewind. Deleting this clause was tried and left BOTH
                    //    `l41b_ack_validation.rs` and `l5_ack_contract.rs` fully green. It is KEPT anyway
                    //    (rule 1b: a guard that became redundant is not a guard you may delete) — it is
                    //    O(1), it keeps a rewind attributable to monotonicity rather than to geometry, and
                    //    it survives any future change to the cursor's seeding.
                    //  * a FRAME BOUNDARY, walked forward from `validated_boundary` (DEBT-22). Stated
                    //    honestly: a mid-frame ack is a CONTRACT violation, not a commit-safety hazard —
                    //    `poll_apply(limit)` applies only frames WHOLLY within the limit, so a mid-frame
                    //    commit UNDER-commits (conservative) and can never over-commit. The check's value
                    //    is fail-closed peer discipline plus the premise that makes majority-of-BYTE-
                    //    positions equal majority-of-entry-indices: acks land on the one cluster-wide
                    //    strictly-monotone boundary sequence. The opposite rationale would be a FALSE one.
                    //
                    // Any of the four ⇒ fail-closed close, NEVER a skip (§9: a skip forks byte-identity).
                    // The three O(1) clauses are checked BEFORE the walk so each refusal stays
                    // attributable to one cause, and so a garbage position costs no walk at all.
                    if term != 0 || position > self.follower_sent || position < self.follower_durable {
                        self.closed = true;
                        return 0;
                    }
                    if !walks_to_boundary(log.committed_bytes(), self.validated_boundary, position) {
                        self.closed = true;
                        return 0;
                    }
                    // ★ WORK IS FORWARD PROGRESS, NOT A FRAME HANDLED — otherwise the PEER owns this
                    // node's duty-cycle rate. ★ A repeat ack (`position == follower_durable`) is ACCEPTED
                    // by design: the monotonicity clause above is `<`, not `<=`, and a repeat is exactly
                    // what a HEARTBEAT ack is — one that advances nothing, which `L5.1` ships
                    // deliberately. But the returned count feeds `idle.idle(work)`
                    // (`crate::repl_node::LeaderNode::replication_cycle`), so reporting `1` for it lets a
                    // peer reset the D13 backoff ladder every cycle and hold the leader off its idle
                    // strategy forever. OBSERVED: a JOINed peer flooding duplicate acks accelerated the
                    // leader's cycle rate by ~3 ORDERS OF MAGNITUDE, with `link_closed=false` and nothing
                    // malformed on the wire — enough to burn `MAX_STALLED_ABORT_CYCLES` in minutes rather
                    // than the ~32 h its disclosure assumes, restoring the round-1 eviction on a peer's
                    // schedule against a client that was keep-aliving throughout. (D3: an UNARCHIVED
                    // in-process observation on the dev box, MAGNITUDE ONLY — no harness, environment or
                    // run artifact is named because none was kept, and the argument needs only the
                    // direction and the order of magnitude. The BEHAVIOUR has a real oracle:
                    // `l5_bend_not_break::a_peer_flooding_non_advancing_acks_…` asserts the work count
                    // itself and is registry-guarded.)
                    //
                    // So the accepted-but-non-advancing ack reports ZERO. This is the SAME rule
                    // `crate::connection::IngressActivity::work_count` already applies to a back-pressure
                    // ABORT — "it consumed nothing and mutated nothing, so counting it as work would keep
                    // the duty loop off its idle strategy" — which the codebase had and had not carried
                    // across the two duties.
                    //
                    // ★ AT A CONFIGURED n=2 this closes the channel PROVABLY rather than by degree: to
                    // manufacture work a peer must ADVANCE its frontier, and at k=2 the commit watermark
                    // IS that frontier, so advancing it is real progress that resets the stall budget
                    // anyway. ★ **That qualification is load-bearing, and an earlier draft stated the
                    // sentence UNQUALIFIED.** At n >= 3 it is FALSE by arithmetic: `commit` is the k-th
                    // largest, so a LAGGARD ratcheting strictly BELOW the watermark advances its own
                    // cursor, reports work on every ack, and moves `commit` not at all — peer-chosen work
                    // with no progress, the same channel one level up. (Observed at the round-4 security
                    // seat at ~20x, supply-limited rather than rate-limited, commit unchanged, both links
                    // open — same D3 label as above.)
                    //
                    // THE GENERAL INVARIANT, which is what a future reader needs rather than either
                    // figure: **work must follow a change in the quantity the budget's DENOMINATOR
                    // depends on — COMMIT — never one link's cursor.** At n=2 the two coincide, which is
                    // exactly why this floor suffices here and stops sufficing the moment a third member
                    // exists. Not composable in production at L5.0 (the only production root is
                    // `with_link`, n=2, and the leader DIALS — there is no inbound follower port), so no
                    // code change is owed now; the n >= 3 shape (`advanced && position > commit_before`,
                    // or DEBT-17's arrival-aware wait, which dissolves this and the backoff reclaim
                    // asymmetry together) is owed at L5.3, where n >= 3 first ships.
                    let advanced = position > self.follower_durable;
                    self.validated_boundary = position;
                    self.follower_durable = position;
                    advanced as usize
                }
                Err(_) => {
                    self.closed = true; // a malformed ack fails the link closed (never a skip)
                    0
                }
            }
        }
    }

    /// The last acked frame-boundary position — this member's contribution to the L5 quorum bag, and
    /// therefore a PRODUCT input to the client's response (`crate::repl_node::LeaderNode`). Also read by
    /// the L4.1b rig's completion frontier and the bench leader child's exit gate. Every ack that advances
    /// it is validated fail-closed in [`FollowerLink::ack_poll`].
    pub fn follower_durable(&self) -> Position {
        self.follower_durable
    }

    /// ★ THE L5.1 ARRIVAL OBSERVATION (SPEC §10 L5.1-AC1). ★ How many COMPLETE control frames have
    /// ARRIVED from this follower and been consumed since construction — `REPL_JOIN` or `REPL_ACK`,
    /// ADVANCING or NOT. Monotone non-decreasing.
    ///
    /// **Distinct from [`ack_poll`](FollowerLink::ack_poll)'s work count BY CONSTRUCTION:** the work count
    /// follows the STATE CHANGE (that is L5.0's security fix, and it must stay), this follows the ARRIVAL.
    /// It is what lets a leader tell *"the peer heartbeated at a stale position"* — a live-but-throttled
    /// member that MUST stay in the quorum bag — from *"the peer sent nothing at all"*, both of which
    /// report `0` work since L5.0. A partially delivered frame is NOT an arrival: this moves only when a
    /// frame's last byte lands.
    ///
    /// It publishes the very FIELD the mechanism decides on — not a summary derived from it:
    /// [`close_progress_window`](FollowerLink::close_progress_window) reads `self.arrivals`, this reads
    /// `self.arrivals`, and one field with two readers cannot disagree with itself. *(Stated precisely
    /// because the earlier wording claimed the exclusion path calls this GETTER, which it does not: the
    /// getter's own callers are the AC1 oracles. The no-drift property comes from the shared field, not
    /// from a call.)*
    ///
    /// It reads NO clock — the link stays clock-free (D21), and the LEADER, which already owns an injected
    /// [`crate::clock::Clock`], stamps the deadline.
    pub fn frames_arrived(&self) -> u64 {
        self.arrivals
    }

    /// Seed this link's progress deadline anchor to the node's cached clock reading at LEADER
    /// construction (L5.1) — the peer analogue of `SessionLiveness`'s construction seed, and the reason a
    /// link built and JOINed seconds BEFORE its leader (the bench leader child's rendezvous) is not
    /// instantly stalled by time that passed before the leader began serving.
    pub(crate) fn seed_progress_anchor(&mut self, cached_nanos: u64) {
        self.progress_anchor_nanos = cached_nanos;
    }

    /// Discharge this link's PROGRESS deadline for one CLOSED clock window (SPEC §10 L5.1-AC3/AC4).
    ///
    /// Called by [`crate::repl_node::LeaderNode`] once per closed window — never per cycle and never with
    /// a fresh clock read: `cached_nanos` is the node's CACHED reading, so the whole timeout costs the
    /// duty cycle nothing but the compare below.
    ///
    /// ★ THE v1.17 RE-ANCHOR RULE, GENERALIZED FROM THE CLIENT'S SESSION TO A PEER DEADLINE. ★ If
    /// [`frames_arrived`](FollowerLink::frames_arrived) MOVED in the window this sample closes — the AC1
    /// observation, and the only fact that can tell a throttled member from a dead one — the deadline is
    /// re-anchored to the FRESH reading. Without it, a leader that was itself off-CPU — a SIGSTOP, a KVM pause / live
    /// migration, the k8s freezer cgroup, extreme vCPU steal — resumes holding an anchor stamped in the
    /// PRE-freeze epoch, compares it against a cache that leapt by the whole frozen span, and declares
    /// every live peer dead in one cycle while holding their frames in its own receive buffer. That is the
    /// detector measuring its OWN unavailability, and at n ≥ 3 it is a self-inflicted total loss of
    /// quorum.
    ///
    /// ★ AND THE RE-ANCHOR MUST NOT BECOME IMMUNITY. ★ The discriminator is whether a frame ARRIVED —
    /// never "was this link ever alive" and never "has the clock leapt". A window with no arrival is NOT
    /// re-anchored, so a genuinely silent peer still leaves the bag; a fix that re-anchored
    /// unconditionally, or suspended the timeout after a leap, would trade a false eviction for a worse
    /// false RETENTION (a frozen in-memory ack counting toward NEW commits forever).
    ///
    /// The exclusion is REVOCABLE and is NOT a close: the socket stays open and keeps being streamed to,
    /// so a member whose frames resume is re-anchored and back in the bag at the next sample.
    ///
    /// ★ **THE ANCHOR MUST BE STAMPED FROM THE READING THAT CLOSES THE WINDOW, NOT FROM THE ONE THAT WAS
    /// CACHED WHILE IT WAS OPEN — AND NO COMMITTED TEST COVERS THAT.** ★ `progress_anchor_nanos` has
    /// exactly two writers (this line and [`seed_progress_anchor`](FollowerLink::seed_progress_anchor)),
    /// both taking a reading the leader hands in, which is why the L3.1b epoch straddle has no second
    /// clock to straddle here. **That is a property of the ONE assignment above, not an impossibility:**
    /// stamping `cached_nanos` as it stood while the window was open re-creates the v1.17 defect exactly,
    /// and the Step-4 process seat demonstrated it evicting a live peer on this suite's own rig while the
    /// whole committed suite stayed green. An arm for it is OWED — do not read the suite's silence here as
    /// coverage.
    pub(crate) fn close_progress_window(&mut self, cached_nanos: u64, timeout_nanos: u64) {
        if self.closed {
            return; // already excluded, and for a reason a deadline cannot revoke
        }
        if self.arrivals != self.arrivals_at_window {
            self.arrivals_at_window = self.arrivals;
            self.progress_anchor_nanos = cached_nanos;
            self.progress_stalled = false;
            return;
        }
        if cached_nanos.saturating_sub(self.progress_anchor_nanos) >= timeout_nanos {
            self.progress_stalled = true;
        }
    }

    /// Whether NO control frame has arrived from this follower for `LINK_PROGRESS_TIMEOUT`, so its
    /// position must be EXCLUDED from the quorum bag ([`crate::repl_node::LeaderNode`]): a frozen
    /// in-memory ack dies with its process, so a member that has stopped sending frames must stop counting
    /// toward NEW commits. A live-but-THROTTLED member — one still heartbeating at a stale position — is
    /// never this, which is the half of the rung that can actually hurt a cluster.
    pub(crate) fn is_progress_stalled(&self) -> bool {
        self.progress_stalled
    }

    /// Whether the follower's `REPL_JOIN` handshake has been received + validated, so streaming has
    /// begun. An OBSERVATION handle: nothing on the client path reads it — a leader ACCEPTS and APPENDS
    /// its client's commands with or without a joined follower (D17). From L5.0 on it does not ANSWER
    /// them until a majority holds them, and an un-joined link contributes no position to the quorum bag,
    /// so a leader whose links have not joined yet appends without applying (design §2.3, cold boot). It
    /// exists because "I was pointed at a follower" and
    /// "the follower joined" are two different facts, and only the second one means replication is
    /// streaming — the bench leader child gates its MEASUREMENT rendezvous on it (L4.1b §4).
    pub fn is_joined(&self) -> bool {
        self.joined
    }

    /// Whether the follower connection has failed closed (EOF, a malformed control frame, or a refused
    /// JOIN). A closed link never closes the client CONNECTION (D17 — it bends, it does not break): the
    /// node keeps consuming and appending its client's commands. From L5.0 on it is also EXCLUDED from
    /// the quorum bag, so once fewer than `k` of the configured members remain, commit STALLS and those
    /// accepted commands stop being ANSWERED until a majority returns
    /// ([`crate::repl_node::LeaderNode::commit_position`]).
    pub fn is_closed(&self) -> bool {
        self.closed
    }
}

// ─── The follower runtime: the follower node's duty loop over one leader connection (design §D20) ────────

/// The FOLLOWER node runtime (design §D20; L5.1's heartbeat arm): connects to a leader, sends the
/// `REPL_JOIN` handshake, then on each cycle READS leader log bytes into its [`Follower`] and WRITES a
/// `REPL_ACK` — on ADVANCE, or, with no advance for
/// [`HEARTBEAT_INTERVAL`](crate::liveness::HEARTBEAT_INTERVAL), a re-send of its latest boundary (Aeron's
/// on-advance-OR-heartbeat shape). At most one ack per cycle, naturally coalescing. One thread,
/// non-blocking duties, no lock/CAS.
///
/// # The follower's FIRST clock (L5.1), and the exact line it may not cross
///
/// L4 shipped this runtime clock-free — *"a dead follower is TCP EOF"* — because nothing consumed
/// leader-side liveness. L5.1's leader-side progress timeout consumes it, so the heartbeat arm exists and
/// it needs a clock. The clock is INJECTED ([`with_clock`](FollowerNode::with_clock)) and is read on the
/// SAME bounded [`CLOCK_REFRESH_CYCLES`] cadence the client-facing node uses: **never per received frame
/// and never per applied frame**, so the REUSED `repl-ack-rt` curve — recorded against a follower that
/// read no clock at all — is not being spent on a changed hot path. The structural oracle is
/// `conclave-core/tests/l51_heartbeat_arm.rs::the_followers_new_clock_costs_its_receive_path_no_per_frame_clock_read`.
///
/// The [`Follower`] state machine it drives is STILL clock-free (D21): the clock never touches receive,
/// apply, or the acked frontier, so replicated state stays a pure function of the bytes.
///
/// # Why the clock parameter carries a DEFAULT
///
/// `C = SystemClock` is what a follower runs unless a caller says otherwise, so naming it is noise at
/// every site that wants the product's own clock — and, decisively, a bare `FollowerNode` in TYPE position
/// keeps resolving. That matters beyond taste: the L4.1 D21 oracle
/// `conclave-core/tests/replication_ack_frontier_is_the_applied_frontier.rs` is a REGISTERED must-survive
/// guard that names this type in a helper signature, and editing a registered guard to accommodate new
/// code is a finding even when the edit is only a type annotation. The default means the L5.1 surface
/// costs that guard **zero lines**.
pub struct FollowerNode<C: Clock = SystemClock> {
    /// The non-blocking connection to the leader (leader→follower log bytes, follower→leader acks).
    stream: TcpStream,
    /// The receive + apply state machine (design §D21). The socket reads DIRECTLY into its log region
    /// ([`Follower::receive_from`] → [`Log::read_into_tail`]) — no bounce buffer (SPEC §5).
    follower: Follower,
    /// The pending ACK egress frame (buffered so a partial write is retried, never re-framed mid-stream).
    ack_buf: [u8; REPL_CONTROL_FRAME_LEN],
    /// The flush cursor into `ack_buf`; `== REPL_CONTROL_FRAME_LEN` means "no ack pending" (fully sent).
    ack_send_start: usize,
    /// Whether the pending ack was framed by the HEARTBEAT arm rather than by an advance — so the write
    /// that flushes it reports ZERO work (see [`ack_poll`](FollowerNode::ack_poll)).
    pending_ack_is_heartbeat: bool,
    /// The last boundary an ACK was FRAMED for — a new ack is framed only when `acked_position` exceeds it.
    last_acked_sent: Position,
    /// The injected monotonic clock (L5.1), read ONLY by the cadence sample in
    /// [`service_cycle`](FollowerNode::service_cycle) — never by the receive/apply duties.
    clock: C,
    /// The most recently sampled reading. The heartbeat arm compares THIS (a free field load), never the
    /// real clock — the L3.1b cached-clock discipline, on the follower.
    cached_nanos: u64,
    /// Duty cycles since the last real-clock sample; a sample fires (and this resets) at
    /// [`CLOCK_REFRESH_CYCLES`].
    cycles_since_sample: u64,
    /// The cached reading at which the last ACK — of either kind — was framed. The heartbeat arm fires
    /// when `cached_nanos - last_beat_nanos >= HEARTBEAT_INTERVAL`, so an ADVANCE resets the interval
    /// exactly as a heartbeat does ("with no advance for `I`, re-send").
    last_beat_nanos: u64,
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

impl FollowerNode<SystemClock> {
    /// Connect the follower to a leader `stream` and send the `REPL_JOIN {term: 0, position: 0}` handshake
    /// (a fresh follower streams from the start), then set the stream NON-BLOCKING. `capacity` sizes the
    /// follower's log region (the receive buffer, pre-sized to the workload — bounded memory, D17).
    ///
    /// The PRODUCTION composition: it runs the monotonic [`SystemClock`] for L5.1's heartbeat arm. A
    /// caller that owns time — every test in this repo, and any harness whose schedule must be
    /// deterministic — uses [`with_clock`](FollowerNode::with_clock) instead.
    ///
    /// # Errors
    /// Returns the socket error if the handshake write or the non-blocking switch fails.
    pub fn new(stream: TcpStream, capacity: usize) -> std::io::Result<FollowerNode<SystemClock>> {
        FollowerNode::with_clock(stream, capacity, SystemClock::new())
    }
}

impl<C: Clock> FollowerNode<C> {
    /// The same composition as [`new`](FollowerNode::new) over an INJECTED `clock` (L5.1) — the seam the
    /// heartbeat arm's oracles drive, so no wall-clock enters an assertion and a 30-minute freeze costs no
    /// wall-clock time. The clock is read ONCE here (seeding the cache and the heartbeat anchor, so time
    /// that passed before this follower existed is not counted against its first interval) and thereafter
    /// only on the [`CLOCK_REFRESH_CYCLES`] cadence.
    ///
    /// # Errors
    /// Returns the socket error if the handshake write or the non-blocking switch fails.
    pub fn with_clock(mut stream: TcpStream, capacity: usize, clock: C) -> std::io::Result<FollowerNode<C>> {
        // Send the fixed 24-byte handshake BLOCKING (setup, never the measured path), THEN go non-blocking.
        stream.set_nodelay(true)?;
        stream.write_all(&encode_repl_join(0, 0))?;
        stream.set_nonblocking(true)?;
        let seed = clock.now_nanos();
        Ok(FollowerNode {
            stream,
            follower: Follower::with_capacity(capacity),
            ack_buf: [0u8; REPL_CONTROL_FRAME_LEN],
            ack_send_start: REPL_CONTROL_FRAME_LEN, // nothing pending
            pending_ack_is_heartbeat: false,
            last_acked_sent: 0,
            clock,
            cached_nanos: seed,
            cycles_since_sample: 0,
            last_beat_nanos: seed,
            idle: IdleStrategy::backoff(),
            closed: false,
        })
    }

    /// Run the follower duty loop until `stop` is set (Acquire) OR the connection fails closed (EOF, a
    /// socket error, or a follower fail-closed): each cycle READs leader bytes into the [`Follower`] and
    /// WRITEs at most one ACK, then idles by the work count. The only clock read is the
    /// [`CLOCK_REFRESH_CYCLES`] cadence sample inside [`service_cycle`](FollowerNode::service_cycle);
    /// receive and apply read none.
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
    /// its own bound. A caller that wants its OWN time bound still owns that clock, off this path — the
    /// injected clock here serves the heartbeat arm and nothing else.
    ///
    /// ★ IT IS ALSO WHERE THE CLOCK CADENCE TICKS, and that is the whole of L5.1's cost on the follower.
    /// ★ Once per [`CLOCK_REFRESH_CYCLES`] iterations the real clock is sampled into the cache; every
    /// other iteration reads a `u64` field. The receive and ack duties themselves are unchanged, and a
    /// caller driving [`receive_poll`](FollowerNode::receive_poll) / [`ack_poll`](FollowerNode::ack_poll)
    /// directly gets exactly the L4 behaviour, cache frozen at the construction reading.
    pub fn service_cycle(&mut self) -> usize {
        self.sample_clock_on_cadence();
        self.receive_poll() + self.ack_poll()
    }

    /// Refresh the cached reading at most once per [`CLOCK_REFRESH_CYCLES`] duty cycles — the L3.1b
    /// cached-clock rule (`crate::liveness`), applied to the follower's first clock. The heartbeat arm
    /// therefore resolves time to one cadence window, which is the SAME resolution the leader's progress
    /// timeout has, and is why [`HEARTBEAT_INTERVAL`](crate::liveness::HEARTBEAT_INTERVAL) is derived
    /// against that window rather than chosen.
    fn sample_clock_on_cadence(&mut self) {
        self.cycles_since_sample += 1;
        if self.cycles_since_sample >= CLOCK_REFRESH_CYCLES {
            self.cached_nanos = self.clock.now_nanos();
            self.cycles_since_sample = 0;
        }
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
    /// previous ack is fully flushed AND either [`Follower::acked_position`] has ADVANCED (bounded +
    /// naturally coalescing — Aeron on-advance cadence, never per-entry) OR — L5.1's HEARTBEAT arm —
    /// [`HEARTBEAT_INTERVAL`](crate::liveness::HEARTBEAT_INTERVAL) has elapsed on the cached clock with no
    /// advance, in which case the LATEST boundary is re-sent unchanged. Then non-blocking `write` as much
    /// as the socket accepts (a partial write retains the tail, retried next cycle).
    ///
    /// # The heartbeat is on-advance-OR-interval, and BOTH halves are load-bearing
    ///
    /// Dropping the on-advance half would put a whole interval inside every client round trip (the
    /// leader's commit waits on exactly this frame). Gating the heartbeat on *"there is a boundary to
    /// re-send"* (`acked > 0`, or "an ack has been sent before") would leave a QUIET cluster — no client
    /// traffic, which is most clusters most of the time — completely silent, and the leader's per-link
    /// progress timeout would then fire on every member at once. Position 0 is a legitimate frame boundary
    /// the leader accepts, so there is nothing to special-case: the heartbeat simply must not be
    /// conditional on progress.
    ///
    /// # DISCLOSED: this function got ~13 instructions longer, and the obvious fix is NOT worth taking
    ///
    /// Making [`FollowerNode`] generic shifted the inlining budget here, so the `encode_repl_ack` call and
    /// a 24-byte stack round-trip that HEAD constant-folded now survive — **an inlining-budget shift, not a
    /// source pessimization**. Priced by the Step-4.5 drift seat against `repl-ack-rt`'s own recorded
    /// figures: **~+13 instructions ≈ 4 ns against a 26 224 ns measured min — 0.007–0.015%, about 1/4500 of
    /// that artifact's own box-to-box spread.** The seat then BUILT the obvious fix (encode through a
    /// borrow directly into `self.ack_buf`) and measured it **net ≈ zero**.
    ///
    /// It is recorded here so the next reader does not rediscover it as a regression and pay for a change
    /// that buys nothing — the reuse of `repl-ack-rt` rests on this being under the artifact's noise, which
    /// is a measured statement rather than a hope.
    ///
    /// ★ RETURNS `1` ONLY FOR FORWARD PROGRESS — an ADVANCE ack being flushed. A HEARTBEAT flush reports
    /// `0`. ★ The count feeds `idle.idle(work)`, and a self-timed frame is not evidence that this duty
    /// loop is keeping up with anything: counting it would reset the D13 ladder once per interval forever,
    /// on a link where nothing is happening. It would also silently disarm a REAL guard — the bench box-B
    /// peer fails a connection CLOSED when NEITHER duty does work for its idle deadline
    /// (`bench/src/probes/repl.rs`), which is what stops a wedged or half-open leader connection from
    /// holding that peer open until TCP keepalive notices ~2 h later. A heartbeat counted as work re-arms
    /// that deadline every interval and the guard can never fire again. This is the same rule
    /// [`FollowerLink::ack_poll`] applies on the leader side, pointed the other way.
    pub fn ack_poll(&mut self) -> usize {
        if self.closed {
            return 0;
        }
        if self.ack_send_start >= REPL_CONTROL_FRAME_LEN {
            let acked = self.follower.acked_position();
            let advanced = acked > self.last_acked_sent;
            // The cached reading only — no clock read on this duty (the REUSED `repl-ack-rt` curve was
            // recorded against a follower that read none at all).
            let interval_elapsed = self.cached_nanos.saturating_sub(self.last_beat_nanos) >= HEARTBEAT_INTERVAL_NANOS;
            if !advanced && !interval_elapsed {
                return 0; // no new boundary to ack, and the interval has not elapsed
            }
            self.ack_buf = encode_repl_ack(0, acked);
            self.ack_send_start = 0;
            self.pending_ack_is_heartbeat = !advanced;
            self.last_acked_sent = acked;
            // An ADVANCE resets the interval exactly as a heartbeat does: the contract is "with no advance
            // for `I`, re-send", so any frame this follower puts on the wire restarts the countdown.
            self.last_beat_nanos = self.cached_nanos;
        }
        match self.stream.write(&self.ack_buf[self.ack_send_start..]) {
            Ok(0) => {
                self.closed = true; // the socket will accept no more — the leader is gone
                0
            }
            Ok(written) => {
                self.ack_send_start += written;
                usize::from(!self.pending_ack_is_heartbeat)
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
