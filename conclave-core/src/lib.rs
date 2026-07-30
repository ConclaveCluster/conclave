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
//! L4 adds the FIRST inter-node replication ([`replication`], D20/D21/D22): the leader streams its
//! RETAINED log bytes ([`log::Log::committed_bytes`]) to ONE follower ([`replication::Follower`]), which
//! records + applies them to BYTE-IDENTICAL state (the §9 cross-node spine's first assertion, via the
//! [`log::Log::poll_apply`] `limit` frontier that fixes the partial-frame apply trap) and acks a durable
//! frame-boundary position. Commit stays LEADER-LOCAL — the client path is byte-for-byte the L3.1a/L3.1b
//! code, composed with the [`replication::FollowerLink`] duties into the [`repl_node::LeaderNode`]
//! runtime; the follower runtime is [`replication::FollowerNode`]. The follower reads NO clock at L4.
//!
//! L5.0 turns the leader's client-visible commit from LEADER-LOCAL into MAJORITY-ACKED (D8): the
//! majority-commit rule is two pure functions ([`quorum`]), the leader composition
//! ([`repl_node::LeaderNode`]) owns N follower links plus a monotone commit watermark recomputed once per
//! duty cycle, and that watermark — not the node's own append cursor — is the apply bound the client path
//! is threaded ([`session_node::SessionNode::service_cycle`]). A standalone [`session_node::SessionNode`]
//! is a configured SINGLE-member cluster, whose quorum IS its own append position, so its behavior is
//! unchanged. `limit` bounds WHEN a frame applies, never WHAT applies or in what order, so the apply path
//! — and byte-identical replay with it — is untouched.
//!
//! L5.1 makes that majority LIVE rather than merely counted: [`replication::FollowerLink`] records that a
//! control frame ARRIVED (the observation L5.0's work-count fix could no longer carry), the
//! [`replication::FollowerNode`] gains its first clock and re-sends its latest boundary once per
//! [`liveness::HEARTBEAT_INTERVAL`] with no advance, and the leader drops a link that has sent NOTHING for
//! [`liveness::LINK_PROGRESS_TIMEOUT`] out of the quorum bag — while a link that is merely THROTTLED, and
//! still heartbeating at a stale position, stays. Both clocks are read on the existing bounded
//! [`liveness::CLOCK_REFRESH_CYCLES`] cadence, so no command or received frame pays for either.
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
pub mod quorum;
pub mod repl_node;
pub mod replication;
pub mod session;
pub mod session_node;
