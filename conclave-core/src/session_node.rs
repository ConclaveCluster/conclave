//! The thin-client session composition root (SPEC §12 rung L3.1a/L3.1b, §2) — one thread, composed duties.
//!
//! A [`SessionNode`] is the runtime assembled over ONE connected [`TcpStream`]: a [`ClientConnection`]
//! (the untrusted socket boundary), the append-only [`Log`], the register-file [`State`], a REUSED L2
//! response ring (the [`FrameRing`] the apply path responds on), an injected [`Authenticator`] (the D15
//! seam), an injected [`IdleStrategy`] (D13), and — from L3.1b — an injected [`Clock`] with the
//! cached-clock [`SessionLiveness`] duty. Its [`run`](SessionNode::run) loop composes the non-blocking
//! `poll -> work_count` duties on the caller's thread:
//!
//! ```text
//! loop {
//!     let ingress = connection.ingress_poll(log, authenticator) // -> Command/Keepalive/BackPressured/None
//!     let work = ingress.work_count()
//!              + log.poll_apply(state, response_writer, commit)  // L2 apply, byte-for-byte UNCHANGED
//!              + connection.egress_poll(response_reader);        // pair pending seq; write RESPONSE
//!     let seen = stall_budget.observe(ingress, applied);        // FIND-4.6-5: bound an unfalsifiable ABORT
//!     if liveness.on_cycle(seen, clock) == Timeout {             // L3.1b: cached-clock idle-timeout
//!         connection.close();                                   //   the LOCAL, unlogged close decision
//!     }
//!     if stop { return; }
//!     if connection.is_closed() { return; }                    // a protocol violation / timeout / EOF ends it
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
//! # Determinism (design §6, SPEC §1/§6)
//!
//! The APPLY path is byte-for-byte UNCHANGED (clock/RNG/`HashMap`/float-free) — the L2/L3.1a
//! byte-identical-replay oracle still passes unchanged. L3.1b's clock is read ONLY by the liveness duty,
//! on a bounded cadence off the apply path; its value NEVER enters the log, a response, or the serialized
//! state, and the idle-timeout decision is NOT logged at L3.1b (§9 — the register file has no
//! session-dependent state). Keep-alives mutate no state and are not logged. The session id is a
//! node-local monotonic counter (not RNG); `seq` is client-supplied, node-validated, and never reaches
//! the apply path. The product-default idle is [`IdleStrategy::backoff`]; the ruler injects
//! [`IdleStrategy::BusySpin`] for the committed baseline.

use std::net::TcpStream;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use crate::clock::Clock;
use crate::command::{RESPONSE_LEN, State};
use crate::connection::{ClientConnection, MAX_IN_FLIGHT};
use crate::frame::FRAME_HEADER_LEN;
use crate::framing::{FrameReader, FrameRing, FrameWriter};
use crate::idle::IdleStrategy;
use crate::liveness::{ClockEpoch, DEFAULT_SESSION_TIMEOUT, LivenessAction, SessionLiveness, StalledAbortBudget};
use crate::log::{Log, Position};
use crate::session::Authenticator;

/// One response frame is the 8-byte header + the 8-byte post-apply register value (design §1).
const RESPONSE_FRAME_BYTES: usize = FRAME_HEADER_LEN + RESPONSE_LEN;

/// Where one duty cycle's apply frontier comes from — the L5 commit bound threaded into the client path
/// (SPEC §12 rung L5). `limit` bounds WHEN a frame applies, never WHAT applies or in what order, so this
/// is a scheduling input, never a state-machine input (determinism, SPEC §1/§6).
///
/// # Why this is an enum and not a plain `Position`
///
/// The two callers differ in WHEN the frontier is read, not only in its value, and that difference is
/// measurable. A configured SINGLE-member cluster's frontier is its own append cursor, and it must be
/// read AFTER ingress — exactly as the L3.1a/L3.1b code does — or a command appended this cycle waits a
/// whole duty cycle to apply, adding one non-blocking socket poll to every command on the committed
/// `session-tcp-rt` measured path. A `Position` parameter cannot express that: the caller would have to
/// read `append_position` BEFORE the call (the extra cycle) or pass a `Position::MAX` sentinel plus a
/// clamp that exists only to serve the sentinel. For a MULTI-member cluster the read order is
/// immaterial — the leader's append cursor is always the maximum of the offered positions, and raising a
/// maximum cannot change the k-th largest for `k >= 2` — so the leader's watermark is passed by value.
///
/// **Mechanism** (a performance claim with no oracle is only half a fact):
/// `conclave-core/tests/l5_commit_read_order.rs` drives this loop ONE duty cycle at a time and asserts
/// the command a cycle appends is answered in that SAME cycle. Reading the frontier before `ingress_poll`
/// reds it at the first command cycle — measured, not argued.
pub(crate) enum CommitBound {
    /// A configured SINGLE-member cluster: `k = (1 >> 1) + 1 = 1` and `positions = {append_position}`, so
    /// the quorum estimate IS this node's own append cursor (`conclave-core/src/quorum.rs`). Read after
    /// ingress, which is byte-for-byte the L3.1a/L3.1b behavior.
    OwnAppend,
    /// A configured MULTI-member cluster: the leader's monotone majority-acked commit watermark
    /// ([`crate::repl_node::LeaderNode::commit_position`]).
    Quorum(Position),
}

/// The reused L2 response ring's capacity, in bytes (a power of two). Sized to hold at least
/// [`MAX_IN_FLIGHT`] responses so the ring never back-pressures BEFORE the connection's in-flight FIFO
/// — the FIFO is the single steady-state ingress back-pressure knob (design §5.5), keeping the
/// exactly-once ABORT/redeliver reasoning on ONE bound. A named constant (auto-derivation is L10).
const RESPONSE_RING_CAPACITY_BYTES: usize = 8192;
// The ring must hold every in-flight response, and the ring constructor requires a power of two.
const _: () = assert!(RESPONSE_RING_CAPACITY_BYTES >= MAX_IN_FLIGHT * RESPONSE_FRAME_BYTES);
const _: () = assert!(RESPONSE_RING_CAPACITY_BYTES.is_power_of_two());

/// The single-connection session runtime composition root (design §4). Owns the client connection, the
/// log, the state machine, the reused response ring (writer + reader), the injected authenticator, the
/// idle strategy, the injected L3.1b clock, and the cached-clock liveness duty; drives them on one thread
/// via [`run`](SessionNode::run).
pub struct SessionNode<A: Authenticator, C: Clock> {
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
    /// The injected L3.1b monotonic clock (design §4). Read ONLY by the liveness duty, on a bounded
    /// cadence — NEVER on the apply path (SPEC §1/§6, determinism).
    clock: C,
    /// The cached-clock session-timeout duty (L3.1b design §5). Polled once per cycle; its
    /// [`LivenessAction::Timeout`] closes the connection. Sessions/keep-alives are UNLOGGED (SPEC §9).
    liveness: SessionLiveness,
    /// The bounded no-progress budget on the back-pressure activity signal (FIND-4.6-5). It is what stops
    /// a refusal the node cannot falsify — a pinned ABORT takes no `read()` once the receive buffer is
    /// full, so the peer's FIN is unobservable — from holding a dead connection open forever.
    stall_budget: StalledAbortBudget,
}

impl<A: Authenticator, C: Clock> SessionNode<A, C> {
    /// Assemble a session node over a connected client `stream`, an append-only `log`, an injected
    /// `authenticator` (the D15 seam), and an injected `clock` (the L3.1b liveness source). The response
    /// ring is built internally (reused from L2); the idle strategy defaults to the product-default
    /// [`IdleStrategy::backoff`] (override with [`with_idle`](SessionNode::with_idle)); the liveness duty
    /// is seeded from the clock with [`DEFAULT_SESSION_TIMEOUT`] (override with
    /// [`with_timeout`](SessionNode::with_timeout)). The connection sets the stream non-blocking
    /// internally. Seeding at construction is the connection-level liveness seed (design §3): a silent
    /// unauthenticated connection also times out.
    pub fn new(stream: TcpStream, log: Log, authenticator: A, clock: C) -> SessionNode<A, C> {
        let (response_writer, response_reader) = FrameRing::with_capacity(RESPONSE_RING_CAPACITY_BYTES);
        let liveness = SessionLiveness::new(DEFAULT_SESSION_TIMEOUT, &clock);
        SessionNode {
            connection: ClientConnection::new(stream),
            log,
            state: State::default(),
            response_writer,
            response_reader,
            authenticator,
            idle: IdleStrategy::backoff(),
            clock,
            liveness,
            stall_budget: StalledAbortBudget::new(),
        }
    }

    /// Override the idle strategy (the ruler injects [`IdleStrategy::BusySpin`] to record the committed
    /// baseline — a parked node would inflate the round-trip tail; the product default stays
    /// [`IdleStrategy::backoff`]).
    pub fn with_idle(mut self, idle: IdleStrategy) -> SessionNode<A, C> {
        self.idle = idle;
        self
    }

    /// Override the session idle timeout (L3.1b design §6), re-seeding the liveness duty from the clock
    /// with the given `timeout`. The bench ruler injects a LARGE timeout so the liveness never fires
    /// during a recording; the D14 safe zero-config default ([`DEFAULT_SESSION_TIMEOUT`]) governs when
    /// this is not called.
    pub fn with_timeout(mut self, timeout: Duration) -> SessionNode<A, C> {
        self.liveness = SessionLiveness::new(timeout, &self.clock);
        self
    }

    /// Run the composed duty cycle until `stop` is set (Acquire) OR the connection fails closed (a
    /// protocol violation, an idle-timeout, or peer EOF). Each iteration polls ingress + apply + egress,
    /// advances the liveness duty (closing the connection on an idle-timeout), and idles by the work
    /// count. The APPLY path (`poll_apply`) reads no clock/RNG and is byte-for-byte UNCHANGED from
    /// L2/L3.1a (determinism, SPEC §1/§6); the clock is read ONLY by the liveness duty, on a bounded
    /// cadence, and its value never enters the log/response/state. Returns (dropping the stream, so the
    /// client observes EOF) once stop is observed or the connection is closed.
    pub fn run(&mut self, stop: &AtomicBool) {
        loop {
            // A standalone node is a configured SINGLE-member cluster: its quorum is its own append
            // position, so the apply bound is unchanged from L3.1a/L3.1b (design §2.2's degeneracy).
            let work = self.service_cycle(CommitBound::OwnAppend);
            if stop.load(Ordering::Acquire) {
                return;
            }
            if self.connection.is_closed() {
                return;
            }
            self.idle.idle(work);
        }
    }

    /// Run ONE iteration of the composed CLIENT duty cycle (ingress + apply + egress + the liveness duty)
    /// bounded by `commit`, returning the work count for the idle strategy — WITHOUT the stop/idle wait.
    /// This is the exact body [`run`](SessionNode::run) loops, factored out so the L4/L5
    /// [`crate::repl_node::LeaderNode`] composes the SAME client path byte-for-byte (design §D20: "the
    /// leader's client path is byte-for-byte the L3.1a/L3.1b code; the duty CYCLE gains the two
    /// replication polls, the PATH gains nothing"). At L5 the leader passes its MAJORITY-ACKED watermark
    /// instead of the single-member frontier — the VALUE of `limit` changes, not the code shape. The APPLY
    /// path (`poll_apply`) reads no clock/RNG and is byte-for-byte UNCHANGED from L2/L3.1a; the clock is
    /// read ONLY by the liveness duty, on a bounded cadence.
    pub(crate) fn service_cycle(&mut self, commit: CommitBound) -> usize {
        // Ingress is split out so its variant is the liveness ACTIVITY signal (design §5/§6): a valid
        // KEEPALIVE (off the measured path) refreshes the deadline from a FRESH clock read; a COMMAND /
        // CONNECT (the measured path) refreshes it from the CACHED value with NO clock read; and a
        // back-pressure ABORT — a validated frame this node is REFUSING, not a silent client — takes that
        // same cached refresh, so a commit stall can never evict the client it is throttling.
        let ingress = self.connection.ingress_poll(&mut self.log, &self.authenticator);
        // The apply frontier: a single-member cluster's quorum is its OWN append_position, read HERE —
        // after ingress — so a command appended this cycle applies this cycle (unchanged L2/L3.1a
        // behavior); a leader's is the majority-acked commit watermark its caller computed.
        let limit = match commit {
            CommitBound::OwnAppend => self.log.append_position(),
            CommitBound::Quorum(position) => position,
        };
        let apply = self.log.poll_apply(&mut self.state, &mut self.response_writer, limit);
        let work = ingress.work_count() + apply.work_count() + self.connection.egress_poll(&mut self.response_reader);
        // The bounded no-progress budget (FIND-4.6-5): a back-pressure ABORT keeps this connection's
        // deadline alive only while the pairing is not WEDGED. Apply progress — including a backlog
        // draining under a full log — resets it, so a client the node can still answer is never reclaimed
        // with responses owed to it; a node getting nowhere for MAX_STALLED_ABORT_CYCLES consecutive
        // cycles stops treating its own refusal as evidence and lets the deadline govern.
        let observed = self.stall_budget.observe(ingress, apply.work_count() > 0);
        // The cached-clock liveness duty: samples the real clock only on the CLOCK_REFRESH_CYCLES
        // cadence (busy or idle — the cadence both bounds a saturated stream's reads and advances the
        // cache during idle so an idle timeout is detected) PLUS one fresh read per valid keep-alive; a
        // COMMAND never reads the clock. It closes the connection on an idle-timeout — the LOCAL,
        // unlogged close decision.
        if self.liveness.on_cycle(observed, &self.clock) == LivenessAction::Timeout {
            self.connection.close();
        }
        work
    }

    /// The append cursor of this session's log — every byte its client's command stream has committed.
    ///
    /// PUBLIC for SYMMETRY with [`crate::repl_node::LeaderNode::append_position`], which has exposed
    /// exactly this quantity since L4.1b — and which now DELEGATES here rather than reaching through
    /// [`log`](SessionNode::log), so the two composition roots answer the same question through one
    /// implementation instead of two. It is an accessor over a plain `u64` — no clock, no allocation, no
    /// syscall, nothing on the measured path, and no change to the struct's layout.
    ///
    /// # Why exposing it is SAFE — the structural reason, not the stylistic one
    ///
    /// Symmetry says the two roots should MATCH; it does not say the quantity may be published. This does:
    ///
    ///  * **Nothing maps a log position into a client-visible frame.** The connection has exactly three
    ///    egress `enqueue` call sites — one in [`ClientConnection::egress_poll`] and two in its
    ///    `dispatch_connect` — carrying a client-supplied `seq`, a post-apply register value, and a session
    ///    id; never a `Position`. `Position` appears ZERO times in `session.rs`, the whole client wire
    ///    codec. So this cursor is not already leaking, and reading it here does not begin to.
    ///  * **NODE-AUTHORED, never PEER-CLAIMED.** ~~"OBSERVATION, never INPUT"~~ — **struck, because it was
    ///    contradicted by the very function it cited**: [`crate::repl_node::LeaderNode::recompute_commit`]
    ///    reads this accessor to build the quorum bag, so the cursor IS an input to the commit decision and
    ///    the bullet forbade what the code does. The distinction that actually holds is provenance, not
    ///    use: this value is **authored by this node** from its own single-writer log, so admitting it to
    ///    the commit rule adds no trust. A peer's
    ///    [`follower_durable`](crate::replication::FollowerLink::follower_durable) is a **claim**, and is
    ///    fail-closed-validated in `ack_poll` before it counts. What this accessor must never become:
    ///    (i) a value emitted across the client↔node or inter-node boundary, or (ii) a substitute for a
    ///    validated peer position in any decision — either would convert "what this node knows" into
    ///    "what someone else asserted".
    ///  * **Per-session BY CONSTRUCTION, today.** Each `SessionNode` OWNS its [`Log`] (moved in at
    ///    [`new`](SessionNode::new)), so the cursor describes one client's own command stream and no one
    ///    else's.
    ///
    /// ★ **L9 RE-DERIVATION TRIGGER.** ★ That last bullet is the load-bearing one and it is a property of
    /// TODAY's composition, not of this method. If L9 gives MANY sessions ONE shared log, this stops being
    /// self-describing and becomes a **cross-session volume side channel** — a client could infer how much
    /// traffic other clients are pushing. Re-derive this justification then; do not inherit it.
    ///
    /// It is also the observable that makes a CYCLE-EXACT oracle possible without a delivery race in its
    /// control flow: "has this node appended command `k` yet" is a NODE-SIDE fact, whereas every
    /// client-side answer to it has the socket in the way
    /// (`conclave-core/tests/l5_commit_read_order.rs`).
    pub fn append_position(&self) -> Position {
        self.log.append_position()
    }

    /// This node's current [`ClockEpoch`] — the cached clock reading and the count of samples that
    /// produced it (L5.1).
    ///
    /// The leader's per-link progress timeout ([`crate::repl_node::LeaderNode`]) evaluates its deadlines
    /// against THIS, rather than reading the clock itself, which is what keeps L5.1's cost at zero
    /// additional `clock_gettime`s on the duty cycle the REUSED `session-tcp-rt` / `session-tcp-repl-rt`
    /// curves priced. A plain field load — no clock, no syscall, no allocation.
    pub(crate) fn clock_epoch(&self) -> ClockEpoch {
        self.liveness.epoch()
    }

    /// The append-only log this session appends client commands to and applies from. The L4
    /// [`crate::repl_node::LeaderNode`] reads its [`committed_bytes`](Log::committed_bytes) to stream the
    /// SAME retained log to a follower with zero re-encode (SPEC §9 "the log IS the wire"); reading it is
    /// `&self` and cannot perturb the client apply cursor.
    pub(crate) fn log(&self) -> &Log {
        &self.log
    }

    /// Whether the client connection has failed closed (a protocol violation, an idle-timeout, or peer
    /// EOF) — the signal the [`run`](SessionNode::run) loop and the L4 leader composition exit on.
    pub(crate) fn is_closed(&self) -> bool {
        self.connection.is_closed()
    }
}
