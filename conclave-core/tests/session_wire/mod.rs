//! Shared wire-protocol harness for the L3.1a/L3.1b SessionNode behavioral tests (SPEC §12).
//!
//! Every correctness proof drives the REAL `conclave_core::session_node::SessionNode` composition
//! root over a REAL connected loopback `TcpStream` (the same surface the bench `conclave-node` child
//! instantiates), and asserts ONLY on what a client observes over the wire: the `SESSION_EVENT` /
//! `SESSION_RESPONSE` frames the node sends back, whether the node CLOSES the connection (the client's
//! read returns EOF), or — for L3.1b — injected-clock read counts / byte-identical serialized state.
//! No node internal is inspected — the prime directive. The test acts as a raw wire client so it can
//! shape adversarial bytes (a malformed frame, a wrong session_id, a KEEPALIVE with a wrong id, a
//! silent connection) the way an untrusted client would (design §0, SPEC §7).
//!
//! INTENDED RED until Step 3 lands `conclave_core::clock::{Clock, SystemClock}`,
//! `conclave_core::liveness::{SessionLiveness, LivenessAction, DEFAULT_SESSION_TIMEOUT}`, the
//! `TYP_SESSION_KEEPALIVE` wire typ, and the L3.1b `SessionNode::new(stream, log, auth, clock)` /
//! `.with_timeout(Duration)` seams. The exact NAMES here are the coordination point with the
//! implementer; the un-fakeable SEMANTICS the tests assert are design-mandated (L3.1a design §1–§4,
//! L3.1b design §1–§12). Coordination seams:
//!   * `SessionNode::new(stream: TcpStream, log: Log, authenticator, clock) -> SessionNode<_, _>` —
//!     the composition root over a connected stream; sets the stream non-blocking internally, replies
//!     to a valid handshake, applies commands, refreshes liveness on any dispatched client frame, and
//!     CLOSES on any protocol violation OR on an idle-timeout (L3.1b design §3/§5/§6).
//!   * `SessionNode::with_idle(self, IdleStrategy) -> Self`,
//!     `SessionNode::with_timeout(self, Duration) -> Self`, `SessionNode::run(&mut self, &AtomicBool)`.
//!   * `ConstantToken::new(expected: Vec<u8>)` — the D15 closed-default authenticator (design §2).
//!   * `conclave_core::clock::Clock::now_nanos(&self) -> u64` — the injected monotonic clock (L3.1b
//!     design §4). The production node injects `SystemClock`; the harness injects a `ManualClock`
//!     (test-advanced) and a read-`CountingClock`, both impl'ing the PUBLIC trait (no test-only variant
//!     pollutes production).
//!
//! The wire grammar this harness encodes/decodes is design §1 (all fields LITTLE-ENDIAN; the header's
//! two pad bytes are require-zero on the wire). Literals (not imported consts) so the test does not
//! couple to a const's name; the values are design-pinned for these slices.

#![allow(dead_code)]

use std::io::{ErrorKind, Read, Write};
use std::net::{Shutdown, TcpListener, TcpStream};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use conclave_core::clock::{Clock, SystemClock};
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
/// Wire typ: `SESSION_KEEPALIVE` (client → node), L3.1b design §1. Payload is the 8-byte `session_id`
/// (LE); no seq, no reply — pure unlogged liveness. Design-pinned literal (not coupled to the const's
/// name), matching `conclave_core::session::TYP_SESSION_KEEPALIVE`.
pub const TYP_SESSION_KEEPALIVE: u8 = 7;
/// `SESSION_KEEPALIVE` payload length (L3.1b design §1): exactly the 8-byte `session_id`.
pub const SESSION_KEEPALIVE_PAYLOAD_LEN: usize = 8;
/// `SESSION_EVENT` reason: session established, `session_id` valid (design §1).
pub const REASON_OPEN: u8 = 0;
/// `SESSION_EVENT` reason: auth failed / bad connect; `session_id == 0`, node then closes (design §1).
pub const REASON_REJECTED: u8 = 1;
/// The register-file `SET` opcode (design §4 / `command.rs`).
pub const OP_SET: u8 = 1;
/// The register-file `ADD` opcode (design §4 / `command.rs`).
pub const OP_ADD: u8 = 2;
/// The node's constant token — the D15 closed default (design §2). The client must present EXACTLY
/// these bytes to authenticate; any other credential is rejected fail-closed.
pub const NODE_TOKEN: &[u8] = b"conclave-l31a-node-secret-token";

/// Bound on how long a wire read waits before it is treated as "no frame / still open" — turns a
/// would-be hang (a node that neither replies nor closes) into a loud test failure with a deadline,
/// never a fixed sleep as synchronization.
const CLIENT_READ_TIMEOUT: Duration = Duration::from_secs(3);

/// A large liveness timeout the L3.1a tests inject so the L3.1b liveness duty NEVER fires during them
/// (L3.1b design §12 uses the same "large measurement timeout" posture for the bench recording): the
/// liveness path is exercised every cycle but never closes a healthy or slow session. Any L3.1a test
/// that never advances a clock is thereby unaffected by the new layer.
const LARGE_TIMEOUT: Duration = Duration::from_secs(86_400);

/// Bounded deadline for an "is it STILL open?" probe (`assert_still_open`): a BusySpin node that is
/// going to time out does so within microseconds of the clock crossing, so a quarter-second of quiet
/// reliably means "open". A deterministic deadline, never a fixed sleep used as synchronization.
const OPEN_PROBE_TIMEOUT: Duration = Duration::from_millis(250);

/// Bounded deadline for [`ManualClock::await_sample`], the cadence-window barrier: a BusySpin node
/// completes its ~1024-cycle clock cadence in microseconds, so exceeding this means the duty loop is not
/// sampling the injected clock at all. A deadline on a real condition, never a sleep.
const SAMPLE_BARRIER_TIMEOUT: Duration = Duration::from_secs(10);

// ------------------------------------------------------------------------------------------------
// Injected clocks (impl the PUBLIC `conclave_core::clock::Clock` trait; no test-only production seam).
// ------------------------------------------------------------------------------------------------

/// A test clock whose monotonic value the TEST sets/advances (shared with the node via an `Arc`), so a
/// timeout is driven by LOGICAL time the test controls — no wall-clock, no fixed sleep (L3.1b design
/// §4, "tests inject their own `Clock` impls"). Cloning shares the same underlying value: the test
/// keeps one handle, the node gets another. It also COUNTS the node's reads, which is what makes
/// [`await_sample`](ManualClock::await_sample) — the cadence-window barrier — possible.
#[derive(Clone)]
pub struct ManualClock {
    nanos: Arc<AtomicU64>,
    /// Every `now_nanos()` the node has performed (the observable the cadence-window barrier waits on).
    reads: Arc<AtomicU64>,
}

impl ManualClock {
    /// A manual clock seeded to `start` nanoseconds.
    pub fn new(start: u64) -> ManualClock {
        ManualClock {
            nanos: Arc::new(AtomicU64::new(start)),
            reads: Arc::new(AtomicU64::new(0)),
        }
    }

    /// Set the clock to an absolute nanosecond value (must be monotonic non-decreasing — the caller's
    /// contract, matching a real monotonic clock).
    pub fn set(&self, nanos: u64) {
        self.nanos.store(nanos, Ordering::Release);
    }

    /// Advance the clock by `by` nanoseconds.
    pub fn advance(&self, by: u64) {
        self.nanos.fetch_add(by, Ordering::AcqRel);
    }

    /// Wait — a bounded condition wait on the node's OWN clock reads, never a sleep — until the node has
    /// taken fresh clock samples that provably CLOSE the cadence window containing the client frames
    /// dispatched so far.
    ///
    /// WHY every manual-clock liveness test that LEAPS the clock after sending a frame needs this: the
    /// liveness duty reads its clock only on a bounded cadence, so it has NO reading between a dispatched
    /// frame and the next sample. Every frame inside one cadence window is therefore indistinguishable in
    /// time from every other frame in that window, and the duty must treat a frame's deadline
    /// conservatively — it may be as late as the window's closing sample (the bounded one-window
    /// detection slack the cached clock is built on). A test that dispatches a frame (a `SESSION_CONNECT`
    /// is one) and then leaps the LOGICAL clock inside that same window is asking the node to time
    /// something it cannot see: whether the leap happened before or after that frame. Under CPU
    /// contention the node may not complete a cadence sample before the leap, so such a test races its
    /// own node. Closing the window first makes the timeout assertions deterministic under any load —
    /// it changes NO assertion, it removes an ambiguity from the SETUP.
    ///
    /// TWO samples are awaited, not one: the first observed read may be the cadence sample of the very
    /// cycle that dispatched the frame — which runs BEFORE that cycle records the frame's activity — so
    /// only the second is guaranteed to fall in a later cycle and close the window.
    pub fn await_sample(&self) {
        let before = self.reads.load(Ordering::Acquire);
        let deadline = Instant::now() + SAMPLE_BARRIER_TIMEOUT;
        while self.reads.load(Ordering::Acquire) < before + 2 {
            assert!(
                Instant::now() < deadline,
                "the node took no fresh clock sample within {SAMPLE_BARRIER_TIMEOUT:?} — its liveness \
                 duty is not sampling the injected clock on its cadence, so it can never detect an idle \
                 timeout at all"
            );
            std::thread::yield_now();
        }
    }
}

impl Clock for ManualClock {
    fn now_nanos(&self) -> u64 {
        self.reads.fetch_add(1, Ordering::AcqRel);
        self.nanos.load(Ordering::Acquire)
    }
}

/// A test clock that COUNTS every `now_nanos()` call and returns a FIXED value (below any timeout, so
/// the node never times out mid-burst). The count — shared with the test via an `Arc` — is the
/// observable for the L3.1b structural drift oracle (design §11): the node must read the real clock
/// FAR fewer times than it processes commands, proving no per-command clock read on the measured
/// command path. Cloning shares the same counter.
#[derive(Clone)]
pub struct CountingClock {
    reads: Arc<AtomicU64>,
    value: u64,
}

impl CountingClock {
    /// A counting clock that always reports `value` nanoseconds and starts with a zero read count.
    pub fn new(value: u64) -> CountingClock {
        CountingClock {
            reads: Arc::new(AtomicU64::new(0)),
            value,
        }
    }

    /// The number of times the node has called `now_nanos()` so far (the observable count).
    pub fn read_count(&self) -> u64 {
        self.reads.load(Ordering::Acquire)
    }
}

impl Clock for CountingClock {
    fn now_nanos(&self) -> u64 {
        self.reads.fetch_add(1, Ordering::AcqRel);
        self.value
    }
}

// ------------------------------------------------------------------------------------------------
// Wire encoding helpers.
// ------------------------------------------------------------------------------------------------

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

/// The canonical 8-byte `SESSION_KEEPALIVE` payload: `session_id` only, little-endian (L3.1b design §1).
pub fn keepalive_payload(session_id: u64) -> Vec<u8> {
    session_id.to_le_bytes().to_vec()
}

// ------------------------------------------------------------------------------------------------
// Node spawning (the composition root under test, over a real loopback connection).
// ------------------------------------------------------------------------------------------------

/// Spawn the real `SessionNode` (built FROM the accepted server stream — exactly the design §0 model)
/// on its own duty-loop thread, with an injected `Clock` and idle strategy. `timeout == None` leaves
/// the CONSTRUCTOR default (`DEFAULT_SESSION_TIMEOUT`) in force — the seam the D14 default-timeout
/// proof needs; `Some(t)` overrides it via `with_timeout` (L3.1b design §6). Returns the join handle;
/// the caller owns the `stop` flag and the client end.
fn spawn_node<C: Clock + Send + 'static>(
    server: TcpStream,
    token: Vec<u8>,
    log_capacity: usize,
    clock: C,
    timeout: Option<Duration>,
    idle: IdleStrategy,
    node_stop: Arc<AtomicBool>,
) -> JoinHandle<()> {
    std::thread::spawn(move || {
        let log = Log::with_capacity(log_capacity);
        let mut node = SessionNode::new(server, log, ConstantToken::new(token), clock).with_idle(idle);
        if let Some(t) = timeout {
            node = node.with_timeout(t);
        }
        node.run(&node_stop);
    })
}

/// Bind a loopback listener, connect a client, accept the server end, and configure the client
/// (nodelay + bounded read timeout). Returns `(client, server)`.
fn loopback_pair() -> (TcpStream, TcpStream) {
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind loopback listener");
    let addr = listener.local_addr().expect("listener local addr");
    let client = TcpStream::connect(addr).expect("client connect");
    let (server, _peer) = listener.accept().expect("accept the server end");
    client.set_nodelay(true).expect("client set_nodelay");
    client
        .set_read_timeout(Some(CLIENT_READ_TIMEOUT))
        .expect("client read timeout");
    (client, server)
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
    /// Start a `SessionNode` (injected `ConstantToken(token)`, BusySpin idle, a monotonic `SystemClock`
    /// and a LARGE timeout so the liveness duty never fires) over a fresh loopback connection. This is
    /// the L3.1a default: the new L3.1b clock/liveness are wired but never close a healthy session, so
    /// every existing L3.1a proof is unaffected.
    pub fn start(token: &[u8], log_capacity: usize) -> SessionHarness {
        Self::start_with_clock(
            token,
            log_capacity,
            SystemClock::new(),
            LARGE_TIMEOUT,
            IdleStrategy::BusySpin,
        )
    }

    /// Start a `SessionNode` with an explicit injected `Clock`, timeout, and idle strategy — the
    /// L3.1b entry point for the liveness/timeout proofs.
    pub fn start_with_clock<C: Clock + Send + 'static>(
        token: &[u8],
        log_capacity: usize,
        clock: C,
        timeout: Duration,
        idle: IdleStrategy,
    ) -> SessionHarness {
        let (client, server) = loopback_pair();
        let stop = Arc::new(AtomicBool::new(false));
        let handle = spawn_node(
            server,
            token.to_vec(),
            log_capacity,
            clock,
            Some(timeout),
            idle,
            Arc::clone(&stop),
        );
        SessionHarness {
            client,
            stop,
            handle: Some(handle),
        }
    }

    /// Start a `SessionNode` driven by a test-controlled [`ManualClock`], returning the harness plus a
    /// clock HANDLE the test advances to drive the (logical-time) idle timeout. BusySpin idle so the
    /// node samples the manual clock every idle cycle and reacts to an advance within microseconds.
    pub fn start_manual(token: &[u8], log_capacity: usize, timeout: Duration) -> (SessionHarness, ManualClock) {
        let clock = ManualClock::new(0);
        let harness = Self::start_with_clock(token, log_capacity, clock.clone(), timeout, IdleStrategy::BusySpin);
        (harness, clock)
    }

    /// Start a `SessionNode` driven by a [`ManualClock`] but with NO `with_timeout` override, so the
    /// CONSTRUCTOR default (`DEFAULT_SESSION_TIMEOUT`) governs — the seam for the D14 safe-default proof.
    pub fn start_manual_default(token: &[u8], log_capacity: usize) -> (SessionHarness, ManualClock) {
        let clock = ManualClock::new(0);
        let (client, server) = loopback_pair();
        let stop = Arc::new(AtomicBool::new(false));
        let handle = spawn_node(
            server,
            token.to_vec(),
            log_capacity,
            clock.clone(),
            None, // no override → the constructor's DEFAULT_SESSION_TIMEOUT is in force
            IdleStrategy::BusySpin,
            Arc::clone(&stop),
        );
        (
            SessionHarness {
                client,
                stop,
                handle: Some(handle),
            },
            clock,
        )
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
    /// `(reason, session_id)`. Panics if the node fails to reply with a SESSION_EVENT.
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

    /// Send a well-formed `SESSION_KEEPALIVE{session_id}` (L3.1b design §1) — 8-byte LE payload, no seq,
    /// no expected reply.
    pub fn send_keepalive(&mut self, session_id: u64) {
        self.send(&frame(TYP_SESSION_KEEPALIVE, &keepalive_payload(session_id)));
    }

    /// Send a `SESSION_KEEPALIVE` with a RAW (possibly wrong-length) payload — the adversarial seam for
    /// the fail-closed length proof (L3.1b design §3).
    pub fn send_keepalive_raw(&mut self, payload: &[u8]) {
        self.send(&frame(TYP_SESSION_KEEPALIVE, payload));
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
    /// FAILURE. A stray frame (`Ok(>0)`) is also a failure (the node admitted work it must have refused).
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
                "{ctx}: the connection is still OPEN {}s after the event — the node did NOT close",
                CLIENT_READ_TIMEOUT.as_secs()
            ),
            Err(e) => panic!("{ctx}: unexpected read error while checking for a close: {e}"),
        }
    }

    /// Assert the node has NOT closed the connection — a bounded, quiet probe: within
    /// [`OPEN_PROBE_TIMEOUT`] the client sees NEITHER EOF nor an unexpected frame (an idle, healthy
    /// session sends nothing). An EOF here means the node closed when it must have stayed open (the
    /// counterweight to `assert_closed`; without it a close-always node would pass the timeout proofs).
    /// Uses a bounded read deadline, never a fixed sleep as synchronization.
    pub fn assert_still_open(&mut self, ctx: &str) {
        self.client
            .set_read_timeout(Some(OPEN_PROBE_TIMEOUT))
            .expect("set open-probe read timeout");
        let mut buf = [0u8; 1];
        let result = self.client.read(&mut buf);
        // Restore the normal (longer) read timeout for any subsequent frame reads.
        self.client
            .set_read_timeout(Some(CLIENT_READ_TIMEOUT))
            .expect("restore client read timeout");
        match result {
            Err(e) if matches!(e.kind(), ErrorKind::WouldBlock | ErrorKind::TimedOut) => {}
            Ok(0) => panic!(
                "{ctx}: the node CLOSED the connection (EOF) when it must have stayed OPEN — the \
                 liveness duty closed a session that was within its timeout"
            ),
            Ok(_) => panic!("{ctx}: the node sent an unexpected frame on a session that should be idle+open"),
            Err(e)
                if matches!(
                    e.kind(),
                    ErrorKind::ConnectionReset | ErrorKind::ConnectionAborted | ErrorKind::BrokenPipe
                ) =>
            {
                panic!("{ctx}: the node RESET the connection when it must have stayed OPEN")
            }
            Err(e) => panic!("{ctx}: unexpected read error while checking the session is still open: {e}"),
        }
    }

    /// The raw client stream, for tests that need it directly.
    pub fn client(&mut self) -> &mut TcpStream {
        &mut self.client
    }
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

/// Start a `SessionNode` and return the RAW client stream plus a [`SessionStopper`] (which joins the
/// node thread on drop) — for tests that split the client across a writer thread and a reader thread
/// (the non-blocking back-pressure burst, the counting-clock drift oracle). L3.1a default wiring:
/// `SystemClock` + a large timeout so liveness never interferes.
pub fn start_split(token: &[u8], log_capacity: usize) -> (TcpStream, SessionStopper) {
    start_split_with_clock(
        token,
        log_capacity,
        SystemClock::new(),
        LARGE_TIMEOUT,
        IdleStrategy::BusySpin,
    )
}

/// Split-client variant of [`SessionHarness::start_with_clock`].
pub fn start_split_with_clock<C: Clock + Send + 'static>(
    token: &[u8],
    log_capacity: usize,
    clock: C,
    timeout: Duration,
    idle: IdleStrategy,
) -> (TcpStream, SessionStopper) {
    let (client, server) = loopback_pair();
    let stop = Arc::new(AtomicBool::new(false));
    let handle = spawn_node(
        server,
        token.to_vec(),
        log_capacity,
        clock,
        Some(timeout),
        idle,
        Arc::clone(&stop),
    );
    (
        client,
        SessionStopper {
            stop,
            handle: Some(handle),
        },
    )
}

/// Split-client variant driven by a read-[`CountingClock`] — the L3.1b structural drift oracle
/// (design §11). Returns the client, the stopper, and the clock handle whose `read_count()` is the
/// observable. The clock reports a fixed value below `timeout`, so the node never times out mid-burst.
pub fn start_split_counting(
    token: &[u8],
    log_capacity: usize,
    timeout: Duration,
    idle: IdleStrategy,
) -> (TcpStream, SessionStopper, CountingClock) {
    let clock = CountingClock::new(1); // a fixed, small monotonic value — never crosses `timeout`.
    let (client, stopper) = start_split_with_clock(token, log_capacity, clock.clone(), timeout, idle);
    (client, stopper, clock)
}

/// Owns stop+join for a harness whose client stream was split out. Dropping it stops the node.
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
