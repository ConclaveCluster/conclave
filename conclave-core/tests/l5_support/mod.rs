//! Shared harness for the L5.0 quorum-commit behavioral suite (SPEC §12 rung L5; `deploy/l5/L5-LAYER-DESIGN.md`).
//!
//! Every proof in this suite drives the REAL `conclave_core` composition roots
//! ([`conclave_core::repl_node::LeaderNode`], [`conclave_core::replication::FollowerLink`]) over REAL
//! loopback `TcpStream`s — the same socket surface the bench `conclave-node` / `conclave-follower`
//! children instantiate — and asserts ONLY on what an outside observer sees:
//!
//!  * the `SESSION_RESPONSE` frames the client receives on the wire (and, decisively, the ones it does
//!    NOT receive), in order, with their post-apply register values;
//!  * the leader's `append_position()` (a public getter, so "the command reached the LOG" and "the
//!    command was APPLIED" are two different observations the tests can separate);
//!  * whether a follower link fails CLOSED;
//!  * a follower's serialized register file (byte-identity, the §9 cross-node spine).
//!
//! No node internal is inspected — the prime directive. The tests play the FOLLOWER by hand
//! ([`ScriptedFollower`]) so they can emit acks a real, honest `FollowerNode` would never emit (a
//! mid-frame position, a rewind, a forged term) and — for the commit gate — so they can WITHHOLD an ack
//! at a chosen frontier, which is the one thing a cooperating follower can never be made to do on cue.
//!
//! # This module deliberately touches NO new L5 surface
//!
//! Everything here compiles against the SHIPPED tree (the L4.1b tip). That is load-bearing: it lets the
//! files that carry the RED-before-implementation existence proofs — `l5_commit_gate.rs`,
//! `l5_ack_contract.rs`, `l5_bend_not_break.rs` — compile TODAY and fail on an ASSERTION rather than on
//! a missing symbol. A test that fails to compile proves nothing about behavior; a test that compiles
//! and reports *"the client received 8 responses while the follower had acked 0 frames"* is an
//! existence proof that the commit gate is not merely a re-description of L4 behavior.
//!
//! The files that DO need the new L5 surface (`l5_quorum_position.rs`, `l5_three_node_quorum.rs`,
//! `l5_watermark_monotonicity.rs`) name it in their own headers; the authoritative statement of the
//! required surface is the header of `l5_three_node_quorum.rs`.
//!
//! # Timing discipline
//!
//! NO fixed `sleep` is used as synchronization anywhere in this suite. Every wait is either a bounded
//! iteration count over single-threaded duty cycles (a livelock is then a loud failure, never a flake)
//! or a bounded condition wait against a deadline. The injected [`FixedClock`] reads 0 forever, so the
//! L3.1b liveness duty can never fire and no wall-clock enters a determinism assertion.

#![allow(dead_code)]

use std::io::{ErrorKind, Read, Write};
use std::net::{Shutdown, TcpListener, TcpStream};
use std::time::{Duration, Instant};

use conclave_core::clock::Clock;
use conclave_core::command::{Command, State};
use conclave_core::replication::{encode_repl_ack, encode_repl_join};

// ─── design-pinned wire literals (values, not imported const NAMES — the L4.1a house style) ─────────────

/// A DATA frame carrying a 16-byte command record is `8 (header) + 16 = 24` bytes, already 8-aligned, so
/// every command frame occupies exactly 24 bytes and log frame boundaries fall on multiples of 24.
pub const COMMAND_FRAME_BYTES: u64 = 24;

/// `FRAME_VERSION` (design §1) — the client wire's version byte.
pub const FRAME_VERSION: u8 = 1;
/// Wire typ: `SESSION_CONNECT` (client → node).
pub const TYP_SESSION_CONNECT: u8 = 3;
/// Wire typ: `SESSION_EVENT` (node → client).
pub const TYP_SESSION_EVENT: u8 = 4;
/// Wire typ: `SESSION_COMMAND` (client → node).
pub const TYP_SESSION_COMMAND: u8 = 5;
/// Wire typ: `SESSION_RESPONSE` (node → client).
pub const TYP_SESSION_RESPONSE: u8 = 6;
/// `SESSION_EVENT` reason: the session opened.
pub const REASON_OPEN: u8 = 0;
/// The register-file `SET` opcode (`command.rs`).
pub const OP_SET: u8 = 1;
/// The register-file `ADD` opcode (`command.rs`).
pub const OP_ADD: u8 = 2;

/// The node token the suite's leaders are constructed with (the D15 closed default).
pub const NODE_TOKEN: &[u8] = b"conclave-l5-quorum-token";

/// The session id a fresh connection is assigned — a node-local monotonic counter starting at 1
/// (`connection.rs::FIRST_SESSION_ID`), so it is deterministic and needs no round-trip to learn.
pub const FIRST_SESSION_ID: u64 = 1;

/// ★ The in-flight cap (`connection.rs::MAX_IN_FLIGHT`, `pub(crate)` so it is pinned here as the
/// design-declared literal). It is the SOLE steady-state ingress back-pressure knob: with commit
/// stalled, apply never advances, the pending-seq FIFO never drains, and ingress ABORT/redelivers from
/// this many appended-but-unresponded commands onward. That makes `append_position() == MAX_IN_FLIGHT *
/// 24` the OBSERVABLE bound on how much a stalled majority can make the leader retain (AC8).
pub const MAX_IN_FLIGHT: u64 = 256;

/// A generous loopback log/region capacity for these workloads (hundreds of 24-byte frames).
pub const LOG_CAPACITY: usize = 1 << 20;

/// The bound on every deterministic single-thread drive loop. A valid stream converges in a few
/// iterations; the bound exists ONLY so a stalled/livelocked implementation is a LOUD failure rather
/// than a hung suite.
pub const MAX_DRIVE_ITERS: usize = 200_000;

/// How many cycles a "and it STAYS that way" assertion drives after reaching the observation. Large
/// enough that a leader which merely commits LATE (rather than not at all) is caught, small enough to
/// stay instant. Chosen against the drive loop's shape, not against wall-clock.
pub const SETTLE_ITERS: usize = 20_000;

/// Bound on a socket condition wait (a scripted ack that the leader is not draining fast enough) — a
/// deadline on a real condition, never a fixed sleep used as synchronization.
pub const WIRE_DEADLINE: Duration = Duration::from_secs(10);

// ─── commands + reference state (the independent witness every assertion is checked against) ────────────

/// Build a 16-byte `SET key=operand` command wire record: opcode@0, key@1, require-zero pad@2..8,
/// LITTLE-ENDIAN operand@8..16.
pub fn set_cmd(key: u8, operand: u64) -> [u8; 16] {
    let mut record = [0u8; 16];
    record[0] = OP_SET;
    record[1] = key;
    record[8..16].copy_from_slice(&operand.to_le_bytes());
    record
}

/// Build a 16-byte `ADD key=operand` command wire record.
pub fn add_cmd(key: u8, operand: u64) -> [u8; 16] {
    let mut record = [0u8; 16];
    record[0] = OP_ADD;
    record[1] = key;
    record[8..16].copy_from_slice(&operand.to_le_bytes());
    record
}

/// An ORDER-SENSITIVE workload of `count` commands: alternating `SET`/`ADD` on two registers with
/// distinctive non-zero operands, so applying them in the wrong order — or applying one twice, or
/// skipping one — produces a different register file AND a different response sequence. A constant or
/// zero operand would let a duplicate alias the correct value and hide exactly the defects these tests
/// exist to catch.
pub fn workload(count: usize) -> Vec<[u8; 16]> {
    (0..count)
        .map(|index| {
            let step = index as u64 + 1;
            if index % 2 == 0 {
                add_cmd(0, 0x0BAD_C0DE_0000_0000 / step + step)
            } else {
                set_cmd(1, 0xDEAD_BEEF_0000_0000 ^ step)
            }
        })
        .collect()
}

/// The post-apply register values a correct leader responds with, in order — computed by applying the
/// SAME commands to a fresh reference [`State`]. The INDEPENDENT witness: it owes nothing to the node
/// under test, and it is order-sensitive, so a response sequence that matches it cannot have been
/// produced by an out-of-order, duplicated, or dropped apply.
pub fn expected_values(commands: &[[u8; 16]]) -> Vec<u64> {
    let mut state = State::default();
    commands
        .iter()
        .map(|record| state.apply(Command::decode(record).expect("a well-formed command")))
        .collect()
}

/// The serialized register file after applying `commands` in order — the leader's byte-identical ground
/// truth every follower must reproduce (the §9 cross-node determinism spine).
pub fn expected_state(commands: &[[u8; 16]]) -> [u8; 64] {
    let mut state = State::default();
    for record in commands {
        state.apply(Command::decode(record).expect("a well-formed command"));
    }
    state.serialize()
}

// ─── the client wire (the OBSERVER the whole suite asserts through) ─────────────────────────────────────

/// An 8-byte frame header (LE `len`, version, typ, require-zero pad) for a client frame of `len` bytes.
fn frame_header(len: usize, typ: u8) -> [u8; 8] {
    let mut header = [0u8; 8];
    header[0..4].copy_from_slice(&(len as i32).to_le_bytes());
    header[4] = FRAME_VERSION;
    header[5] = typ;
    header
}

/// Encode a `SESSION_CONNECT{credentials}` frame.
pub fn encode_connect(credentials: &[u8]) -> Vec<u8> {
    let len = 8 + credentials.len();
    let mut frame = Vec::with_capacity(len);
    frame.extend_from_slice(&frame_header(len, TYP_SESSION_CONNECT));
    frame.extend_from_slice(credentials);
    frame
}

/// Encode a `SESSION_COMMAND{session_id, seq, command}` frame: 8 header + 32 payload.
pub fn encode_command(session_id: u64, seq: u64, command16: &[u8; 16]) -> [u8; 40] {
    let mut frame = [0u8; 40];
    frame[0..8].copy_from_slice(&frame_header(40, TYP_SESSION_COMMAND));
    frame[8..16].copy_from_slice(&session_id.to_le_bytes());
    frame[16..24].copy_from_slice(&seq.to_le_bytes());
    frame[24..40].copy_from_slice(command16);
    frame
}

/// Wire typ: `SESSION_KEEPALIVE` (client → node) — pure UNLOGGED liveness, payload is the 8-byte
/// assigned `session_id`, no reply (`session.rs`).
pub const TYP_SESSION_KEEPALIVE: u8 = 7;

/// Encode a `SESSION_KEEPALIVE{session_id}` frame: 8 header + 8 payload.
///
/// This is the ONLY way a client with an outstanding command can prove it still exists while the node
/// owes it a response — see the contract in `conclave_core::liveness`'s module docs.
pub fn encode_keepalive(session_id: u64) -> [u8; 16] {
    let mut frame = [0u8; 16];
    frame[0..8].copy_from_slice(&frame_header(16, TYP_SESSION_KEEPALIVE));
    frame[8..16].copy_from_slice(&session_id.to_le_bytes());
    frame
}

/// A connected loopback TCP pair (both ends BLOCKING on return; the compositions set their own end
/// non-blocking internally). The listener is dropped after the accept — the pair outlives it.
pub fn loopback_pair() -> (TcpStream, TcpStream) {
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind loopback");
    let addr = listener.local_addr().expect("local addr");
    let near = TcpStream::connect(addr).expect("connect loopback");
    let (far, _peer) = listener.accept().expect("accept loopback");
    (near, far)
}

/// A fixed monotonic clock reading 0 forever: the L3.1b liveness duty can never fire during a drive, so
/// no wall-clock enters any assertion (determinism, SPEC §1/§6). The follower reads no clock at all.
pub struct FixedClock;

impl Clock for FixedClock {
    fn now_nanos(&self) -> u64 {
        0
    }
}

/// The raw client end of a leader's session connection, driven as an untrusted wire peer: it writes
/// `SESSION_CONNECT` / `SESSION_COMMAND` frames and parses back `SESSION_EVENT` / `SESSION_RESPONSE`
/// frames. Its `responses` vector IS the observable the commit gate is proven against — including, and
/// especially, when it is EMPTY.
pub struct ClientWire {
    stream: TcpStream,
    recv: Vec<u8>,
    /// Whether a `SESSION_EVENT{REASON_OPEN}` arrived — the session is alive even while commit is
    /// stalled (the handshake reply is enqueued by ingress, never by the apply path), so this is the
    /// control that separates "commit is gated" from "the node is dead".
    pub opened: bool,
    /// Every `SESSION_RESPONSE{seq, value}` the node has sent, in wire order.
    pub responses: Vec<(u64, u64)>,
}

impl ClientWire {
    /// Wrap the client end. The stream stays BLOCKING so a test can pre-load frames before the leader
    /// runs; call [`start`](ClientWire::start) to switch to non-blocking for the drive loop.
    pub fn attach(stream: TcpStream) -> ClientWire {
        stream.set_nodelay(true).expect("client set_nodelay");
        ClientWire {
            stream,
            recv: Vec::new(),
            opened: false,
            responses: Vec::new(),
        }
    }

    /// Pre-load bytes with a BLOCKING write (setup, before the leader is driven). The kernel buffers
    /// them; the node drains one frame per cycle.
    pub fn preload(&mut self, bytes: &[u8]) {
        self.stream.write_all(bytes).expect("client preload write");
    }

    /// Pre-load a `SESSION_CONNECT` plus `commands` as `SESSION_COMMAND`s with seqs `1..=n`.
    pub fn preload_session(&mut self, token: &[u8], commands: &[[u8; 16]]) {
        self.preload(&encode_connect(token));
        for (index, record) in commands.iter().enumerate() {
            self.preload(&encode_command(FIRST_SESSION_ID, index as u64 + 1, record));
        }
    }

    /// Switch to non-blocking for the drive loop (reads must never block the single-threaded drive).
    pub fn start(&mut self) {
        self.stream.set_nonblocking(true).expect("client non-blocking");
    }

    /// Non-blocking write; `None` means the socket back-pressured (`WouldBlock`) — the AC8 observable.
    pub fn try_write(&mut self, bytes: &[u8]) -> Option<usize> {
        match self.stream.write(bytes) {
            Ok(written) => Some(written),
            Err(ref error) if error.kind() == ErrorKind::WouldBlock => None,
            Err(error) => panic!("client write failed: {error}"),
        }
    }

    /// Non-blocking write of the WHOLE slice, retrying until it is all accepted or the socket
    /// back-pressures. Returns the bytes accepted (`< bytes.len()` ⇒ back-pressure).
    pub fn try_write_all(&mut self, bytes: &[u8]) -> usize {
        let mut written = 0usize;
        while written < bytes.len() {
            match self.try_write(&bytes[written..]) {
                Some(count) => written += count,
                None => break,
            }
        }
        written
    }

    /// Read whatever the node has sent and parse every COMPLETE `SESSION_EVENT` / `SESSION_RESPONSE`
    /// frame out of the running buffer. Non-blocking: a quiet node is simply no new frames.
    pub fn drain(&mut self) {
        let mut scratch = [0u8; 8192];
        match self.stream.read(&mut scratch) {
            Ok(0) => {}
            Ok(count) => self.recv.extend_from_slice(&scratch[..count]),
            Err(ref error) if error.kind() == ErrorKind::WouldBlock => {}
            Err(error) => panic!("client read failed: {error}"),
        }
        let mut offset = 0usize;
        while self.recv.len() - offset >= 8 {
            let len = i32::from_le_bytes(self.recv[offset..offset + 4].try_into().expect("4-byte len")) as usize;
            assert!(len >= 8, "a node frame length must be at least a header, got {len}");
            if self.recv.len() - offset < len {
                break; // the rest of this frame has not arrived yet
            }
            let typ = self.recv[offset + 5];
            let payload = &self.recv[offset + 8..offset + len];
            match typ {
                TYP_SESSION_EVENT => {
                    assert_eq!(payload[8], REASON_OPEN, "the session must open (REASON_OPEN)");
                    self.opened = true;
                }
                TYP_SESSION_RESPONSE => {
                    let seq = u64::from_le_bytes(payload[0..8].try_into().expect("8-byte seq"));
                    let value = u64::from_le_bytes(payload[8..16].try_into().expect("8-byte value"));
                    self.responses.push((seq, value));
                }
                other => panic!("unexpected node frame typ {other}"),
            }
            offset += len;
        }
        self.recv.drain(..offset);
    }

    /// HANG UP: shut both directions down and drop the socket, so the node observes EOF on its next
    /// `read` of this connection.
    ///
    /// Takes `self` because a hung-up client is gone — there is nothing left to drain or assert on. The
    /// node-side observable is `LeaderNode::is_closed()`, which is exactly what `run` returns on.
    pub fn hang_up(self) {
        let _ = self.stream.shutdown(Shutdown::Both);
    }

    /// The response VALUES in wire order (the post-apply register values).
    pub fn values(&self) -> Vec<u64> {
        self.responses.iter().map(|(_seq, value)| *value).collect()
    }

    /// The response SEQs in wire order (the correlation the FIFO pairing produces).
    pub fn seqs(&self) -> Vec<u64> {
        self.responses.iter().map(|(seq, _value)| *seq).collect()
    }
}

// ─── the scripted follower (the peer that can WITHHOLD, and can LIE) ────────────────────────────────────

/// The leader's follower peer, played BY HAND over a raw socket. It speaks the production control-frame
/// codec ([`encode_repl_join`] / [`encode_repl_ack`]) — rule 3: the REAL producer's bytes reach the REAL
/// consumer — but the test chooses WHAT it acks and, decisively, WHEN. A cooperating `FollowerNode`
/// cannot be made to withhold an ack at a chosen frontier, and it can never emit a mid-frame position,
/// a rewind, or a forged term; both are required to prove the commit gate and the ack contract.
pub struct ScriptedFollower {
    stream: TcpStream,
    received: u64,
    last_acked: u64,
}

impl ScriptedFollower {
    /// Attach to the follower end of the leader's replication connection (non-blocking + `TCP_NODELAY`,
    /// matching a real peer) WITHOUT joining yet.
    pub fn attach(stream: TcpStream) -> ScriptedFollower {
        stream.set_nodelay(true).expect("follower set_nodelay");
        stream.set_nonblocking(true).expect("follower non-blocking");
        ScriptedFollower {
            stream,
            received: 0,
            last_acked: 0,
        }
    }

    /// Attach AND send the production `REPL_JOIN{term, position}` handshake.
    pub fn join_at(stream: TcpStream, term: u64, position: u64) -> ScriptedFollower {
        let mut follower = ScriptedFollower::attach(stream);
        follower.write_frame(&encode_repl_join(term, position));
        follower.received = position;
        follower.last_acked = 0;
        follower
    }

    /// Attach AND send the canonical fresh-follower handshake `REPL_JOIN{0, 0}`.
    pub fn join(stream: TcpStream) -> ScriptedFollower {
        ScriptedFollower::join_at(stream, 0, 0)
    }

    /// Drain whatever the leader has streamed (so the leader's send never back-pressures for want of a
    /// reader) and add it to the received count. Non-blocking; EOF/errors leave the count as-is.
    pub fn pump(&mut self) {
        let mut scratch = [0u8; 16384];
        loop {
            match self.stream.read(&mut scratch) {
                Ok(0) => return,
                Ok(count) => self.received += count as u64,
                Err(ref error) if error.kind() == ErrorKind::WouldBlock => return,
                Err(_) => return,
            }
        }
    }

    /// The total bytes of leader log stream this follower has received (its OWN accounting, not read
    /// back out of the leader).
    pub fn received(&self) -> u64 {
        self.received
    }

    /// The last position this scripted follower acked.
    pub fn last_acked(&self) -> u64 {
        self.last_acked
    }

    /// Send an honest `REPL_ACK{0, position}`.
    pub fn ack(&mut self, position: u64) {
        self.ack_raw(0, position);
    }

    /// Send a `REPL_ACK{term, position}` VERBATIM — including `(term, position)` pairs a real follower
    /// could never produce. The adversarial seam the ack-contract proofs need.
    pub fn ack_raw(&mut self, term: u64, position: u64) {
        self.write_frame(&encode_repl_ack(term, position));
        self.last_acked = position;
    }

    /// Ack the largest frame BOUNDARY within the bytes received so far, if it advances the frontier.
    /// This is the honest cadence a real follower produces (ack on advance, on a complete-frame
    /// boundary) and it is what drains a backlog after a stall.
    pub fn ack_received_boundary(&mut self) {
        let boundary = self.received - (self.received % COMMAND_FRAME_BYTES);
        if boundary > self.last_acked {
            self.ack(boundary);
        }
    }

    /// Kill the peer: shut both directions down and drop the socket, so the leader observes EOF on its
    /// next `ack_poll` / a write error on its next `replicate_poll` (which branch fires first depends on
    /// FIN-vs-RST timing; the D17 property holds either way, so tests key on `is_closed`, never on the
    /// branch).
    pub fn kill(self) {
        let _ = self.stream.shutdown(Shutdown::Both);
    }

    /// Write a whole control frame, pumping between attempts if the socket back-pressures. A bounded
    /// condition wait against [`WIRE_DEADLINE`] — never a fixed sleep, and a leader that has stopped
    /// reading control frames entirely is a LOUD failure rather than a hang.
    fn write_frame(&mut self, frame: &[u8]) {
        let deadline = Instant::now() + WIRE_DEADLINE;
        let mut written = 0usize;
        while written < frame.len() {
            match self.stream.write(&frame[written..]) {
                Ok(0) => panic!("the leader closed the control channel mid-frame"),
                Ok(count) => written += count,
                Err(ref error) if error.kind() == ErrorKind::WouldBlock => {
                    self.pump();
                    assert!(
                        Instant::now() < deadline,
                        "the leader accepted no control-frame bytes within {WIRE_DEADLINE:?} — it has \
                         stopped consuming follower acks entirely"
                    );
                }
                Err(error) => panic!("control-channel write failed: {error}"),
            }
        }
    }
}
