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
//! # The EXTERNAL-NODE mode ([`SessionTcpListener`], L3.C M1 → D7)
//!
//! Spawning a child is impossible ACROSS A CONTAINER BOUNDARY — and separating the busy-spinning DRIVER
//! from the quota'd NODE is precisely what stops the pacer from burning the node's CFS budget and
//! manufacturing a false refutation of D13. So the driver can instead bind a KNOWN address, ANNOUNCE it,
//! and await a node that somebody else started: same handshake, same measured round-trip, no child. The
//! SPAWN path stays the DEFAULT and is byte-identical — the committed `session-tcp-rt` baseline is
//! recorded through it.
//!
//! **M9 then killed the TWO-CONTAINER version of that fix under gVisor** (measured, not read): a driver
//! and a node in one runsc pod land in ONE *unlimited* sandbox scope under ONE shared pod quota, so the
//! separation does not exist there at all. The session cells therefore become TWO PODS (D7) — which means
//! the driver must bind a routable address (`--listen-addr`, the downward API's `status.podIP`), and the
//! round-trip crosses a CNI/veth hop. That is a DIFFERENT PHYSICAL PATH, so it is a different metric
//! ([`SESSION_POD2POD_METRIC`]), derived from the bind address and not from anything an operator types.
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

use std::io::{self, BufRead, BufReader, Read, Write};
use std::net::{IpAddr, Ipv4Addr, Shutdown, SocketAddr, TcpListener, TcpStream};
use std::path::PathBuf;
use std::process::{Child, ChildStdout, Command, Stdio};
use std::time::{Duration, Instant};

use conclave_core::command::ADD_OPCODE;
use conclave_core::frame::{FRAME_HEADER_LEN, FRAME_VERSION};
use conclave_core::session::{
    REASON_OPEN, SESSION_COMMAND_PAYLOAD_LEN, SESSION_EVENT_FRAME_LEN, SESSION_RESPONSE_FRAME_LEN, TYP_SESSION_COMMAND,
    TYP_SESSION_CONNECT, TYP_SESSION_EVENT, TYP_SESSION_RESPONSE,
};

use crate::harness::{Probe, ProbeError, samples_for_rate};
use crate::probes::repl::{
    CELL2_CONFIGURED_MEMBERS, CommitRule, FOLLOWER_JOIN_TIMEOUT, derive_venue, parse_peer_identity_line,
    session_repl_metric,
};
use crate::probes::tcp::{IDENTITY_PREAMBLE_TIMEOUT, canonical_ip, is_wildcard};

/// The metric id the LOOPBACK session layer records under — the artifact `metric` and the drift baseline
/// filename stem. **The committed `bench/baselines/session-tcp-rt.json` is this id**, and the differ KEYS
/// ON `metric`.
pub const SESSION_TCP_METRIC: &str = "session-tcp-rt";

/// The metric id the TWO-POD session layer records under (design D7).
///
/// **A pod-to-pod path must NEVER be recorded under the committed loopback baseline's id.** The differ
/// keys on `metric`, so a `session-pod2pod-rt` curve wearing the `session-tcp-rt` name would be diffed
/// against a baseline measured over a different physical path (loopback, no CNI/veth hop) and the ~10–30 µs
/// the hop costs would be published as a REGRESSION of the layer — or, worse, silently absorbed into the
/// D10 ruler on the next recording.
pub const SESSION_POD2POD_METRIC: &str = "session-pod2pod-rt";

/// Which metric a session sweep records under, **DERIVED FROM THE PHYSICAL PATH the packets take** — never
/// from a flag the operator could forget or mistype.
///
/// A driver bound to a LOOPBACK address can only be reached from its own network namespace (its own pod),
/// so the measured round-trip is the loopback path the committed baseline was recorded over. A driver bound
/// to its POD IP is reachable from another pod, so the round-trip crosses the CNI/veth hop — a different
/// path, and therefore a different metric. The geometry decides the id, so recording a pod-to-pod number
/// under the loopback baseline's name is not something an operator can do by forgetting a flag.
pub fn session_metric_for(bind_addr: IpAddr) -> &'static str {
    // CANONICALISED (`probes::tcp::canonical_ip`), and this is the fail-OPEN case, not a tidiness one:
    // `[::ffff:127.0.0.1]` is not `::1`, so a naive `is_loopback()` calls a genuinely-loopback bind
    // ROUTABLE and this function then files a loopback curve under `session-pod2pod-rt` — a name whose
    // baseline was recorded across a CNI/veth hop. The wildcard guard admits that address (it is not
    // unspecified either), so `--listen-addr [::ffff:127.0.0.1]` reached it by TYPING, which is exactly
    // what the docstring above promises cannot happen.
    if canonical_ip(bind_addr).is_loopback() {
        SESSION_TCP_METRIC
    } else {
        SESSION_POD2POD_METRIC
    }
}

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

/// DEFAULT upper bound on how long one round-trip waits for its reply before recording a lost sample —
/// turns a dead/killed node into a `LostSample` rather than a hang (the L3.0/udp lineage). A same-host
/// framed round-trip lands in microseconds, so this is only reached when the node is gone.
///
/// The committed `session-tcp-rt` baseline was recorded under THIS value, so it is the default the
/// `floor` binary uses whenever `--read-timeout` is absent. The flag exists for the L3.C pod venue
/// (M3): under a CFS quota a single throttle stall can exceed one second, and a lost sample voids the
/// WHOLE rate — deleting the exact tail the cell was run to measure (the histogram itself holds 60 s).
pub const DEFAULT_READ_TIMEOUT: Duration = Duration::from_secs(1);

/// How long [`SessionTcpProbe::spawn_with`] waits for the freshly spawned child to `connect` back before
/// failing construction closed. Generous so a cold box under heavy parallel load still connects in time.
const ACCEPT_TIMEOUT: Duration = Duration::from_secs(5);

/// Poll backoff between non-blocking `accept` attempts while awaiting the child's connection.
const ACCEPT_POLL_INTERVAL: Duration = Duration::from_millis(1);

/// How long `Drop` waits for the child to observe the shutdown (EOF) and exit before SIGKILL.
const STOP_TIMEOUT: Duration = Duration::from_secs(2);

/// How long [`SessionTcpProbe::finish_leader_child`] waits for the CELL-2 leader child to exit before
/// SIGKILL. Well above the ~6 s a healthy child needs (its duty loop returns on the client's EOF, its
/// bounded follower-ack drain runs, it prints its report), so it can never false-refuse a live cell —
/// it exists only so a WEDGED child fails the cell instead of hanging the paid box until the
/// cloud-init self-destruct backstop.
const LEADER_CHILD_EXIT_TIMEOUT: Duration = Duration::from_secs(30);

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
    /// The `conclave-node` child this probe SPAWNED, retired on `Drop`. `None` in EXTERNAL-NODE mode
    /// ([`SessionTcpListener`]), where the node is a process in another CONTAINER that this driver did
    /// not spawn and must not reap.
    child: Option<Child>,
    /// The CELL-2 leader child's piped stdout, after its venue announcement has been consumed. `None`
    /// for every other geometry (stdout stays inherited there). [`finish_leader_child`] drains the rest
    /// — the `REPL …` exit report — onto this process's stdout, so the launcher's log carries it.
    ///
    /// [`finish_leader_child`]: SessionTcpProbe::finish_leader_child
    child_stdout: Option<BufReader<ChildStdout>>,
    /// The metric this probe's curve is recorded under — [`SESSION_TCP_METRIC`] for every loopback
    /// topology (the spawn path and a same-pod listener), [`SESSION_POD2POD_METRIC`] when the driver bound
    /// a routable pod IP and the node reached it across the CNI. DERIVED from the bind address
    /// ([`session_metric_for`]), never chosen.
    metric: &'static str,
}

impl SessionTcpProbe {
    /// Production constructor: an identity node (the `conclave-node` child runs the REAL `SessionNode`
    /// with the default child-log capacity and the default read deadline). Fallible because locating the
    /// binary, binding the listener, spawning the child, completing the accept handshake, and the
    /// SESSION_CONNECT handshake can each fail. This is what the direct-probe crossing tests instantiate.
    pub fn new() -> io::Result<SessionTcpProbe> {
        Self::spawn_with(false, DEFAULT_LOG_CAPACITY_BYTES, DEFAULT_READ_TIMEOUT, None)
    }

    /// Production constructor with a workload-SIZED child log and an explicit client read deadline: the
    /// `floor` session arm computes `log_capacity` from the grid / `--n` / `--warmup` via
    /// [`session_log_capacity_for_sweep`] and forwards it to the child, so a millions-of-round-trips
    /// sweep never wedges the child's non-wrapping log; `read_timeout` is [`DEFAULT_READ_TIMEOUT`]
    /// unless `--read-timeout` moved it (M3). Identity node, BusySpin idle (the committed baseline
    /// regime).
    pub fn spawning_node(log_capacity: usize, read_timeout: Duration) -> io::Result<SessionTcpProbe> {
        Self::spawn_with(false, log_capacity, read_timeout, None)
    }

    /// **L4.1b CELL 2** (`floor --probe session --follower-peer <ip:port>`, design §F2): the identical
    /// DEFAULT spawn path — the exact loopback venue the committed `session-tcp-rt` baseline was recorded
    /// through, so the D4 basis is honest — except that the spawned child additionally receives
    /// `--follower-peer` and composes a `LeaderNode` instead of a `SessionNode`. The measured client edge
    /// is therefore the same one, with the leader's duty cycle carrying two extra polls; that added duty
    /// is the ONE variable this cell changes.
    ///
    /// The artifact's metric is DERIVED, never chosen: only the CHILD talks to box B, so it announces the
    /// peer's IMDS-authenticated identity on stdout and THIS driver runs `session_repl_metric` over that
    /// fact and its own IMDS read (RC8 — facts travel, labels are derived). A cross-AZ venue, a
    /// same-instance pair, or any failed read REFUSES construction.
    pub fn spawning_leader(
        log_capacity: usize,
        read_timeout: Duration,
        follower_peer: SocketAddr,
        follower_connect_timeout: Duration,
    ) -> io::Result<SessionTcpProbe> {
        Self::spawn_with(
            false,
            log_capacity,
            read_timeout,
            Some((follower_peer, follower_connect_timeout)),
        )
    }

    /// Test-seam constructor (the anti-phantom mandatory negative): spawns `conclave-node --corrupt`,
    /// whose corrupting session-serve loop authenticates + handshakes normally but responds with the
    /// perturbed applied value. Because [`round_trip`](SessionTcpProbe::round_trip) is transform-UNAWARE,
    /// every sample mismatches and the run is a lost sample — proof the round-trip crosses append + apply.
    pub fn with_corrupt_node() -> io::Result<SessionTcpProbe> {
        Self::spawn_with(true, DEFAULT_LOG_CAPACITY_BYTES, DEFAULT_READ_TIMEOUT, None)
    }

    /// The OS process id of the `conclave-node` child this probe SPAWNED — distinct from the driver's
    /// `std::process::id()`, the proof that the node is a SEPARATE process (the S0.4 / L3.0 lineage).
    ///
    /// `None` in EXTERNAL-NODE mode ([`SessionTcpListener`]): there is no child, because the node runs in
    /// another container. An honest `None` rather than a `0` sentinel — the anti-phantom tests feed this
    /// pid to `kill(1)`, and a sentinel there would be a live footgun.
    pub fn child_pid(&self) -> Option<u32> {
        self.child.as_ref().map(Child::id)
    }

    /// The single place SPAWN-mode construction happens; the spawn constructors delegate here. Resolves
    /// the node binary FIRST (fail closed before any socket is bound), binds the driver's listener,
    /// spawns the child, completes the bounded accept handshake, sets `TCP_NODELAY` + the bounded read
    /// timeout, then performs the SESSION_CONNECT handshake with the known token (session OPEN before
    /// measurement).
    fn spawn_with(
        corrupt: bool,
        log_capacity: usize,
        read_timeout: Duration,
        follower: Option<(SocketAddr, Duration)>,
    ) -> io::Result<SessionTcpProbe> {
        let node_bin = resolve_node_binary()?;

        // The DRIVER owns the listener: bind loopback + an ephemeral port, learn it synchronously.
        let listener = TcpListener::bind("127.0.0.1:0")?;
        let local_addr = listener.local_addr()?;

        // Spawn `conclave-node --connect <addr> [--corrupt] [--log-capacity <bytes>] [--follower-peer …]`.
        let mut command = Command::new(&node_bin);
        command.arg("--connect").arg(local_addr.to_string());
        if corrupt {
            command.arg("--corrupt");
        } else {
            command.arg("--log-capacity").arg(log_capacity.to_string());
        }
        if let Some((peer, connect_timeout)) = follower {
            command.arg("--follower-peer").arg(peer.to_string());
            // ONE knob bounds BOTH of the child's REFUSED-connection retries: its connect-back to this
            // driver (which has already bound, so the first attempt succeeds) and its dial to box B,
            // whose re-accept loop is re-binding between runs and may still be booting before the first.
            command
                .arg("--connect-timeout")
                .arg(connect_timeout.as_secs().to_string());
            // CELL 2 ONLY: the child's stdout carries the peer-identity announcement this driver derives
            // the artifact's metric from, and the exit report the launcher reads. Every OTHER invocation
            // leaves stdout INHERITED, byte-identical to the path the committed baseline was recorded
            // through (a piped stdout the driver never drained could otherwise block a chatty child).
            command.stdout(Stdio::piped());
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

        // ★ THE ACCEPT DEADLINE IS COMPOSED, not a constant, when the child has a follower to reach. ★
        // A cell-2 child cannot connect back until it has DIALLED box B (retrying a refused connect for
        // `connect_timeout`), read TWO bounded preamble lines, and completed the JOIN — so the plain 5 s
        // would fire on nothing but cloud-init skew between two paid boxes, and it would blame the CHILD
        // for a slow box B. Every other geometry keeps the 5 s it has always had.
        let accept_timeout = match follower {
            Some((_, connect_timeout)) => {
                ACCEPT_TIMEOUT + connect_timeout + 2 * IDENTITY_PREAMBLE_TIMEOUT + FOLLOWER_JOIN_TIMEOUT
            }
            None => ACCEPT_TIMEOUT,
        };
        // Bounded accept = the ready handshake. On any failure, reap the child so construction never
        // leaks a process (before the probe owns it, its Drop cannot).
        let stream = match accept_child(&listener, &mut child, accept_timeout) {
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
        if let Err(error) = configure_stream(&stream, read_timeout) {
            let _ = child.kill();
            let _ = child.wait();
            return Err(error);
        }

        // The CLIENT EDGE is loopback in both geometries, so absent `--follower-peer` the metric is the
        // committed `session-tcp-rt` — the topology that baseline was recorded through, byte-identical.
        // WITH a follower peer the layer is a different one (the leader is replicating while it serves),
        // so it wears a DIFFERENT id, DERIVED from the peer identity the child authenticated.
        let Some((peer, _)) = follower else {
            return Self::handshake_over(stream, Some(child), SESSION_TCP_METRIC, None);
        };
        // The child announced the peer's identity BEFORE it connected back, so the line is already in the
        // pipe by the time the accept above returned — this read cannot block on a live child, and a
        // child that died instead of announcing reads as EOF and fails construction CLOSED.
        let mut stdout = BufReader::new(child.stdout.take().ok_or_else(|| {
            io::Error::other("the cell-2 leader child's stdout was not piped (the driver cannot derive its venue)")
        })?);
        let metric = match read_child_venue(&mut stdout, peer) {
            Ok(metric) => metric,
            Err(error) => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(error);
            }
        };
        Self::handshake_over(stream, Some(child), metric, Some(stdout))
    }

    /// Finish construction over an accepted, configured `stream`: assemble the probe (owning `child` in
    /// spawn mode, `None` in external-node mode) and complete the D15 SESSION_CONNECT handshake with the
    /// KNOWN token — session OPEN before measurement. A rejected/absent OPEN fails construction CLOSED
    /// (proving the fail-closed auth admitted the token, and refusing to measure a node that never
    /// opened a session). Shared by BOTH modes, so the external node crosses the identical handshake the
    /// committed baseline was recorded through.
    fn handshake_over(
        stream: TcpStream,
        child: Option<Child>,
        metric: &'static str,
        child_stdout: Option<BufReader<ChildStdout>>,
    ) -> io::Result<SessionTcpProbe> {
        let mut probe = SessionTcpProbe {
            stream,
            session_id: 0,
            next_seq: 1,
            next_expected: 0,
            command_buf: [0u8; SESSION_COMMAND_FRAME_LEN],
            response_buf: [0u8; SESSION_RESPONSE_FRAME_LEN],
            child,
            child_stdout,
            metric,
        };
        // Drop reaps any child, so an error here never leaks a process.
        probe.session_id = probe.handshake()?;
        Ok(probe)
    }

    /// **L4.1b CELL 2**: shut the client connection down, reap the leader child, RELAY its remaining
    /// stdout (the `REPL follower_durable=… append=… drained=… link_closed=… follower_capacity=… venue=…`
    /// exit report) onto this
    /// process's stdout, and FAIL if it exited non-zero.
    ///
    /// This is what carries the child's refusal out to the launcher. The child exits non-zero when its
    /// follower link closed mid-sweep or its durable frontier never advanced — a run whose product
    /// behaved CORRECTLY (D17: a dead follower never closes the client connection; from L5.0 a 2-member
    /// cluster that lost it also stops ANSWERING until a majority returns) but whose
    /// `session-tcp-repl-rt` LABEL would be false. Without this the driver would happily publish that
    /// curve. A no-op for every non-cell-2 geometry (no leader child ⇒ nothing to reap here; `Drop` still
    /// retires an ordinary spawned node).
    pub fn finish_leader_child(&mut self) -> Result<(), String> {
        let Some(mut stdout) = self.child_stdout.take() else {
            return Ok(()); // not a cell-2 probe
        };
        let Some(mut child) = self.child.take() else {
            return Ok(());
        };
        // Client EOF is what ends the child's duty loop; then it drains its in-flight acks and reports.
        let _ = self.stream.shutdown(Shutdown::Both);
        // A BOUNDED wait, then SIGKILL. A healthy child exits within ~6 s of the EOF (its duty loop
        // returns, its bounded ack drain runs, it prints), so this deadline cannot false-refuse one — but
        // an unbounded `wait()` on a wedged child would hang the paid box until the cloud-init
        // self-destruct backstop terminates it mid-campaign. A killed child's status is non-zero, which is
        // the honest verdict for a cell whose leader never finished.
        let status = match wait_for_child(&mut child, LEADER_CHILD_EXIT_TIMEOUT) {
            Some(status) => status,
            None => {
                let _ = child.kill();
                child
                    .wait()
                    .map_err(|error| format!("failed to reap the wedged cell-2 leader child: {error}"))?
            }
        };
        let mut report = String::new();
        stdout
            .read_to_string(&mut report)
            .map_err(|error| format!("failed to read the cell-2 leader child's exit report: {error}"))?;
        for line in report.lines() {
            println!("{line}");
        }
        if status.success() {
            return Ok(());
        }
        Err(format!(
            "the cell-2 leader child exited {:?}: its follower link closed mid-sweep, or the follower \
             never acked a byte. The product behaved correctly (D17: a dead follower never closes the \
             client connection; a 2-member cluster that lost it keeps ACCEPTING commands and stops \
             ANSWERING them until a majority returns), but this cell's replication label would be FALSE \
             — refusing to publish it. Child report:\n{report}",
            status.code()
        ))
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
        self.metric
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
        // Close the connection so the node's ingress reads EOF and its duty loop returns. In
        // EXTERNAL-NODE mode this is the ONLY shutdown signal the other container's node gets (we did
        // not spawn it and must not signal it) — and it is enough: the node exits on ingress EOF.
        let _ = self.stream.shutdown(Shutdown::Both);
        // Bounded wait for a graceful exit, then SIGKILL as a last resort, so no node process leaks
        // across the many probes a sweep creates. Every operation is best-effort (a Drop must not panic).
        let Some(child) = self.child.as_mut() else {
            return;
        };
        let deadline = Instant::now() + STOP_TIMEOUT;
        loop {
            match child.try_wait() {
                Ok(Some(_)) => break,
                Ok(None) if Instant::now() >= deadline => {
                    let _ = child.kill();
                    let _ = child.wait();
                    break;
                }
                Ok(None) => std::thread::sleep(STOP_POLL_INTERVAL),
                Err(_) => break,
            }
        }
    }
}

/// The EXTERNAL-NODE rendezvous (`floor --probe session --listen <port>`) — the M1 prerequisite.
///
/// M1's remedy for "the busy-spinning DRIVER burns the node's CFS quota and manufactures a false
/// refutation of D13" is a TWO-CONTAINER pod: the quota is applied to the `conclave-node` container
/// ONLY, with the driver generous alongside it (same pod ⇒ shared netns ⇒ they meet over localhost).
/// But a driver in container A **cannot spawn a process in container B**, so the driver needs a mode
/// where it binds a KNOWN port and awaits a node somebody ELSE started. Without this, M1's quota
/// isolation cannot be built at all.
///
/// Construction is TWO-PHASE on purpose: [`bind`](SessionTcpListener::bind) binds and learns the
/// address, and only [`await_external_node`](SessionTcpListener::await_external_node) blocks. That lets
/// `floor` ANNOUNCE the bound address (`LISTEN addr=…`) BEFORE it starts waiting — the node container
/// has no other way to find an ephemeral port, and a listener that announced nothing would be a
/// rendezvous nobody can keep.
pub struct SessionTcpListener {
    /// The bound listener the external node connects back to.
    listener: TcpListener,
    /// The address it actually bound (an ephemeral `port 0` resolves here, not at the caller).
    local_addr: SocketAddr,
    /// The metric a sweep through this listener records under — DERIVED from the bound address.
    metric: &'static str,
}

/// The DEFAULT address the driver's external-node listener binds: loopback. Absent `--listen-addr`, the
/// `session` probe is byte-identical to the topology the committed `session-tcp-rt` baseline was recorded
/// through.
pub const DEFAULT_LISTEN_ADDR: IpAddr = IpAddr::V4(Ipv4Addr::LOCALHOST);

impl SessionTcpListener {
    /// Bind the driver's listener at `addr:port` (`0` ⇒ an ephemeral port, which
    /// [`local_addr`](SessionTcpListener::local_addr) then reports).
    ///
    /// `addr` DEFAULTS to loopback ([`DEFAULT_LISTEN_ADDR`]) at the CLI, and that default is load-bearing:
    /// the committed `session-tcp-rt` recording path must stay byte-identical.
    ///
    /// **It cannot stay loopback-ONLY, and that is D7.** The two-container pod is dead under gVisor (M9:
    /// a driver and a node in one pod land in ONE unlimited sandbox scope under ONE shared quota, so the
    /// busy-spinning driver eats the node's budget and the pacer itself throttles — coordinated omission
    /// injected straight into the instrument). The session cells therefore become TWO PODS, and **a
    /// cross-pod driver cannot reach a loopback listener**: all 12 of them would die `ECONNREFUSED` after
    /// the cluster is paid for. So the driver binds its OWN POD IP (the downward API's `status.podIP`).
    ///
    /// **The WILDCARD is REFUSED** (`0.0.0.0` / `::`), before any socket is opened: a pod binds the address
    /// it was given, and "listen on everything" is a strictly wider §7 posture than the geometry needs.
    /// This probe is a MEASUREMENT peer, never a trust boundary — but the posture stays as tight as a pod
    /// allows.
    pub fn bind(addr: IpAddr, port: u16) -> io::Result<SessionTcpListener> {
        // `is_wildcard`, not `is_unspecified`: `[::ffff:0.0.0.0]` passes the naive test and binds the true
        // wildcard (see `probes::tcp::canonical_ip`).
        if is_wildcard(addr) {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                format!(
                    "--listen-addr {addr} is the WILDCARD: the driver must bind the ONE address the node \
                     will reach it on (its own pod IP, from the downward API `status.podIP`), never every \
                     address on the host. Refused BEFORE any socket is opened"
                ),
            ));
        }
        let listener = TcpListener::bind((addr, port))?;
        let local_addr = listener.local_addr()?;
        Ok(SessionTcpListener {
            listener,
            local_addr,
            metric: session_metric_for(addr),
        })
    }

    /// The address the listener actually bound — what `floor` announces so the external node can find it.
    pub fn local_addr(&self) -> SocketAddr {
        self.local_addr
    }

    /// Await the EXTERNAL `conclave-node`'s connection (bounded by `listen_timeout`), configure the
    /// accepted stream with `read_timeout`, and complete the SESSION_CONNECT handshake — the same
    /// handshake the spawn path performs, so the external node is measured through the identical
    /// protocol the committed baseline was recorded through.
    ///
    /// FAIL-CLOSED, never a hang and never a fake success: a node that never connects times out
    /// (`TimedOut`), and a peer that connects and vanishes without handshaking fails the handshake. Both
    /// are construction errors, so `floor` exits non-zero and writes NO artifact — an unmeasured cell is
    /// never reported as a run.
    pub fn await_external_node(self, listen_timeout: Duration, read_timeout: Duration) -> io::Result<SessionTcpProbe> {
        let stream = accept_external(&self.listener, listen_timeout)?;
        drop(self.listener);
        configure_stream(&stream, read_timeout)?;
        SessionTcpProbe::handshake_over(stream, None, self.metric, None)
    }
}

/// Poll `child` for exit until `timeout`, returning its status — or `None` if it is STILL RUNNING at the
/// deadline. A bounded condition wait, never a fixed sleep and never an unbounded block.
fn wait_for_child(child: &mut Child, timeout: Duration) -> Option<std::process::ExitStatus> {
    let deadline = Instant::now() + timeout;
    loop {
        match child.try_wait() {
            Ok(Some(status)) => return Some(status),
            Ok(None) if Instant::now() >= deadline => return None,
            Ok(None) => std::thread::sleep(STOP_POLL_INTERVAL),
            // An un-waitable child is not a running one: stop polling and let the caller SIGKILL + reap.
            Err(_) => return None,
        }
    }
}

/// Read the CELL-2 leader child's `REPL-PEER instance=… az=…` announcement and DERIVE this cell's
/// metric from it (design §F4 / RC8).
///
/// The child is the only process that talked to box B, so it is the only one holding box B's
/// IMDS-authenticated identity — but what crosses this seam is that FACT, not a label: the derivation
/// runs HERE, in the same audited `venue_metric` mapping every other cell uses. FAIL-CLOSED: a child
/// that announced nothing (EOF), or a line missing a field, refuses the cell rather than letting a
/// driver publish an unauthenticated venue.
fn read_child_venue(stdout: &mut BufReader<ChildStdout>, peer: SocketAddr) -> io::Result<&'static str> {
    let mut line = String::new();
    if stdout.read_line(&mut line)? == 0 {
        return Err(io::Error::new(
            io::ErrorKind::UnexpectedEof,
            "the cell-2 leader child exited before announcing its follower peer's authenticated identity \
             — refusing to label a client-edge curve whose replication venue is unknown",
        ));
    }
    let peer_identity = parse_peer_identity_line(&line)?;
    // The SECOND axis of the cell-2 id, derived — not asserted — from the cluster the child composes:
    // `--follower-peer` hands `LeaderNode::with_link` exactly one link, so the configured size is
    // `CELL2_CONFIGURED_MEMBERS` and the rule follows from `(n >> 1) + 1`. Without it the venue alone
    // names the curve, and a commit-gated re-run would wear the leader-local baseline's id (`CommitRule`).
    let rule = CommitRule::for_configured_members(CELL2_CONFIGURED_MEMBERS);
    derive_venue(peer, &peer_identity, |local, peer| {
        session_repl_metric(local, peer, rule)
    })
}

/// Set the accepted stream blocking, anti-Nagle (`TCP_NODELAY`), and a bounded read timeout so a
/// lost/late reply becomes a `LostSample`, never a hang (the udp/L3.0 lineage).
fn configure_stream(stream: &TcpStream, read_timeout: Duration) -> io::Result<()> {
    stream.set_nonblocking(false)?;
    stream.set_nodelay(true)?;
    stream.set_read_timeout(Some(read_timeout))?;
    Ok(())
}

/// Poll the listener for the EXTERNAL node's connection against an explicit deadline (the same bounded
/// condition wait the spawn path uses, minus the `try_wait` — there is no child to reap). A node that
/// never arrives is a `TimedOut` construction error: the pod's node container crashed, and an unmeasured
/// cell must fail closed rather than hang the job or publish an empty curve.
fn accept_external(listener: &TcpListener, listen_timeout: Duration) -> io::Result<TcpStream> {
    listener.set_nonblocking(true)?;
    let deadline = Instant::now() + listen_timeout;
    loop {
        match listener.accept() {
            Ok((stream, _peer)) => {
                // Back to blocking: the bounded read timeout only has meaning on a blocking socket.
                stream.set_nonblocking(false)?;
                return Ok(stream);
            }
            Err(error) if error.kind() == io::ErrorKind::WouldBlock => {
                if Instant::now() >= deadline {
                    return Err(io::Error::new(
                        io::ErrorKind::TimedOut,
                        format!(
                            "no external conclave-node connected within {}s — the node container never \
                             arrived, so this cell measured nothing",
                            listen_timeout.as_secs()
                        ),
                    ));
                }
                std::thread::sleep(ACCEPT_POLL_INTERVAL);
            }
            Err(error) => return Err(error),
        }
    }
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
fn accept_child(listener: &TcpListener, child: &mut Child, accept_timeout: Duration) -> io::Result<TcpStream> {
    listener.set_nonblocking(true)?;
    let deadline = Instant::now() + accept_timeout;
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
                        format!(
                            "conclave-node child did not connect within the {accept_timeout:?} \
                             handshake deadline (a cell-2 child must first dial its follower peer, read \
                             its preamble and complete the JOIN — that whole rendezvous is inside this \
                             bound)"
                        ),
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

#[cfg(test)]
mod metric_derivation_tests {
    //! The session metric is DERIVED FROM THE PHYSICAL PATH, and that derivation must see the
    //! IPv4-MAPPED form (fix round FIND-5-1).

    use super::*;

    /// PROVES (**FIND-5-1**, the fail-OPEN site): a genuinely-loopback bind derives the LOOPBACK metric
    /// even in its IPv4-mapped form, so a loopback curve can never wear the pod-to-pod name.
    ///
    /// ANTI-FAKE: MEASURED, not reasoned. `[::ffff:127.0.0.1].is_loopback()` is `false` (it is not
    /// `::1`), while `is_unspecified()` is also false — so the wildcard guard ADMITS the address and the
    /// naive classifier then calls it routable. `floor --probe session --listen <port> --listen-addr
    /// [::ffff:127.0.0.1]` therefore recorded a loopback run under `session-pod2pod-rt`: the
    /// collapsed-bucket hazard, reachable by TYPING an address, in a function whose own docstring
    /// promises "recording a pod-to-pod number under the loopback baseline's name is not something an
    /// operator can do by forgetting a flag".
    ///
    /// The two controls make this a claim about a classifier that discriminates: plain `127.0.0.1` must
    /// still be loopback, and a real pod IP must still be pod-to-pod.
    #[test]
    fn the_session_metric_classifies_the_ipv4_mapped_loopback_as_loopback() {
        for loopback in ["127.0.0.1", "::1", "::ffff:127.0.0.1"] {
            let addr: IpAddr = loopback.parse().expect("a literal address");
            assert_eq!(
                session_metric_for(addr),
                SESSION_TCP_METRIC,
                "{loopback} is a LOOPBACK bind, so the round-trip never leaves the host and the curve must \
                 wear the committed loopback id. Deriving `{SESSION_POD2POD_METRIC}` here files a loopback \
                 measurement under a name whose baseline was recorded across a CNI/veth hop"
            );
        }
        // DIFFERENTIAL CONTROL: a routable bind is still the pod-to-pod path.
        for routable in ["10.0.1.23", "192.168.4.7", "::ffff:10.0.1.23"] {
            let addr: IpAddr = routable.parse().expect("a literal address");
            assert_eq!(
                session_metric_for(addr),
                SESSION_POD2POD_METRIC,
                "{routable} is reachable from another pod, so the round-trip crosses the hop and must NOT \
                 wear the loopback baseline's id — otherwise the fix above would just be 'classify \
                 everything as loopback'"
            );
        }
    }
}
