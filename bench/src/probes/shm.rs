//! The same-host shared-memory IPC round-trip floor probe (SPEC §10 AC5).
//!
//! This measures the speed of light for a same-host, cross-PROCESS shared-memory round
//! trip: a `u64` token published into a one-page `MAP_SHARED` mmap region by the driver
//! process, observed and echoed back through the same region by a SEPARATE `shm-echo`
//! child process, then observed and identity-verified by the driver. The only shared
//! state between the two processes is the mapped page; there is no socket, no pipe, and
//! no kernel copy on the round trip — just two cache-line stores/loads across the process
//! boundary (`AtomicU64` cells over the mapping), so it is the fastest same-host IPC
//! primitive and the mechanism underlying the eventual memory-mapped log buffer (Aeron
//! uses memory-mapped logs).
//!
//! It is a PEER floor to the in-process ring ([`super::ring`], AC2), the UDP-loopback
//! round-trip ([`super::udp`], AC3), and the durable page-cache write ([`super::fdatasync`],
//! AC4): a DISTINCT metric with no drift relationship to any of them (cross-process shared
//! memory is not a layer "below" a ring, a socket, or a durability barrier), so the drift
//! gate takes the honest `NoBaseline` path for this floor rather than diffing it against a
//! peer. **D5 (same-host transport) stays OPEN — this slice decides nothing about the
//! product; it only measures.**
//!
//! # What distinguishes AC5 from AC2
//!
//! The ring (AC2) is in-process, cross-THREAD — the echo is another thread of the same
//! process. AC5 is cross-PROCESS ("IPC"): the echo is a real separate OS process with its
//! own address space, and the only shared state is the mmap'd region. That cross-process
//! property is proven behaviorally (a distinct child pid; SIGKILL-ing the child surfaces as
//! a lost sample) in `bench/tests/shm_crossing.rs`.
//!
//! # Why `memmap2` (D9)
//!
//! The region is mapped with [`memmap2`]'s `map_mut` (a `MAP_SHARED`, read-write mapping),
//! the hardened standard mmap wrapper. Hand-rolling `libc::mmap`/`munmap` would be
//! reinvention (forbidden pattern 12) and the drift gate has not measured `memmap2`
//! standing in the way. It is also cloud/container-native (D11): a plain `mmap` of a
//! regular temp file needs no privilege, no io_uring, and no kernel bypass.
//!
//! # The region layout (cache-line separated to avoid false sharing)
//!
//! One page (4096 bytes) backed by a regular temp file, four `AtomicU64` cells each on its
//! own 64-byte cache line so the driver's writes and the echo's writes never contend on the
//! same line:
//!
//! | offset | cell    | single writer | meaning                                        |
//! |--------|---------|---------------|------------------------------------------------|
//! | 0      | `ping`  | driver        | the request token                              |
//! | 64     | `pong`  | echo          | the echoed token                               |
//! | 128    | `ready` | echo          | stamped [`READY_MAGIC`] once mapped + polling  |
//! | 192    | `stop`  | driver        | stamped nonzero on `Drop`; echo observes + exits |
//!
//! Exactly one writer per cell (forbidden pattern 4: no lock, no CAS — single-writer
//! ownership suffices), message-passing ordering (`Release` store / `Acquire` load).
//!
//! # The protocol (one round trip)
//!
//! Tokens start at 1 and strictly increase (`wrapping_add(1)`); the region starts all-zero
//! (a freshly sized temp file). The driver publishes the token into `ping`, then spins on
//! `pong` until it DIFFERS from the previous `pong` value — because the echo responds
//! exactly once per ping, any change IS this round's response — and identity-verifies it
//! equals the token sent. A mismatch is a [`ProbeError`] (→ a lost sample, AC7). The wait
//! is bounded by a ~1 s deadline (mirroring [`super::udp`]'s `CLIENT_READ_TIMEOUT`) so a
//! dead/wedged echo becomes a lost sample, not a hang; the deadline is seeded LAZILY (only
//! once a sample first reaches the coarse `DEADLINE_CHECK_SPINS` checkpoint, by then already
//! slow), so a sustained-band round trip returns before the checkpoint and the measured hot
//! spin stays a bare `Acquire` load + `spin_loop` — ZERO clock reads, no syscall, no
//! allocation on the fast path (forbidden patterns 1/2).
//!
//! # Anti-phantom contract
//!
//! [`ShmProbe::round_trip`] identity-verifies the echoed token ALWAYS — it is
//! transform-UNAWARE. The corrupting echo lives ONLY in the child process
//! ([`ShmProbe::with_corrupt_echo`] spawns `shm-echo --corrupt`, which echoes `token + 1`),
//! so a corrupting echo surfaces as a token mismatch — the proof that the round-trip
//! genuinely crosses the region rather than returning a locally-remembered or constant
//! value. The cross-PROCESS property is proven two more ways: the child's pid differs from
//! the driver's ([`ShmProbe::child_pid`]), and SIGKILL-ing that pid mid-run freezes `pong`
//! so the next round trip fails by its deadline.
//!
//! # Cloud/rig note (D10/D11)
//!
//! Both processes busy-spin — that is the RULER on a dedicated pinned box, not product
//! runtime. On the D10 `c7g.xlarge` the driver's `taskset -c 2,3` affinity is inherited by
//! the spawned echo, so both are confined to cores 2,3 (one-per-core is emergent CFS
//! placement across the two free cores of the 4-vCPU box, NOT enforced per-entity pinning —
//! the recording-time protocol escalates to per-entity pinning only if the v1.5 bar fails).
//! On the D10
//! AL2023 AMI `std::env::temp_dir()` is `/tmp` (a `tmpfs`), which is the CORRECT backing for
//! a shared-memory floor — it IS memory, and no durability semantics are measured or claimed
//! (this probe never calls `fsync`), so — unlike the fdatasync floor — there is no `!tmpfs`
//! gate and no `--scratch-dir` override.

use std::fs::{File, OpenOptions};
use std::io;
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

use memmap2::{MmapMut, MmapOptions};

use crate::harness::{Probe, ProbeError};

/// The metric id this probe records under — the artifact `metric` and the drift
/// baseline filename stem.
pub const SHM_METRIC: &str = "shm-ipc-rt";

/// The fixed offered-rate grid (round-trips/sec) the shared-memory IPC floor is swept
/// over, strictly ascending. STARTING grid, to be tuned by the first two-stage D10
/// recording on the AUTHORITATIVE environment (SPEC §8 D10, spec v1.5) exactly as the
/// ring/UDP/fdatasync grids were — an ephemeral pinned `c7g.xlarge`, NOT the darwin dev box
/// (whose tails are not reproducible within D4's 2×), N=7 boxes × M=3 runs. The committed
/// baseline `bench/baselines/shm-ipc-rt.json` is recorded there via
/// `just record-baseline shm bench/baselines/shm-ipc-rt.json`, never a local run.
///
/// A cross-process shared-memory round trip is two cache-line transfers across the process
/// boundary — the same CPU-class regime as the in-process ring, so the grid is the ring's
/// `[500k, 1M, 2M, 4M, 8M]` (D10's "gated grid begins ≥500 kHz" harness consequence applies)
/// with a much lower dev-box safety anchor PREPENDED, as measured below:
///
/// - **2000 round-trips/sec (a 500 µs period) — the dev-box safety anchor.** Unlike EVERY
///   other floor's echo — the ring's is a same-process thread, the UDP echo BLOCKS in
///   `recv_from` (no CPU while idle), and fdatasync is not CPU-bound — the shm echo is a
///   SEPARATE process that busy-spins. So each e2e `floor --probe shm` process pegs TWO cores
///   (driver + echo), and the several parallel e2e `floor` processes `cargo test` runs
///   oversubscribe the dev box far harder than any prior floor; when a driver/echo pair is
///   descheduled together, a round trip stalls for a whole scheduler quantum, so under a heavy
///   parallel-suite soak even the ring-class rates (500k+) intermittently fail to sustain.
///   The e2e floor test requires only that the recorded curve be NON-EMPTY (≥1 sustained
///   rate ⇒ `floor` exits 0), not that a specific rate sustain; 2000 is the anchor that
///   reliably sustains under that load (measured: across repeated 8-way soaks — 16 busy
///   processes on 10 cores, heavier than the real 3-process e2e — every process kept a
///   non-empty curve and printed its AC7 `RUN INVALID`, and the full `cargo test` suite's
///   three e2e shm runs passed every repeat). This is the same low-anchor discipline the UDP
///   floor applied (500k→10k) and the fdatasync floor (100→25) — a floor whose e2e spawns K
///   busy peers picks a lowest rate with headroom under the box's K-way-LOADED ceiling, not
///   its idle one — pushed lower here because the busy-spin CHILD makes the load pathological.
///   2000 is trivially sustained on the single-tenant pinned Graviton, so it stays in the
///   committed curve as a stable low point.
/// - **The middle band (500k, 1M, 2M round-trips/sec)** is the ring-class sustained band the
///   D10 recording is expected to keep: on the isolated single-tenant `c7g.xlarge`, with
///   driver+echo confined to cores 2,3 (one-per-core by CFS placement, not enforced
///   per-entity pinning) on an otherwise-idle box, there is no oversubscription, so these
///   sustain with headroom and form the committed curve's sustained edge, tuned by the real
///   recording per the D10 v1.5 median-of-medians-VALUE bar. (On the loaded dev box they
///   sustain only intermittently —
///   which is why they cannot be the e2e anchor, and why 2000 is prepended.)
/// - **The high band (4M, 8M round-trips/sec)** is UNSUSTAINABLE on any same-host
///   cross-process round trip (8M is a 125 ns period, below two cross-core cache-line bounces
///   plus the change-detect spin), so it brackets the sustained ceiling AND exercises the AC7
///   `RUN INVALID` (Unsustainable) validity gate in the real baseline even on the faster
///   Graviton (measured dev-box raw ceiling ≈ 3.7M idle).
///
/// A fixed grid also guarantees the baseline and a future same-metric candidate share
/// offered rates by construction (the emitter side of the disjoint-grid guard).
pub const SHM_OFFERED_RATES_OPS_PER_SEC: &[u64] = &[2_000, 500_000, 1_000_000, 2_000_000, 4_000_000, 8_000_000];

/// The region's fixed size: one page. Big enough for the four cache-line-separated cells;
/// the region never grows.
const PAGE_BYTES: usize = 4096;

/// Cache-line-separated cell offsets within the region (each an 8-byte-aligned `AtomicU64`
/// on its own 64-byte line so the driver's and echo's writes never false-share).
const PING_OFFSET: usize = 0;
const PONG_OFFSET: usize = 64;
const READY_OFFSET: usize = 128;
const STOP_OFFSET: usize = 192;

/// The handshake sentinel the echo stamps into `ready` once it has mapped the region and
/// begun polling. An arbitrary distinctive nonzero value: the driver waits for exactly this
/// before it starts measuring, so a cold echo that has not yet mapped is never mistaken for
/// ready (which starts as the region's zero fill).
const READY_MAGIC: u64 = 0xC0FF_EE00_5EAD_C0DE;

/// Upper bound on how long one round trip waits for the echo's reply before recording a lost
/// sample. A same-host shared-memory reply lands in nanoseconds-to-microseconds, so this is
/// only ever reached if the echo is dead or wedged — it turns a would-be hang (e.g. after
/// the kill test SIGKILLs the child) into a `LostSample` rather than wedging the whole sweep.
/// Mirrors [`super::udp`]'s `CLIENT_READ_TIMEOUT`.
const ROUND_TRIP_TIMEOUT: Duration = Duration::from_secs(1);

/// How many hot spins between deadline checks in [`ShmProbe::round_trip`]. The deadline test
/// reads the clock, so it runs only once per this many spins — keeping the steady-state hot
/// spin a bare `Acquire` load + `spin_loop` (no per-op clock read). A power of two so the
/// `is_multiple_of` interval check compiles to a mask.
const DEADLINE_CHECK_SPINS: u64 = 4096;

/// How long [`ShmProbe::new`] waits for the freshly spawned echo child to stamp `ready`
/// before failing construction closed. Generous so a cold box under heavy parallel test
/// load still maps and signals in time; only reached if the child never comes up.
const READY_TIMEOUT: Duration = Duration::from_secs(5);

/// How long `Drop` waits for the echo to observe `stop` and exit gracefully before SIGKILL.
const STOP_TIMEOUT: Duration = Duration::from_secs(2);

/// Poll backoff between `try_wait` checks while `Drop` waits for the echo to exit. A short
/// sleep (not a busy-spin) so teardown does not peg a core; the echo exits within
/// microseconds of observing `stop`, so the first or second poll reaps it.
const STOP_POLL_INTERVAL: Duration = Duration::from_millis(1);

/// The echo child binary target name (built alongside `floor` in `target/<profile>/`).
const ECHO_BIN_NAME: &str = "shm-echo";

/// Process-wide counter making each probe's region path unique, so parallel probes in one
/// test run never collide on a filename.
static REGION_COUNTER: AtomicU64 = AtomicU64::new(0);

/// A `MAP_SHARED` view of the four-cell handshake region, mapped identically by the driver
/// ([`ShmProbe`]) and the `shm-echo` child. Both processes map the SAME backing file, so a
/// store to a cell in one process is observed by the other.
pub struct Region {
    /// The read-write `MAP_SHARED` mapping of the one-page region file. Kept alive for the
    /// lifetime of the `Region`; the cell accessors borrow `AtomicU64`s out of it.
    mmap: MmapMut,
}

impl Region {
    /// Map the one-page region backing `file` `MAP_SHARED` read-write.
    fn map(file: &File) -> io::Result<Region> {
        // SAFETY: `map_mut` is unsafe because the mapped file may be mutated by another
        // process — which is exactly the point: the `shm-echo` child maps the SAME file
        // `MAP_SHARED` and writes the `pong`/`ready` cells. The file is sized to `PAGE_BYTES`
        // before mapping and never resized afterward, and every access to the mapping goes
        // through the 8-byte-aligned `AtomicU64` cells below (never a non-atomic read/write),
        // so there is no torn or data-racing access. The mapping (and thus the physical page)
        // outlives every borrowed cell reference (they borrow `&self`).
        let mmap = unsafe { MmapOptions::new().len(PAGE_BYTES).map_mut(file)? };
        Ok(Region { mmap })
    }

    /// Open and map an EXISTING region file `MAP_SHARED` read-write — the `shm-echo` child's
    /// entry (the driver created and sized the file, then spawned the child with its path).
    ///
    /// Opens with `O_NOFOLLOW` so the re-open-by-name refuses to traverse a symlink swapped in
    /// at the path between the driver's `O_EXCL` create and this open — the re-open-side
    /// complement of the driver's create-side `O_EXCL` (the S0.3 confused-deputy lesson,
    /// extended to the child). If the final path component is a symlink the open fails closed
    /// (`ELOOP`), so the child can never be tricked into mapping and writing an arbitrary file.
    pub fn open(path: &Path) -> io::Result<Region> {
        let file = OpenOptions::new()
            .read(true)
            .write(true)
            .custom_flags(libc::O_NOFOLLOW)
            .open(path)?;
        Region::map(&file)
    }

    /// A shared reference to the `AtomicU64` cell at `offset` within the mapping.
    fn cell(&self, offset: usize) -> &AtomicU64 {
        debug_assert!(offset + 8 <= self.mmap.len(), "cell offset within the page");
        // SAFETY: `offset` is one of the fixed cell constants (0/64/128/192), each a multiple
        // of 8, and the mapping base is page-aligned, so the pointer is 8-byte aligned (the
        // alignment `AtomicU64` requires). It points to 8 bytes within the `PAGE_BYTES`
        // mapping, valid for atomic reads and writes for the lifetime of the returned
        // reference (bounded to `&self`, so the mapping stays alive). Only atomic operations
        // ever go through this reference (from this process, and — over `MAP_SHARED` — the
        // echo process), so `from_ptr`'s no-non-atomic-access requirement holds.
        unsafe { AtomicU64::from_ptr(self.mmap.as_ptr().add(offset) as *mut u64) }
    }

    /// The `ping` request cell — single writer: the driver. Module-private: the cell protocol
    /// is an internal detail; external callers use [`ShmProbe`] (driver) or [`echo_serve`] (echo).
    fn ping(&self) -> &AtomicU64 {
        self.cell(PING_OFFSET)
    }

    /// The `pong` reply cell — single writer: the echo.
    fn pong(&self) -> &AtomicU64 {
        self.cell(PONG_OFFSET)
    }

    /// The `ready` handshake cell — single writer: the echo (stamps [`READY_MAGIC`]).
    fn ready(&self) -> &AtomicU64 {
        self.cell(READY_OFFSET)
    }

    /// The `stop` shutdown cell — single writer: the driver (stamps nonzero on `Drop`).
    fn stop(&self) -> &AtomicU64 {
        self.cell(STOP_OFFSET)
    }
}

/// Serve one echo process: stamp `ready`, then reflect each new `ping` token into `pong`
/// (transformed) until the driver sets `stop`. This is the echo half of the round-trip
/// protocol, run by the `shm-echo` child binary; the identity transform is production, a
/// corrupting transform is the anti-phantom test seam (`shm-echo --corrupt`).
///
/// The echo tracks the last `ping` it served and acts only when `ping` changes, so it
/// responds exactly once per request (which is what lets the driver treat any `pong` change
/// as this round's reply). `stop` is re-checked each iteration so `Drop` can retire the child
/// promptly. A busy-spin `Acquire`-load loop — the RULER on a pinned box (see the module doc).
pub fn echo_serve(region: &Region, transform: fn(u64) -> u64) {
    // Announce readiness only AFTER the mapping is live, so the driver's `ready` wait is a
    // true handshake (a cold, not-yet-mapped echo never reads as ready).
    region.ready().store(READY_MAGIC, Ordering::Release);

    let mut last_ping = 0u64;
    loop {
        if region.stop().load(Ordering::Acquire) != 0 {
            return;
        }
        let ping = region.ping().load(Ordering::Acquire);
        if ping != last_ping {
            last_ping = ping;
            region.pong().store(transform(ping), Ordering::Release);
        }
        std::hint::spin_loop();
    }
}

/// A real same-host, cross-process shared-memory round-trip probe.
///
/// Owns the `MAP_SHARED` region, the region's backing file path, and a handle to the
/// spawned `shm-echo` child. Dropping the probe signals the echo to stop, reaps it (SIGKILL
/// as a last resort), and removes the region file, so no echo process or region file leaks
/// across the many probes a test run creates.
pub struct ShmProbe {
    /// The driver's `MAP_SHARED` view of the region (the echo maps the same file).
    region: Region,
    /// The region file's path, removed on `Drop`.
    path: PathBuf,
    /// The spawned echo process, retired on `Drop`.
    child: Child,
    /// Monotonic token published into `ping` each round trip so the echo can be verified.
    next_token: u64,
    /// The `pong` value observed at the end of the previous round trip. The next round trip
    /// waits for `pong` to DIFFER from this, then identity-verifies the change. Starts at 0
    /// (the region's zero fill), which no real token equals until it has been echoed.
    last_pong: u64,
}

impl ShmProbe {
    /// Production constructor: an identity echo (the `shm-echo` child reflects each token
    /// UNCHANGED). This is what `floor --probe shm` instantiates. Fallible because creating
    /// and mapping the region, locating the child binary, spawning it, and completing the
    /// ready handshake can each fail (like [`super::udp::UdpProbe::new`]).
    pub fn new() -> io::Result<ShmProbe> {
        Self::spawn_with(false)
    }

    /// Test-seam constructor: spawns `shm-echo --corrupt`, whose echo writes back
    /// `token + 1` instead of `token`. Because [`round_trip`](ShmProbe::round_trip) is
    /// transform-UNAWARE and identity-verifies the reply, every sample mismatches and the
    /// run is a lost sample — the anti-phantom proof that the round-trip genuinely crosses
    /// the region (the process-level analogue of [`super::udp::UdpProbe::with_echo_transform`]).
    pub fn with_corrupt_echo() -> io::Result<ShmProbe> {
        Self::spawn_with(true)
    }

    /// The OS process id of the spawned echo child. Distinct from the driver's
    /// `std::process::id()` — the proof that the echo is a SEPARATE process (IPC, AC5), not
    /// the ring's cross-thread hand-off (AC2).
    pub fn child_pid(&self) -> u32 {
        self.child.id()
    }

    /// The single place construction actually happens; `new`/`with_corrupt_echo` delegate
    /// here. Resolves the echo binary FIRST (so a missing binary fails closed before any
    /// file is created), creates and sizes the region file, maps it, spawns the child, and
    /// completes the ready handshake.
    fn spawn_with(corrupt: bool) -> io::Result<ShmProbe> {
        // Fail closed on a missing echo binary BEFORE creating the region file, so a missing
        // binary never leaks a temp file (no stub, no silent no-op — a real construction error).
        let echo_bin = resolve_echo_binary()?;

        let path = unique_region_path();
        // `.create_new(true)` opens `O_CREAT|O_EXCL`: it fails closed on ANY pre-existing path
        // (including a symlink planted at the process-unique name), so this can never be a
        // confused deputy that maps/writes an arbitrary file on a shared host. The name is
        // process-unique + removed on Drop, so no legitimate collision occurs within a run.
        // `.mode(0o600)` creates it owner-only rather than umask-default (which is commonly
        // world-readable): least-privilege by construction — there is no secret in the region
        // today, but a shared-host temp file need never be readable by other users.
        let file = OpenOptions::new()
            .read(true)
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(&path)?;
        // Size the file to one page BEFORE mapping so the whole mapping is backed by real
        // storage (accessing a mapping past EOF would SIGBUS); the fresh file is zero-filled,
        // which is exactly the protocol's empty (0) initial state for every cell.
        if let Err(error) = file.set_len(PAGE_BYTES as u64) {
            let _ = std::fs::remove_file(&path);
            return Err(error);
        }
        let region = match Region::map(&file) {
            Ok(region) => region,
            Err(error) => {
                let _ = std::fs::remove_file(&path);
                return Err(error);
            }
        };
        // The mapping holds its own reference to the underlying page, so the File handle is
        // no longer needed and closes here at end of scope.

        let mut command = Command::new(&echo_bin);
        command.arg("--region").arg(&path);
        if corrupt {
            command.arg("--corrupt");
        }
        let child = match command.spawn() {
            Ok(child) => child,
            Err(error) => {
                let _ = std::fs::remove_file(&path);
                return Err(io::Error::new(
                    error.kind(),
                    format!("failed to spawn the shm-echo child {}: {error}", echo_bin.display()),
                ));
            }
        };

        // From here the probe owns the child + region file, so its Drop cleans up on any
        // further error (the ready handshake).
        let mut probe = ShmProbe {
            region,
            path,
            child,
            next_token: 1,
            last_pong: 0,
        };
        probe.await_ready()?;
        Ok(probe)
    }

    /// Wait for the echo child to stamp [`READY_MAGIC`] into `ready` (a condition wait with an
    /// explicit deadline, never a fixed sleep). Fails closed if the child dies before
    /// signalling or the deadline elapses.
    fn await_ready(&mut self) -> io::Result<()> {
        let deadline = Instant::now() + READY_TIMEOUT;
        loop {
            if self.region.ready().load(Ordering::Acquire) == READY_MAGIC {
                return Ok(());
            }
            // Fail fast if the child exited before signalling ready (e.g. it could not map
            // the region), rather than spinning to the full deadline.
            if let Ok(Some(status)) = self.child.try_wait() {
                return Err(io::Error::other(format!(
                    "shm-echo child exited before signalling ready (status: {status})"
                )));
            }
            if Instant::now() >= deadline {
                return Err(io::Error::new(
                    io::ErrorKind::TimedOut,
                    "shm-echo child did not signal ready within the handshake deadline",
                ));
            }
            std::hint::spin_loop();
        }
    }
}

impl Probe for ShmProbe {
    fn metric(&self) -> &str {
        SHM_METRIC
    }

    fn round_trip(&mut self) -> Result<(), ProbeError> {
        let token = self.next_token;
        self.next_token = self.next_token.wrapping_add(1);
        let prev_pong = self.last_pong;

        // Publish the request token; the echo (single reader of `ping`) observes the change.
        self.region.ping().store(token, Ordering::Release);

        // Spin until `pong` differs from its previous value — the echo responds exactly once
        // per ping, so any change IS this round's response — then identity-verify it equals
        // the token sent. This is transform-UNAWARE by design: a corrupting echo writes back
        // `token + 1`, which differs from `prev_pong` (so it IS detected as this round's
        // reply) but does not equal `token` (so it is a mismatch → a lost sample).
        //
        // The measured fast path reads the clock ZERO times: the deadline is seeded LAZILY,
        // only once a sample has spun long enough to reach the first `DEADLINE_CHECK_SPINS`
        // checkpoint (by then already µs+ of spinning — a genuinely stuck round trip). A
        // sustained-band round trip completes in a handful of spins and returns BEFORE that
        // checkpoint, so the hot path is purely a bare `Acquire` load + `spin_loop` with no
        // clock read and no syscall at all. Only a dead/wedged echo pays: it seeds the
        // deadline on the first checkpoint and re-checks it each one, becoming a `LostSample`
        // (not a hang) — the cost lands entirely on the already-slow sample, never the floor.
        let mut deadline: Option<Instant> = None;
        let mut spins: u64 = 0;
        loop {
            let pong = self.region.pong().load(Ordering::Acquire);
            if pong != prev_pong {
                self.last_pong = pong;
                return if pong == token {
                    Ok(())
                } else {
                    Err(ProbeError::new("shm echo token mismatch"))
                };
            }
            spins = spins.wrapping_add(1);
            if spins.is_multiple_of(DEADLINE_CHECK_SPINS) {
                let deadline = *deadline.get_or_insert_with(|| Instant::now() + ROUND_TRIP_TIMEOUT);
                if Instant::now() >= deadline {
                    return Err(ProbeError::new(
                        "shm round-trip timed out: the echo process did not respond",
                    ));
                }
            }
            std::hint::spin_loop();
        }
    }
}

impl Drop for ShmProbe {
    fn drop(&mut self) {
        // Tell the echo to exit (it re-checks `stop` each iteration).
        self.region.stop().store(1, Ordering::Release);
        // Bounded wait for a graceful exit, then SIGKILL as a last resort, so no echo process
        // or region file leaks across the many probes a test run creates. Every operation is
        // best-effort: an error here (e.g. the child was already reaped by `await_ready`'s
        // try_wait on a failed construction) cannot be propagated out of Drop and is discarded.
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
        let _ = std::fs::remove_file(&self.path);
    }
}

/// A process-unique region path in the system temp dir, keyed by pid + a per-process atomic
/// counter so parallel probes never collide. Dependency-free (no `tempfile`), like the tests'
/// `out_path`. The system temp dir (`/tmp`, a tmpfs, on the D10 AL2023 box) is the CORRECT
/// backing for a shared-memory floor — it IS memory; no durability is measured (see the module
/// doc), so this floor takes no `--scratch-dir` override.
fn unique_region_path() -> PathBuf {
    let counter = REGION_COUNTER.fetch_add(1, Ordering::Relaxed);
    std::env::temp_dir().join(format!("conclave-shm-{}-{counter}", std::process::id()))
}

/// Locate the `shm-echo` child binary next to the running binary
/// (`target/<profile>/shm-echo`, where `floor` sits and where `measure-cloud.sh` ships it),
/// else one level up (covers a test binary in `target/<profile>/deps/`, whose sibling
/// `shm-echo` is in the parent). Those two candidates cover every real layout — the local
/// `floor`/test binaries and the cloud rig — so no env override is offered (YAGNI). A missing
/// binary is a hard, fail-closed construction error (no stub).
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
