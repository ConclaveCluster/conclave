//! The L3.1a thin-client command layer probe (SPEC §12 rung L3.1a, §8 D5), metric `session-tcp-rt`.
//!
//! This measures a real cross-PROCESS, framed-SESSION round-trip over TCP THROUGH THE REAL
//! [`conclave_core::session_node::SessionNode`] composition root (the L3.1a product code): the driver
//! process performs the D15 `SESSION_CONNECT` handshake (with the known token — session OPEN before
//! measurement), then each measured `round_trip` sends `SESSION_COMMAND{session_id, seq++, ADD key=0
//! operand=1}` and reads back `SESSION_RESPONSE{seq, value}`, verifying the echoed `seq` AND that
//! `value` equals a driver-local running count (state-entangled — stronger than an identity echo). So
//! the drift gate can diff the L3.1a layer against the RECOMPOSED PRIOR (`log-apply-rt` ⊕
//! `tcp-loopback-rt`, D4; `inproc-ring-rt` ⊕ `tcp-loopback-rt`, D12; ENVELOPE §2).
//!
//! # The cross-process architecture (the anti-phantom, S0.4 / L3.0 lineage)
//!
//! The DRIVER owns the listener: [`SessionTcpProbe::spawn_with`] binds `127.0.0.1:0`, spawns the
//! `conclave-node --connect <addr> [--corrupt]` child PROCESS, completes a BOUNDED accept handshake
//! (non-blocking `accept` polled against a deadline, `try_wait`-ing the child so a child that dies or
//! never connects fails construction closed), sets `TCP_NODELAY` + a bounded read timeout, then does
//! the SESSION_CONNECT handshake. The child connects back and runs the REAL `SessionNode` over the
//! stream (identity apply, BusySpin idle — a parked node would inflate the round-trip tail).
//!
//! # Anti-phantom contract (three axes a same-process/stub fake cannot satisfy)
//!
//! [`SessionTcpProbe::round_trip`] verifies the response against a driver-local running count ALWAYS —
//! it is transform-UNAWARE. First: a `--corrupt` child ([`with_corrupt_node`](SessionTcpProbe::with_corrupt_node))
//! runs a corrupting session-serve loop that responds with the perturbed applied value, so every sample
//! mismatches (a lost sample) — the mandatory negative, proving the round-trip genuinely crosses the
//! node's append-and-apply. Second: the child's pid ([`child_pid`](SessionTcpProbe::child_pid)) differs
//! from the driver's. Third: SIGKILL-ing that pid mid-run breaks the connection so the next round-trip
//! fails within the bounded read timeout. `floor --probe session` instantiates the real identity path
//! (production); the corrupt node is reachable ONLY via the test seam — no phantom-in-production.
//!
//! # D9 / D11 (pure std, cloud-native)
//!
//! Pure `std::net` — no new dependency; a plain loopback TCP socket is unprivileged, default-seccomp-
//! safe, gVisor-supported, and cross-pod. The measured round-trip allocates nothing (reused fixed-size
//! frame buffers, a `Copy` seq/counter).

use std::io::{self, Read, Write};
use std::net::{Shutdown, TcpListener, TcpStream};
use std::path::PathBuf;
use std::process::{Child, Command};
use std::time::{Duration, Instant};

use conclave_core::command::ADD_OPCODE;
use conclave_core::frame::{FRAME_HEADER_LEN, FRAME_VERSION};
use conclave_core::session::{
    REASON_OPEN, SESSION_COMMAND_PAYLOAD_LEN, SESSION_EVENT_FRAME_LEN, SESSION_RESPONSE_FRAME_LEN, TYP_SESSION_COMMAND,
    TYP_SESSION_CONNECT, TYP_SESSION_EVENT, TYP_SESSION_RESPONSE,
};

use crate::harness::{Probe, ProbeError, samples_for_rate};

/// The metric id this probe records under — the artifact `metric` and the drift baseline filename stem.
pub const SESSION_TCP_METRIC: &str = "session-tcp-rt";

/// The node's constant token — the D15 closed default (design §2). The driver presents EXACTLY these
/// bytes in the `SESSION_CONNECT` handshake; the `conclave-node` child injects the SAME token into its
/// `ConstantToken`. Shared here so the driver and the child agree on the one valid credential.
pub const SESSION_TOKEN: &[u8] = b"conclave-l31a-node-secret-token";

/// The fixed offered-rate grid (round-trips/sec) the session layer is swept over, strictly ascending —
/// the `tcp-loopback-rt` grid (a framed-session round-trip is TCP-bottlenecked, the same two-syscall
/// kernel round-trip class). The committed baseline `bench/baselines/session-tcp-rt.json` is recorded
/// on the D10 AUTHORITATIVE environment (SPEC §8 D10, two-stage N=7×M=3 on an ephemeral pinned
/// `c7g.xlarge`) under BusySpin via `just record-baseline session bench/baselines/session-tcp-rt.json`,
/// NOT a dev box; the first recording validates + prunes any non-reproducible high point (the udp/tcp
/// 400k/800k precedent). 10k is the loaded-box low anchor (sustains under a parallel `just test`), 50k
/// the reproducible sustained edge, 400k/800k UNSUSTAINABLE (bracketing the ceiling + guaranteeing the
/// AC7 `RUN INVALID`). A fixed grid also guarantees the baseline and a candidate share offered rates.
pub const SESSION_TCP_OFFERED_RATES_OPS_PER_SEC: &[u64] = &[10_000, 50_000, 400_000, 800_000];

/// Upper bound on how long one round-trip waits for its reply before recording a lost sample — turns a
/// dead/killed node into a `LostSample` rather than a hang (the L3.0/udp lineage). A same-host framed
/// round-trip lands in microseconds, so this is only reached when the node is gone.
const READ_TIMEOUT: Duration = Duration::from_secs(1);

/// How long [`SessionTcpProbe::spawn_with`] waits for the freshly spawned child to `connect` back before
/// failing construction closed. Generous so a cold box under heavy parallel load still connects in time.
const ACCEPT_TIMEOUT: Duration = Duration::from_secs(5);

/// Poll backoff between non-blocking `accept` attempts while awaiting the child's connection.
const ACCEPT_POLL_INTERVAL: Duration = Duration::from_millis(1);

/// How long `Drop` waits for the child to observe the shutdown (EOF) and exit before SIGKILL.
const STOP_TIMEOUT: Duration = Duration::from_secs(2);

/// Poll backoff between `try_wait` checks while `Drop` waits for the child to exit.
const STOP_POLL_INTERVAL: Duration = Duration::from_millis(1);

/// The child node binary target name (built alongside `floor` in `target/<profile>/`, where
/// `measure-cloud.sh` also ships it).
const NODE_BIN_NAME: &str = "conclave-node";

/// Default child-log capacity for [`SessionTcpProbe::new`] / [`with_corrupt_node`] — sized for the
/// direct-probe crossing tests (a few thousand 24-byte command appends). 8 MiB (≈ 349k round-trips) is
/// generous margin, pre-touched in sub-millisecond time. The `floor` binary passes the workload-sized
/// capacity from [`session_log_capacity_for_sweep`] instead (the D10 recording's millions of round-trips).
const DEFAULT_LOG_CAPACITY_BYTES: usize = 8 * 1024 * 1024;

/// A command frame is the 8-byte header + the 16-byte command payload = 24 bytes (already 8-aligned),
/// the per-round-trip append size used to size the child log to the whole sweep workload.
const COMMAND_FRAME_BYTES: usize = 24;

/// Slack added to the workload-sized log capacity — a safety margin over the exact append count.
const LOG_CAPACITY_SLACK_BYTES: usize = 64 * 1024;

/// Full `SESSION_COMMAND` frame length: 8-byte header + 32-byte payload (session_id + seq + command).
const SESSION_COMMAND_FRAME_LEN: usize = FRAME_HEADER_LEN + SESSION_COMMAND_PAYLOAD_LEN;

/// The workload-sized child-log capacity for a sweep (mirrors `log_apply`'s `log_capacity_for_sweep`):
/// enough retained bytes to hold EVERY round-trip's 24-byte append across the whole grid — `Σ_rates
/// (warmup + samples_for_rate(rate, n_ceiling)) × 24 + slack`. The child log never wraps/truncates
/// (L2 lineage), so it must hold the entire sweep; the `floor` session arm passes the result to
/// [`SessionTcpProbe::with_log_capacity`], which forwards it to the child.
pub fn session_log_capacity_for_sweep(rates: &[u64], n_ceiling: u64, warmup: u64) -> usize {
    let round_trips: u64 = rates
        .iter()
        .map(|&rate| warmup.saturating_add(samples_for_rate(rate, n_ceiling)))
        .fold(0u64, |acc, count| acc.saturating_add(count));
    (round_trips as usize)
        .saturating_mul(COMMAND_FRAME_BYTES)
        .saturating_add(LOG_CAPACITY_SLACK_BYTES)
}

/// A real cross-process, framed-session TCP round-trip probe (the CLIENT/driver).
///
/// Owns the driver's accepted `TcpStream` (the one `round_trip` writes and reads), the assigned
/// `session_id` (from the handshake), reused fixed-size frame buffers (zero per-op alloc), and a handle
/// to the spawned `conclave-node` child. Dropping the probe shuts the connection down (the child sees
/// EOF and exits), then reaps the child (SIGKILL as a last resort) so no node process leaks.
pub struct SessionTcpProbe {
    /// The driver's accepted, connected loopback stream — the SAME one `round_trip` writes and reads.
    stream: TcpStream,
    /// The session id the node assigned in the handshake (echoed into every command; the node checks it).
    session_id: u64,
    /// The next command `seq` (strictly monotonic per the session's exactly-once rule).
    next_seq: u64,
    /// The expected post-apply `reg[0]` — a driver-local monotonic count (each round applies `ADD +1`),
    /// mirroring the node's state. The response `value` must equal this (state-entangled anti-phantom).
    next_expected: u64,
    /// Reused command-frame send buffer (40 bytes) — no per-op heap allocation.
    command_buf: [u8; SESSION_COMMAND_FRAME_LEN],
    /// Reused response-frame receive buffer (24 bytes) — no per-op heap allocation.
    response_buf: [u8; SESSION_RESPONSE_FRAME_LEN],
    /// The spawned `conclave-node` child, retired on `Drop`.
    child: Child,
}

impl SessionTcpProbe {
    /// Production constructor: an identity node (the `conclave-node` child runs the REAL `SessionNode`
    /// with the default child-log capacity). Fallible because locating the binary, binding the listener,
    /// spawning the child, completing the accept handshake, and the SESSION_CONNECT handshake can each
    /// fail. This is what the direct-probe crossing tests instantiate.
    pub fn new() -> io::Result<SessionTcpProbe> {
        Self::spawn_with(false, DEFAULT_LOG_CAPACITY_BYTES)
    }

    /// Production constructor with a workload-SIZED child log: the `floor` session arm computes
    /// `log_capacity` from the grid / `--n` / `--warmup` via [`session_log_capacity_for_sweep`] and
    /// forwards it to the child, so a millions-of-round-trips sweep never wedges the child's non-wrapping
    /// log. Identity node, BusySpin idle (the committed baseline regime).
    pub fn with_log_capacity(log_capacity: usize) -> io::Result<SessionTcpProbe> {
        Self::spawn_with(false, log_capacity)
    }

    /// Test-seam constructor (the anti-phantom mandatory negative): spawns `conclave-node --corrupt`,
    /// whose corrupting session-serve loop authenticates + handshakes normally but responds with the
    /// perturbed applied value. Because [`round_trip`](SessionTcpProbe::round_trip) is transform-UNAWARE,
    /// every sample mismatches and the run is a lost sample — proof the round-trip crosses append + apply.
    pub fn with_corrupt_node() -> io::Result<SessionTcpProbe> {
        Self::spawn_with(true, DEFAULT_LOG_CAPACITY_BYTES)
    }

    /// The OS process id of the spawned `conclave-node` child. Distinct from the driver's
    /// `std::process::id()` — the proof that the node is a SEPARATE process (the S0.4 / L3.0 lineage).
    pub fn child_pid(&self) -> u32 {
        self.child.id()
    }

    /// The single place construction happens; the constructors delegate here. Resolves the node binary
    /// FIRST (fail closed before any socket is bound), binds the driver's listener, spawns the child,
    /// completes the bounded accept handshake, sets `TCP_NODELAY` + a bounded read timeout, then
    /// performs the SESSION_CONNECT handshake with the known token (session OPEN before measurement).
    fn spawn_with(corrupt: bool, log_capacity: usize) -> io::Result<SessionTcpProbe> {
        let node_bin = resolve_node_binary()?;

        // The DRIVER owns the listener: bind loopback + an ephemeral port, learn it synchronously.
        let listener = TcpListener::bind("127.0.0.1:0")?;
        let local_addr = listener.local_addr()?;

        // Spawn `conclave-node --connect <addr> [--corrupt] [--log-capacity <bytes>]`.
        let mut command = Command::new(&node_bin);
        command.arg("--connect").arg(local_addr.to_string());
        if corrupt {
            command.arg("--corrupt");
        } else {
            command.arg("--log-capacity").arg(log_capacity.to_string());
        }
        let mut child = command.spawn().map_err(|error| {
            io::Error::new(
                error.kind(),
                format!(
                    "failed to spawn the conclave-node child {}: {error}",
                    node_bin.display()
                ),
            )
        })?;

        // Bounded accept = the ready handshake. On any failure, reap the child so construction never
        // leaks a process (before the probe owns it, its Drop cannot).
        let stream = match accept_child(&listener, &mut child) {
            Ok(stream) => stream,
            Err(error) => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(error);
            }
        };
        drop(listener);

        // The accepted stream is blocking by default; make it explicit (the bounded read timeout below
        // only has meaning in blocking mode), then anti-Nagle + the bounded timeout.
        if let Err(error) = configure_stream(&stream) {
            let _ = child.kill();
            let _ = child.wait();
            return Err(error);
        }

        let mut probe = SessionTcpProbe {
            stream,
            session_id: 0,
            next_seq: 1,
            next_expected: 0,
            command_buf: [0u8; SESSION_COMMAND_FRAME_LEN],
            response_buf: [0u8; SESSION_RESPONSE_FRAME_LEN],
            child,
        };

        // The D15 SESSION_CONNECT handshake with the KNOWN token — session OPEN before measurement. A
        // rejected/absent OPEN fails construction closed (proving the fail-closed auth admitted the token).
        match probe.handshake() {
            Ok(session_id) => probe.session_id = session_id,
            Err(error) => {
                // Drop will reap the child; return the handshake failure.
                return Err(error);
            }
        }
        Ok(probe)
    }

    /// Send `SESSION_CONNECT{SESSION_TOKEN}` and read the `SESSION_EVENT` reply, returning the assigned
    /// `session_id` on `REASON_OPEN`. A rejected/malformed/absent reply is a fail-closed construction error.
    fn handshake(&mut self) -> io::Result<u64> {
        let mut connect = [0u8; FRAME_HEADER_LEN + 64];
        let connect_len = FRAME_HEADER_LEN + SESSION_TOKEN.len();
        assert!(
            connect_len <= connect.len(),
            "the node token must fit the handshake buffer"
        );
        write_frame_header(&mut connect[..FRAME_HEADER_LEN], connect_len, TYP_SESSION_CONNECT);
        connect[FRAME_HEADER_LEN..connect_len].copy_from_slice(SESSION_TOKEN);
        self.stream.write_all(&connect[..connect_len])?;

        let mut event = [0u8; SESSION_EVENT_FRAME_LEN];
        self.stream.read_exact(&mut event)?;
        // Validate the event frame: version, typ, and the OPEN reason (payload reason byte @ header+8).
        if event[4] != FRAME_VERSION || event[5] != TYP_SESSION_EVENT {
            return Err(io::Error::other(
                "session handshake: reply was not a SESSION_EVENT frame",
            ));
        }
        let reason = event[FRAME_HEADER_LEN + 8];
        if reason != REASON_OPEN {
            return Err(io::Error::other(
                "session handshake: the node did not OPEN the session (auth rejected the token)",
            ));
        }
        let session_id = u64::from_le_bytes(event[FRAME_HEADER_LEN..FRAME_HEADER_LEN + 8].try_into().unwrap());
        if session_id == 0 {
            return Err(io::Error::other(
                "session handshake: OPEN carried a zero session_id (the reject sentinel)",
            ));
        }
        Ok(session_id)
    }
}

impl Probe for SessionTcpProbe {
    fn metric(&self) -> &str {
        SESSION_TCP_METRIC
    }

    fn round_trip(&mut self) -> Result<(), ProbeError> {
        let seq = self.next_seq;
        self.next_seq = self.next_seq.wrapping_add(1);
        // Each round applies `ADD key=0 operand=1`, so the node's post-apply reg[0] is the running
        // round-trip count — the value the response must carry (verification is transform-UNAWARE).
        self.next_expected = self.next_expected.wrapping_add(1);
        let expected = self.next_expected;

        // Frame COMMAND{session_id, seq, ADD key=0 operand=1} into the reused buffer and write it.
        build_command_frame(&mut self.command_buf, self.session_id, seq);
        if self.stream.write_all(&self.command_buf).is_err() {
            return Err(ProbeError::new("session command write failed"));
        }

        // Read the 24-byte RESPONSE frame (bounded by the read timeout) and verify it. Transform-UNAWARE:
        // a corrupting node returns a perturbed value, detected as a lost sample; a read error means the
        // node is gone (the kill test) or a timeout fired.
        if self.stream.read_exact(&mut self.response_buf).is_err() {
            return Err(ProbeError::new("session response read timed out or failed"));
        }
        if self.response_buf[4] != FRAME_VERSION || self.response_buf[5] != TYP_SESSION_RESPONSE {
            return Err(ProbeError::new("session response was not a SESSION_RESPONSE frame"));
        }
        let echoed_seq = u64::from_le_bytes(
            self.response_buf[FRAME_HEADER_LEN..FRAME_HEADER_LEN + 8]
                .try_into()
                .unwrap(),
        );
        let value = u64::from_le_bytes(
            self.response_buf[FRAME_HEADER_LEN + 8..FRAME_HEADER_LEN + 16]
                .try_into()
                .unwrap(),
        );
        if echoed_seq == seq && value == expected {
            Ok(())
        } else {
            Err(ProbeError::new(
                "session response seq/value mismatch (corrupted or lost round-trip)",
            ))
        }
    }
}

impl Drop for SessionTcpProbe {
    fn drop(&mut self) {
        // Close the connection so the node's ingress reads EOF and its duty loop returns.
        let _ = self.stream.shutdown(Shutdown::Both);
        // Bounded wait for a graceful exit, then SIGKILL as a last resort, so no node process leaks
        // across the many probes a sweep creates. Every operation is best-effort (a Drop must not panic).
        let deadline = Instant::now() + STOP_TIMEOUT;
        loop {
            match self.child.try_wait() {
                Ok(Some(_)) => break,
                Ok(None) if Instant::now() >= deadline => {
                    let _ = self.child.kill();
                    let _ = self.child.wait();
                    break;
                }
                Ok(None) => std::thread::sleep(STOP_POLL_INTERVAL),
                Err(_) => break,
            }
        }
    }
}

/// Set the accepted stream blocking, anti-Nagle (`TCP_NODELAY`), and a bounded read timeout so a
/// lost/late reply becomes a `LostSample`, never a hang (the udp/L3.0 lineage).
fn configure_stream(stream: &TcpStream) -> io::Result<()> {
    stream.set_nonblocking(false)?;
    stream.set_nodelay(true)?;
    stream.set_read_timeout(Some(READ_TIMEOUT))?;
    Ok(())
}

/// Write an 8-byte frame header into `header` (`header.len() == FRAME_HEADER_LEN`): `len` (LE i32) @0,
/// `FRAME_VERSION` @4, `typ` @5, require-zero pad @6..8.
fn write_frame_header(header: &mut [u8], frame_len: usize, typ: u8) {
    header[0..4].copy_from_slice(&(frame_len as i32).to_le_bytes());
    header[4] = FRAME_VERSION;
    header[5] = typ;
    header[6] = 0;
    header[7] = 0;
}

/// Build the 40-byte `SESSION_COMMAND{session_id, seq, ADD key=0 operand=1}` frame into `buf` (design
/// §1/§4): the header + payload (`session_id` LE @8, `seq` LE @16, the 16-byte command record @24 —
/// `ADD` opcode @24, key 0 @25, require-zero pad @26..32, operand 1 LE @32).
fn build_command_frame(buf: &mut [u8; SESSION_COMMAND_FRAME_LEN], session_id: u64, seq: u64) {
    write_frame_header(
        &mut buf[..FRAME_HEADER_LEN],
        SESSION_COMMAND_FRAME_LEN,
        TYP_SESSION_COMMAND,
    );
    buf[8..16].copy_from_slice(&session_id.to_le_bytes());
    buf[16..24].copy_from_slice(&seq.to_le_bytes());
    // The 16-byte command record @24..40.
    buf[24] = ADD_OPCODE;
    buf[25] = 0; // key 0
    buf[26..32].fill(0); // require-zero command pad
    buf[32..40].copy_from_slice(&1u64.to_le_bytes()); // operand 1, little-endian
}

/// Complete the ready handshake: poll the driver's listener for the child's connection against an
/// explicit deadline, `try_wait`-ing the child each iteration so a child that dies or never connects
/// fails construction closed (the shm `await_ready` discipline, never a fixed sleep).
fn accept_child(listener: &TcpListener, child: &mut Child) -> io::Result<TcpStream> {
    listener.set_nonblocking(true)?;
    let deadline = Instant::now() + ACCEPT_TIMEOUT;
    loop {
        match listener.accept() {
            Ok((stream, _peer)) => return Ok(stream),
            Err(error) if error.kind() == io::ErrorKind::WouldBlock => {
                if let Ok(Some(status)) = child.try_wait() {
                    return Err(io::Error::other(format!(
                        "conclave-node child exited before connecting (status: {status})"
                    )));
                }
                if Instant::now() >= deadline {
                    return Err(io::Error::new(
                        io::ErrorKind::TimedOut,
                        "conclave-node child did not connect within the handshake deadline",
                    ));
                }
                std::thread::sleep(ACCEPT_POLL_INTERVAL);
            }
            Err(error) => return Err(error),
        }
    }
}

/// Locate the `conclave-node` child binary next to the running binary (`target/<profile>/conclave-node`,
/// where `floor` sits and where `measure-cloud.sh` ships it), else one level up (covers a test binary in
/// `target/<profile>/deps/`). A missing binary is a hard, fail-closed construction error (no stub).
/// Mirrors the tcp/shm resolvers.
fn resolve_node_binary() -> io::Result<PathBuf> {
    let exe = std::env::current_exe()?;
    let dir = exe
        .parent()
        .ok_or_else(|| io::Error::other("the running binary has no parent directory"))?;

    let mut candidates = vec![dir.join(NODE_BIN_NAME)];
    if let Some(parent) = dir.parent() {
        candidates.push(parent.join(NODE_BIN_NAME));
    }
    for candidate in candidates {
        if candidate.is_file() {
            return Ok(candidate);
        }
    }
    Err(io::Error::new(
        io::ErrorKind::NotFound,
        format!(
            "could not locate the `{NODE_BIN_NAME}` binary next to {} or its parent directory",
            exe.display()
        ),
    ))
}
