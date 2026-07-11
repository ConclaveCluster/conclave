//! L2-AC3 (D6) — the register-file state machine, proven at its observable boundary: the
//! `u64` a command's apply RETURNS (the post-apply register value that becomes the response),
//! the 64-byte serialized state, and whether `decode` accepts or REJECTS a wire record.
//!
//! This is the deterministic apply contract the whole correctness spine rests on: SET/ADD
//! semantics, the response is the POST-apply register, the untrusted-input seam fails closed
//! (the MANDATORY NEGATIVE), and apply is order-sensitive so replay order is observable.
//!
//! INTENDED RED until Step 3 (design §4). Coordination seams (names open, SEMANTICS
//! design-mandated):
//!   * `conclave_core::command::Command::decode(payload: &[u8]) -> Result<Command, DecodeError>`
//!     — rejects `len != 16`, `opcode ∉ {SET=1, ADD=2}`, `key >= 8` (all fail-closed).
//!   * `conclave_core::command::State::default() -> State` (zeroed `[u64;8]`).
//!   * `State::apply(&mut self, cmd: Command) -> u64` — SET ⇒ reg[key]=operand;
//!     ADD ⇒ reg[key]=reg[key].wrapping_add(operand); returns the POST-apply reg[key].
//!   * `State::serialize(&self) -> [u8; 64]` — fixed little-endian.

use conclave_core::command::{Command, State};

/// SET opcode (design §4). Design-pinned literal.
const SET: u8 = 1;
/// ADD opcode (design §4).
const ADD: u8 = 2;

/// Build the 16-byte native-endian command wire record (design §4: opcode@0, key@1, operand@8).
fn cmd_bytes(opcode: u8, key: u8, operand: u64) -> [u8; 16] {
    let mut buf = [0u8; 16];
    buf[0] = opcode;
    buf[1] = key;
    buf[8..16].copy_from_slice(&operand.to_ne_bytes());
    buf
}

/// Decode a command from its 16-byte wire form, panicking with context if it is rejected
/// (used only for wire records the test intends to be VALID).
fn decode_ok(bytes: &[u8]) -> Command {
    Command::decode(bytes).unwrap_or_else(|_| panic!("this wire record must decode as a valid command: {bytes:?}"))
}

/// PROVES (L2-AC3, SET/ADD semantics + the response IS the post-apply register): `SET`
/// overwrites `reg[key]` with the operand; `ADD` adds (WRAPPING) to it; and `apply` returns
/// the register's value AFTER the mutation, which is exactly what the response frame carries.
///
/// ANTI-FAKE: the returned value is asserted to equal the post-apply register at each step —
/// `SET key=1 = 40` returns 40, `ADD key=1 + 2` returns 42 (not 2, the operand; not 40, the
/// prior value). Then `SET key=1 = u64::MAX; ADD key=1 + 1` returns 0, pinning WRAPPING
/// (a saturating or panicking add returns u64::MAX or aborts, and fails). The serialized state
/// is cross-checked so a `apply` that returned the right value but wrote the wrong register is
/// caught. A stub returning the operand, or the pre-apply value, fails every step.
#[test]
fn set_and_add_return_the_post_apply_register_value_and_add_wraps() {
    let mut state = State::default();

    assert_eq!(
        state.apply(decode_ok(&cmd_bytes(SET, 1, 40))),
        40,
        "SET returns the post-apply reg[1] (the operand it just stored), i.e. 40"
    );
    assert_eq!(
        state.apply(decode_ok(&cmd_bytes(ADD, 1, 2))),
        42,
        "ADD returns the post-apply reg[1] = 40 + 2 = 42 (not the operand 2, not the prior 40)"
    );
    // reg[1] in the serialized state must equal 42 (bytes [8..16], little-endian).
    assert_eq!(
        state.serialize()[8..16],
        42u64.to_le_bytes(),
        "the serialized reg[1] must reflect the post-apply value 42"
    );

    // WRAPPING add: MAX + 1 == 0 (never saturate, never panic).
    assert_eq!(state.apply(decode_ok(&cmd_bytes(SET, 1, u64::MAX))), u64::MAX);
    assert_eq!(
        state.apply(decode_ok(&cmd_bytes(ADD, 1, 1))),
        0,
        "ADD must WRAP: u64::MAX + 1 == 0 (a saturating add returns u64::MAX; a checked add \
         panics) — this pins the deterministic, panic-free wrapping_add contract"
    );
}

/// PROVES (L2-AC3, the MANDATORY NEGATIVE — the untrusted-input seam fails closed): `decode`
/// REJECTS a record with `key >= 8`, an unknown opcode, or a length other than 16 — while a
/// well-formed record IS accepted.
///
/// ANTI-FAKE: `key = 8` is exactly one past the last valid register (0..=7); an impl that
/// indexed `reg[key]` without the bound would either accept it (and later panic / corrupt out
/// of bounds) or silently mask it — the `is_err()` assertion forces the explicit fail-closed
/// reject. The unknown-opcode (9) and wrong-length (15 and 17 bytes) rejects pin the other two
/// guards. The well-formed COUNTERWEIGHT (`SET key=7`, the LAST valid register) proves `decode`
/// is not a vacuous reject-everything stub AND that the bound is `>= 8`, not an off-by-one that
/// wrongly rejects key 7.
#[test]
fn decode_fails_closed_on_out_of_range_key_bad_opcode_and_wrong_length() {
    // key == 8 is one past the last valid register (design: key must be < 8).
    assert!(
        Command::decode(&cmd_bytes(SET, 8, 1)).is_err(),
        "a command with key >= 8 must be rejected fail-closed (registers are 0..=7)"
    );
    assert!(
        Command::decode(&cmd_bytes(SET, 200, 1)).is_err(),
        "a far-out-of-range key must be rejected fail-closed"
    );
    // Unknown opcode (neither SET=1 nor ADD=2).
    assert!(
        Command::decode(&cmd_bytes(9, 0, 1)).is_err(),
        "an unknown opcode must be rejected fail-closed"
    );
    assert!(
        Command::decode(&cmd_bytes(0, 0, 1)).is_err(),
        "opcode 0 is not SET/ADD and must be rejected fail-closed"
    );
    // Wrong length: not exactly 16 bytes.
    assert!(
        Command::decode(&[0u8; 15]).is_err(),
        "a 15-byte record (one short) must be rejected fail-closed"
    );
    assert!(
        Command::decode(&[0u8; 17]).is_err(),
        "a 17-byte record (one long) must be rejected fail-closed"
    );
    assert!(
        Command::decode(&[]).is_err(),
        "an empty record must be rejected fail-closed"
    );

    // COUNTERWEIGHT: the LAST valid register (key == 7) with a valid opcode IS accepted —
    // proving the guard rejects only the genuinely invalid, not one register early, and that
    // decode is not a vacuous reject-everything stub.
    assert!(
        Command::decode(&cmd_bytes(ADD, 7, 1)).is_ok(),
        "a well-formed command on the last valid register (key == 7) MUST decode — the key \
         bound is >= 8, not an off-by-one that rejects key 7"
    );
}

/// PROVES (L2-AC3, order-sensitivity — determinism is observable): applying the SAME two
/// commands in a DIFFERENT order yields a DIFFERENT serialized state, so command ORDER affects
/// state — the precondition that makes the byte-identical-replay proof (AC4) non-vacuous.
///
/// ANTI-FAKE: `SET key=0 = 5` then `ADD key=0 + 3` yields reg[0] = 8; the reverse
/// (`ADD` then `SET`) yields reg[0] = 5. If apply were order-INSENSITIVE (e.g. both opcodes
/// treated as SET, or ADD ignoring the prior value), the two states would be equal and this
/// `assert_ne!` on the 64-byte serialized state would fail. Byte inequality of serialized
/// state is the observable, and the specific 8-vs-5 values confirm the exact semantics.
#[test]
fn apply_is_order_sensitive_set_then_add_differs_from_add_then_set() {
    let mut set_then_add = State::default();
    set_then_add.apply(decode_ok(&cmd_bytes(SET, 0, 5)));
    set_then_add.apply(decode_ok(&cmd_bytes(ADD, 0, 3)));

    let mut add_then_set = State::default();
    add_then_set.apply(decode_ok(&cmd_bytes(ADD, 0, 3)));
    add_then_set.apply(decode_ok(&cmd_bytes(SET, 0, 5)));

    assert_eq!(
        set_then_add.serialize()[0..8],
        8u64.to_le_bytes(),
        "SET(0)=5 then ADD(0)+3 leaves reg[0] = 8"
    );
    assert_eq!(
        add_then_set.serialize()[0..8],
        5u64.to_le_bytes(),
        "ADD(0)+3 then SET(0)=5 leaves reg[0] = 5"
    );
    assert_ne!(
        set_then_add.serialize(),
        add_then_set.serialize(),
        "the two orderings must produce DIFFERENT serialized state — apply is order-sensitive, \
         which is what makes the AC4 replay proof non-vacuous"
    );
}
