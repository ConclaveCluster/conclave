//! Shared, no-I/O harness for the L4.1a replication behavioral suite (SPEC §12 rung L4).
//!
//! Every proof drives the REAL `conclave_core` surface — the extended `Log` (the `limit` parameter,
//! `committed_bytes`) and the new `replication::Follower` / wire codec — and asserts ONLY on OBSERVABLES:
//! the serialized `State` (byte-identity), the follower's ack position (a frame boundary), the number of
//! frames applied, whether the follower fails closed. No node internal is inspected (the prime directive).
//!
//! INTENDED RED at HEAD: the `limit` parameter, `Log::committed_bytes`, and the whole `replication` module
//! do not exist yet — this file will not compile against the committed tree, which is the point of Step 2.
//! The exact NAMES are the coordination point with the implementer (the L4.0 wire-codec precedent); the
//! un-fakeable SEMANTICS the tests assert are design-mandated (L4.1-LAYER-DESIGN §D20/§D21, §5 AC1–AC6).

#![allow(dead_code)]

use conclave_core::command::{Command, STATE_SERIALIZED_LEN, State};
use conclave_core::framing::{FrameReader, FrameRing, FrameWriter};
use conclave_core::log::Log;

/// A DATA frame carrying a 16-byte command is `8 (header) + 16 = 24` bytes, already 8-aligned — so every
/// command frame occupies exactly 24 bytes and frame boundaries fall on multiples of 24.
pub const COMMAND_FRAME_BYTES: u64 = 24;

/// The register-file `SET` opcode (design §4 / `command.rs`): overwrite `reg[key]` with the operand.
pub const OP_SET: u8 = 1;
/// The register-file `ADD` opcode (design §4 / `command.rs`): wrapping-add the operand to `reg[key]`.
pub const OP_ADD: u8 = 2;

/// A generous follower/leader log capacity (hundreds of 24-byte frames fit easily).
pub const LOG_CAPACITY: usize = 1 << 20;

/// Build a 16-byte `SET key=operand` command wire record (design §4): opcode@0, key@1, require-zero
/// pad@2..8, LITTLE-ENDIAN operand@8..16.
pub fn set_cmd(key: u8, operand: u64) -> [u8; 16] {
    let mut c = [0u8; 16];
    c[0] = OP_SET;
    c[1] = key;
    c[8..16].copy_from_slice(&operand.to_le_bytes());
    c
}

/// Build a 16-byte `ADD key=operand` command wire record.
pub fn add_cmd(key: u8, operand: u64) -> [u8; 16] {
    let mut c = [0u8; 16];
    c[0] = OP_ADD;
    c[1] = key;
    c[8..16].copy_from_slice(&operand.to_le_bytes());
    c
}

/// A response ring the apply path writes to. Sized well above the per-test workload so it never
/// back-pressures (the byte-identity proofs are about STATE, not ring pressure).
pub fn response_ring() -> (FrameWriter, FrameReader) {
    FrameRing::with_capacity(1 << 16)
}

/// A leader driven by appending `commands` — the SOURCE of the replication stream. Records, per command
/// index, the frame BOUNDARY position and the serialized state after applying commands `0..=i`, so a
/// follower's `(acked_position, state)` can be checked against the leader's ground truth at that boundary.
pub struct Leader {
    /// The leader's committed log bytes `[0, append_position)` — exactly what replication streams verbatim.
    pub committed: Vec<u8>,
    /// `boundary_states[i] == (24*(i+1), serialized state after commands 0..=i)`.
    pub boundary_states: Vec<(u64, [u8; STATE_SERIALIZED_LEN])>,
}

impl Leader {
    /// Append every command to a real `Log`, applying each to a reference `State`, recording boundaries.
    pub fn driven_by(commands: &[[u8; 16]]) -> Leader {
        let mut log = Log::with_capacity(LOG_CAPACITY);
        let mut state = State::default();
        let mut boundary_states = Vec::with_capacity(commands.len());
        for cmd in commands {
            log.append(cmd).expect("leader log has capacity");
            state.apply(Command::decode(cmd).expect("a well-formed command"));
            boundary_states.push((log.append_position(), state.serialize()));
        }
        Leader {
            committed: log.committed_bytes().to_vec(),
            boundary_states,
        }
    }

    /// The serialized state at frame boundary `position` (0 == the zero state), or `None` if `position` is
    /// not a frame boundary the leader recorded.
    pub fn state_at(&self, position: u64) -> Option<[u8; STATE_SERIALIZED_LEN]> {
        if position == 0 {
            return Some(State::default().serialize());
        }
        self.boundary_states
            .iter()
            .find(|(boundary, _)| *boundary == position)
            .map(|(_, state)| *state)
    }

    /// The leader's final serialized state (after every command).
    pub fn final_state(&self) -> [u8; STATE_SERIALIZED_LEN] {
        self.boundary_states
            .last()
            .map(|(_, state)| *state)
            .unwrap_or_else(|| State::default().serialize())
    }
}
