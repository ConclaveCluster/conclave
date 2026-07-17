//! L2-AC4 — the correctness spine goes live: byte-identical replay / determinism, proven at
//! its observable boundary — the 64-byte SERIALIZED state and the sequence of response values.
//!
//! The proof (design §10): applying a RETAINED log from Position 0 through the SAME apply code
//! into a FRESH state reproduces byte-identical serialized state AND identical per-command
//! responses; a DIFFERENT command order produces DIFFERENT state (the negative that proves the
//! assertion is not vacuous). Nothing on the path may read a wall clock, an RNG, or a
//! HashMap-iteration order — the assertion is byte equality of serialized state (SPEC §1/§5/§6,
//! the DETERMINISM-class invariant of PROJECT_CONTEXT).
//!
//! This drives the whole log→apply→respond PIPELINE (not just the pure `apply` fn, whose order
//! sensitivity is covered in `command_state_machine.rs`): the log frames the commands, the live
//! cursor applies them, and `replay` re-applies the retained bytes — two independent traversals
//! of the same ordered inputs, asserted byte-identical.
//!
//! INTENDED RED until Step 3 (design §2/§10). Coordination seams as in the sibling files
//! (`Log::append`, `Log::poll_apply`, the `Log::replay` retained-artifact seam, `State`,
//! `FrameRing`).

use conclave_core::command::State;
use conclave_core::framing::{FrameReader, FrameRing};
use conclave_core::log::Log;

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

/// Append the whole `commands` sequence to a fresh log of `capacity` bytes.
fn log_of(commands: &[[u8; 16]], capacity: usize) -> Log {
    let mut log = Log::with_capacity(capacity);
    for cmd in commands {
        log.append(cmd).expect("each command must fit the log");
    }
    log
}

/// A rich, order-sensitive command sequence: SET/ADD across multiple registers, including
/// BOTH a SET-then-ADD and an ADD-then-SET on the same register (design §10), so replay order
/// is observable in the final state.
fn rich_sequence() -> [[u8; 16]; 8] {
    [
        cmd_bytes(SET, 0, 5),   // reg0 = 5
        cmd_bytes(ADD, 0, 3),   // reg0 = 8   (SET-then-ADD on reg0)
        cmd_bytes(SET, 3, 900), // reg3 = 900
        cmd_bytes(ADD, 7, 1),   // reg7 = 1
        cmd_bytes(ADD, 3, 100), // reg3 = 1000
        cmd_bytes(ADD, 5, 42),  // reg5 = 42  (ADD before any SET: adds to the 0 init)
        cmd_bytes(SET, 5, 7),   // reg5 = 7   (ADD-then-SET on reg5)
        cmd_bytes(SET, 2, u64::MAX),
    ]
}

/// PROVES (L2-AC4, byte-identical replay / determinism): the live apply of a log and a replay
/// of the SAME retained log from Position 0 produce BYTE-IDENTICAL serialized state and the
/// IDENTICAL sequence of responses — the deterministic-state-machine guarantee.
///
/// ANTI-FAKE: both traversals run the SAME real decode+apply code over the SAME ordered log,
/// so the ONLY way the 64-byte serialized states could differ is a non-deterministic input
/// leaking onto the apply path (a wall clock, an RNG, HashMap iteration order) — exactly what
/// the correctness spine forbids. Asserting FULL 64-byte byte equality (not a field, not
/// `is_some`) is the determinism-class oracle. The response sequences are also compared, so a
/// state that happened to match but responses that diverged is caught. The non-default guard
/// keeps the equality from being a vacuous all-zero comparison.
#[test]
fn a_retained_log_replays_byte_identically_through_the_same_apply_code() {
    let commands = rich_sequence();
    let mut log = log_of(&commands, 4096);

    // LIVE apply through the cursor.
    let mut live = State::default();
    let (mut live_w, mut live_r) = FrameRing::with_capacity(8192);
    for _ in 0..(commands.len() * 2) {
        log.poll_apply(&mut live, &mut live_w, log.append_position());
    }
    let live_responses = drain_responses(&mut live_r, commands.len() * 2);
    let live_state = live.serialize();

    // REPLAY the retained log from Position 0 into a fresh state via the same apply code.
    let mut replayed = State::default();
    let (mut replay_w, mut replay_r) = FrameRing::with_capacity(8192);
    log.replay(&mut replayed, &mut replay_w);
    let replay_responses = drain_responses(&mut replay_r, commands.len() * 2);

    assert_ne!(
        live_state,
        State::default().serialize(),
        "the applied state must be non-default so the byte-equality below is not vacuous"
    );
    assert_eq!(
        replayed.serialize(),
        live_state,
        "replaying the retained log from Position 0 through the same apply code must reproduce \
         BYTE-IDENTICAL serialized state — any divergence means a non-deterministic input \
         (clock/RNG/HashMap order) leaked onto the apply path"
    );
    assert_eq!(
        replay_responses, live_responses,
        "the replay must reproduce the IDENTICAL response sequence, command-for-command"
    );
    // The final state must reflect the order-sensitive sequence exactly (reg0 = 8, reg3 = 1000,
    // reg5 = 7 after the ADD-then-SET, reg7 = 1) — pinning that replay preserved order.
    let s = live_state;
    assert_eq!(s[0..8], 8u64.to_le_bytes(), "reg0 = 5 then +3 = 8");
    assert_eq!(s[24..32], 1000u64.to_le_bytes(), "reg3 = 900 then +100 = 1000");
    assert_eq!(
        s[40..48],
        7u64.to_le_bytes(),
        "reg5 = +42 then SET 7 = 7 (ADD-then-SET)"
    );
    assert_eq!(s[56..64], 1u64.to_le_bytes(), "reg7 = +1 = 1");
}

/// PROVES (L2-AC4, the NON-VACUOUS negative): a PERMUTED command order replays to a DIFFERENT
/// serialized state — so the byte-identical-replay proof above is asserting a real, order-
/// dependent equality, not one that would hold for any inputs.
///
/// ANTI-FAKE: the permutation swaps the ADD-then-SET pair on reg5 into SET-then-ADD (7 then
/// +42 = 49, instead of +42 then SET 7 = 7) and moves the reg0 SET after its ADD, so the
/// resulting reg5/reg0 differ. If apply were order-insensitive (or replay ignored order), the
/// two serialized states would be EQUAL and this `assert_ne!` would fail — proving the positive
/// test's equality is meaningful. Byte inequality of the 64-byte serialized state is the
/// observable.
#[test]
fn a_permuted_command_order_replays_to_a_different_state() {
    let ordered = rich_sequence();
    // A genuine permutation of the SAME multiset of commands, with the order-sensitive pairs
    // reversed so the outcome must differ.
    let permuted = [
        cmd_bytes(ADD, 0, 3),  // reg0 = 3   (ADD before SET now)
        cmd_bytes(SET, 0, 5),  // reg0 = 5
        cmd_bytes(SET, 5, 7),  // reg5 = 7   (SET before ADD now)
        cmd_bytes(ADD, 5, 42), // reg5 = 49
        cmd_bytes(SET, 3, 900),
        cmd_bytes(ADD, 3, 100),
        cmd_bytes(ADD, 7, 1),
        cmd_bytes(SET, 2, u64::MAX),
    ];

    let ordered_state = replay_state_of(&ordered);
    let permuted_state = replay_state_of(&permuted);

    assert_eq!(ordered_state[0..8], 8u64.to_le_bytes(), "ordered: reg0 = 8");
    assert_eq!(permuted_state[0..8], 5u64.to_le_bytes(), "permuted: reg0 = 5");
    assert_eq!(ordered_state[40..48], 7u64.to_le_bytes(), "ordered: reg5 = 7");
    assert_eq!(permuted_state[40..48], 49u64.to_le_bytes(), "permuted: reg5 = 49");
    assert_ne!(
        ordered_state, permuted_state,
        "a permuted command order must replay to a DIFFERENT serialized state — proving the \
         byte-identical-replay guarantee is order-dependent, not vacuous"
    );
}

/// Replay a command sequence from Position 0 into a fresh state and return its serialized form.
fn replay_state_of(commands: &[[u8; 16]]) -> [u8; 64] {
    let log = log_of(commands, 4096);
    let mut state = State::default();
    let (mut resp_w, mut resp_r) = FrameRing::with_capacity(8192);
    log.replay(&mut state, &mut resp_w);
    let _ = drain_responses(&mut resp_r, commands.len() * 2);
    state.serialize()
}
