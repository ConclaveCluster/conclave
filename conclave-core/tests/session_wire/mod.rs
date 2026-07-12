//! Shared wire-protocol harness for the L3.1a SessionNode behavioral tests (SPEC §12 L3.1a).
//!
//! Every L3.1a correctness proof drives the REAL `conclave_core::session_node::SessionNode`
//! composition root over a REAL connected loopback `TcpStream` (the same surface the bench
//! `conclave-node` child instantiates), and asserts ONLY on what a client observes over the wire:
//! the `SESSION_EVENT` / `SESSION_RESPONSE` frames the node sends back, and whether the node
//! CLOSES the connection (the client's read returns EOF). No node internal is inspected — the
//! prime directive. The test acts as a raw wire client so it can shape adversarial bytes (a
//! malformed frame, a wrong session_id, a non-monotonic seq, a wrong credential) the way an
//! untrusted client would — L3.1a is the FIRST untrusted-input boundary (design §0, SPEC §7).
//!
//! INTENDED RED until Step 3 lands `conclave_core::session_node::SessionNode` and
//! `conclave_core::session::ConstantToken`. The exact constructor/method NAMES here are a
//! coordination point with the implementer (as in the sibling `framing_ring.rs` /
//! `command_state_machine.rs` files); the un-fakeable SEMANTICS the tests assert are
//! design-mandated (design §1–§4, §11). Coordination seams:
//!   * `SessionNode::new(stream: TcpStream, log: Log, authenticator) -> SessionNode<_>` — the
//!     composition root over a connected stream; sets the stream non-blocking internally (design
//!     §3), replies to a valid handshake, applies commands, and CLOSES on any protocol violation.
//!   * `SessionNode::with_idle(self, IdleStrategy) -> Self`, `SessionNode::run(&mut self, &AtomicBool)`.
//!   * `ConstantToken::new(expected: Vec<u8>)` — the D15 closed-default authenticator (design §2).
//!
//! The wire grammar this harness encodes/decodes is design §1 (all fields LITTLE-ENDIAN; the
//! header's two pad bytes are require-zero on the wire). Literals (not imported consts) so the
//! test does not couple to a const's name; the values are design-pinned for this slice.

#![allow(dead_code)]

use std::io::{ErrorKind, Read, Write};
use std::net::{Shutdown, TcpListener, TcpStream};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread::JoinHandle;
use std::time::Duration;

use conclave_core::idle::IdleStrategy;
use conclave_core::log::Log;
use conclave_core::session::ConstantToken;
use conclave_core::session_node::SessionNode;

/// `FRAME_VERSION` (design §1). A frame whose version byte is not this is rejected fail-closed.
pub const FRAME_VERSION: u8 = 1;
/// Wire typ: `SESSION_CONNECT` (client → node), design §1.
pub const TYP_SESSION_CONNECT: u8 = 3;
/// Wire typ: `SESSION_EVENT` (node → client), design §1.
pub const TYP_SESSION_EVENT: u8 = 4;
/// Wire typ: `SESSION_COMMAND` (client → node), design §1.
pub const TYP_SESSION_COMMAND: u8 = 5;
/// Wire typ: `SESSION_RESPONSE` (node → client), design §1.
pub const TYP_SESSION_RESPONSE: u8 = 6;
/// `SESSION_EVENT` reason: session established, `session_id` valid (design §1).
pub const REASON_OPEN: u8 = 0;
/// `SESSION_EVENT` reason: auth failed / bad connect; `session_id == 0`, node then closes (design §1).
pub const REASON_REJECTED: u8 = 1;
/// The register-file `SET` opcode (design §4 / `command.rs`).
pub const OP_SET: u8 = 1;
/// The register-file `ADD` opcode (design §4 / `command.rs`).
pub const OP_ADD: u8 = 2;
/// The node's constant token — the D15 closed default (design §2). The client must present
/// EXACTLY these bytes to authenticate; any other credential is rejected fail-closed.
pub const NODE_TOKEN: &[u8] = b"conclave-l31a-node-secret-token";

/// Bound on how long a wire read waits before it is treated as "no frame / still open" — turns a
/// would-be hang (a node that neither replies nor closes) into a loud test failure with a deadline,
/// never a fixed sleep as synchronization.
const CLIENT_READ_TIMEOUT: Duration = Duration::from_secs(3);

/// Encode a well-formed frame: header `len` = `8 + payload.len()` (LE i32), version = `FRAME_VERSION`,
/// the given `typ`, require-zero pad, then the payload (design §1).
pub fn frame(typ: u8, payload: &[u8]) -> Vec<u8> {
    frame_bytes((8 + payload.len()) as i32, FRAME_VERSION, typ, [0, 0], payload)
}

/// Encode a frame with FULL control of the header (declared `len`, version, typ, the two pad bytes)
/// so a test can inject an adversarial header the clean `frame` can never emit — the header-injection
/// seam for the fail-closed decode proofs (a bad version, a non-zero pad, an oversized declared `len`).
pub fn frame_bytes(declared_len: i32, version: u8, typ: u8, pad: [u8; 2], payload: &[u8]) -> Vec<u8> {
    let mut f = Vec::with_capacity(8 + payload.len());
    f.extend_from_slice(&declared_len.to_le_bytes());
    f.push(version);
    f.push(typ);
    f.extend_from_slice(&pad);
    f.extend_from_slice(payload);
    f
}

/// Build the 16-byte `ADD key=0 operand` command wire record (design §4): opcode@0, key@1,
/// require-zero pad@2..8, LITTLE-ENDIAN operand@8..16 (the L4 endianness pin the wire pulls forward).
pub fn add_cmd(operand: u64) -> [u8; 16] {
    let mut c = [0u8; 16];
    c[0] = OP_ADD;
    c[1] = 0; // key 0
    // c[2..8] stays zero — the require-zero command pad pin (design §5).
    c[8..16].copy_from_slice(&operand.to_le_bytes());
    c
}

/// Build a 32-byte `SESSION_COMMAND` payload (design §1): session_id@0, seq@8, command@16 (all LE).
pub fn command_payload(session_id: u64, seq: u64, cmd16: [u8; 16]) -> Vec<u8> {
    let mut p = Vec::with_capacity(32);
    p.extend_from_slice(&session_id.to_le_bytes());
    p.extend_from_slice(&seq.to_le_bytes());
    p.extend_from_slice(&cmd16);
    p
}

/// A running SessionNode plus the client end of its connection. The node runs its duty loop on a
/// dedicated thread; the test drives the client end as a raw wire peer. Dropping the harness stops
/// and joins the node thread so nothing leaks across the many nodes a test run creates.
pub struct SessionHarness {
    client: TcpStream,
    stop: Arc<AtomicBool>,
    handle: Option<JoinHandle<()>>,
}

impl SessionHarness {
    /// Start a `SessionNode` (injected `ConstantToken(token)`, BusySpin idle) over a fresh loopback
    /// connection and return the client end (with a bounded read timeout). The node is constructed
    /// FROM the accepted server stream — exactly the design §0 model (the connect-back handshake lives
    /// in the caller/child, not `SessionNode`).
    pub fn start(token: &[u8], log_capacity: usize) -> SessionHarness {
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind loopback listener");
        let addr = listener.local_addr().expect("listener local addr");
        let client = TcpStream::connect(addr).expect("client connect");
        let (server, _peer) = listener.accept().expect("accept the server end");
        client.set_nodelay(true).expect("client set_nodelay");
        client
            .set_read_timeout(Some(CLIENT_READ_TIMEOUT))
            .expect("client read timeout");

        let stop = Arc::new(AtomicBool::new(false));
        let node_stop = Arc::clone(&stop);
        let token = token.to_vec();
        let handle = std::thread::spawn(move || {
            let log = Log::with_capacity(log_capacity);
            let mut node = SessionNode::new(server, log, ConstantToken::new(token)).with_idle(IdleStrategy::BusySpin);
            node.run(&node_stop);
        });
        SessionHarness {
            client,
            stop,
            handle: Some(handle),
        }
    }

    /// Write raw bytes to the node (a whole frame, or a deliberately partial/oversized header).
    pub fn send(&mut self, bytes: &[u8]) {
        self.client.write_all(bytes).expect("client write to node");
    }

    /// Best-effort write that IGNORES an error — for pushing bytes at a connection the node may
    /// already have closed (a broken pipe is then expected, not a test failure).
    pub fn try_send(&mut self, bytes: &[u8]) {
        let _ = self.client.write_all(bytes);
    }

    /// Read one complete frame the node sent, or `None` on EOF/timeout/error (a closed or silent node).
    pub fn read_frame(&mut self) -> Option<(u8, u8, Vec<u8>)> {
        let mut header = [0u8; 8];
        self.client.read_exact(&mut header).ok()?;
        let len = i32::from_le_bytes([header[0], header[1], header[2], header[3]]);
        if len < 8 {
            return None;
        }
        let mut payload = vec![0u8; (len as usize) - 8];
        self.client.read_exact(&mut payload).ok()?;
        Some((header[4], header[5], payload))
    }

    /// Send a `SESSION_CONNECT{credentials}` and read the node's `SESSION_EVENT` reply, returning
    /// `(reason, session_id)`. Panics if the node fails to reply with a SESSION_EVENT (the design
    /// mandates a reply — an OPEN on success, a REJECTED on failure — before any close).
    pub fn connect(&mut self, creds: &[u8]) -> (u8, u64) {
        self.send(&frame(TYP_SESSION_CONNECT, creds));
        let (version, typ, payload) = self
            .read_frame()
            .expect("the node must reply to SESSION_CONNECT with a SESSION_EVENT frame");
        assert_eq!(
            version, FRAME_VERSION,
            "the SESSION_EVENT frame version must be FRAME_VERSION"
        );
        assert_eq!(
            typ, TYP_SESSION_EVENT,
            "the reply to SESSION_CONNECT must be a SESSION_EVENT (typ 4)"
        );
        assert_eq!(
            payload.len(),
            16,
            "a SESSION_EVENT payload is 16 bytes (session_id@0 + reason@8 + pad@9)"
        );
        let session_id = u64::from_le_bytes(payload[0..8].try_into().unwrap());
        (payload[8], session_id)
    }

    /// Authenticate with the correct node token and assert the session OPENs; returns the assigned
    /// `session_id`. A convenience for tests whose subject is post-auth behavior.
    pub fn open_session(&mut self) -> u64 {
        let (reason, session_id) = self.connect(NODE_TOKEN);
        assert_eq!(
            reason, REASON_OPEN,
            "the correct token must OPEN the session (REASON_OPEN)"
        );
        assert_ne!(
            session_id, 0,
            "an OPEN session_id must be non-zero — 0 is the REASON_REJECTED sentinel"
        );
        session_id
    }

    /// Send a `SESSION_COMMAND{session_id, seq, command}` (design §1).
    pub fn send_command(&mut self, session_id: u64, seq: u64, cmd16: [u8; 16]) {
        self.send(&frame(TYP_SESSION_COMMAND, &command_payload(session_id, seq, cmd16)));
    }

    /// Read one `SESSION_RESPONSE{seq, value}` the node sent, or `None` on EOF/timeout.
    pub fn read_response(&mut self) -> Option<(u64, u64)> {
        let (_v, typ, payload) = self.read_frame()?;
        assert_eq!(typ, TYP_SESSION_RESPONSE, "expected a SESSION_RESPONSE frame (typ 6)");
        assert_eq!(
            payload.len(),
            16,
            "a SESSION_RESPONSE payload is 16 bytes (seq@0 + value@8)"
        );
        let seq = u64::from_le_bytes(payload[0..8].try_into().unwrap());
        let value = u64::from_le_bytes(payload[8..16].try_into().unwrap());
        Some((seq, value))
    }

    /// Assert the node has CLOSED the connection (the fail-closed observable): the client's next read
    /// returns EOF or a connection reset. A still-open connection (read times out with no data) is the
    /// FAILURE — the node did not fail-closed. A stray frame (`Ok(>0)`) is also a failure (the node
    /// admitted work it must have refused).
    pub fn assert_closed(&mut self, ctx: &str) {
        let mut buf = [0u8; 1];
        match self.client.read(&mut buf) {
            Ok(0) => {}
            Ok(_) => panic!("{ctx}: expected the node to CLOSE the connection (fail-closed), but it sent more data"),
            Err(e)
                if matches!(
                    e.kind(),
                    ErrorKind::ConnectionReset | ErrorKind::ConnectionAborted | ErrorKind::BrokenPipe
                ) => {}
            Err(e) if matches!(e.kind(), ErrorKind::WouldBlock | ErrorKind::TimedOut) => panic!(
                "{ctx}: the connection is still OPEN {}s after the violation — the node did NOT \
                 fail-closed (no CLOSE observed by the client)",
                CLIENT_READ_TIMEOUT.as_secs()
            ),
            Err(e) => panic!("{ctx}: unexpected read error while checking for a close: {e}"),
        }
    }

    /// The raw client stream, for tests that need it directly (e.g. a bounded getsockopt query).
    pub fn client(&mut self) -> &mut TcpStream {
        &mut self.client
    }
}

/// Start a `SessionNode` and return the RAW client stream plus a `SessionStopper` (which joins the
/// node thread on drop) — for tests that need to split the client across a writer thread and a
/// reader thread (the non-blocking back-pressure burst). Same node wiring as [`SessionHarness::start`].
pub fn start_split(token: &[u8], log_capacity: usize) -> (TcpStream, SessionStopper) {
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind loopback listener");
    let addr = listener.local_addr().expect("listener local addr");
    let client = TcpStream::connect(addr).expect("client connect");
    let (server, _peer) = listener.accept().expect("accept the server end");
    client.set_nodelay(true).expect("client set_nodelay");

    let stop = Arc::new(AtomicBool::new(false));
    let node_stop = Arc::clone(&stop);
    let token = token.to_vec();
    let handle = std::thread::spawn(move || {
        let log = Log::with_capacity(log_capacity);
        let mut node = SessionNode::new(server, log, ConstantToken::new(token)).with_idle(IdleStrategy::BusySpin);
        node.run(&node_stop);
    });
    (
        client,
        SessionStopper {
            stop,
            handle: Some(handle),
        },
    )
}

impl Drop for SessionHarness {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Release);
        let _ = self.client.shutdown(Shutdown::Both);
        if let Some(handle) = self.handle.take() {
            let _ = handle.join();
        }
    }
}

/// Owns stop+join for a harness whose client stream was split out (the back-pressure test needs a
/// writer thread and a reader thread over clones of the client stream). Dropping it stops the node.
pub struct SessionStopper {
    stop: Arc<AtomicBool>,
    handle: Option<JoinHandle<()>>,
}

impl Drop for SessionStopper {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Release);
        if let Some(handle) = self.handle.take() {
            let _ = handle.join();
        }
    }
}
