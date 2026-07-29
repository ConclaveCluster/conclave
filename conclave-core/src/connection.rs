//! The per-connection servicing duty (SPEC §12 rung L3.1a, §3/§5/§7) — the untrusted-socket boundary.
//!
//! A [`ClientConnection`] owns one connected, non-blocking [`TcpStream`] and drives the fail-closed
//! session protocol over it: the D15 handshake, correlated command ingress, and back-pressured
//! response egress. It is composed on ONE thread by [`crate::session_node::SessionNode`] as three
//! non-blocking `poll -> work_count` duties ([`ingress_poll`](ClientConnection::ingress_poll),
//! `crate::log::Log::poll_apply`, [`egress_poll`](ClientConnection::egress_poll)); it reads NO clock
//! itself (the L3.1b idle-timeout is decided by the [`crate::liveness`] duty, which drives
//! [`close`](ClientConnection::close) here) and holds NO lock/CAS (single-writer `&mut`). L3.1b adds one
//! client→node typ, `SESSION_KEEPALIVE` — pure UNLOGGED liveness, validated + consumed with no reply.
//!
//! # Fail-closed vs back-pressure (design §7)
//!
//! Two distinct error classes, both observable at the wire:
//!  * **Fail-closed-LOUD (⇒ close):** any malformed / unauthorized / out-of-order wire input — a bad
//!    frame `version`, an unknown `typ`, a non-zero header pad, a `len` above [`MAX_WIRE_FRAME`], a
//!    non-`CONNECT` first frame (a `SESSION_KEEPALIVE` as the first frame is NOT a handshake bypass), a
//!    rejected credential, a wrong `session_id`, a non-monotonic `seq`, an undecodable command, a
//!    mis-sized / mismatched `SESSION_KEEPALIVE`, or a second `CONNECT`. The connection is marked closed;
//!    the duty loop then exits and drops the stream, and the client observes EOF. No command applies on a
//!    closed connection. (The L3.1b idle-timeout closes the same way, driven by [`crate::liveness`].)
//!  * **Back-pressure (⇒ ABORT/redeliver, NOT close):** a full in-flight FIFO, a full log, a full
//!    response ring, or a `WouldBlock` on read/write. The frame's bytes are NOT consumed and no state
//!    mutates, so it redelivers and applies EXACTLY ONCE once the pressure clears; the client's TCP
//!    window fills, propagating the back-pressure to the sender (Aeron `Action.ABORT`). An ingress ABORT
//!    is reported as [`IngressActivity::BackPressured`], NOT as `None`: the node is holding a complete,
//!    valid, authenticated frame it chose not to consume, which is positive evidence the client is
//!    ALIVE — see that variant for why collapsing the two is a liveness defect.
//!
//! # The five L2→L3 obligations, discharged here (design §5)
//!
//! 1. **max-frame bound** — [`classify`](ClientConnection::classify) rejects any `len` above
//!    [`MAX_WIRE_FRAME`] on the 8-byte HEADER, before reading/allocating the payload.
//! 2. **stale-byte hygiene** — every egress encode writes EXACTLY a fixed-size frame; the one
//!    variable-length payload (credentials) is edge-parsed from the receive buffer, never claimed into a
//!    ring, so no stale bytes leak.
//! 3. **`Claim`-`Drop`-abort** — discharged in [`crate::framing`]; L3.1a holds no fallible work across a
//!    response claim (the reused L2 apply path is infallible between claim and commit).
//! 4. **decode-halt-CLOSE (edge half)** — a malformed WIRE frame closes + is countable, never an
//!    eternal stall; the LOG-side poison-frame skip stays L4/L6 (the log producer is the trusted node).
//! 5. **cgroup-aware bounded sizing (bounding half)** — bounded [`MAX_WIRE_FRAME`] receive buffer + a
//!    bounded send buffer + a hard session cap of 1 + a bounded [`MAX_IN_FLIGHT`] FIFO. Sizes are named
//!    constants (auto-derivation from `memory.max` is L10).

use std::collections::VecDeque;
use std::io::{ErrorKind, Read, Write};
use std::net::TcpStream;

use crate::command::{Command, RESPONSE_LEN};
use crate::frame::{self, FRAME_HEADER_LEN, FRAME_VERSION};
use crate::framing::{DecodeError, FrameReader};
use crate::log::Log;
use crate::session::{
    self, AuthOutcome, Authenticator, MAX_WIRE_FRAME, REASON_OPEN, REASON_REJECTED, SESSION_COMMAND_PAYLOAD_LEN,
    SESSION_EVENT_FRAME_LEN, SESSION_KEEPALIVE_PAYLOAD_LEN, SESSION_RESPONSE_FRAME_LEN, TYP_SESSION_COMMAND,
    TYP_SESSION_CONNECT, TYP_SESSION_KEEPALIVE,
};

/// The node-local session id assigned to the (single) session on a connection — a plain monotonic
/// counter starting HERE, NOT an RNG/clock (determinism, design §6): two fresh nodes fed identical
/// inputs assign the SAME first id. At L3.1a a connection hosts exactly one session, so the counter
/// assigns once; keeping it a counter (not a bare constant) readies multi-session fan-out at L4/L9
/// with no RNG. `0` is the `REASON_REJECTED` sentinel, so a real id starts at 1.
const FIRST_SESSION_ID: u64 = 1;

/// The maximum number of commands appended-but-not-yet-responded (the in-flight cap, design §5.5). A
/// named constant (never auto-derived; cgroup auto-sizing is L10). Bounds the pending-seq FIFO; with
/// the response ring sized to hold this many responses ([`crate::session_node`]), it is the sole
/// steady-state ingress back-pressure knob — a full FIFO ABORTs the next command (redeliver), never
/// drops or closes.
pub(crate) const MAX_IN_FLIGHT: usize = 256;

/// What the ingress duty ([`ClientConnection::ingress_poll`]) observed of its client this cycle — the
/// liveness ACTIVITY signal the [`crate::liveness::SessionLiveness`] duty consumes (L3.1b design §5/§6).
/// It distinguishes a KEEPALIVE (a valid keep-alive keeping a silent session alive — OFF the measured
/// command path; the `session-tcp-rt` probe sends none) from a COMMAND / CONNECT (the MEASURED command
/// path) so the liveness duty can read the clock FRESH for a keep-alive yet refresh a command's deadline
/// from the CACHED value with NO clock read — no per-command syscall on the measured path (SPEC §5
/// forbidden-pattern-2/6), so the reused `session-tcp-rt` baseline stays honest. Its
/// [`work_count`](IngressActivity::work_count) feeds the idle strategy exactly as the L3.1a `usize`
/// return did (mirrors [`crate::log::ApplyPoll`]).
///
/// [`BackPressured`](IngressActivity::BackPressured) is the fourth state, and it is a state and not an
/// absence: "we chose not to consume this client's frame" is a different FACT from "nothing arrived from
/// this client", and collapsing the two at the liveness boundary makes the node read its OWN inability
/// to progress as its CLIENT's silence.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum IngressActivity {
    /// Nothing was heard from the client this cycle: a `WouldBlock`, a partial frame, or a fail-closed
    /// close. No liveness activity and no work.
    None,
    /// A `SESSION_COMMAND` was appended, or a `SESSION_CONNECT` authenticated — the MEASURED command
    /// path. The liveness duty refreshes the deadline from the CACHED clock (NO clock read).
    Command,
    /// A valid `SESSION_KEEPALIVE` was consumed — pure unlogged liveness, OFF the measured command path.
    /// The liveness duty refreshes the deadline from a FRESH clock read (never measured, never flakes).
    Keepalive,
    /// A COMPLETE, well-formed, session-bound, seq-validated, decodable `SESSION_COMMAND` from an
    /// AUTHENTICATED session was deliberately NOT consumed, because the node cannot accept it yet (a full
    /// in-flight FIFO or a full log — the back-pressure ABORT/redeliver path). No work was done, nothing
    /// was dispatched and no state mutated, so this is not a `Command` — but it IS direct, positive
    /// evidence that the client is alive, so the liveness duty refreshes the deadline from the CACHED
    /// clock exactly as a [`Command`](IngressActivity::Command) does (NO clock read).
    ///
    /// This exists because reporting an ABORT as [`None`](IngressActivity::None) is a LIVENESS DEFECT,
    /// not a cosmetic one: under an L5 commit stall the pending FIFO never drains, so ingress ABORTs
    /// every cycle on the SAME buffered frame, and the ingress duty refills its receive buffer only when
    /// it does NOT already hold a complete frame — so the client's own keep-alives queue behind that
    /// pinned frame and are never read either. A leader whose majority is away for longer than the
    /// session timeout would therefore evict the very client it is back-pressuring, having last heard
    /// from it microseconds ago (the SPEC v1.17 stale-anchor defect class re-entering through a peer).
    ///
    /// It admits nothing a squatter can produce: reaching this point requires a COMPLETE frame that has
    /// already passed the header, length, session-binding, monotonic-`seq` and command-decode checks on
    /// an AUTHENTICATED connection. A silent session, a silent pre-auth squatter and a squatter dribbling
    /// an incomplete frame all still yield [`None`](IngressActivity::None) and still time out.
    ///
    /// ★ WHAT THIS CHANGES, AND WHAT RECLAIMS IT. Four claims that stood here were REFUTED BY MEASUREMENT
    /// INSIDE THIS SLICE; they are struck in place rather than deleted, because a rationale that was
    /// plausible and wrong is exactly what the next reader needs to see marked (rule 1). ★
    ///
    /// ~~The ONE case this changes: a client that sends MORE than the in-flight window and then stops BOTH
    /// sending and reading.~~ **REFUTED — that describes ONE of the two ABORT sites, and it is not one
    /// case.** The `LogFull` site is reached by a client that DRAINED EVERY RESPONSE and never exceeded
    /// the window (`l5_bend_not_break::a_client_that_hangs_up_while_a_full_log_pins_its_frame_is_reclaimed`
    /// runs an honest, acking majority and fills the log LONG before the in-flight cap). The second shape
    /// is not the client's doing at all: it is PEER-caused — a follower that JOINs and never acks, with the
    /// client simply disconnecting, which is D17's own headline scenario.
    ///
    /// ~~Its blast radius is bounded BY CONSTRUCTION at this rung — the only thing the wedged client holds
    /// is its own.~~ **REFUTED, and BACKWARDS.** One connection per node and NO accept loop mean a wedge
    /// holds the ENTIRE NODE, which then serves nobody: `run` returns only on `is_closed`, so the process
    /// never exits, a supervisor never restarts it, and it burns a core under `--idle spin`. DEBT-26 has
    /// the positive control — healthy peer: the duty loop returns in ~500 ns; wedged: still running
    /// seconds later.
    ///
    /// ~~Before this variant existed the idle timeout reclaimed such a connection; now it does not.~~
    /// **SUPERSEDED by this slice's own fix.** Two mechanisms reclaim it now, and a maintainer who
    /// believes the struck sentence will read both as guarding nothing:
    ///  * this cycle takes an EOF-detecting `read` on the ABORT path
    ///    ([`ClientConnection::ingress_poll`]) whenever the receive buffer has free tail, so a peer's FIN
    ///    is observable again — with the residual named there: once the client has filled all
    ///    [`MAX_WIRE_FRAME`] bytes there is no free tail and the read no-ops;
    ///  * and that residual is why [`crate::liveness::StalledAbortBudget`] exists — past
    ///    [`crate::liveness::MAX_STALLED_ABORT_CYCLES`] consecutive no-progress cycles `observe` reports
    ///    [`None`](IngressActivity::None), `crate::session_node::SessionNode::service_cycle` feeds THAT to
    ///    the liveness duty, no anchor refresh happens, and the deadline closes the connection.
    ///
    /// **Delete either mechanism and the round-2/3 BLOCKER returns.** Both are registry-guarded.
    ///
    /// ~~A progress timeout becomes load-bearing when a node hosts many sessions (L9).~~ **RE-SCOPED: the
    /// hazard is LIVE AT L5.0 WITH ONE SESSION** and was partly landed here (the budget above); the
    /// original framing sent the obligation to the wrong rung. DEBT-26 carries it. What genuinely remains
    /// L9 is a PER-SESSION progress timeout across MANY sessions.
    ///
    /// What is unchanged is the trade itself, and it is still the honest side of it: the alternative is
    /// evicting clients that are demonstrably alive, which is the defect this variant exists to fix, and
    /// "not draining your responses" is a PROGRESS failure rather than a LIVENESS one.
    BackPressured,
}

impl IngressActivity {
    /// The work this ingress poll did (0 or 1), for the duty loop's idle strategy: `1` when a client
    /// frame was dispatched ([`Command`](IngressActivity::Command) or
    /// [`Keepalive`](IngressActivity::Keepalive)), `0` for [`None`](IngressActivity::None) and for
    /// [`BackPressured`](IngressActivity::BackPressured) — the same 0/1 the L3.1a `ingress_poll`
    /// returned, and deliberately unchanged by the back-pressure signal: an ABORT consumed nothing and
    /// mutated nothing, so counting it as work would keep the duty loop off its D13 idle strategy for
    /// the whole of a stall and spend a core on a node that has nothing to do.
    pub fn work_count(&self) -> usize {
        matches!(self, IngressActivity::Command | IngressActivity::Keepalive) as usize
    }
}

/// The established session state on an authenticated connection (design §3).
struct Session {
    /// The node-assigned session id (echoed in every `SESSION_EVENT`; a command must carry it).
    session_id: u64,
    /// The highest accepted command `seq`; a new command's `seq` must be STRICTLY greater (the
    /// exactly-once foundation). Advanced only when a command is actually appended (never on ABORT).
    last_seq: u64,
}

/// The classification of the frame (if any) currently at the FRONT of the receive buffer.
enum FrameStatus {
    /// Not enough bytes buffered yet for a complete, ready-to-dispatch frame — read more.
    NeedMore,
    /// The 8-byte header is malformed (bad `len`/version/pad, or `len > MAX_WIRE_FRAME`) — close.
    Invalid,
    /// A complete frame is buffered and ready to dispatch.
    Ready {
        /// The exact total frame length (header + payload), `<= MAX_WIRE_FRAME`.
        frame_len: usize,
        /// The frame's `typ` byte.
        typ: u8,
    },
}

/// The per-connection servicing state (design §3): the non-blocking stream, a bounded receive buffer
/// (at most one frame beyond a drained tail), a bounded send buffer (an un-flushed egress tail), the
/// session state, the node-local session-id counter, and the bounded pending-seq FIFO. Single-writer
/// `&mut` throughout — no lock/CAS, zero steady-state heap allocation.
pub struct ClientConnection {
    /// The connected client stream (non-blocking — set at construction).
    stream: TcpStream,
    /// A fixed-length ([`MAX_WIRE_FRAME`]) byte arena; `recv_buf[0..recv_len]` is the buffered prefix.
    recv_buf: Vec<u8>,
    /// Number of valid buffered bytes at the front of `recv_buf`.
    recv_len: usize,
    /// The egress buffer: queued `SESSION_EVENT` / `SESSION_RESPONSE` frame bytes, written from
    /// `send_start`. Cleared (reused, no realloc) once fully flushed.
    send_buf: Vec<u8>,
    /// The first un-written byte in `send_buf` (the flush cursor).
    send_start: usize,
    /// The established session, or `None` until a `SESSION_CONNECT` authenticates.
    session: Option<Session>,
    /// The next session id to assign — a node-local monotonic counter (design §6).
    next_session_id: u64,
    /// Oldest-first `seq`s of commands appended but not yet responded (correlation state, NOT logged —
    /// SPEC §9). Pre-sized to [`MAX_IN_FLIGHT`]; egress pairs each drained response with the front.
    pending: VecDeque<u64>,
    /// Set once the connection has failed closed or the peer is gone; the duty loop then exits.
    closed: bool,
}

impl ClientConnection {
    /// Wrap a connected client stream, setting it NON-BLOCKING (design §3 — the duties never block; the
    /// D13 idle strategy owns the wait) and `TCP_NODELAY` (Nagle OFF — the safe low-latency PRODUCT
    /// default). Nagle-off is the get-out-the-way / D14 safe-zero-config choice for this small-frame
    /// request/response latency runtime: with Nagle ON, Nagle + delayed-ACK stalls a small-frame
    /// round-trip by up to ~40 ms — a tail the NODELAY-set loopback floor cannot reveal, so the runtime
    /// must default it safely rather than inherit it from a future accept-side listener. The receive
    /// buffer is pre-allocated to [`MAX_WIRE_FRAME`] and the pending FIFO to [`MAX_IN_FLIGHT`] (zero
    /// steady-state alloc).
    ///
    /// # Panics
    /// Panics if the stream cannot be put in non-blocking mode or accept `TCP_NODELAY` (construction
    /// preconditions — for a freshly accepted/connected loopback stream neither fails), analogous to the
    /// ring/log constructors' documented preconditions.
    pub fn new(stream: TcpStream) -> ClientConnection {
        stream
            .set_nonblocking(true)
            .expect("the session stream must accept non-blocking mode");
        stream
            .set_nodelay(true)
            .expect("the session stream must accept TCP_NODELAY (the safe low-latency product default)");
        ClientConnection {
            stream,
            recv_buf: vec![0u8; MAX_WIRE_FRAME],
            recv_len: 0,
            send_buf: Vec::with_capacity(SESSION_EVENT_FRAME_LEN.max(SESSION_RESPONSE_FRAME_LEN)),
            send_start: 0,
            session: None,
            next_session_id: FIRST_SESSION_ID,
            pending: VecDeque::with_capacity(MAX_IN_FLIGHT),
            closed: false,
        }
    }

    /// Whether the connection has failed closed (a protocol violation) or the peer is gone (EOF/error).
    /// The duty loop returns once this is true, dropping the stream so the client observes EOF.
    pub fn is_closed(&self) -> bool {
        self.closed
    }

    /// Mark the connection closed from the liveness duty (L3.1b design §3): an idle-timeout is a LOCAL
    /// close decision (unlogged at L3.1b). The duty loop then returns and drops the stream, so the client
    /// observes EOF — the SAME fail-closed observable as a protocol violation. Mirrors the internal
    /// fail-closed marks; idempotent.
    pub(crate) fn close(&mut self) {
        self.closed = true;
    }

    /// Ingress duty (controlledPoll-shaped, AT MOST ONE frame per call — Aeron rations ingress):
    /// non-blocking read available bytes, then if a COMPLETE frame is buffered, decode + dispatch it
    /// (CONNECT → auth + reply; COMMAND → validate + append + push-seq; KEEPALIVE → validate + consume).
    /// Returns the [`IngressActivity`] the duty loop threads to the liveness duty (design §5/§6): a valid
    /// KEEPALIVE ⇒ [`IngressActivity::Keepalive`]; a COMMAND / CONNECT dispatch ⇒
    /// [`IngressActivity::Command`]; a fully validated COMMAND left buffered by back-pressure ⇒
    /// [`IngressActivity::BackPressured`]; no frame (`WouldBlock` / partial) or any fail-closed close ⇒
    /// [`IngressActivity::None`]. A malformed frame marks the connection closed (fail-closed) and returns
    /// [`IngressActivity::None`].
    ///
    /// A cycle that ABORTs takes its own `read()` before returning, so that refusing a frame never blinds
    /// the node to its peer's EOF — see the comment on that branch for why the alternative is an immortal
    /// connection rather than a merely delayed one.
    pub fn ingress_poll(&mut self, log: &mut Log, authenticator: &impl Authenticator) -> IngressActivity {
        if self.closed {
            return IngressActivity::None;
        }
        // Pull more bytes when we do not already hold a complete (or header-invalid) frame. The ABORT
        // branch below reads too, so this is no longer the ONLY refill and the old wording — "the buffer
        // never grows past one frame beyond a drained tail" — no longer describes the mechanism. The
        // BOUND is unchanged and is what design §3/§5.5 actually needs: `fill_recv` reads into the free
        // tail of a FIXED `MAX_WIRE_FRAME` buffer and returns immediately when there is none, so the
        // buffer is capped at `MAX_WIRE_FRAME` by construction however many callers there are.
        if matches!(self.classify(), FrameStatus::NeedMore) {
            self.fill_recv();
            if self.closed {
                return IngressActivity::None;
            }
        }
        match self.classify() {
            FrameStatus::NeedMore => IngressActivity::None,
            FrameStatus::Invalid => {
                // Malformed header (bad len/version/pad, or len > MAX_WIRE_FRAME): fail-closed close
                // (design §5.4). The oversized-len case closes on the HEADER, never reading the payload.
                self.closed = true;
                IngressActivity::None
            }
            FrameStatus::Ready { frame_len, typ } => {
                let activity = self.dispatch(frame_len, typ, log, authenticator);
                if activity == IngressActivity::BackPressured {
                    // ★ AN ACTIVITY SIGNAL IS ONLY AS GOOD AS THE SYSCALL THAT WOULD HAVE CONTRADICTED IT. ★
                    //
                    // We are REFUSING this frame, so we consumed nothing, and the branch above therefore
                    // took no `read()` this cycle. Under a commit stall we also produce no response, so
                    // `flush_send` has nothing to write and takes no `write()` either. With neither
                    // syscall running, the peer's FIN/RST is PHYSICALLY UNOBSERVABLE — and an ABORT that
                    // reports "the client is alive" while nothing could ever contradict it is an
                    // unfalsifiable signal, which is how the fix for the round-1 eviction turned a
                    // hung-up client into an immortal zombie (a duty loop that never returns, a process a
                    // supervisor never restarts, a core burnt under `--idle spin`).
                    //
                    // So the refusal PAYS FOR ITSELF: it takes the read the rest of the cycle no longer
                    // does. `fill_recv` self-bounds on the fixed `MAX_WIRE_FRAME` buffer, so this cannot
                    // grow memory, and it is placed on the ABORT path rather than on every cycle with a
                    // free tail so that it adds a syscall ONLY where the cycle was making no progress
                    // anyway — no measured path gains one (the `session-tcp-rt` and `session-tcp-repl-rt`
                    // regimes are 1-in-flight ping-pongs that never pin a frame across a cycle).
                    //
                    // RESIDUAL, stated because it is what makes the no-progress budget non-optional: once
                    // the client has filled all `MAX_WIRE_FRAME` bytes (≈ 6.6 command frames), there is no
                    // free tail, `fill_recv` returns immediately, and EOF is unobservable again.
                    self.fill_recv();
                    if self.closed {
                        return IngressActivity::None;
                    }
                }
                activity
            }
        }
    }

    /// Egress duty (AT MOST ONE response per call): flush any un-written egress tail, then — only once
    /// the send buffer is fully drained — drain one value from the response ring, pair it with the
    /// oldest pending `seq`, encode `SESSION_RESPONSE{seq, value}`, and non-blocking `write` as much as
    /// the socket accepts. On `WouldBlock` the un-written tail is retained (the response ring then fills
    /// ⇒ apply ABORTs ⇒ full back-pressure). Returns `1` only when a response was framed this call.
    pub fn egress_poll(&mut self, response_reader: &mut FrameReader) -> usize {
        // 1. Flush any un-written egress tail (a queued event, or a partly-written response frame).
        self.flush_send();
        if self.closed {
            return 0;
        }
        // 2. Frame a NEW response only once the send buffer is fully drained (bounded send buffer — at
        //    most one message in flight, design §3/§5.5).
        if self.send_start < self.send_buf.len() {
            return 0;
        }
        // 3. Drain AT MOST ONE response value from the reused L2 response ring.
        let mut value: Option<u64> = None;
        response_reader
            .poll(|_version, _typ, payload| decode_response_value(payload).map(|drained| value = Some(drained)));
        let Some(value) = value else {
            return 0;
        };
        // Pair it with the OLDEST pending seq (append order == apply order == response order == FIFO order).
        let Some(seq) = self.pending.pop_front() else {
            // A response with no pending seq is an accounting bug — fail-closed rather than mis-correlate.
            self.closed = true;
            return 0;
        };
        self.enqueue(&session::encode_response(seq, value));
        self.flush_send();
        1
    }

    /// Classify the frame (if any) at the FRONT of the receive buffer, validating the 8-byte header
    /// fail-closed (design §5.1/§5.4). The max-frame bound + version + require-zero pad are all decided
    /// from the header, so an oversized/garbage header is `Invalid` (close) the moment 8 bytes arrive —
    /// never waiting for the (possibly never-sent) payload.
    fn classify(&self) -> FrameStatus {
        if self.recv_len < FRAME_HEADER_LEN {
            return FrameStatus::NeedMore;
        }
        let header = &self.recv_buf[..FRAME_HEADER_LEN];
        let declared = frame::read_len(header);
        if declared < FRAME_HEADER_LEN as i32 {
            return FrameStatus::Invalid; // a len below a bare header can never be a valid frame
        }
        let frame_len = declared as usize;
        if frame_len > MAX_WIRE_FRAME {
            return FrameStatus::Invalid; // max-frame bound (design §5.1) — before reading the payload
        }
        if frame::read_version(header) != FRAME_VERSION {
            return FrameStatus::Invalid; // fail-closed on an unknown wire version
        }
        if header[6] != 0 || header[7] != 0 {
            return FrameStatus::Invalid; // require-zero header pad (the canonical wire, design §1)
        }
        if self.recv_len < frame_len {
            return FrameStatus::NeedMore; // header valid, payload still arriving
        }
        FrameStatus::Ready {
            frame_len,
            typ: frame::read_typ(header),
        }
    }

    /// Dispatch a complete, header-valid frame by the connection's auth state.
    fn dispatch(
        &mut self,
        frame_len: usize,
        typ: u8,
        log: &mut Log,
        authenticator: &impl Authenticator,
    ) -> IngressActivity {
        if self.session.is_none() {
            self.dispatch_connect(frame_len, typ, authenticator)
        } else {
            self.dispatch_command(frame_len, typ, log)
        }
    }

    /// Handle a frame on an UNAUTHENTICATED connection: the ONLY accepted typ is `SESSION_CONNECT`
    /// (design §1). Any other first frame closes with no reply. A `CONNECT` is authenticated
    /// fail-closed: an accepted credential OPENs a session (assigning a monotonic id) and replies
    /// `REASON_OPEN`; a rejected credential replies `REASON_REJECTED` then closes (admits nothing).
    fn dispatch_connect(&mut self, frame_len: usize, typ: u8, authenticator: &impl Authenticator) -> IngressActivity {
        if typ != TYP_SESSION_CONNECT {
            // Non-CONNECT first frame (e.g. an unauthenticated COMMAND): close, no reply (design §5.4).
            self.closed = true;
            return IngressActivity::None;
        }
        let outcome = authenticator.authenticate(&self.recv_buf[FRAME_HEADER_LEN..frame_len]);
        match outcome {
            AuthOutcome::Authenticated => {
                let session_id = self.next_session_id;
                self.next_session_id = self.next_session_id.wrapping_add(1);
                self.session = Some(Session {
                    session_id,
                    last_seq: 0,
                });
                self.enqueue(&session::encode_event(session_id, REASON_OPEN));
                self.consume_front(frame_len);
                // A successful handshake is client activity on the MEASURED path (a cached-clock deadline
                // refresh, NO clock read).
                IngressActivity::Command
            }
            AuthOutcome::Rejected => {
                // Reply REJECTED (session_id 0), then close — fail-closed, admit nothing (D15/§7).
                self.enqueue(&session::encode_event(0, REASON_REJECTED));
                self.consume_front(frame_len);
                self.closed = true;
                IngressActivity::None
            }
        }
    }

    /// Handle a frame on an AUTHENTICATED connection, COMMAND-FIRST (L3.1b design §3): the measured hot
    /// path is a SINGLE `typ == TYP_SESSION_COMMAND` compare — a hair FEWER than L3.1a's two-comparison
    /// guard, never more. A `SESSION_COMMAND` is validated + appended ([`dispatch_command_frame`]); a
    /// `SESSION_KEEPALIVE` is validated + consumed as pure UNLOGGED liveness ([`dispatch_keepalive`]); any
    /// other typ (a second `SESSION_CONNECT` — one session per connection — or an unknown typ) fails
    /// closed (design §1/§5.4/§5.5).
    fn dispatch_command(&mut self, frame_len: usize, typ: u8, log: &mut Log) -> IngressActivity {
        if typ == TYP_SESSION_COMMAND {
            self.dispatch_command_frame(frame_len, log)
        } else if typ == TYP_SESSION_KEEPALIVE {
            self.dispatch_keepalive(frame_len)
        } else {
            self.closed = true; // a second SESSION_CONNECT or an unknown typ ⇒ close (design §5.4/§5.5)
            IngressActivity::None
        }
    }

    /// Validate + consume a `SESSION_KEEPALIVE` on an authenticated connection (L3.1b design §3): the
    /// payload must be EXACTLY the 8-byte assigned `session_id`. A wrong length or a mismatched id fails
    /// closed (close ⇒ [`IngressActivity::None`]). A valid keep-alive is consumed as pure liveness — NO
    /// log append, NO response, NO `seq` change (unlogged, SPEC §9) — and returns
    /// [`IngressActivity::Keepalive`], the OFF-the-measured-path activity the liveness duty refreshes its
    /// deadline from with a FRESH clock read ([`crate::session_node`]).
    fn dispatch_keepalive(&mut self, frame_len: usize) -> IngressActivity {
        if frame_len != FRAME_HEADER_LEN + SESSION_KEEPALIVE_PAYLOAD_LEN {
            self.closed = true; // a KEEPALIVE payload must be EXACTLY the 8-byte session_id (design §3)
            return IngressActivity::None;
        }
        let payload = &self.recv_buf[FRAME_HEADER_LEN..frame_len];
        let session_id = u64::from_le_bytes(payload[0..8].try_into().expect("8-byte session_id"));
        let assigned_id = self
            .session
            .as_ref()
            .expect("authenticated ⇒ session present")
            .session_id;
        if session_id != assigned_id {
            self.closed = true; // wrong session id — session binding enforced on the keep-alive path too
            return IngressActivity::None;
        }
        // Consume the frame (stale-byte hygiene: a fixed 8-byte payload, edge-parsed, never claimed into
        // a ring — the L3.1a obligation-2 property holds). Unlogged: no append, no response, no seq change.
        self.consume_front(frame_len);
        IngressActivity::Keepalive
    }

    /// Validate + append a `SESSION_COMMAND` on an authenticated connection (the L3.1a command path,
    /// UNCHANGED): fail-closed on a wrong length / session-id / non-monotonic seq / undecodable command,
    /// then — subject to back-pressure (ABORT/redeliver, NOT close) — append to the log with its `seq`
    /// pushed onto the pending FIFO.
    fn dispatch_command_frame(&mut self, frame_len: usize, log: &mut Log) -> IngressActivity {
        if frame_len != FRAME_HEADER_LEN + SESSION_COMMAND_PAYLOAD_LEN {
            self.closed = true; // a COMMAND payload must be EXACTLY the 32-byte record
            return IngressActivity::None;
        }

        // Extract the fixed fields (owned) so the receive-buffer borrow ends before any mutation.
        let payload = &self.recv_buf[FRAME_HEADER_LEN..frame_len];
        let session_id = u64::from_le_bytes(payload[0..8].try_into().expect("8-byte session_id"));
        let seq = u64::from_le_bytes(payload[8..16].try_into().expect("8-byte seq"));
        let mut command16 = [0u8; 16];
        command16.copy_from_slice(&payload[16..32]);

        let (assigned_id, last_seq) = {
            let session = self.session.as_ref().expect("authenticated ⇒ session present");
            (session.session_id, session.last_seq)
        };
        if session_id != assigned_id {
            self.closed = true; // wrong session id — session binding (design §1 step 3)
            return IngressActivity::None;
        }
        if seq <= last_seq {
            self.closed = true; // non-monotonic seq (replay/reorder) — exactly-once foundation
            return IngressActivity::None;
        }
        if Command::decode(&command16).is_err() {
            self.closed = true; // undecodable command (D6 codec) — fail-closed before any append
            return IngressActivity::None;
        }

        // BACK-PRESSURE (ABORT/redeliver, NOT close, design §3/§7): a full in-flight FIFO or a full log
        // leaves the frame buffered and last_seq unchanged, so it redelivers and applies EXACTLY ONCE
        // once the pressure clears (the client's TCP window fills, propagating back-pressure).
        //
        // Both ABORTs report BackPressured, never None: every validation above has passed, so we are
        // holding a complete, well-formed, authenticated frame FROM THIS CLIENT that we are refusing for
        // OUR OWN reasons. That is evidence of the client's liveness, and the liveness duty must not read
        // it as silence (see IngressActivity::BackPressured).
        if self.pending.len() >= MAX_IN_FLIGHT {
            return IngressActivity::BackPressured;
        }
        if log.append(&command16).is_err() {
            return IngressActivity::BackPressured; // LogFull ⇒ ABORT/redeliver
        }

        // Committed: record the seq for correlation (NOT logged), advance last_seq, consume the frame.
        self.pending.push_back(seq);
        self.session.as_mut().expect("authenticated ⇒ session present").last_seq = seq;
        self.consume_front(frame_len);
        // A committed command is client activity on the MEASURED path (a cached-clock deadline refresh,
        // NO clock read — what keeps the reused session-tcp-rt baseline honest).
        IngressActivity::Command
    }

    /// Non-blocking read of available bytes into the free tail of the receive buffer. EOF (`Ok(0)`) or a
    /// socket error marks the connection closed; `WouldBlock` is a no-op (no data yet). Bounded by the
    /// fixed buffer length, so the read never grows the buffer.
    fn fill_recv(&mut self) {
        if self.recv_len >= self.recv_buf.len() {
            return; // buffer full — classify already decided the front frame is complete or oversized
        }
        match self.stream.read(&mut self.recv_buf[self.recv_len..]) {
            Ok(0) => self.closed = true, // EOF: the client closed the connection
            Ok(read) => self.recv_len += read,
            Err(ref error) if error.kind() == ErrorKind::WouldBlock => {} // no data available now
            Err(_) => self.closed = true,                                 // connection error
        }
    }

    /// Consume the front `frame_len` bytes of the receive buffer (a dispatched frame), shifting any
    /// remaining bytes to the front (a memmove, no alloc). Only called after a frame is fully handled.
    fn consume_front(&mut self, frame_len: usize) {
        let remaining = self.recv_len - frame_len;
        if remaining > 0 {
            self.recv_buf.copy_within(frame_len..self.recv_len, 0);
        }
        self.recv_len = remaining;
    }

    /// Append egress frame bytes to the send buffer's tail. Callers only enqueue when the buffer is
    /// fully drained (an event at handshake, a response only after a drained flush), so the buffer holds
    /// at most one message and its capacity is reused across the connection (zero steady-state alloc).
    fn enqueue(&mut self, bytes: &[u8]) {
        self.send_buf.extend_from_slice(bytes);
    }

    /// Flush the un-written egress tail as far as the socket accepts (non-blocking). `WouldBlock`
    /// retains the tail (back-pressure); `Ok(0)` or an error marks the connection closed. Once fully
    /// drained the buffer is cleared (reused, no realloc).
    fn flush_send(&mut self) {
        while self.send_start < self.send_buf.len() {
            match self.stream.write(&self.send_buf[self.send_start..]) {
                Ok(0) => {
                    self.closed = true; // the socket will accept no more — the peer is gone
                    return;
                }
                Ok(written) => self.send_start += written,
                Err(ref error) if error.kind() == ErrorKind::WouldBlock => return, // retain the tail
                Err(_) => {
                    self.closed = true;
                    return;
                }
            }
        }
        // Fully drained — reset so the next enqueue starts at the front (reused capacity).
        self.send_buf.clear();
        self.send_start = 0;
    }
}

/// Decode an 8-byte little-endian `u64` response value (the post-apply register) from a response-ring
/// DATA-frame payload, or a fail-closed [`DecodeError`] if it is not exactly [`RESPONSE_LEN`] bytes
/// (the ring `poll` already validated the frame `version`/`typ`).
fn decode_response_value(payload: &[u8]) -> Result<u64, DecodeError> {
    let bytes: [u8; RESPONSE_LEN] = payload
        .try_into()
        .map_err(|_| DecodeError::new("session response ring payload is not the 8-byte register value"))?;
    Ok(u64::from_le_bytes(bytes))
}
