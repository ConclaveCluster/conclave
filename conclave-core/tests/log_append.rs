//! L2-AC1 — the append-only, position-indexed, RETAINED log, proven at its observable
//! boundary: the `Position` values `append` returns, whether an over-capacity append is
//! REJECTED (never a silent wrap/overwrite), and — the property that distinguishes a log
//! from the L1 ring — that a CONSUMED frame is RETAINED (not zeroed), so the whole log
//! replays byte-for-byte from Position 0 after it has been fully applied.
//!
//! Every assertion is on an outside-observable effect: a returned `Position`, an
//! `Err` vs `Ok`, or the serialized state / responses a replay of the retained bytes
//! reproduces. No internal field (`append_position`, `applied_position`, the raw region)
//! is inspected.
//!
//! INTENDED RED — does not compile until Step 3 lands the `conclave-core` crate (design §2)
//! with these modules/signatures (the exact NAMES are a coordination point; the SEMANTICS
//! asserted are design-mandated, §3 / §11):
//!   * `conclave_core::log::Log::with_capacity(capacity: usize) -> Log`
//!   * `Log::append(&mut self, payload: &[u8]) -> Result<Position, LogFull>`  (Position a u64
//!     byte offset — SPEC §9 "positions-as-u64"; LogFull terminal, never a wrap)
//!   * `Log::poll_apply(&mut self, state: &mut State, response_writer: &mut FrameWriter)
//!      -> ApplyPoll`  (the live apply cursor; at-most-one frame per call — §3/§5)
//!   * `Log::replay(&self, state: &mut State, response_writer: &mut FrameWriter)` — the
//!     RETAINED-ARTIFACT seam AC4 promises ("Replaying the SAME log from Position 0"):
//!     re-applies every retained frame from Position 0 into a FRESH `state` through the
//!     SAME apply/decode code, WITHOUT disturbing the live cursor. This is the observable
//!     that makes "never zeroes a consumed frame" falsifiable at L2 — a ring-like impl that
//!     zeroed on consume replays an empty state and fails.
//!   * `conclave_core::command::{State, Command}`, `conclave_core::framing::FrameRing`.

use conclave_core::command::State;
use conclave_core::framing::{FrameReader, FrameRing};
use conclave_core::log::Log;

/// SET opcode (design §3/§4). A literal, not an imported const, so the test does not couple
/// to the const's name; the value is design-pinned for this slice.
const SET: u8 = 1;
/// ADD opcode (design §4).
const ADD: u8 = 2;
/// The fixed frame header length (design §2 `FRAME_HEADER_LEN`, L1 format unchanged): a frame
/// is `HEADER_LEN + payload_len` bytes, 8-aligned. Design-pinned literal.
const HEADER_LEN: usize = 8;

/// Build the 16-byte native-endian command wire record (design §4: opcode@0, key@1,
/// _pad[6]@2, operand@8, native-endian). Hand-built from the design-pinned layout so the
/// test does not couple to an encoder's name.
fn cmd_bytes(opcode: u8, key: u8, operand: u64) -> [u8; 16] {
    let mut buf = [0u8; 16];
    buf[0] = opcode;
    buf[1] = key;
    buf[8..16].copy_from_slice(&operand.to_ne_bytes());
    buf
}

/// Drain every 8-byte little-endian response value a response ring has delivered (design §5
/// step 4: responses are `value.to_le_bytes()`). Over-polling is harmless.
fn drain_responses(reader: &mut FrameReader, polls: usize) -> Vec<u64> {
    let mut out = Vec::new();
    for _ in 0..polls {
        let _ = reader.poll(|_version, _typ, payload| {
            let bytes: [u8; 8] = payload.try_into().expect("a response payload is exactly 8 bytes");
            out.push(u64::from_le_bytes(bytes));
            Ok(())
        });
    }
    out
}

/// PROVES (L2-AC1, monotonic frame-aligned positions): each `append` returns the frame's
/// start `Position` as a monotonically increasing, 8-aligned `u64` byte offset, and the
/// offset advances by exactly the aligned frame length of the PRECEDING append.
///
/// ANTI-FAKE: three 16-byte payloads each frame to `HEADER_LEN + 16 = 24` bytes (already
/// 8-aligned), so the ONLY positions a correct append-only log can return are `0, 24, 48`.
/// A log that returned the SAME position twice (an overwriting ring), that failed to advance
/// by the aligned length, or that returned a non-8-aligned offset produces a different
/// sequence and fails. The exact 0/24/48 values (design-pinned header + alignment) make this
/// un-fakeable by a stub that returns a constant or a raw counter.
#[test]
fn append_returns_monotonic_frame_aligned_byte_positions() {
    let mut log = Log::with_capacity(4096);
    let payload = [0xABu8; 16];
    let aligned = HEADER_LEN + 16; // 24, already 8-aligned

    let p0 = log
        .append(&payload)
        .expect("the first append must fit an empty 4 KiB log");
    let p1 = log.append(&payload).expect("the second append must fit");
    let p2 = log.append(&payload).expect("the third append must fit");

    assert_eq!(p0, 0, "the first frame starts at Position 0");
    assert_eq!(
        p1, aligned as u64,
        "the second frame starts one aligned frame ({aligned} B) after the first"
    );
    assert_eq!(
        p2,
        (2 * aligned) as u64,
        "the third frame starts two aligned frames after the first"
    );
    // Monotonic and 8-aligned by construction — a byte offset into a never-wrapping region.
    assert!(
        p0 < p1 && p1 < p2,
        "positions must be strictly monotonic; got {p0}, {p1}, {p2}"
    );
    for p in [p0, p1, p2] {
        assert_eq!(p % 8, 0, "every frame Position must be 8-aligned; got {p}");
    }
}

/// PROVES (L2-AC1, LogFull is terminal — never a wrap/overwrite): once the retained region is
/// full, `append` returns an `Err` (fail-closed, a lost sample) rather than wrapping and
/// clobbering an earlier frame; the frames that WERE admitted remain intact and replay in
/// order; and a further append still fails (the log never frees space by wrapping).
///
/// ANTI-FAKE: a 64-byte log holds exactly two 24-byte frames (48 B); the third (72 B) cannot
/// fit and MUST be rejected. Two independent teeth: (1) the third append is `Err` — a
/// wrapping ring would instead return `Ok` with a position that overwrites frame 0, so `Ok`
/// here proves data was clobbered; (2) replaying the retained log reproduces EXACTLY the two
/// admitted commands' post-apply responses in order — a wrap that clobbered frame 0 would
/// replay a corrupted / reordered / short sequence. A stub that never rejects fails tooth 1;
/// a stub that rejected but corrupted the region fails tooth 2.
#[test]
fn log_full_is_returned_terminal_never_a_wrapping_overwrite() {
    // 64-byte region: two 24-byte frames fit (48 B); the third (72 B) cannot.
    let mut log = Log::with_capacity(64);
    let c0 = cmd_bytes(SET, 0, 100);
    let c1 = cmd_bytes(SET, 1, 200);
    let c2 = cmd_bytes(SET, 2, 300);

    log.append(&c0).expect("frame 0 fits the 64-byte log");
    log.append(&c1).expect("frame 1 fits the 64-byte log");

    // The third frame would exceed capacity — it MUST be rejected, not wrapped.
    assert!(
        log.append(&c2).is_err(),
        "a 24-byte frame that would exceed the 64-byte log's capacity must return LogFull \
         (terminal, fail-closed) — an Ok here proves the log wrapped and overwrote frame 0"
    );
    // Terminal: retrying still fails (the log never frees space by wrapping).
    assert!(
        log.append(&c2).is_err(),
        "LogFull is terminal — the log never wraps, so a retry after a full log still fails"
    );

    // The admitted frames are RETAINED intact: replaying reproduces exactly the two commands'
    // post-apply responses (100, 200), in order. A wrap that clobbered frame 0 fails here.
    let mut state = State::default();
    let (mut resp_w, mut resp_r) = FrameRing::with_capacity(1024);
    log.replay(&mut state, &mut resp_w);
    let replayed = drain_responses(&mut resp_r, 8);
    assert_eq!(
        replayed,
        vec![100, 200],
        "the two admitted frames must replay intact and in order (post-apply reg values \
         100, 200); a wrapping overwrite would corrupt or reorder this sequence"
    );
}

/// PROVES (L2-AC1, the RETAINED artifact — never zeroes a consumed frame): after the live
/// apply cursor has FULLY consumed the log, the retained bytes still replay from Position 0
/// into a byte-identical state — the property that makes a log a log and not the L1 ring.
///
/// ANTI-FAKE: this is the log-vs-ring teeth. The L1 ring returns a consumed frame's latch to
/// `0` so a reused offset reads empty; a log that (wrongly) did the same would, after the
/// live poll_apply drains every frame, replay an EMPTY state (all latches zeroed ⇒ Idle at
/// Position 0). So asserting the replayed serialized state EQUALS the live one AND is
/// non-trivial (a SET wrote a known non-zero register) catches a zero-on-consume impl: it
/// would replay `State::default()` (all-zero) and fail. The comparison is on the 64-byte
/// serialized state (byte equality), never an internal cursor.
#[test]
fn a_consumed_frame_is_retained_not_zeroed_so_the_full_log_replays() {
    let mut log = Log::with_capacity(4096);
    // A rich enough sequence that the final state is unmistakably non-default.
    for cmd in [
        cmd_bytes(SET, 0, 7),
        cmd_bytes(ADD, 0, 5), // reg[0] = 12
        cmd_bytes(SET, 3, 900),
        cmd_bytes(ADD, 3, 100), // reg[3] = 1000
    ] {
        log.append(&cmd).expect("each command fits the 4 KiB log");
    }

    // LIVE consume: apply every frame through the live cursor (which, per §3, advances
    // WITHOUT zeroing the consumed frame).
    let mut live = State::default();
    let (mut live_w, mut live_r) = FrameRing::with_capacity(4096);
    for _ in 0..16 {
        log.poll_apply(&mut live, &mut live_w, log.append_position());
    }
    let _ = drain_responses(&mut live_r, 16);
    let live_state = live.serialize();
    assert_ne!(
        live_state,
        State::default().serialize(),
        "the applied state must be non-default (a SET wrote reg[0]=... and reg[3]=...) so the \
         retention assertion below is not vacuously comparing two empty states"
    );

    // REPLAY the RETAINED log from Position 0 into a fresh state: it must reproduce the SAME
    // 64-byte serialized state. A zero-on-consume (ring-like) log replays an empty state here.
    let mut replayed = State::default();
    let (mut replay_w, mut replay_r) = FrameRing::with_capacity(4096);
    log.replay(&mut replayed, &mut replay_w);
    let _ = drain_responses(&mut replay_r, 16);

    assert_eq!(
        replayed.serialize(),
        live_state,
        "after the live cursor consumed every frame, replaying the RETAINED log from Position \
         0 must reproduce the byte-identical serialized state — proving poll_apply did NOT \
         zero the consumed frames (the log is the retained artifact, unlike the L1 ring)"
    );
}
