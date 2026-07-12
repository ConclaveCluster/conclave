//! The register-file command codec + state machine (SPEC §12 L2-AC3, §8 D6).
//!
//! D6 (resolved this slice): the state machine is a fixed `[u64; 8]` **register file** with
//! order-sensitive `SET`/`ADD`. A command is a 16-byte `#[repr(C)]`-shaped wire record
//! `{opcode: u8 @0, key: u8 @1, _pad: [u8; 6] @2, operand: u64 @8}`. The operand is **little-endian**
//! and the reserved `_pad[2..8]` bytes are **require-zero** (both pinned at L3.1a — the wire is now
//! public). Baseline impact, stated precisely: the LE change is a byte-no-op on the LE targets Conclave
//! ships to (`from_le == from_ne`); the require-zero-pad check DOES add a few ns the committed
//! `log-apply-rt` baseline predates, but CONSERVATIVELY — it makes the recomposed-prior software floor
//! term slightly UNDER-state cost, so the L3.1a gate is slightly TIGHTER (never looser). No re-record is
//! warranted; the code↔baseline skew is disclosed (the ENVELOPE note). A non-canonical non-zero pad is
//! rejected fail-closed; the response is the 8-byte post-apply register value.
//!
//! # Determinism (SPEC §1/§5/§6 — the correctness spine)
//!
//! [`Command::decode`], [`State::apply`], and [`State::serialize`] are pure, allocation-free,
//! clock-free, RNG-free, and read no `HashMap`/`RandomState`/float — identical ordered commands
//! produce byte-identical state on every replica, forever. `apply` is order-sensitive
//! (`SET`-then-`ADD` ≠ `ADD`-then-`SET`), so replay order is observable (the property that makes
//! the AC4 byte-identical-replay proof non-vacuous).
//!
//! # Fail-closed decode (the untrusted-input seam)
//!
//! [`Command::decode`] rejects a record that is not exactly 16 bytes, whose opcode is not `SET`/
//! `ADD`, or whose `key` is `>= 8` (out of the register range 0..=7). It is the seam the security
//! auditor reviews even though the L2 producer is in-process — establishing the fail-closed
//! posture before an untrusted client (L3) drives it.

/// The `SET` opcode: overwrite `reg[key]` with the operand.
pub const SET_OPCODE: u8 = 1;
/// The `ADD` opcode: wrapping-add the operand to `reg[key]`.
pub const ADD_OPCODE: u8 = 2;

/// The number of registers in the state machine's register file (`key` is valid in `0..REGISTERS`).
const REGISTERS: usize = 8;
/// The fixed command wire-record length in bytes (`opcode @0`, `key @1`, `_pad @2..8`, `operand @8`).
const COMMAND_WIRE_LEN: usize = 16;
/// The response length in bytes: the 8-byte little-endian post-apply register value.
pub const RESPONSE_LEN: usize = 8;
/// The serialized state length in bytes: `REGISTERS` little-endian `u64`s.
pub const STATE_SERIALIZED_LEN: usize = REGISTERS * 8;

/// A rejected command wire record (fail-closed): wrong length, unknown opcode, or out-of-range key.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DecodeError;

impl std::fmt::Display for DecodeError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "malformed command: expected {COMMAND_WIRE_LEN} bytes, opcode in {{SET, ADD}}, key < {REGISTERS}"
        )
    }
}

impl std::error::Error for DecodeError {}

/// The decoded, VALIDATED operation of a command. Held as an enum (not the raw opcode byte) so
/// [`State::apply`] dispatches exhaustively with no catch-all and no reachable panic — `decode`
/// already rejected any opcode outside `{SET, ADD}`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Op {
    /// Overwrite `reg[key]` with the operand.
    Set,
    /// Wrapping-add the operand to `reg[key]`.
    Add,
}

/// A decoded, validated command: an operation, a register index (`< 8`, checked at decode), and a
/// `u64` operand. `Copy` so it is applied by value with no allocation.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Command {
    op: Op,
    key: u8,
    operand: u64,
}

impl Command {
    /// Decode a 16-byte little-endian wire record into a validated [`Command`], or [`DecodeError`]
    /// fail-closed. Rejects `payload.len() != 16`, an opcode outside `{SET=1, ADD=2}`, a `key`
    /// `>= 8`, and (the L3.1a canonical-wire pin) any non-zero reserved `_pad[2..8]` byte. No
    /// clock/RNG/allocation — a pure, deterministic parse.
    pub fn decode(payload: &[u8]) -> Result<Command, DecodeError> {
        if payload.len() != COMMAND_WIRE_LEN {
            return Err(DecodeError);
        }
        let op = match payload[0] {
            SET_OPCODE => Op::Set,
            ADD_OPCODE => Op::Add,
            _ => return Err(DecodeError),
        };
        let key = payload[1];
        if key as usize >= REGISTERS {
            return Err(DecodeError);
        }
        // Require-zero reserved pad bytes @2..8 (the canonical public wire — design §5). L2's decode
        // ignored the pad; now the wire is public, non-zero pad is a non-canonical encoding rejected
        // fail-closed (the only valid form has `_pad == 0`), closing a wire-ambiguity abuse surface.
        if payload[2..8].iter().any(|&byte| byte != 0) {
            return Err(DecodeError);
        }
        // Little-endian operand @8..16 (the L4 endianness pin pulled forward at L3.1a — the wire is now
        // public; `from_le == from_ne` on the LE targets Conclave ships to, so this LE read is a byte-
        // no-op there while the byte order is now pinned against a `from_be`). The require-zero-pad check
        // above is the only added work vs the committed `log-apply-rt` baseline, and it is conservative
        // (it under-states the recomposed-prior software floor ⇒ a tighter gate — see the module doc).
        let operand = u64::from_le_bytes([
            payload[8],
            payload[9],
            payload[10],
            payload[11],
            payload[12],
            payload[13],
            payload[14],
            payload[15],
        ]);
        Ok(Command { op, key, operand })
    }
}

/// The deterministic register-file state machine: `[u64; 8]`, zeroed at construction.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct State {
    registers: [u64; REGISTERS],
}

impl Default for State {
    fn default() -> State {
        State {
            registers: [0; REGISTERS],
        }
    }
}

impl State {
    /// Apply a validated [`Command`] and return the POST-apply register value (which becomes the
    /// command's response). `SET ⇒ reg[key] = operand`; `ADD ⇒ reg[key] = reg[key].wrapping_add(
    /// operand)`. Infallible and panic-free: `key < 8` is guaranteed by [`Command::decode`], so the
    /// index is in bounds, and `wrapping_add` never panics — the property the apply loop's §5 ABORT
    /// ordering relies on (only infallible work runs after the response claim).
    pub fn apply(&mut self, command: Command) -> u64 {
        let index = command.key as usize;
        let updated = match command.op {
            Op::Set => command.operand,
            Op::Add => self.registers[index].wrapping_add(command.operand),
        };
        self.registers[index] = updated;
        updated
    }

    /// Serialize the state deterministically: the 8 registers as fixed little-endian `u64`s, 64
    /// bytes total. The byte-identical-replay oracle (AC4) compares this — a fixed encoding with no
    /// `HashMap` iteration order, clock, or float leaking in.
    pub fn serialize(&self) -> [u8; STATE_SERIALIZED_LEN] {
        let mut out = [0u8; STATE_SERIALIZED_LEN];
        for (index, register) in self.registers.iter().enumerate() {
            out[index * 8..index * 8 + 8].copy_from_slice(&register.to_le_bytes());
        }
        out
    }
}
