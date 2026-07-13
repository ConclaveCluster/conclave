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
use std::net::{Shutdown, SocketAddr, TcpListener, TcpStream};
use std::path::PathBuf;
use std::process::{Child, Command};
use std::time::{Duration, Instant};

use crate::harness::{Probe, ProbeError};

/// The metric id this probe records under — the artifact `metric` and the drift baseline
/// filename stem.
pub const TCP_METRIC: &str = "tcp-loopback-rt";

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
    /// The spawned echo process, retired on `Drop`.
    child: Child,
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
    pub fn child_pid(&self) -> u32 {
        self.child.id()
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
        let probe = TcpProbe {
            stream,
            recv_buf: [0u8; 8],
            next_token: 1,
            child,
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
}

impl Probe for TcpProbe {
    fn metric(&self) -> &str {
        TCP_METRIC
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
        // Close the connection so the child's blocking `read_exact` returns EOF and it exits.
        let _ = self.stream.shutdown(Shutdown::Both);
        // Bounded wait for a graceful exit, then SIGKILL as a last resort, so no echo process
        // leaks across the many probes a test run creates. Every operation is best-effort: an
        // error here (e.g. the child was already reaped after a failed accept handshake) cannot
        // be propagated out of Drop and is discarded (a Drop must not panic).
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
