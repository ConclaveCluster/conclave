//! The same-host UDP-loopback round-trip floor probe (SPEC §10 AC3).
//!
//! This measures the speed of light for a same-host datagram round-trip through the
//! kernel networking stack: a `u64` token sent as 8 native-endian bytes over a
//! `127.0.0.1` UDP socket to an echo thread bound to a second loopback socket, which
//! reflects it to the source; the caller receives the reply and verifies it decodes
//! to the exact token it sent. It is a REAL cross-socket round-trip — two syscalls
//! per sample (`send` + `recv`), no allocation per sample (the token is `Copy` and
//! the receive buffer is reused).
//!
//! It is a PEER floor to the in-process ring ([`super::ring`]): a datagram through
//! the loopback stack, not a lock-free in-process hand-off. The two are DISTINCT
//! metrics with no drift relationship — the ring is not a layer "below" UDP — so the
//! drift gate takes the honest `NoBaseline` path for the UDP floor rather than
//! diffing it against the ring.
//!
//! # Anti-phantom contract
//!
//! [`UdpProbe::round_trip`] verifies the echoed 8 bytes against an **identity**
//! expectation ALWAYS — it is transform-UNAWARE. The optional echo transform in
//! [`UdpProbe::with_echo_transform`] lives ONLY in the echo thread; a corrupting
//! transform therefore surfaces as a token mismatch (a lost sample), which is what
//! proves the round-trip genuinely crosses the socket rather than returning a
//! locally-remembered or constant value.
//!
//! # Loopback-only, no external exposure
//!
//! Both sockets bind to `127.0.0.1:0` (IPv4 loopback, ephemeral port) — never a
//! routable address — and the client `connect`s to the echo so the kernel
//! peer-filters its receive queue to the echo's datagrams. This is a measurement
//! probe: no privileged action, no persistence, no untrusted external input.
//! Authentication and encryption are OPEN (SPEC §8 D5) and out of scope for a
//! loopback floor. Worst case, a co-located local process injecting datagrams can
//! only corrupt a run (→ a token mismatch → `LostSample` → a re-run).

use std::io;
use std::net::UdpSocket;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread::JoinHandle;
use std::time::Duration;

use crate::harness::{Probe, ProbeError};

/// The metric id this probe records under — the artifact `metric` and the drift
/// baseline filename stem.
pub const UDP_METRIC: &str = "udp-loopback-rt";

/// The fixed offered-rate grid (round-trips/sec) the UDP-loopback floor is swept
/// over, strictly ascending. VALIDATED by the first two-stage D10 recording on the
/// AUTHORITATIVE environment (SPEC §8 D10, spec v1.3) — an ephemeral pinned
/// `c7g.xlarge`, NOT the darwin dev box (whose tails are not reproducible within
/// D4's 2×), N=7 boxes × M=3 runs. The committed baseline
/// `bench/baselines/udp-loopback-rt.json` is recorded there via
/// `just record-baseline udp bench/baselines/udp-loopback-rt.json` (the TWO-STAGE
/// median-of-medians reducer, N=7 boxes × M=3 runs; positional args because just has
/// no keyword args), never a local run.
///
/// A same-host UDP-loopback round-trip is two syscalls through the kernel stack, so
/// it costs several microseconds — an order of magnitude slower than the in-process
/// ring. Its RAW hardware ceiling reaches into the hundreds of thousands of
/// round-trips/sec (hardware- and OS-dependent), but that upper band is NOT reproducibly
/// gate-able on this environment: above ~50k the tail spreads past D4's 2× box-to-box, so
/// the REPRODUCIBLE (committable) band is only tens of thousands (≤50k). The grid
/// therefore lives an order of magnitude below the ring's and spans a wide 80× range so it
/// brackets BOTH that reproducible band and the (unsustainable) raw ceiling on both the
/// (slower) dev box and the (faster) authoritative box:
///
/// - The lowest rate (10k round-trips/sec) is deliberately set well below the dev-box
///   ceiling so it sustains RELIABLY under a parallel `just test` load — which the e2e
///   floor tests REQUIRE (the lowest rate must keep the recorded curve non-empty so
///   `floor` exits 0). Measured on the darwin dev box: min round-trip ~12–13µs, so the
///   idle ceiling is ~60k round-trips/sec, but under a heavy parallel load (all cores
///   busy while the whole test suite runs) the achieved ceiling collapses to ~25–30k;
///   25k proved marginal there (achieved dipped to ~24k, just under the sustain
///   tolerance, and flaked), so the lowest rate was lowered to 10k, which keeps ~2.5×
///   headroom over that loaded ceiling and held across a heavy 12× concurrent-suite
///   soak with zero misses.
/// - The middle band (now just 50k round-trips/sec) sustains REPRODUCIBLY on the
///   pinned `c7g.xlarge`: across the first two-stage recording its per-box medians
///   span only ~1.3× over the N=7 boxes, well within D4's 2×, so it forms the
///   committed curve's sustained edge. On the darwin dev box 50k sustains only when
///   idle.
/// - 100k round-trips/sec was DROPPED. The first two-stage D10 recording measured its
///   per-box medians spanning 15× (12.9–193.7 µs across the 7 boxes) — far beyond D4's
///   2× budget: at that rate the round-trip sits at the ragged sustain edge where
///   placement/co-tenancy noise dominates rather than a stable floor, so it failed
///   D10's own reproducibility bar. Gating a future candidate on it would fire on
///   placement noise, not real drift. Per D3 (every recorded number names its run
///   artifact): that 15× was measured in the PRE-DROP UDP baseline committed at
///   `10c168b` (the S0.2 commit). Re-recording this 4-point grid erases 100k from the
///   working-tree baseline, so retrieve the number from that artifact —
///   `git show 10c168b:bench/baselines/udp-loopback-rt.json`, whose provenance carries
///   `p99_9-spread[… 100000:12903-193663]` (12.9–193.7 µs).
/// - The high band (400k, 800k round-trips/sec) is UNSUSTAINABLE on any same-host
///   loopback (800k is a 1.25µs period, far below a two-syscall round-trip), so it
///   brackets the sustained ceiling AND exercises the AC7 `RUN INVALID` validity gate
///   in the real baseline — guaranteeing at least one unsustainable rate even on the
///   faster Graviton.
///
/// A fixed grid also guarantees the baseline and a future same-metric candidate share
/// offered rates by construction (the emitter side of the disjoint-grid guard).
pub const UDP_OFFERED_RATES_OPS_PER_SEC: &[u64] = &[10_000, 50_000, 400_000, 800_000];

/// How long the echo thread blocks in one `recv_from` before waking to re-check the
/// stop flag. Bounds `Drop` latency (the join waits at most this long for the echo to
/// observe the flag) without busy-spinning while idle. It never affects a recorded
/// latency: a pending datagram wakes `recv_from` immediately, well before this fires.
const ECHO_POLL_TIMEOUT: Duration = Duration::from_millis(100);

/// Upper bound on how long one round-trip waits for its reply before recording a lost
/// sample. A same-host loopback reply arrives in microseconds, so this is only ever
/// reached if a datagram is genuinely dropped — it turns a would-be hang into a
/// `LostSample` (which invalidates the rate and triggers a re-run) rather than
/// wedging the whole sweep on one lost datagram.
const CLIENT_READ_TIMEOUT: Duration = Duration::from_secs(1);

/// A real same-host UDP-loopback round-trip probe.
///
/// Owns the caller's socket (`connect`ed to the echo so `recv` is kernel
/// peer-filtered) and a handle to the echo thread. Dropping the probe signals the
/// echo thread to stop and joins it, so no thread or bound socket leaks across the
/// many probes a test run creates.
pub struct UdpProbe {
    /// The caller's socket, `connect`ed to the echo so `recv` only accepts the echo's
    /// datagrams (the kernel peer-filters the receive queue).
    socket: UdpSocket,
    /// Reused receive buffer for the 8-byte reply — no per-sample heap allocation.
    recv_buf: [u8; 8],
    /// Monotonic token stamped onto each request so the echo can be verified.
    next_token: u64,
    /// Set on `Drop` to tell the echo thread to exit.
    stop: Arc<AtomicBool>,
    /// The echo thread handle, joined on `Drop` so nothing leaks.
    echo: Option<JoinHandle<()>>,
}

impl UdpProbe {
    /// Production constructor: an identity echo (the echo thread reflects each token
    /// UNCHANGED). This is what `floor --probe udp` instantiates. Fallible because
    /// binding a loopback socket can fail.
    pub fn new() -> io::Result<UdpProbe> {
        Self::with_echo_transform(|token| token)
    }

    /// Test-seam constructor: the echo thread applies `transform` to each token before
    /// reflecting it. A corrupting transform (e.g. `|t| t.wrapping_add(1)`) makes every
    /// reply mismatch the identity expectation, surfacing as a lost sample — the
    /// anti-phantom proof that the round-trip really crosses the socket.
    pub fn with_echo_transform(transform: fn(u64) -> u64) -> io::Result<UdpProbe> {
        // Bind the echo first so we can learn its ephemeral address; the client then
        // connects to it (the kernel peer-filters the client's receive queue).
        let echo_socket = UdpSocket::bind("127.0.0.1:0")?;
        let echo_addr = echo_socket.local_addr()?;
        // A bounded read timeout so the echo wakes to re-check the stop flag on Drop.
        echo_socket.set_read_timeout(Some(ECHO_POLL_TIMEOUT))?;

        let socket = UdpSocket::bind("127.0.0.1:0")?;
        socket.connect(echo_addr)?;
        // A bounded read timeout so a genuinely lost reply becomes a LostSample rather
        // than a hang.
        socket.set_read_timeout(Some(CLIENT_READ_TIMEOUT))?;

        let stop = Arc::new(AtomicBool::new(false));
        let echo_stop = Arc::clone(&stop);
        let echo = std::thread::spawn(move || echo_loop(echo_socket, transform, echo_stop));

        Ok(UdpProbe {
            socket,
            recv_buf: [0u8; 8],
            next_token: 1,
            stop,
            echo: Some(echo),
        })
    }
}

/// The echo thread body: reflect each datagram of EXACTLY 8 bytes to its source,
/// transformed.
///
/// Loops until the stop flag is set (checked each iteration) or a hard socket error
/// occurs. A `recv_from` timeout (the bounded read timeout firing on an idle socket)
/// loops back to re-check the flag; a datagram that is not exactly 8 bytes (shorter, or
/// 9-or-more read into the oversized buffer) is ignored (not one of ours); any other
/// socket error exits.
fn echo_loop(socket: UdpSocket, transform: fn(u64) -> u64, stop: Arc<AtomicBool>) {
    // One byte larger than a token ON PURPOSE: a `recv_from` into a `[u8; 8]` reports
    // `Ok((8, ..))` for ANY datagram of 8-OR-MORE bytes — a larger datagram is silently
    // truncated to 8 and its `MSG_TRUNC` is not inspected — so the `Ok((8, ..))` arm
    // would misread an oversized datagram as one of ours. Receiving into 9 bytes makes
    // `Ok((8, ..))` mean EXACTLY 8 bytes (a genuine token), while a >= 9-byte datagram
    // reports `Ok((9, ..))` and correctly falls to the ignore arm below.
    let mut buf = [0u8; 9];
    loop {
        if stop.load(Ordering::Relaxed) {
            return;
        }
        match socket.recv_from(&mut buf) {
            Ok((8, src)) => {
                // Exactly 8 bytes were received; decode the token from the first 8 (the
                // `try_into` cannot fail here — the arm matched a length of 8).
                let token = u64::from_ne_bytes(buf[..8].try_into().expect("matched exactly 8 bytes"));
                let echoed = transform(token);
                // A blocking loopback `send_to` does not return `WouldBlock`; any error
                // here means the socket is unusable, so exit — the caller then observes
                // the missing reply as a lost sample.
                if socket.send_to(&echoed.to_ne_bytes(), src).is_err() {
                    return;
                }
            }
            // A datagram that is not EXACTLY 8 bytes (shorter, or 9-or-more read into the
            // oversized buffer) is not one of ours; ignore it and keep serving.
            Ok(_) => {}
            Err(error) => {
                // The read timeout fired: loop back to re-check the stop flag. Any other
                // error is a hard socket failure — exit.
                if error.kind() == io::ErrorKind::WouldBlock || error.kind() == io::ErrorKind::TimedOut {
                    continue;
                }
                return;
            }
        }
    }
}

impl Probe for UdpProbe {
    fn metric(&self) -> &str {
        UDP_METRIC
    }

    fn round_trip(&mut self) -> Result<(), ProbeError> {
        let token = self.next_token;
        self.next_token = self.next_token.wrapping_add(1);

        // Send the token's 8 native-endian bytes to the connected echo.
        if self.socket.send(&token.to_ne_bytes()).is_err() {
            return Err(ProbeError::new("udp send failed"));
        }

        // Receive the reply into the reused 8-byte buffer (bounded by the read timeout)
        // and verify it against the IDENTITY expectation. This is transform-UNAWARE by
        // design: a corrupting echo returns a value != the token we sent and is
        // therefore detected as a lost sample. Only a datagram of exactly 8 bytes
        // whose decoded token equals the one sent is a completed round-trip.
        //
        // This measured hot path KEEPS a `[u8; 8]` buffer + a direct `from_ne_bytes` (no
        // oversized buffer, no slice/try_into) by design — unlike the echo side, it needs
        // no length-exactness widening: the socket is `connect()`-peer-filtered to the
        // echo, which only ever sends exactly 8 bytes, so the oversized-truncated-to-8
        // ambiguity guarded on the echo side cannot arise here — `Ok(8)` on this socket
        // is always exactly 8.
        match self.socket.recv(&mut self.recv_buf) {
            Ok(8) if u64::from_ne_bytes(self.recv_buf) == token => Ok(()),
            Ok(_) => Err(ProbeError::new("udp echo token mismatch or short reply")),
            Err(_) => Err(ProbeError::new("udp recv timed out or failed")),
        }
    }
}

impl Drop for UdpProbe {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        if let Some(handle) = self.echo.take() {
            // Wait for the echo thread to observe the flag and exit so no OS thread or
            // bound socket leaks across the many probes a test run creates. The echo
            // thread has no panicking path, so this join returns Ok; a join error could
            // only be a thread panic, which cannot be propagated out of Drop and must
            // not re-panic here (a panic during Drop-while-unwinding aborts the
            // process), so it is intentionally discarded.
            let _ = handle.join();
        }
    }
}
