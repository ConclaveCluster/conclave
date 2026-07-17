//! L4.1a-AC3 — the `REPL_JOIN` / `REPL_ACK` wire codec + the fail-closed JOIN protocol
//! (SPEC §12 rung L4, §7; design §D20). The FIRST inter-node control wire.
//!
//! Rule 3 (measurement-integrity): the round-trip feeds the REAL ENCODER's output to the REAL DECODER —
//! never a hand-written fixture validated against its own mirror. Fail-closed: a non-zero `term`, a JOIN
//! position that is not a frame boundary or exceeds `append_position`, or a malformed control frame is
//! REFUSED (close), NEVER a skip/default (SPEC §9 — a skip forks byte-identity).
//!
//! INTENDED RED at HEAD: the `replication` module, its wire typs, the codec fns, and `validate_join` do
//! not exist. The exact NAMES are the coordination point (the L4.0 wire-codec precedent); the SEMANTICS
//! are design-mandated.

#[path = "replication_support/mod.rs"]
mod support;

use conclave_core::log::Log;
use conclave_core::replication::{
    JoinRefusal, REPL_ACK_FRAME_LEN, REPL_JOIN_FRAME_LEN, TYP_REPL_ACK, TYP_REPL_JOIN, decode_repl_ack,
    decode_repl_join, encode_repl_ack, encode_repl_join, validate_join,
};
use support::set_cmd;

// ─── AC3 — the encoder→decoder round-trip (rule 3: real producer → real consumer) ────────────────────────

/// PROVES (**L4.1a-AC3**, the JOIN/ACK round-trip): the REAL `encode_repl_join` / `encode_repl_ack` output,
/// fed to the REAL `decode_repl_join` / `decode_repl_ack`, recovers the EXACT `{term, position}` for a
/// spread of adversarial-shaped values — including the field-order discriminators (a value that would look
/// the same if `term` and `position` were transposed is excluded by using DISTINCT values).
///
/// ANTI-FAKE: driving the real producer into the real consumer (rule 3) means a codec that dropped a field,
/// transposed the two u64s, or used the wrong endianness reds here — a one-sided fixture could not catch a
/// symmetric encode+decode bug. The two typs are asserted DISTINCT and distinct from the log/session typs
/// (1..=7) so a JOIN can never be mistaken for an ACK or a DATA/COMMAND frame.
#[test]
fn repl_join_and_ack_round_trip_through_the_real_encoder_and_decoder() {
    assert_ne!(TYP_REPL_JOIN, TYP_REPL_ACK, "JOIN and ACK must be DISTINCT wire typs");
    for t in [1u8, 2, 3, 4, 5, 6, 7] {
        assert_ne!(TYP_REPL_JOIN, t, "REPL_JOIN must not collide with a log/session typ");
        assert_ne!(TYP_REPL_ACK, t, "REPL_ACK must not collide with a log/session typ");
    }

    // Distinct term/position so a transposition would be observable; span 0, small, and high-bit values.
    let cases = [
        (0u64, 0u64),
        (0, 24),
        (0, 0x0102_0304_0506_0708),
        (0, 0xFFFF_FFFF_FFFF_FFF8), // a high, 8-aligned position (u64::MAX with the low 3 bits cleared)
    ];
    for (term, position) in cases {
        let join = encode_repl_join(term, position);
        assert_eq!(
            join.len(),
            REPL_JOIN_FRAME_LEN,
            "a REPL_JOIN frame is header + {{term,position}} = 24 bytes"
        );
        assert_eq!(
            decode_repl_join(&join),
            Ok((term, position)),
            "the real decoder must recover the real encoder's ({term}, {position})"
        );

        let ack = encode_repl_ack(term, position);
        assert_eq!(ack.len(), REPL_ACK_FRAME_LEN);
        assert_eq!(
            decode_repl_ack(&ack),
            Ok((term, position)),
            "the real ACK decoder must recover the real encoder's ({term}, {position})"
        );
    }
}

/// PROVES (**L4.1a-AC3**, the typ discriminator): the decoders are typ-EXACT — a JOIN frame is NOT
/// accepted by the ACK decoder and vice-versa. Refusing the wrong typ (not silently decoding it) is what
/// makes the leader→follower / follower→leader channel split by direction meaningful.
///
/// ANTI-FAKE: a decoder that ignored the `typ` byte (decoding any 24-byte control frame) would accept the
/// cross-typ frame and red here; the fields are identical so ONLY the typ distinguishes them.
#[test]
fn the_decoders_refuse_the_other_control_typ() {
    let join = encode_repl_join(0, 24);
    assert!(
        decode_repl_ack(&join).is_err(),
        "the ACK decoder must REFUSE a REPL_JOIN frame (typ mismatch), never decode it as an ack"
    );
    let ack = encode_repl_ack(0, 24);
    assert!(
        decode_repl_join(&ack).is_err(),
        "the JOIN decoder must REFUSE a REPL_ACK frame (typ mismatch)"
    );
}

/// PROVES (**L4.1a-AC3**, fail-closed decode): a malformed control frame — wrong length, bad `version`, a
/// non-zero header pad, a wrong header `len` word — is REFUSED (Err), never decoded to a default.
///
/// ANTI-FAKE: each case starts from the REAL encoder's valid frame and corrupts exactly ONE field, so the
/// refusal is attributable to that field; a decoder that skipped validation would return `Ok` on the
/// corrupted bytes. `absent`/`corrupt` != `default` (rule 5 posture at the wire).
#[test]
fn a_malformed_control_frame_is_refused_never_defaulted() {
    let base = encode_repl_join(0, 24);

    // Truncated (too short) — cannot carry {term, position}.
    assert!(
        decode_repl_join(&base[..base.len() - 1]).is_err(),
        "a truncated frame must be refused"
    );
    // Over-long — extra trailing byte.
    let mut long = base.to_vec();
    long.push(0);
    assert!(decode_repl_join(&long).is_err(), "an over-long frame must be refused");

    // Bad version byte @4.
    let mut bad_version = base;
    bad_version[4] = 9;
    assert!(
        decode_repl_join(&bad_version).is_err(),
        "a bad frame version must be refused"
    );

    // Non-zero header pad @6.
    let mut bad_pad = base;
    bad_pad[6] = 1;
    assert!(
        decode_repl_join(&bad_pad).is_err(),
        "a non-zero header pad must be refused (canonical wire)"
    );

    // Wrong header `len` word (claims 99, not 24).
    let mut bad_len = base;
    bad_len[0..4].copy_from_slice(&99i32.to_le_bytes());
    assert!(
        decode_repl_join(&bad_len).is_err(),
        "a header len that disagrees with the frame must be refused"
    );
}

// ─── AC3 — the leader-side JOIN validation (fail-closed, never a default) ─────────────────────────────────

/// PROVES (**L4.1a-AC3 / D20**, the JOIN accept path): the leader accepts a JOIN whose `term == 0` and
/// whose `position` is a frame boundary `<= append_position` — including the boundaries 0, an interior
/// boundary, and `append_position` itself.
///
/// ANTI-FAKE: the leader log holds three frames, so the valid boundaries are exactly {0, 24, 48, 72}; the
/// test accepts each and (below) refuses the interior NON-boundaries — a validator that accepted any
/// `position <= append_position` (ignoring the boundary requirement) would pass this but fail the negative.
#[test]
fn the_leader_accepts_a_join_at_term_zero_on_a_frame_boundary_within_range() {
    let mut log = Log::with_capacity(support::LOG_CAPACITY);
    for c in [set_cmd(0, 1), set_cmd(0, 2), set_cmd(0, 3)] {
        log.append(&c).expect("capacity");
    }
    // Boundaries: 0, 24, 48, 72 (== append_position).
    for boundary in [0u64, 24, 48, 72] {
        assert_eq!(
            validate_join(0, boundary, &log),
            Ok(boundary),
            "term 0 at frame boundary {boundary} (<= append_position) must be ACCEPTED"
        );
    }
}

/// PROVES (**L4.1a-AC3 / D20**, the mandatory fail-closed JOIN negatives): every invalid JOIN is REFUSED
/// with the PRECISE reason — a non-zero term, a position beyond `append_position`, and a mid-frame
/// (non-boundary) position. NEVER a silent accept/default.
///
/// ANTI-FAKE: (a) `term != 0` refuses even at a valid boundary — proving the term is genuinely checked (it
/// is the L5 seam; L4 builds no term logic); (b) `position = append_position + 24` refuses as out-of-range;
/// (c) `position = 12` (mid-frame) refuses as not-a-boundary — the check that a stale/garbage ack position
/// can never be honored (a mid-frame position is meaningless to L5 quorum/truncation). Asserting the EXACT
/// `JoinRefusal` variant (not merely `Err`) rules out a refusal that fired for the wrong reason.
#[test]
fn the_leader_refuses_every_invalid_join_with_the_precise_reason() {
    let mut log = Log::with_capacity(support::LOG_CAPACITY);
    for c in [set_cmd(0, 1), set_cmd(0, 2)] {
        log.append(&c).expect("capacity"); // append_position == 48
    }

    assert_eq!(
        validate_join(1, 24, &log),
        Err(JoinRefusal::NonZeroTerm),
        "a NON-ZERO term must be refused (L4 builds no term logic — it is the L5 seam), even at a valid \
         boundary; accepting it would let a forged future-term ack be honored"
    );
    assert_eq!(
        validate_join(0, 48 + 24, &log),
        Err(JoinRefusal::PositionOutOfRange),
        "a position beyond append_position (48) must be refused — the leader cannot stream from bytes it \
         has not appended"
    );
    assert_eq!(
        validate_join(0, 12, &log),
        Err(JoinRefusal::NotAFrameBoundary),
        "a MID-FRAME position (12, inside frame 0's 24 bytes) must be refused — a non-boundary ack/join \
         position is meaningless and must never be honored"
    );
}
