//! The per-connection servicing duty (SPEC §12 rung L3.1a, §3/§5/§7) — the untrusted-socket boundary.
//!
//! A [`ClientConnection`] owns one connected, non-blocking [`TcpStream`] and drives the fail-closed
//! session protocol over it: the D15 handshake, correlated command ingress, and back-pressured
//! response egress. It is composed on ONE thread by [`crate::session_node::SessionNode`] as three
//! non-blocking `poll -> work_count` duties ([`ingress_poll`](ClientConnection::ingress_poll),
//! `crate::log::Log::poll_apply`, [`egress_poll`](ClientConnection::egress_poll)); it reads NO clock
//! (timeouts are L3.1b) and holds NO lock/CAS (single-writer `&mut`).
//!
//! # Fail-closed vs back-pressure (design §7)
//!
//! Two distinct error classes, both observable at the wire:
//!  * **Fail-closed-LOUD (⇒ close):** any malformed / unauthorized / out-of-order wire input — a bad
//!    frame `version`, an unknown `typ`, a non-zero header pad, a `len` above [`MAX_WIRE_FRAME`], a
//!    non-`CONNECT` first frame, a rejected credential, a wrong `session_id`, a non-monotonic `seq`, an
//!    undecodable command, or a second `CONNECT`. The connection is marked closed; the duty loop then
//!    exits and drops the stream, and the client observes EOF. No command applies on a closed connection.
//!  * **Back-pressure (⇒ ABORT/redeliver, NOT close):** a full in-flight FIFO, a full log, a full
//!    response ring, or a `WouldBlock` on read/write. The frame's bytes are NOT consumed and no state
//!    mutates, so it redelivers and applies EXACTLY ONCE once the pressure clears; the client's TCP
//!    window fills, propagating the back-pressure to the sender (Aeron `Action.ABORT`).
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
    SESSION_EVENT_FRAME_LEN, SESSION_RESPONSE_FRAME_LEN, TYP_SESSION_COMMAND, TYP_SESSION_CONNECT,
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

    /// Ingress duty (controlledPoll-shaped, AT MOST ONE frame per call — Aeron rations ingress):
    /// non-blocking read available bytes, then if a COMPLETE frame is buffered, decode + dispatch it
    /// (CONNECT → auth + reply; COMMAND → validate + append + push-seq). Returns `1` on a dispatched
    /// frame, `0` on `WouldBlock` / partial frame / back-pressure ABORT. A malformed frame marks the
    /// connection closed (fail-closed) and returns `0`.
    pub fn ingress_poll(&mut self, log: &mut Log, authenticator: &impl Authenticator) -> usize {
        if self.closed {
            return 0;
        }
        // Pull more bytes ONLY when we do not already hold a complete (or header-invalid) frame — so the
        // bounded receive buffer never grows past one frame beyond a drained tail (design §3/§5.5).
        if matches!(self.classify(), FrameStatus::NeedMore) {
            self.fill_recv();
            if self.closed {
                return 0;
            }
        }
        match self.classify() {
            FrameStatus::NeedMore => 0,
            FrameStatus::Invalid => {
                // Malformed header (bad len/version/pad, or len > MAX_WIRE_FRAME): fail-closed close
                // (design §5.4). The oversized-len case closes on the HEADER, never reading the payload.
                self.closed = true;
                0
            }
            FrameStatus::Ready { frame_len, typ } => self.dispatch(frame_len, typ, log, authenticator),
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
    fn dispatch(&mut self, frame_len: usize, typ: u8, log: &mut Log, authenticator: &impl Authenticator) -> usize {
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
    fn dispatch_connect(&mut self, frame_len: usize, typ: u8, authenticator: &impl Authenticator) -> usize {
        if typ != TYP_SESSION_CONNECT {
            // Non-CONNECT first frame (e.g. an unauthenticated COMMAND): close, no reply (design §5.4).
            self.closed = true;
            return 0;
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
                1
            }
            AuthOutcome::Rejected => {
                // Reply REJECTED (session_id 0), then close — fail-closed, admit nothing (D15/§7).
                self.enqueue(&session::encode_event(0, REASON_REJECTED));
                self.consume_front(frame_len);
                self.closed = true;
                0
            }
        }
    }

    /// Handle a frame on an AUTHENTICATED connection: only `SESSION_COMMAND` is accepted. A second
    /// `SESSION_CONNECT` closes (one session per connection). A command is validated fail-closed
    /// (session-id match, strictly-monotonic seq, decodable D6 command) then, subject to back-pressure,
    /// appended to the log with its `seq` pushed onto the pending FIFO.
    fn dispatch_command(&mut self, frame_len: usize, typ: u8, log: &mut Log) -> usize {
        if typ == TYP_SESSION_CONNECT {
            self.closed = true; // one session per connection — the hard cap of 1 (design §1/§5.5)
            return 0;
        }
        if typ != TYP_SESSION_COMMAND {
            self.closed = true; // unknown typ on an authenticated connection (design §5.4)
            return 0;
        }
        if frame_len != FRAME_HEADER_LEN + SESSION_COMMAND_PAYLOAD_LEN {
            self.closed = true; // a COMMAND payload must be EXACTLY the 32-byte record
            return 0;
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
            return 0;
        }
        if seq <= last_seq {
            self.closed = true; // non-monotonic seq (replay/reorder) — exactly-once foundation
            return 0;
        }
        if Command::decode(&command16).is_err() {
            self.closed = true; // undecodable command (D6 codec) — fail-closed before any append
            return 0;
        }

        // BACK-PRESSURE (ABORT/redeliver, NOT close, design §3/§7): a full in-flight FIFO or a full log
        // leaves the frame buffered and last_seq unchanged, so it redelivers and applies EXACTLY ONCE
        // once the pressure clears (the client's TCP window fills, propagating back-pressure).
        if self.pending.len() >= MAX_IN_FLIGHT {
            return 0;
        }
        if log.append(&command16).is_err() {
            return 0; // LogFull ⇒ ABORT/redeliver
        }

        // Committed: record the seq for correlation (NOT logged), advance last_seq, consume the frame.
        self.pending.push_back(seq);
        self.session.as_mut().expect("authenticated ⇒ session present").last_seq = seq;
        self.consume_front(frame_len);
        1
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
