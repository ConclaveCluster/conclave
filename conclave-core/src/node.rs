//! The node duty-cycle runner (SPEC §12 L2-AC2/AC5/AC6) — the runtime composition root.
//!
//! A [`Node`] is the single-node runtime assembled from the L2 primitives: a request-ring reader
//! (client → node), an append-only [`Log`], a register-file [`State`], a response-ring writer (node
//! → client), and an injected [`IdleStrategy`]. Its [`run`](Node::run) loop is the one duty cycle
//! the whole slice composes:
//!
//! ```text
//! loop {
//!     let work = ingress_poll()   // poll the request ring at-most-one; append to the log
//!              + apply_poll();     // apply-poll the log at-most-one; apply + respond
//!     if stop { return; }
//!     idle.idle(work);            // D13: back off when there is no work
//! }
//! ```
//!
//! # One thread, both duties (design §13, get-out-the-way)
//!
//! BOTH duties run on ONE thread (the caller's). A second product thread would be an unjustified
//! thread-hop that poisons the drift diff (§9 split-path stays a HYPOTHESIS the gate must earn per
//! layer, never assumed). The log is node-thread-local; only the two rings cross cores. No lock/CAS:
//! single-writer `&mut` ownership throughout.
//!
//! # Determinism setup
//!
//! The runner reads NO clock/RNG (D13/§1): timing lives in the measurement harness, never on the
//! apply path. Idle injection is by constructor argument ([`with_idle`](Node::with_idle)); the
//! product default is [`IdleStrategy::backoff`] (yields the CPU under a container's CFS quota, D11).

use std::sync::atomic::{AtomicBool, Ordering};

use crate::command::State;
use crate::framing::{DecodeError, FrameReader, FrameWriter};
use crate::idle::IdleStrategy;
use crate::log::Log;

/// The single-node runtime composition root (design §7). Owns the request-ring reader, the log, the
/// state machine, the response-ring writer, and the idle strategy; drives them on one thread.
pub struct Node {
    /// Client → node: the request ring's single reader (ingress-polled, appended to the log).
    request_reader: FrameReader,
    /// The append-only, position-indexed retained log.
    log: Log,
    /// The deterministic register-file state machine.
    state: State,
    /// Node → client: the response ring's single writer (the apply loop responds here).
    response_writer: FrameWriter,
    /// How the duty loop waits when there is no work (D13). Defaults to [`IdleStrategy::backoff`].
    idle: IdleStrategy,
}

impl Node {
    /// Assemble a node with the PRODUCT-DEFAULT idle strategy ([`IdleStrategy::backoff`] — yields the
    /// CPU under sustained idle, the CFS-quota-friendly default, D11/D13). Override with
    /// [`with_idle`](Node::with_idle).
    pub fn new(request_reader: FrameReader, log: Log, state: State, response_writer: FrameWriter) -> Node {
        Node {
            request_reader,
            log,
            state,
            response_writer,
            idle: IdleStrategy::backoff(),
        }
    }

    /// Override the idle strategy (the ruler injects [`IdleStrategy::BusySpin`] to record the
    /// committed floor baseline; the product default stays [`IdleStrategy::backoff`]).
    pub fn with_idle(mut self, idle: IdleStrategy) -> Node {
        self.idle = idle;
        self
    }

    /// Run the duty cycle until `stop` is set (Acquire): poll ingress + apply, then idle by the work
    /// count. Returns when `stop` is observed true. Reads no clock/RNG (determinism, D13).
    pub fn run(&mut self, stop: &AtomicBool) {
        loop {
            let work = self.ingress_poll() + self.apply_poll();
            if stop.load(Ordering::Acquire) {
                return;
            }
            self.idle.idle(work);
        }
    }

    /// Poll the request ring at-most-one and append the delivered command frame to the log. Returns
    /// `1` if a command was appended, `0` otherwise. A full log is a terminal duty fault: the command
    /// is left in the request ring (fail-closed [`DecodeError`], the reader does NOT advance), so the
    /// floor sees a wedged node as a lost sample rather than silently dropping a command. At L2 the
    /// floor sizes the log to the whole workload, so this is unreachable in a correct recording.
    fn ingress_poll(&mut self) -> usize {
        let log = &mut self.log;
        let mut appended = 0usize;
        self.request_reader
            .poll(|_version, _typ, payload| match log.append(payload) {
                Ok(_position) => {
                    appended = 1;
                    Ok(())
                }
                Err(_full) => Err(DecodeError::new("node ingress: the append-only log is full")),
            });
        appended
    }

    /// Apply-poll the log at-most-one (apply + respond). Returns `1` if a frame was applied, `0`
    /// otherwise ([`Idle`], an ABORTed back-pressure, or a fail-closed decode all count as no work).
    ///
    /// [`Idle`]: crate::log::ApplyPoll::Idle
    fn apply_poll(&mut self) -> usize {
        // Leader-local commit: apply up to this node's OWN append_position (unchanged L2 behavior — the
        // `limit` frontier is the append cursor, so every committed frame is within it).
        let limit = self.log.append_position();
        self.log
            .poll_apply(&mut self.state, &mut self.response_writer, limit)
            .work_count()
    }
}
