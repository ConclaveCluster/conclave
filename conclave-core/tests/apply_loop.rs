//! L2-AC2 — the bounded-poll apply loop (`controlledPoll`-shaped), proven at its observable
//! boundary: the responses written to the response ring and the serialized state after each
//! poll. It asserts (1) a committed DATA frame is applied and its response emitted; (2) AT
//! MOST ONE frame is applied per `poll_apply` call; (3) at the frontier a poll is a no-op
//! (Idle — no state change, no response); (4) a frame with a bad `version`/`typ` is
//! fail-closed (DecodeError) and the cursor does NOT advance, so a valid frame BEYOND the
//! poison is never reached.
//!
//! Observability: "Idle" and "DecodeError" are asserted through their EFFECTS (no new
//! response, serialized state unchanged, a later frame never applied), never by pinning an
//! `ApplyPoll` enum variant — the design leaves the outcome shape open (§7 constructs only
//! the outcomes it uses), and the memory lesson "assert the invariant at the outermost
//! observable boundary" applies.
//!
//! INTENDED RED until Step 3 (design §2/§3/§5). Coordination seams (names open, SEMANTICS
//! design-mandated):
//!   * `Log::poll_apply(&mut self, state: &mut State, response_writer: &mut FrameWriter)` —
//!     applies at most ONE committed frame; advances the cursor by the aligned length ONLY on
//!     a successful apply.
//!   * `Log::append_with_header(&mut self, payload: &[u8], version: u8, typ: u8)
//!      -> Result<Position, LogFull>` — a TEST-ONLY seam (the direct analogue of framing's
//!     `FrameWriter::try_claim_with_header`) that stamps a CHOSEN `version`/`typ` so the
//!     fail-closed decode can be exercised; the clean `append` always writes the valid
//!     `version=1`/`typ=DATA`, so a corrupt log frame cannot otherwise arise.

use conclave_core::command::State;
use conclave_core::framing::{FrameReader, FrameRing};
use conclave_core::log::Log;

/// SET opcode (design §4). Design-pinned literal.
const SET: u8 = 1;
/// ADD opcode (design §4).
const ADD: u8 = 2;
/// `typ = DATA` (design §2, L1 frame format). Design-pinned literal.
const DATA: u8 = 1;
/// `FRAME_VERSION` (design §2). Design-pinned literal.
const VERSION: u8 = 1;

/// Build the 16-byte native-endian command wire record (design §4: opcode@0, key@1, operand@8).
fn cmd_bytes(opcode: u8, key: u8, operand: u64) -> [u8; 16] {
    let mut buf = [0u8; 16];
    buf[0] = opcode;
    buf[1] = key;
    buf[8..16].copy_from_slice(&operand.to_ne_bytes());
    buf
}

/// Drain every 8-byte little-endian response value the response ring has delivered.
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

/// PROVES (L2-AC2, one-frame-per-poll + response + advance): each `poll_apply` applies EXACTLY
/// ONE committed frame, in append order, emits that command's post-apply response, and
/// advances so the NEXT poll applies the NEXT frame — never two at once, never zero when a
/// frame is committed.
///
/// ANTI-FAKE: two order-sensitive commands are appended — `SET key=0 = 5` then `ADD key=0 +3`.
/// After ONE poll the response ring must hold EXACTLY `[5]` and the state's reg[0] must be 5
/// (not 8): a loop that drained BOTH frames in one call would emit `[5, 8]` and set reg[0]=8,
/// failing the at-most-one assertion. After the second poll the response is `8` and reg[0]=8.
/// The exact post-apply values (5 then 8) are produced only by real decode+apply in append
/// order — a stub echoing a constant or applying out of order fails.
#[test]
fn poll_apply_applies_exactly_one_committed_frame_per_call_in_order() {
    let mut log = Log::with_capacity(4096);
    log.append(&cmd_bytes(SET, 0, 5)).expect("append SET fits");
    log.append(&cmd_bytes(ADD, 0, 3)).expect("append ADD fits");

    let mut state = State::default();
    let (mut resp_w, mut resp_r) = FrameRing::with_capacity(1024);

    // First poll: exactly the SET is applied.
    log.poll_apply(&mut state, &mut resp_w, log.append_position());
    assert_eq!(
        drain_responses(&mut resp_r, 8),
        vec![5],
        "one poll must apply EXACTLY the first frame (SET key=0 = 5) and emit its post-apply \
         response 5 — draining both frames (yielding [5, 8]) violates at-most-one-per-poll"
    );
    assert_eq!(
        state.serialize()[0..8],
        5u64.to_le_bytes(),
        "after one poll reg[0] must be 5 (SET only), not 8 (SET then ADD applied together)"
    );

    // Second poll: exactly the ADD is applied.
    log.poll_apply(&mut state, &mut resp_w, log.append_position());
    assert_eq!(
        drain_responses(&mut resp_r, 8),
        vec![8],
        "the second poll applies the ADD, emitting the post-apply response 5+3 = 8"
    );
    assert_eq!(
        state.serialize()[0..8],
        8u64.to_le_bytes(),
        "after the second poll reg[0] must be 8"
    );
}

/// PROVES (L2-AC2, Idle at the frontier): once every committed frame has been applied, a
/// further `poll_apply` is a no-op — it emits no response and does not mutate the state.
///
/// ANTI-FAKE: after applying the single committed frame, the serialized state is captured;
/// three further polls must leave it byte-identical AND produce no new response. A poll that
/// re-applied the last frame (a cursor that failed to advance) would emit another response
/// and re-mutate the state — an ADD re-applied would change reg[0] — and fail. Byte equality
/// of the 64-byte serialized state is the observable, never an internal cursor value.
#[test]
fn poll_apply_at_the_frontier_is_a_no_op_neither_responds_nor_mutates() {
    let mut log = Log::with_capacity(4096);
    log.append(&cmd_bytes(ADD, 2, 41)).expect("append fits");

    let mut state = State::default();
    let (mut resp_w, mut resp_r) = FrameRing::with_capacity(1024);

    log.poll_apply(&mut state, &mut resp_w, log.append_position());
    assert_eq!(
        drain_responses(&mut resp_r, 8),
        vec![41],
        "the single committed frame applies once (post-apply reg[2] = 41)"
    );
    let at_frontier = state.serialize();

    // At the frontier: further polls do nothing observable.
    for _ in 0..3 {
        log.poll_apply(&mut state, &mut resp_w, log.append_position());
    }
    assert!(
        drain_responses(&mut resp_r, 8).is_empty(),
        "a poll at the frontier (nothing committed ahead of the cursor) must emit NO response"
    );
    assert_eq!(
        state.serialize(),
        at_frontier,
        "a poll at the frontier must not mutate the state — a re-applied frame (cursor did not \
         advance) would change reg[2] and fail this byte-equality"
    );
}

/// PROVES (L2-AC2, fail-closed decode does NOT advance — the frame-level negative): a committed
/// log frame carrying a bad `version` (or a bad `typ`) halts the apply cursor fail-closed — it
/// is never applied, and a VALID frame appended AFTER it is therefore NEVER reached.
///
/// ANTI-FAKE: the log holds `[valid c0][corrupt version=0xFF][valid c2]`. Repeated polls must
/// apply c0 (response 111) and then STOP: c2's response (222) must NEVER appear and the state
/// must never reflect c2. A poll that SKIPPED the corrupt frame (advanced past it) would go on
/// to apply c2 — emitting 222 and mutating reg[2] — and fail. The "c2 never applied" assertion
/// is the fail-closed teeth: deleting the version check makes the cursor skip and c2 leaks.
/// The corrupt frame is injectable only through the `append_with_header` test seam (the clean
/// `append` always stamps the valid version/typ), the direct analogue of L1's
/// `try_claim_with_header`.
#[test]
fn poll_apply_fails_closed_on_a_bad_frame_version_and_does_not_advance() {
    let mut log = Log::with_capacity(4096);
    log.append(&cmd_bytes(SET, 0, 111)).expect("valid c0 fits");
    // A committed frame with a bogus version (0xFF != FRAME_VERSION) but a valid DATA typ.
    log.append_with_header(&cmd_bytes(SET, 1, 999), 0xFF, DATA)
        .expect("the header seam reserves a frame regardless of the (bogus) version it stamps");
    // A perfectly valid command BEYOND the poison frame — must never be reached.
    log.append(&cmd_bytes(SET, 2, 222)).expect("valid c2 fits");

    let mut state = State::default();
    let (mut resp_w, mut resp_r) = FrameRing::with_capacity(1024);

    // Poll many times: the cursor applies c0, then halts fail-closed at the corrupt frame.
    let mut responses = Vec::new();
    for _ in 0..16 {
        log.poll_apply(&mut state, &mut resp_w, log.append_position());
        responses.extend(drain_responses(&mut resp_r, 4));
    }

    assert_eq!(
        responses,
        vec![111],
        "only c0 (post-apply reg[0] = 111) may ever be applied — the corrupt-version frame must \
         halt the cursor fail-closed, so c2's response (222) MUST NEVER appear; a poll that \
         skipped the poison frame would apply c2 and emit 222, failing here"
    );
    // c2 (reg[2]) must be untouched — the cursor never advanced past the poison frame.
    assert_eq!(
        state.serialize()[16..24],
        0u64.to_le_bytes(),
        "reg[2] must remain 0: the valid frame after the poison frame was never reached, proving \
         the fail-closed decode did not advance the cursor"
    );
}

/// PROVES (L2-AC2, fail-closed decode on a bad `typ` — the second decode axis): a committed log
/// frame carrying a `typ` outside {DATA} halts the apply cursor fail-closed, exactly as the bad
/// `version` frame does; a valid frame beyond it is never reached.
///
/// ANTI-FAKE: the log holds `[valid c0][valid version, typ=7][valid c2]`. The frame's `version`
/// is the correct `FRAME_VERSION`, so ONLY the `typ` check can reject it — isolating the typ
/// axis from the version axis of the sibling test. Repeated polls must apply c0 (response 111)
/// and then STOP: c2's response (222) must never appear and reg[2] must stay 0. A poll that
/// dispatched on `typ` with a permissive default (treating any typ as DATA) would apply the
/// poison frame or skip past it to c2, and fail. Deleting the typ check flips this red.
#[test]
fn poll_apply_fails_closed_on_a_bad_frame_typ_and_does_not_advance() {
    let mut log = Log::with_capacity(4096);
    log.append(&cmd_bytes(SET, 0, 111)).expect("valid c0 fits");
    // A committed frame with the VALID version but an unknown typ (7 is neither DATA nor PADDING).
    log.append_with_header(&cmd_bytes(SET, 1, 999), VERSION, 7)
        .expect("the header seam reserves a frame regardless of the (unknown) typ it stamps");
    log.append(&cmd_bytes(SET, 2, 222)).expect("valid c2 fits");

    let mut state = State::default();
    let (mut resp_w, mut resp_r) = FrameRing::with_capacity(1024);

    let mut responses = Vec::new();
    for _ in 0..16 {
        log.poll_apply(&mut state, &mut resp_w, log.append_position());
        responses.extend(drain_responses(&mut resp_r, 4));
    }

    assert_eq!(
        responses,
        vec![111],
        "only c0 may ever be applied — a frame with an unknown typ (valid version) must halt the \
         cursor fail-closed, so c2's response (222) MUST NEVER appear"
    );
    assert_eq!(
        state.serialize()[16..24],
        0u64.to_le_bytes(),
        "reg[2] must remain 0: the fail-closed typ rejection did not advance the cursor to c2"
    );
}
