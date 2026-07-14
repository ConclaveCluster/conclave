//! The client↔node TCP-loopback transport floor probe (SPEC §12 L3.0, §8 D5).
//!
//! This measures the speed of light for a same-host, cross-PROCESS TCP round-trip: a
//! fixed 8-byte token (a monotonic `u64`, native-endian) written by the driver process
//! over a connected `127.0.0.1` TCP stream, echoed back through the same connection by a
//! SEPARATE `tcp-echo` child process, then read back and identity-verified by the driver.
//! Two syscalls per op on the measured hot path (`write` + `read`), ZERO per-op heap
//! allocation (a reused `[u8; 8]` buffer, a `Copy` token) — the bare transport, no framing
//! (framing is the L3.1 LAYER cost, diffed against THIS floor; parsing a frame here would
//! measure the wrong thing).
//!
//! It resolves **D5 (client↔node transport = TCP)** and measures TCP's floor as the
//! committed **`tcp-loopback-rt`** baseline. Like every S0 floor it is a **PEER floor** — a
//! DISTINCT metric with no drift relationship to the ring ([`super::ring`]), the UDP-loopback
//! round-trip ([`super::udp`]), the durable page-cache write ([`super::fdatasync`]), or the
//! shared-memory IPC round-trip ([`super::shm`]): TCP is not a layer "below" any of them — so
//! the drift gate takes the honest `NoBaseline` path for this floor. The REAL D4/D12 drift
//! verdict belongs to the L3.1 LAYER (diffed against the recomposed prior `log-apply-rt` ⊕
//! `tcp-loopback-rt`, ENVELOPE §2), not to this floor.
//!
//! # Why `TCP_NODELAY` on BOTH ends (a correctness requirement, not tuning)
//!
//! Nagle's algorithm batches small writes (coalescing until an ack or ~40 ms). For a latency
//! floor this is fatal: without `set_nodelay(true)` the floor would measure Nagle's batching
//! timer, not the transport — a phantom number. So the driver's accepted stream AND the
//! `tcp-echo` child's connected stream each `set_nodelay(true)`; Nagle on EITHER end would
//! coalesce. The driver-side option is proven by the `stream().nodelay()` assertion in
//! `bench/tests/tcp_crossing.rs`; the child-side is set in [`echo_serve`].
//!
//! # The cross-process architecture (the anti-phantom, S0.4 lineage)
//!
//! The DRIVER owns the listener: [`TcpProbe::new`] binds `127.0.0.1:0`, learns the ephemeral
//! port synchronously (no race), spawns `tcp-echo --connect <addr>`, and completes a BOUNDED
//! accept handshake (non-blocking `accept` polled against a deadline, `try_wait`-ing the child
//! each iteration so a child that dies or never connects fails construction closed — the shm
//! `await_ready` discipline, never a fixed sleep). The `tcp-echo` child `connect`s back,
//! `set_nodelay(true)`, then reflects each 8-byte token until EOF/error (see [`echo_serve`]).
//!
//! The cross-PROCESS property is proven three ways in `bench/tests/tcp_crossing.rs`, none of
//! which a same-process thread fake can satisfy: a corrupting child ([`TcpProbe::with_corrupt_echo`]
//! spawns `tcp-echo --corrupt`, which echoes `token + 1`) surfaces as a token mismatch (a lost
//! sample); the child's pid ([`TcpProbe::child_pid`]) differs from the driver's; and SIGKILL-ing
//! that pid mid-run breaks the connection so the next round-trip fails within the bounded read
//! timeout rather than hanging.
//!
//! # Anti-phantom contract
//!
//! [`TcpProbe::round_trip`] identity-verifies the echoed token ALWAYS — it is transform-UNAWARE.
//! The corrupting transform lives ONLY in the child (`tcp-echo --corrupt`), so a corrupting echo
//! surfaces as a mismatch — the proof that the round-trip genuinely crosses the connection rather
//! than returning a locally-remembered or constant value. `floor --probe tcp` instantiates the
//! real identity [`TcpProbe::new`] (the production path); the corrupt echo is reachable ONLY via
//! the test seam — no phantom-in-production.
//!
//! # D9 / D11 (pure std, cloud-native)
//!
//! Pure `std::net` (`TcpStream` / `TcpListener` / `Shutdown`) — no new dependency. A plain TCP
//! loopback socket is unprivileged, default-seccomp-safe, gVisor-supported, and cross-pod
//! (io_uring / kernel-bypass are D11-banned and unnecessary). `std::net` IS the hardened
//! standard.

use std::io::{self, Read, Write};
use std::net::{IpAddr, Shutdown, SocketAddr, TcpListener, TcpStream};
use std::path::PathBuf;
use std::process::{Child, Command};
use std::time::{Duration, Instant};

use crate::harness::{Probe, ProbeError};

/// The metric id the LOOPBACK transport floor records under — the artifact `metric` and the drift
/// baseline filename stem.
pub const TCP_METRIC: &str = "tcp-loopback-rt";

/// The metric id the TWO-POD transport floor records under (design D7/D8).
///
/// **The pod-to-pod session LAYER needs a same-geometry FLOOR to stand on** — that is the L1/L2/L3.1a
/// gating discipline: a layer is diffed against the floor beneath it, and a layer measured across a
/// CNI/veth hop cannot be diffed against a floor measured over loopback without publishing the hop as
/// layer overhead. *Renaming a layer cell is not running a floor cell*, so this floor is a real `tcp`
/// probe against a real external `tcp-echo` peer in another pod.
pub const TCP_POD2POD_METRIC: &str = "tcp-pod2pod-rt";

/// Which metric a TCP floor sweep records under, **DERIVED FROM THE PHYSICAL PATH the packets take** —
/// never from a flag the operator could forget. A loopback peer is the loopback floor (the committed
/// baseline's path); a routable peer is a pod-to-pod floor, one CNI/veth hop away.
pub fn tcp_metric_for(peer: IpAddr) -> &'static str {
    if peer.is_loopback() {
        TCP_METRIC
    } else {
        TCP_POD2POD_METRIC
    }
}

/// The fixed offered-rate grid (round-trips/sec) the TCP-loopback floor is swept over,
/// strictly ascending. STARTING grid, to be validated + pruned by the first two-stage D10
/// recording on the AUTHORITATIVE environment (SPEC §8 D10) exactly as the udp/shm/fdatasync
/// grids were — an ephemeral pinned `c7g.xlarge`, NOT the darwin dev box (whose tails are not
/// reproducible within D4's 2×), N=7 boxes × M=3 runs. The committed baseline
/// `bench/baselines/tcp-loopback-rt.json` is recorded there via
/// `just record-baseline tcp bench/baselines/tcp-loopback-rt.json`, never a local run; any
/// non-reproducible point is DROPPED (the udp-100k / fdatasync-500 precedent, a DEBT-N entry).
///
/// A TCP-loopback round-trip is a two-syscall kernel round-trip in the SAME ~10 µs class as
/// UDP (anchor: `udp-loopback-rt` p99.9 ≈ 11–13 µs). Unlike the shm floor's busy-spinning
/// child, the `tcp-echo` child BLOCKS in `read_exact` (no CPU while idle, like the UDP echo's
/// blocking `recv`), so an e2e `floor --probe tcp` does NOT peg a core — the low anchor can
/// match UDP's, not shm's. The grid therefore mirrors UDP's `[10k, 50k, 400k, 800k]`:
///
/// - **10k round-trips/sec (a 100 µs period) — the loaded-box low anchor.** Set well below the
///   dev-box ceiling so it sustains RELIABLY under a parallel `just test` load — which the e2e
///   floor tests REQUIRE (the lowest rate must keep the recorded curve non-empty so `floor`
///   exits 0). UDP proved 10k holds under a heavy concurrent-suite soak (~2.5× headroom over a
///   ~40 µs loopback round-trip); TCP is the same syscall class. Not the idle ceiling — the
///   loaded one.
/// - **50k round-trips/sec** — the reproducible sustained-edge candidate on the pinned
///   `c7g.xlarge` (UDP's committed sustained edge; TCP is the same syscall class), tuned by the
///   real recording per the D10 v1.5 median-of-medians-VALUE bar.
/// - **400k / 800k round-trips/sec** are UNSUSTAINABLE on any same-host loopback (800k is a
///   1.25 µs period, below a two-syscall round-trip), so they bracket the sustained ceiling AND
///   guarantee at least one `RUN INVALID` (AC7) even on the faster Graviton.
///
/// A fixed grid also guarantees the baseline and a future same-metric candidate share offered
/// rates by construction (the emitter side of the disjoint-grid guard).
pub const TCP_OFFERED_RATES_OPS_PER_SEC: &[u64] = &[10_000, 50_000, 400_000, 800_000];

/// DEFAULT upper bound on how long one round-trip waits for its reply before recording a lost sample.
/// A same-host loopback reply arrives in microseconds, so this is only ever reached if the
/// echo is dead (e.g. after the kill test SIGKILLs the child and the kernel does not reset the
/// connection immediately) — it turns a would-be hang into a `LostSample` (which invalidates
/// the rate and triggers a re-run) rather than wedging the whole sweep. Mirrors
/// [`super::udp`]'s `CLIENT_READ_TIMEOUT`.
///
/// The committed `tcp-loopback-rt` baseline was recorded under THIS value, so it is the default
/// whenever `floor --read-timeout` is absent. The flag exists for the L3.C pod venue (M3): under a CFS
/// quota one throttle stall can exceed a second, and a lost sample voids the WHOLE rate — deleting the
/// exact tail the cell was run to measure.
pub const DEFAULT_READ_TIMEOUT: Duration = Duration::from_secs(1);

/// How long [`TcpProbe::new`] waits for the freshly spawned echo child to `connect` back
/// before failing construction closed. Generous so a cold box under heavy parallel test load
/// still connects in time; only reached if the child never comes up. Mirrors [`super::shm`]'s
/// `READY_TIMEOUT`.
const ACCEPT_TIMEOUT: Duration = Duration::from_secs(5);

/// Poll backoff between non-blocking `accept` attempts while awaiting the child's connection.
/// A short sleep (not a busy-spin) so the handshake does not peg a core; the child connects
/// within microseconds over loopback, so the first or second poll accepts it.
const ACCEPT_POLL_INTERVAL: Duration = Duration::from_millis(1);

/// How long `Drop` waits for the echo to observe the connection shutdown (EOF) and exit
/// gracefully before SIGKILL. Mirrors [`super::shm`]'s `STOP_TIMEOUT`.
const STOP_TIMEOUT: Duration = Duration::from_secs(2);

/// Poll backoff between `try_wait` checks while `Drop` waits for the echo to exit. A short
/// sleep (not a busy-spin) so teardown does not peg a core; the echo exits within microseconds
/// of observing EOF, so the first or second poll reaps it.
const STOP_POLL_INTERVAL: Duration = Duration::from_millis(1);

/// The echo child binary target name (built alongside `floor` in `target/<profile>/`, where
/// `measure-cloud.sh` also ships it).
const ECHO_BIN_NAME: &str = "tcp-echo";

/// Serve one echo process: `connect` to the driver's listener at `addr`, set `TCP_NODELAY`,
/// then reflect each 8-byte request token (transformed) back over the connection until the
/// driver closes it (EOF) or the connection breaks. This is the echo half of the round-trip
/// protocol, run by the `tcp-echo` child binary; the identity transform is production, a
/// corrupting transform is the anti-phantom test seam (`tcp-echo --corrupt`).
///
/// # Loopback-only (SPEC §7 security)
///
/// `addr` MUST be a loopback address. The measurement floor is same-host, same-user loopback,
/// and this is the single choke point EVERY caller (production `TcpProbe` and the `tcp-echo`
/// bin alike) passes through — so enforcing the constraint HERE makes the module-doc promise
/// ("MUST NEVER accept a peer/attacker-supplied target") hold by construction rather than by
/// convention. A non-loopback `addr` fails closed with `InvalidInput` BEFORE any `connect`; this
/// is invisible today (every current caller binds `127.0.0.1`) but is inherited for free by any
/// future L3.1 reuse.
///
/// The child needs no read timeout — it BLOCKS in `read_exact` until data or EOF (no CPU while
/// idle, the UDP-echo lineage). A clean close by the driver (`shutdown` on `Drop`) reads as
/// `UnexpectedEof`; a SIGKILLed driver reads as a connection reset — EITHER ends the loop with
/// a clean `Ok(())` exit (design §7 axis 4: child EOF/error ⇒ clean exit). Only a failed
/// `connect` (or the loopback refusal above) returns `Err`, which the driver's bounded accept
/// handshake observes as the child exiting before connecting (fail-closed).
pub fn echo_serve(addr: SocketAddr, transform: fn(u64) -> u64) -> io::Result<()> {
    // Refuse a non-loopback target at construction time, before any `connect` — the single choke
    // point every caller crosses, so the "never a peer/attacker-supplied target" contract holds
    // regardless of caller (§ doc above / SPEC §7). Executed once per child, off the measured
    // per-op hot path (~0 drift).
    if !addr.ip().is_loopback() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "tcp-echo refuses a non-loopback --connect target (measurement floor is loopback-only)",
        ));
    }
    let mut stream = TcpStream::connect(addr)?;
    // Anti-Nagle on the child's end (§ module doc): Nagle here would coalesce the reply and
    // the floor would measure the batching timer instead of the transport.
    stream.set_nodelay(true)?;

    let mut buf = [0u8; 8];
    loop {
        match stream.read_exact(&mut buf) {
            Ok(()) => {
                let echoed = transform(u64::from_ne_bytes(buf));
                // A blocking loopback `write_all` does not return `WouldBlock`; any error here
                // means the driver closed the connection, so exit cleanly — the driver then
                // observes the missing reply as a lost sample.
                if stream.write_all(&echoed.to_ne_bytes()).is_err() {
                    return Ok(());
                }
            }
            // EOF (the driver's `shutdown`) or any socket error (a SIGKILLed driver's reset):
            // the driver is gone, so exit cleanly.
            Err(_) => return Ok(()),
        }
    }
}

/// Serve one echo process the OTHER way round (`tcp-echo --listen <addr>`): BIND `addr`, announce it,
/// accept ONE driver, and reflect tokens until it goes away — **the peer half of the `tcp-pod2pod-rt`
/// FLOOR** (design D7/D8).
///
/// # Why the echo listens instead of connecting (SPEC §7, and a live test)
///
/// [`echo_serve`] REFUSES a non-loopback `--connect` target, and that refusal is pinned by
/// `tcp_crossing.rs::tcp_echo_refuses_a_non_loopback_connect_target`. It is a real guard — a measurement
/// peer must never be pointed at an off-host target — and the pod-to-pod floor does **not** need it
/// weakened: it needs the geometry INVERTED. The echo binds its own pod IP (the downward API's
/// `status.podIP`) and the DRIVER connects out. The measured path is the same one either way (an
/// established TCP connection across one CNI/veth hop; the direction of the initial SYN is not on the
/// measured hot path), and no measurement peer ever gains the ability to connect off-host.
///
/// The WILDCARD is refused for the same reason `SessionTcpListener::bind` refuses it: a pod binds the ONE
/// address it was given, keeping the §7 posture as tight as a pod allows.
///
/// It announces `LISTEN addr=<ip:port>` on stdout BEFORE it blocks — that line is this binary's DATA
/// output, and an ephemeral port (`:0`) has no other way of reaching the driver. FAIL-CLOSED: a driver
/// that never arrives inside `accept_timeout` is an error, never a hang and never a fake success.
pub fn echo_listen(addr: SocketAddr, transform: fn(u64) -> u64, accept_timeout: Duration) -> io::Result<()> {
    if addr.ip().is_unspecified() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            format!(
                "tcp-echo --listen {addr} is the WILDCARD: bind the ONE address the driver will reach this \
                 peer on (its own pod IP), never every address on the host"
            ),
        ));
    }
    let listener = TcpListener::bind(addr)?;
    println!("LISTEN addr={}", listener.local_addr()?);

    let mut stream = accept_external(&listener, accept_timeout)?;
    drop(listener);
    // Anti-Nagle on the peer's end (§ module doc): Nagle here would coalesce the reply and the floor
    // would measure the batching timer instead of the transport.
    stream.set_nodelay(true)?;

    let mut buf = [0u8; 8];
    loop {
        match stream.read_exact(&mut buf) {
            Ok(()) => {
                let echoed = transform(u64::from_ne_bytes(buf));
                if stream.write_all(&echoed.to_ne_bytes()).is_err() {
                    return Ok(());
                }
            }
            // EOF (the driver's `shutdown`) or any socket error (a killed driver's reset): exit cleanly.
            Err(_) => return Ok(()),
        }
    }
}

/// Poll a listener for the external driver's connection against an explicit deadline — the same bounded
/// condition wait the spawn path uses, minus the `try_wait` (there is no child to reap). A driver that
/// never arrives is a `TimedOut` error: an unmeasured cell must fail closed rather than hang the job.
fn accept_external(listener: &TcpListener, accept_timeout: Duration) -> io::Result<TcpStream> {
    listener.set_nonblocking(true)?;
    let deadline = Instant::now() + accept_timeout;
    loop {
        match listener.accept() {
            Ok((stream, _peer)) => {
                // Back to blocking: the child's `read_exact` must block, not spin.
                stream.set_nonblocking(false)?;
                return Ok(stream);
            }
            Err(error) if error.kind() == io::ErrorKind::WouldBlock => {
                if Instant::now() >= deadline {
                    return Err(io::Error::new(
                        io::ErrorKind::TimedOut,
                        format!(
                            "no driver connected within {}s — the driver pod never arrived, so this peer \
                             measured nothing",
                            accept_timeout.as_secs()
                        ),
                    ));
                }
                std::thread::sleep(ACCEPT_POLL_INTERVAL);
            }
            Err(error) => return Err(error),
        }
    }
}

/// A real same-host, cross-process TCP-loopback round-trip probe.
///
/// Owns the driver's accepted `TcpStream` (the one `round_trip` writes and reads) and a handle
/// to the spawned `tcp-echo` child. Dropping the probe shuts the connection down (the child
/// sees EOF and exits), then reaps the child (SIGKILL as a last resort), so no echo process
/// leaks across the many probes a test run creates.
pub struct TcpProbe {
    /// The driver's accepted, connected loopback stream — the SAME one `round_trip` writes and
    /// reads, and that `stream()` hands back so a test can query its real `TCP_NODELAY`.
    stream: TcpStream,
    /// Reused receive buffer for the 8-byte reply — no per-op heap allocation.
    recv_buf: [u8; 8],
    /// Monotonic token written into each request so the echo can be verified.
    next_token: u64,
    /// The spawned echo process, retired on `Drop`. `None` in EXTERNAL-PEER mode
    /// ([`TcpProbe::connect_to_peer`]), where the echo is a process in another POD that this driver did
    /// not spawn and must not reap.
    child: Option<Child>,
    /// The metric this probe's curve is recorded under — DERIVED from the peer's address
    /// ([`tcp_metric_for`]), never chosen.
    metric: &'static str,
}

impl TcpProbe {
    /// Production constructor: an identity echo (the `tcp-echo` child reflects each token
    /// UNCHANGED), with the [`DEFAULT_READ_TIMEOUT`]. Fallible because locating the child binary,
    /// binding the listener, spawning the child, and completing the accept handshake can each fail
    /// (like [`super::shm::ShmProbe::new`]).
    pub fn new() -> io::Result<TcpProbe> {
        Self::spawn_with(false, DEFAULT_READ_TIMEOUT)
    }

    /// Production constructor with an explicit client read deadline — what `floor --probe tcp`
    /// instantiates, passing [`DEFAULT_READ_TIMEOUT`] unless `--read-timeout` moved it (M3: a >1 s
    /// CFS-throttle stall in a pod would otherwise become a lost sample that voids the whole rate).
    pub fn with_read_timeout(read_timeout: Duration) -> io::Result<TcpProbe> {
        Self::spawn_with(false, read_timeout)
    }

    /// Test-seam constructor: spawns `tcp-echo --corrupt`, whose echo writes back `token + 1`
    /// instead of `token`. Because [`round_trip`](TcpProbe::round_trip) is transform-UNAWARE
    /// and identity-verifies the reply, every sample mismatches and the run is a lost sample —
    /// the anti-phantom proof that the round-trip genuinely crosses the connection.
    pub fn with_corrupt_echo() -> io::Result<TcpProbe> {
        Self::spawn_with(true, DEFAULT_READ_TIMEOUT)
    }

    /// The OS process id of the spawned echo child. Distinct from the driver's
    /// `std::process::id()` — the proof that the echo is a SEPARATE process (the S0.4 lineage),
    /// not the ring's cross-thread hand-off.
    ///
    /// `None` in EXTERNAL-PEER mode: there is no child, because the echo runs in another POD. An honest
    /// `None` rather than a `0` sentinel — the anti-phantom tests feed this pid to `kill(1)`, and a
    /// sentinel there would be a live footgun (the `SessionTcpProbe::child_pid` lineage).
    pub fn child_pid(&self) -> Option<u32> {
        self.child.as_ref().map(Child::id)
    }

    /// A shared reference to the driver's OWN accepted, connected loopback stream — the same
    /// one `round_trip` writes and reads. Lets a test query the REAL `TCP_NODELAY` socket
    /// option via [`TcpStream::nodelay`] (a `getsockopt` syscall reading kernel state), not a
    /// probe-owned bool a stub could hard-code.
    pub fn stream(&self) -> &TcpStream {
        &self.stream
    }

    /// The single place construction actually happens; the constructors delegate here.
    /// Resolves the echo binary FIRST (so a missing binary fails closed before any socket is
    /// bound), binds the driver's listener, spawns the child, completes the bounded accept
    /// handshake, and sets `TCP_NODELAY` + the bounded `read_timeout` on the accepted stream.
    fn spawn_with(corrupt: bool, read_timeout: Duration) -> io::Result<TcpProbe> {
        // Fail closed on a missing echo binary BEFORE binding anything (no stub, no silent
        // no-op — a real construction error). Mirrors [`super::shm`]'s resolve-first discipline.
        let echo_bin = resolve_echo_binary()?;

        // The DRIVER owns the listener: bind loopback + an ephemeral port, and learn the port
        // synchronously so the child is told exactly where to connect (no race).
        //
        // Load-bearing assumption (SPEC §7): the `127.0.0.1` bind CLOSES the off-host boundary
        // fully — no remote peer can reach this listener. What it does NOT provide is a
        // socket-level uid gate: unlike the shm floor's `0o600` region file (a real owner-only
        // filesystem control), a loopback TCP port has NO owner check, and the ephemeral port is
        // `ps`-visible on the `tcp-echo --connect` command line, so any local uid that learns it
        // could race the `accept()` below. The floor's "same-user" integrity therefore rests on
        // the single-tenant, destroyed-per-run D10 venue plus the eventual L3.1 auth seam (SPEC
        // §8 D15), NOT on a socket-level uid control. A same-host PEER restriction over loopback
        // TCP simply IS the D15 auth handshake, correctly deferred to L3.1 — so do NOT bolt a
        // fake peer check on here (that would be speculative half-security this floor cannot honestly claim).
        let listener = TcpListener::bind("127.0.0.1:0")?;
        let local_addr = listener.local_addr()?;

        // Spawn `tcp-echo --connect <addr> [--corrupt]`.
        let mut command = Command::new(&echo_bin);
        command.arg("--connect").arg(local_addr.to_string());
        if corrupt {
            command.arg("--corrupt");
        }
        let mut child = command.spawn().map_err(|error| {
            io::Error::new(
                error.kind(),
                format!("failed to spawn the tcp-echo child {}: {error}", echo_bin.display()),
            )
        })?;

        // Bounded accept = the ready handshake. On any failure, reap the child so a failed
        // construction never leaks a process (before the probe owns it, its Drop cannot).
        let stream = match accept_child(&listener, &mut child) {
            Ok(stream) => stream,
            Err(error) => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(error);
            }
        };
        // The single connection is accepted; the listener is no longer needed.
        drop(listener);

        // From here the probe owns the child + connection, so its Drop cleans up on any further
        // error (the socket-option calls below).
        //
        // The spawn path always binds `127.0.0.1`, so it is ALWAYS the loopback metric — the topology the
        // committed `tcp-loopback-rt` baseline was recorded through, byte-identical.
        let probe = TcpProbe {
            stream,
            recv_buf: [0u8; 8],
            next_token: 1,
            child: Some(child),
            metric: TCP_METRIC,
        };
        // The accepted stream is blocking by default (Rust's `accept` does not inherit the
        // listener's non-blocking flag); make that explicit because the bounded read timeout
        // below (SO_RCVTIMEO) only has meaning in blocking mode.
        probe.stream.set_nonblocking(false)?;
        // Anti-Nagle on the driver's end (§ module doc), and a bounded read timeout so a
        // lost/late reply becomes a LostSample, never a hang (the udp lineage).
        probe.stream.set_nodelay(true)?;
        probe.stream.set_read_timeout(Some(read_timeout))?;
        Ok(probe)
    }

    /// EXTERNAL-PEER mode (`floor --probe tcp --peer <addr>`): connect OUT to a `tcp-echo --listen` peer
    /// that somebody else started — **the `tcp-pod2pod-rt` FLOOR** (design D7/D8).
    ///
    /// # Why the driver CONNECTS here, while the session driver LISTENS
    ///
    /// `tcp-echo --connect` REFUSES a non-loopback target ([`echo_serve`], SPEC §7) and that refusal is a
    /// live behavioural test — so the cross-pod peer cannot be reached by handing the echo a routable
    /// address. It is therefore the ECHO that binds its own pod IP and the DRIVER that connects out. The
    /// measured path is identical either way (one established TCP connection across one CNI/veth hop; the
    /// direction of the initial SYN is not on the measured hot path), and the §7 posture is strictly
    /// tighter: no measurement peer ever accepts an operator-supplied off-host *connect* target.
    ///
    /// FAIL-CLOSED: `connect_timeout` bounds a RETRY of a REFUSED connection only (the echo pod may still
    /// be starting — the same container-start race `conclave-node --connect-timeout` exists for). Every
    /// other error returns at once; a retry loop that swallowed every error would turn a real fault into a
    /// slow timeout.
    pub fn connect_to_peer(
        peer: SocketAddr,
        read_timeout: Duration,
        connect_timeout: Duration,
    ) -> io::Result<TcpProbe> {
        let stream = connect_with_retry(peer, connect_timeout)?;
        stream.set_nonblocking(false)?;
        stream.set_nodelay(true)?;
        stream.set_read_timeout(Some(read_timeout))?;
        Ok(TcpProbe {
            stream,
            recv_buf: [0u8; 8],
            next_token: 1,
            child: None,
            metric: tcp_metric_for(peer.ip()),
        })
    }
}

/// Connect to `addr`, RETRYING a refused connection until `timeout` elapses (`Duration::ZERO` ⇒ exactly
/// one attempt). Mirrors `conclave-node`'s `connect_with_retry`, and for the same measured reason: the
/// kubelet starts pods independently, so the driver races the peer pod's `bind`.
fn connect_with_retry(addr: SocketAddr, timeout: Duration) -> io::Result<TcpStream> {
    /// Backoff between attempts. Short: the peer binds within milliseconds of starting.
    const RETRY_INTERVAL: Duration = Duration::from_millis(100);

    let deadline = Instant::now() + timeout;
    loop {
        match TcpStream::connect(addr) {
            Ok(stream) => return Ok(stream),
            Err(error) if error.kind() == io::ErrorKind::ConnectionRefused && Instant::now() < deadline => {
                std::thread::sleep(RETRY_INTERVAL);
            }
            Err(error) => return Err(error),
        }
    }
}

impl Probe for TcpProbe {
    fn metric(&self) -> &str {
        self.metric
    }

    fn round_trip(&mut self) -> Result<(), ProbeError> {
        let token = self.next_token;
        self.next_token = self.next_token.wrapping_add(1);

        // Write the token's 8 native-endian bytes over the connected loopback stream.
        if self.stream.write_all(&token.to_ne_bytes()).is_err() {
            return Err(ProbeError::new("tcp write failed"));
        }

        // Read the 8-byte reply into the reused buffer (bounded by the read timeout) and verify
        // it against the IDENTITY expectation. This is transform-UNAWARE by design: a corrupting
        // echo returns `token + 1`, which is therefore detected as a lost sample. TCP is
        // reliable and ordered with exactly one token in flight, so a genuine loss cannot occur
        // on a live connection — a mismatch means the reply was corrupted (the anti-phantom
        // seam) and a read error means the peer is gone (the kill test) or a timeout fired.
        match self.stream.read_exact(&mut self.recv_buf) {
            Ok(()) if u64::from_ne_bytes(self.recv_buf) == token => Ok(()),
            Ok(()) => Err(ProbeError::new("tcp echo token mismatch")),
            Err(_) => Err(ProbeError::new("tcp read timed out or failed")),
        }
    }
}

impl Drop for TcpProbe {
    fn drop(&mut self) {
        // Close the connection so the peer's blocking `read_exact` returns EOF and it exits. In
        // EXTERNAL-PEER mode this is the ONLY shutdown signal the other pod's echo gets (we did not spawn
        // it and must not signal it) — and it is enough: the echo exits on EOF.
        let _ = self.stream.shutdown(Shutdown::Both);
        // Bounded wait for a graceful exit, then SIGKILL as a last resort, so no echo process
        // leaks across the many probes a test run creates. Every operation is best-effort: an
        // error here (e.g. the child was already reaped after a failed accept handshake) cannot
        // be propagated out of Drop and is discarded (a Drop must not panic).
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

/// Complete the ready handshake: poll the driver's listener for the child's connection against
/// an explicit deadline, `try_wait`-ing the child each iteration so a child that dies or never
/// connects fails construction closed — a condition wait with a deadline, never a fixed sleep
/// (the [`super::shm`] `await_ready` discipline). Returns the accepted stream on success.
fn accept_child(listener: &TcpListener, child: &mut Child) -> io::Result<TcpStream> {
    listener.set_nonblocking(true)?;
    let deadline = Instant::now() + ACCEPT_TIMEOUT;
    loop {
        match listener.accept() {
            Ok((stream, _peer)) => return Ok(stream),
            Err(error) if error.kind() == io::ErrorKind::WouldBlock => {
                // Fail fast if the child exited before connecting (e.g. a bad connect target or
                // a failed bind), rather than spinning to the full deadline.
                if let Ok(Some(status)) = child.try_wait() {
                    return Err(io::Error::other(format!(
                        "tcp-echo child exited before connecting (status: {status})"
                    )));
                }
                if Instant::now() >= deadline {
                    return Err(io::Error::new(
                        io::ErrorKind::TimedOut,
                        "tcp-echo child did not connect within the handshake deadline",
                    ));
                }
                std::thread::sleep(ACCEPT_POLL_INTERVAL);
            }
            Err(error) => return Err(error),
        }
    }
}

/// Locate the `tcp-echo` child binary next to the running binary
/// (`target/<profile>/tcp-echo`, where `floor` sits and where `measure-cloud.sh` ships it),
/// else one level up (covers a test binary in `target/<profile>/deps/`, whose sibling
/// `tcp-echo` is in the parent). Those two candidates cover every real layout — the local
/// `floor`/test binaries and the cloud rig — so no env override is offered (YAGNI). A missing
/// binary is a hard, fail-closed construction error (no stub). Mirrors [`super::shm`]'s
/// resolver.
fn resolve_echo_binary() -> io::Result<PathBuf> {
    let exe = std::env::current_exe()?;
    let dir = exe
        .parent()
        .ok_or_else(|| io::Error::other("the running binary has no parent directory"))?;

    let mut candidates = vec![dir.join(ECHO_BIN_NAME)];
    if let Some(parent) = dir.parent() {
        candidates.push(parent.join(ECHO_BIN_NAME));
    }
    for candidate in candidates {
        if candidate.is_file() {
            return Ok(candidate);
        }
    }
    Err(io::Error::new(
        io::ErrorKind::NotFound,
        format!(
            "could not locate the `{ECHO_BIN_NAME}` binary next to {} or its parent directory",
            exe.display()
        ),
    ))
}
