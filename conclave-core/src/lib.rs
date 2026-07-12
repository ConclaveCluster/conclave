//! `conclave-core` — the deterministic runtime core (SPEC §12 rung L2).
//!
//! The FIRST product crate, created by demand at L2 (its log/apply loop is the first runtime
//! consumer of framing — obligation (i)). It holds the shared frame format ([`frame`]), the
//! Aeron-lineage commit-latch framing ring ([`framing`], lifted from the L1 bench crate), the
//! append-only position-indexed retained log ([`log`]), the register-file command codec + state
//! machine ([`command`], D6), the injected idle strategy ([`idle`], D13), and the single-node duty-
//! cycle runner ([`node`]) — the ring-fed L2 composition root the ruler drives.
//!
//! L3.1a adds the thin-client command layer over TCP: the client↔node wire grammar + the D15
//! fail-closed auth seam ([`session`]), the per-connection servicing duty ([`connection`]), and the
//! TCP-fed session composition root ([`session_node`]) — one thread composing the socket duties with
//! the UNCHANGED L2 apply path. The `command` codec's operand is pinned little-endian and its reserved
//! pad require-zero (the now-public wire), and [`framing::Claim`] gains a Drop-abort-to-PADDING.
//!
//! L3.1b adds the UNLOGGED thin-client liveness surface: the node's first clock read (an injected
//! monotonic [`clock`]), the cached-clock session-timeout duty ([`liveness`], sampling the clock on a
//! bounded cadence so no per-command syscall lands on the measured path), and the additive
//! `SESSION_KEEPALIVE` wire typ ([`session`]/[`connection`]). The apply path stays byte-for-byte
//! UNCHANGED — the clock never enters the log, a response, or the replay contract (SPEC §6/§9).
//!
//! Pure `std` (D9): the register file is `[u64; 8]`, so no dependency exists. The two spine
//! invariants bind here: get-out-the-way (single-writer `&mut`, zero per-op alloc, one thread for
//! both duties) and determinism (no wall-clock/RNG/`HashMap`/float on the apply path; the retained
//! log replays byte-identically forever).

pub mod clock;
pub mod command;
pub mod connection;
pub mod frame;
pub mod framing;
pub mod idle;
pub mod liveness;
pub mod log;
pub mod node;
pub mod session;
pub mod session_node;
