//! L2-AC5 — non-blocking back-pressure + ABORT-idempotence (§5/§9), the key determinism-
//! integrity test, proven at its observable boundary: the serialized state and the response
//! values before, during, and after a forced response-ring ABORT.
//!
//! The invariant (design §5): the apply loop claims the response frame BEFORE mutating state;
//! on `Backpressured` it returns ABORT having touched NOTHING (no state mutation, no cursor
//! advance), so the SAME log entry redelivers on the next poll and applies EXACTLY ONCE across
//! the ABORT/redeliver cycle. A double-apply, a lost entry, or a state mutation on the aborted
//! poll each breaks determinism and is caught here.
//!
//! The "forced full response ring" seam is built from the PUBLIC framing API (no impl seam
//! needed): the test fills the response ring it owns until a claim back-pressures, then hands
//! that same full writer to `poll_apply` so its internal response claim must abort.
//!
//! INTENDED RED until Step 3 (design §5). Coordination seams as in the sibling files
//! (`Log::append`, `Log::poll_apply`, `State`, `FrameRing`).

use conclave_core::command::State;
use conclave_core::framing::{FrameReader, FrameRing, FrameWriter};
use conclave_core::log::Log;

/// SET opcode (design §4). Design-pinned literal.
const SET: u8 = 1;
/// A sentinel dummy value used to pre-fill the response ring — distinct from any legitimate
/// response so a real response (77) can never be mistaken for a fill.
const FILL_SENTINEL: u64 = u64::MAX;
/// The command's operand and therefore its post-apply response (`SET key=0 = 77`).
const EXPECTED_RESPONSE: u64 = 77;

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

/// Fill a response ring with 8-byte `FILL_SENTINEL` frames until a claim back-pressures, so the
/// next claim (the one `poll_apply` makes) must abort. Returns the number of frames committed.
/// Bounded so a broken (never-back-pressuring) ring fails loudly rather than hanging.
fn fill_until_full(writer: &mut FrameWriter) -> usize {
    let mut committed = 0usize;
    for _ in 0..10_000 {
        match writer.try_claim(8) {
            Ok(mut claim) => {
                claim.payload_mut().copy_from_slice(&FILL_SENTINEL.to_le_bytes());
                claim.commit();
                committed += 1;
            }
            Err(_) => return committed,
        }
    }
    panic!("the response ring never back-pressured — it must reject a claim once full (L1 AC3)");
}

/// PROVES (L2-AC5, ABORT-idempotence / exactly-once apply): when the response ring is full, the
/// apply loop ABORTS having mutated NOTHING and advanced NOTHING; after the ring drains, the
/// same log entry applies EXACTLY ONCE and never again.
///
/// ANTI-FAKE: four observable phases pin the invariant.
///  1. DURING ABORT — the serialized state is byte-identical to the pre-state (all-zero). An
///     impl that applied BEFORE claiming the response (wrong order, §5) would set reg[0] = 77
///     here and fail. And the response ring, drained, holds ONLY the fill sentinels (never 77)
///     — the aborted poll wrote no response.
///  2. AFTER REDELIVER — reg[0] == 77 and EXACTLY ONE response of 77 is emitted: the entry that
///     aborted was NOT lost (a cursor that advanced on ABORT would skip it, leaving reg[0] = 0
///     and no response) and NOT double-counted.
///  3. STEADY — a further poll is Idle (no new response, state unchanged): the entry applied
///     exactly once, never twice (a cursor that re-applied would emit a second 77 / re-mutate).
///
/// Together these catch every way the ABORT/redeliver cycle could break exactly-once: apply-on-
/// abort, advance-on-abort, lose-the-entry, or double-apply. All assertions are on serialized
/// state bytes and response values — never an internal cursor.
#[test]
fn a_backpressured_response_ring_aborts_without_applying_then_redelivers_exactly_once() {
    let mut log = Log::with_capacity(4096);
    log.append(&cmd_bytes(SET, 0, EXPECTED_RESPONSE))
        .expect("the single command fits the log");

    let mut state = State::default();
    let state_pre = state.serialize();
    // A small response ring, then filled to capacity so the apply loop's claim must abort.
    let (mut resp_w, mut resp_r) = FrameRing::with_capacity(256);
    let fills = fill_until_full(&mut resp_w);
    assert!(
        fills >= 1,
        "the fill must commit at least one sentinel frame before the ring is full"
    );

    // PHASE 1 — the aborted poll: the response claim back-pressures, so nothing is applied.
    log.poll_apply(&mut state, &mut resp_w, log.append_position());
    assert_eq!(
        state.serialize(),
        state_pre,
        "on a back-pressured response ring the apply loop must ABORT before mutating state — \
         reg[0] must still be 0 (an impl that applied before claiming the response fails here)"
    );

    // Drain the ring: it must contain ONLY the fill sentinels — the aborted poll wrote no
    // response. This also frees the ring for redelivery.
    let drained = drain_responses(&mut resp_r, fills + 8);
    assert_eq!(
        drained.len(),
        fills,
        "the drained ring must contain exactly the {fills} fill frames — the aborted poll must \
         NOT have written a response frame"
    );
    assert!(
        drained.iter().all(|&v| v == FILL_SENTINEL),
        "every drained frame must be a fill sentinel; a value of {EXPECTED_RESPONSE} would mean \
         the aborted poll wrote a response despite back-pressure"
    );

    // PHASE 2 — redeliver into the now-empty ring: the SAME entry applies exactly once.
    log.poll_apply(&mut state, &mut resp_w, log.append_position());
    assert_eq!(
        state.serialize()[0..8],
        EXPECTED_RESPONSE.to_le_bytes(),
        "after the ring drained, the redelivered entry must apply — reg[0] == 77. A cursor that \
         advanced on ABORT would have skipped it, leaving reg[0] == 0"
    );
    assert_eq!(
        drain_responses(&mut resp_r, 8),
        vec![EXPECTED_RESPONSE],
        "the redelivered entry must emit EXACTLY ONE response (77) — not zero (lost) and not two \
         (double-applied)"
    );

    // PHASE 3 — steady: the entry does not apply again (exactly-once across the whole cycle).
    for _ in 0..4 {
        log.poll_apply(&mut state, &mut resp_w, log.append_position());
    }
    assert!(
        drain_responses(&mut resp_r, 8).is_empty(),
        "after the single redelivery the entry must never apply again — no further response"
    );
    assert_eq!(
        state.serialize()[0..8],
        EXPECTED_RESPONSE.to_le_bytes(),
        "reg[0] stays 77 — the entry applied EXACTLY once across the ABORT/redeliver cycle"
    );
}
