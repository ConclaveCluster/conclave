//! L3.1a — the two `command.rs` pins (design §5): the operand is decoded LITTLE-ENDIAN, and a command
//! whose reserved pad bytes `_pad[2..8]` are non-zero is REJECTED fail-closed (the canonical public
//! wire). Proven at `Command::decode`'s observable boundary: whether a wire record is accepted or
//! rejected, and the post-apply value the operand bytes produce.
//!
//! These are regression LOCKS on a design deliverable (§11 `command.rs`), driving the real, existing
//! `Command::decode` / `State::apply` surface (no new module needed). The require-zero pad pin is NEW
//! behavior (L2's decode ignored the pad), so those assertions are behaviorally RED until the pin
//! lands; the LE round-trip locks the operand byte order against an accidental big-endian read.

use conclave_core::command::{Command, State};

/// The `SET` opcode (design §4). Design-pinned literal.
const SET: u8 = 1;
/// The `ADD` opcode (design §4).
const ADD: u8 = 2;

/// Build a 16-byte command wire record with EXPLICIT pad bytes and a LITTLE-ENDIAN operand:
/// opcode@0, key@1, `pad`@2..8, operand@8..16 (LE).
fn record(opcode: u8, key: u8, pad: [u8; 6], operand: u64) -> [u8; 16] {
    let mut r = [0u8; 16];
    r[0] = opcode;
    r[1] = key;
    r[2..8].copy_from_slice(&pad);
    r[8..16].copy_from_slice(&operand.to_le_bytes());
    r
}

/// PROVES (design §5, the require-zero command pad pin — THE new fail-closed behavior): `Command::decode`
/// REJECTS a 16-byte record whose reserved `_pad[2..8]` bytes are non-zero, while a zero-pad record is
/// accepted.
///
/// ANTI-FAKE: the canonical wire pins `_pad[2..8] == 0` (the only valid encoding); a decoder that
/// ignored the pad (L2's behavior) would accept a non-canonical record — an ambiguity across the
/// public wire boundary. Each pad byte is tripped independently (all six positions), so a partial pin
/// (checking only some bytes) is caught. The zero-pad COUNTERWEIGHT proves the guard is not a vacuous
/// reject-everything (which would also pass the reject asserts) and pins the bound at "any non-zero pad
/// byte", not one position. `is_err`/`is_ok` are the observable — accept-vs-reject.
#[test]
fn decode_rejects_a_command_with_non_zero_reserved_pad_bytes() {
    // COUNTERWEIGHT: a well-formed zero-pad record IS accepted.
    assert!(
        Command::decode(&record(ADD, 0, [0; 6], 5)).is_ok(),
        "a well-formed command with zero reserved pad must decode — the pin rejects only NON-zero pad"
    );

    // Each of the six reserved pad bytes, tripped alone, must be rejected fail-closed.
    for i in 0..6 {
        let mut pad = [0u8; 6];
        pad[i] = 1;
        assert!(
            Command::decode(&record(ADD, 0, pad, 5)).is_err(),
            "a command with a NON-ZERO reserved pad byte at position {i} (_pad[{}]) must be REJECTED \
             fail-closed (the require-zero command pad pin, design §5)",
            i + 2
        );
    }
}

/// PROVES (design §5, the LE operand pin): the operand bytes are read LITTLE-ENDIAN — a byte-asymmetric
/// operand round-trips through decode + apply to its little-endian value, not its byte-reversed one.
///
/// ANTI-FAKE: the operand `0x0102_0304_0506_0708` is byte-asymmetric, so a big-endian read would apply
/// `0x0807_0605_0403_0201` instead — the post-apply register value distinguishes them. This locks the
/// operand byte order against an accidental `from_be` (a real regression on the now-public wire). The
/// observable is the applied register value via `SET` then `serialize`. (On the little-endian targets
/// Conclave ships to, `from_ne == from_le`, so this cannot by itself distinguish the design's
/// `from_ne`→`from_le` change from a no-op — that portability change is a byte-no-op on the CI arch,
/// covered by the reviewer's code read and the determinism/cross-arch invariant; this test locks the
/// stronger property that the order is little-endian, catching a big-endian mistake.)
#[test]
fn decode_reads_the_operand_little_endian() {
    let operand: u64 = 0x0102_0304_0506_0708;
    let command = Command::decode(&record(SET, 0, [0; 6], operand)).expect("a valid SET record must decode");

    let mut state = State::default();
    let post_apply = state.apply(command);
    assert_eq!(
        post_apply,
        operand,
        "SET must store the LITTLE-ENDIAN operand {operand:#018x}; a big-endian read would yield the \
         byte-reversed value ({:#018x})",
        operand.swap_bytes()
    );
    assert_eq!(
        state.serialize()[0..8],
        operand.to_le_bytes(),
        "the serialized reg[0] must be the little-endian operand — pinning the operand byte order"
    );
}
