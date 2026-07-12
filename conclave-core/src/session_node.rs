//! The thin-client session composition root (SPEC §12 rung L3.1a, §2) — one thread, composed duties.
//!
//! A [`SessionNode`] is the L3.1a runtime assembled over ONE connected [`TcpStream`]: a
//! [`ClientConnection`] (the untrusted socket boundary), the append-only [`Log`], the register-file
//! [`State`], a REUSED L2 response ring (the [`FrameRing`] the apply path responds on), an injected
//! [`Authenticator`] (the D15 seam), and an injected [`IdleStrategy`] (D13). Its [`run`](SessionNode::run)
//! loop composes three non-blocking `poll -> work_count` duties on the caller's thread:
//!
//! ```text
//! loop {
//!     let work = connection.ingress_poll(log, authenticator)   // read a frame; auth/append
//!              + log.poll_apply(state, response_writer)         // L2 apply, UNCHANGED
//!              + connection.egress_poll(response_reader);       // pair pending seq; write RESPONSE
//!     if stop { return; }
//!     if connection.is_closed() { return; }                    // a protocol violation ends the loop
//!     idle.idle(work);                                         // D13: back off when there is no work
//! }
//! ```
//!
//! # One thread, get-out-the-way (design §4, SPEC §2)
//!
//! BOTH the socket duties and the apply duty run on ONE thread. A second thread would be an unjustified
//! thread-hop (forbidden-pattern-3) that poisons the drift diff — the split-path stays a HYPOTHESIS the
//! gate must earn per layer, never assumed. No lock/CAS: single-writer `&mut` ownership throughout.
//! The response ring is REUSED from L2 ([`Log::poll_apply`] and its determinism-critical apply loop are
//! structurally UNCHANGED — no edit to `log.rs`); the one extra 8-byte in-thread memcpy (apply → ring →
//! egress) is sub-noise vs a ~14 µs TCP round-trip (the drift gate arbitrates — a response-sink refactor
//! is the fallback ONLY if the measured number demands it). The only per-command work added vs the
//! committed `log-apply-rt` baseline is the command decode's new require-zero-pad check, which is
//! CONSERVATIVE (a tighter gate, never looser — see [`crate::command`]), so no re-record is warranted.
//!
//! # Determinism (design §6, SPEC §1)
//!
//! The runner reads NO clock/RNG. The apply path is UNCHANGED (clock/RNG/`HashMap`/float-free). The
//! session id is a node-local monotonic counter (not RNG); `seq` is client-supplied, node-validated,
//! and never reaches the apply path; sessions are not logged. The product-default idle is
//! [`IdleStrategy::backoff`]; the ruler injects [`IdleStrategy::BusySpin`] for the committed baseline.

use std::net::TcpStream;
use std::sync::atomic::{AtomicBool, Ordering};

use crate::command::{RESPONSE_LEN, State};
use crate::connection::{ClientConnection, MAX_IN_FLIGHT};
use crate::frame::FRAME_HEADER_LEN;
use crate::framing::{FrameReader, FrameRing, FrameWriter};
use crate::idle::IdleStrategy;
use crate::log::Log;
use crate::session::Authenticator;

/// One response frame is the 8-byte header + the 8-byte post-apply register value (design §1).
const RESPONSE_FRAME_BYTES: usize = FRAME_HEADER_LEN + RESPONSE_LEN;

/// The reused L2 response ring's capacity, in bytes (a power of two). Sized to hold at least
/// [`MAX_IN_FLIGHT`] responses so the ring never back-pressures BEFORE the connection's in-flight FIFO
/// — the FIFO is the single steady-state ingress back-pressure knob (design §5.5), keeping the
/// exactly-once ABORT/redeliver reasoning on ONE bound. A named constant (auto-derivation is L10).
const RESPONSE_RING_CAPACITY_BYTES: usize = 8192;
// The ring must hold every in-flight response, and the ring constructor requires a power of two.
const _: () = assert!(RESPONSE_RING_CAPACITY_BYTES >= MAX_IN_FLIGHT * RESPONSE_FRAME_BYTES);
const _: () = assert!(RESPONSE_RING_CAPACITY_BYTES.is_power_of_two());

/// The single-connection session runtime composition root (design §4). Owns the client connection, the
/// log, the state machine, the reused response ring (writer + reader), the injected authenticator, and
/// the idle strategy; drives them on one thread via [`run`](SessionNode::run).
pub struct SessionNode<A: Authenticator> {
    /// The untrusted client socket boundary (ingress + egress duties).
    connection: ClientConnection,
    /// The append-only, position-indexed retained log.
    log: Log,
    /// The deterministic register-file state machine.
    state: State,
    /// The apply path's response-ring writer (L2, UNCHANGED).
    response_writer: FrameWriter,
    /// The egress duty's response-ring reader (drained + paired with the oldest pending seq).
    response_reader: FrameReader,
    /// The injected D15 authenticator (consulted on every `SESSION_CONNECT`).
    authenticator: A,
    /// How the duty loop waits when there is no work (D13). Defaults to [`IdleStrategy::backoff`].
    idle: IdleStrategy,
}

impl<A: Authenticator> SessionNode<A> {
    /// Assemble a session node over a connected client `stream`, an append-only `log`, and an injected
    /// `authenticator` (the D15 seam). The response ring is built internally (reused from L2); the idle
    /// strategy defaults to the product-default [`IdleStrategy::backoff`] (override with
    /// [`with_idle`](SessionNode::with_idle)). The connection sets the stream non-blocking internally.
    pub fn new(stream: TcpStream, log: Log, authenticator: A) -> SessionNode<A> {
        let (response_writer, response_reader) = FrameRing::with_capacity(RESPONSE_RING_CAPACITY_BYTES);
        SessionNode {
            connection: ClientConnection::new(stream),
            log,
            state: State::default(),
            response_writer,
            response_reader,
            authenticator,
            idle: IdleStrategy::backoff(),
        }
    }

    /// Override the idle strategy (the ruler injects [`IdleStrategy::BusySpin`] to record the committed
    /// baseline — a parked node would inflate the round-trip tail; the product default stays
    /// [`IdleStrategy::backoff`]).
    pub fn with_idle(mut self, idle: IdleStrategy) -> SessionNode<A> {
        self.idle = idle;
        self
    }

    /// Run the composed duty cycle until `stop` is set (Acquire) OR the connection fails closed (a
    /// protocol violation / peer EOF). Each iteration polls ingress + apply + egress and idles by the
    /// work count. Reads no clock/RNG (determinism, D13). Returns (dropping the stream, so the client
    /// observes EOF) once stop is observed or the connection is closed.
    pub fn run(&mut self, stop: &AtomicBool) {
        loop {
            let work = self.connection.ingress_poll(&mut self.log, &self.authenticator)
                + self
                    .log
                    .poll_apply(&mut self.state, &mut self.response_writer)
                    .work_count()
                + self.connection.egress_poll(&mut self.response_reader);
            if stop.load(Ordering::Acquire) {
                return;
            }
            if self.connection.is_closed() {
                return;
            }
            self.idle.idle(work);
        }
    }
}
