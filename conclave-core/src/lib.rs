//! `conclave-core` — the deterministic runtime core (SPEC §12 rung L2).
//!
//! The FIRST product crate, created by demand at L2 (its log/apply loop is the first runtime
//! consumer of framing — obligation (i)). It holds the shared frame format ([`frame`]), the
//! Aeron-lineage commit-latch framing ring ([`framing`], lifted from the L1 bench crate), the
//! append-only position-indexed retained log ([`log`]), the register-file command codec + state
//! machine ([`command`], D6), the injected idle strategy ([`idle`], D13), and the single-node duty-
//! cycle runner ([`node`]) — the runtime composition root the ruler drives.
//!
//! Pure `std` (D9): the register file is `[u64; 8]`, so no dependency exists. The two spine
//! invariants bind here: get-out-the-way (single-writer `&mut`, zero per-op alloc, one thread for
//! both duties) and determinism (no wall-clock/RNG/`HashMap`/float on the apply path; the retained
//! log replays byte-identically forever).

pub mod command;
pub mod frame;
pub mod framing;
pub mod idle;
pub mod log;
pub mod node;
