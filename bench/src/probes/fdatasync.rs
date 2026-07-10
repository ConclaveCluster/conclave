//! The durable page-cache write floor probe (SPEC §10 AC4).
//!
//! This measures the speed of light for a WAL-class durability barrier: overwrite a
//! pre-allocated, one-page (4096-byte) scratch file in place — the first 8 bytes
//! carrying a monotonic `u64` token — then flush it with
//! [`File::sync_data`](std::fs::File::sync_data), which is `fdatasync(2)` on Linux (the
//! authoritative D10 platform, ARM Graviton, `linux`/`aarch64`). One sample is exactly
//! one positioned `pwrite` at offset 0 + one `fdatasync` (the `pwrite` carries its offset
//! as an argument, so there is NO `lseek` on the measured path): no allocation per sample
//! (the 4096-byte page buffer is pre-allocated once and reused, the token is `Copy`), and
//! no read on the timed path.
//!
//! It is a PEER floor to the in-process ring ([`super::ring`], AC2) and the UDP-loopback
//! round-trip ([`super::udp`], AC3): a DISTINCT metric with no drift relationship to
//! either (durable storage is not a layer "below" a socket or a ring), so the drift gate
//! takes the honest `NoBaseline` path for the fdatasync floor rather than diffing it
//! against either peer.
//!
//! # Why `fdatasync` is correct here AND strictly faster than `fsync`
//!
//! Construction pre-allocates the file to exactly one page and calls
//! [`File::sync_all`](std::fs::File::sync_all) (fsync) ONCE, durably establishing the
//! file's **size and block allocation** — the inode metadata `fdatasync` deliberately
//! does NOT flush. After that, every measured sample is a **same-size overwrite**: the
//! size and block map never change, so `sync_data` (fdatasync) flushes just the dirtied
//! page with **no inode-metadata journal write**, strictly faster than `fsync`/`sync_all`
//! (which additionally flush mtime/ctime). This is the exact WAL append-then-flush
//! pattern, so `fdatasync` is both the correct durability primitive AND the fastest one
//! for it. The one construction fsync is UNMEASURED (outside the timed sweep).
//!
//! # Why `/var/tmp`, NEVER `/tmp` (the scratch MUST be on durable block storage)
//!
//! The scratch file defaults to **`/var/tmp`**, not `std::env::temp_dir()` (`/tmp`).
//! This is load-bearing for the measurement's honesty: on the D10-authoritative AL2023
//! AMI, **`/tmp` is a `tmpfs` (RAM) mount**, and the kernel wires a tmpfs inode's flush
//! op to `noop_fsync` — so `fdatasync` on a `/tmp` file is a **no-op** and the probe would
//! record a RAM-write latency **mislabeled as an EBS durability floor**. `/var/tmp` stays
//! on the EBS root filesystem on AL2023 (and is APFS — durable — on the macOS dev box), so
//! the barrier actually reaches block storage. The recorded provenance names the backing
//! device + fstype (via `measure-cloud.sh`), and both the committed-baseline test's
//! in-band `!tmpfs` assertion and `measure-cloud.sh`'s `findmnt` tmpfs-refusal fail closed
//! if a future scratch dir ever lands on RAM. Callers may override the dir
//! ([`FdatasyncProbe::new_in`] / `floor --scratch-dir`), but the default is durable.
//!
//! # Chosen over `io_uring` (D11, cloud/container-native)
//!
//! `fdatasync` (and the positioned `pwrite`/`pread` this probe uses) are bog-standard
//! POSIX syscalls allowed by the default container seccomp profile and implemented by
//! gVisor, so a runtime built on them starts on managed cloud. `io_uring` is blocked by
//! that default seccomp profile and unimplemented by gVisor (D11), so this floor
//! deliberately does NOT use it. Pure `std` — no `libc`, no `nix` (D9: the std syscall IS
//! the standard).
//!
//! # macOS dev-box caveat (non-authoritative)
//!
//! On macOS `std`'s `File::sync_data` maps to `fcntl(fd, F_FULLFSYNC)` — a REAL ~5 ms
//! drive-cache media barrier. Measured on an otherwise-idle dev box, the aggregate
//! durable-write throughput rises MONOTONICALLY with concurrency — from ~208/sec for a
//! single writer up to ~332/sec across four concurrent writers (each figure the sum of the
//! concurrent writers' measured per-writer rates). The barrier SERIALIZES — every writer
//! waits on a full drive-cache flush, so per-writer latency RISES with contention — yet
//! each `F_FULLFSYNC` COALESCES: one flush group-commits ALL the concurrent writers'
//! pending pages at once, so AGGREGATE throughput also rises with writer count. (A
//! serialized barrier with group commit, not a flat serial queue — which is why
//! "serializes" and "rising aggregate" are both true and not contradictory.) It is a slow
//! but HONEST durability flush, not a cheap non-media hint. It is still non-authoritative per
//! SPEC §8 D10: the dev box's tail is not reproducible within D4's 2× and it is not the
//! frozen config, so the dev-box run is a smoke test only, never a committed number. The
//! committed baseline is recorded exclusively on the D10-authoritative ARM-Linux Graviton,
//! where `sync_data` is `fdatasync(2)` against network-attached EBS.
//!
//! # Anti-phantom contract (read-back of durable state, and its known limit)
//!
//! `fdatasync` is one-way durability, not a round-trip, so — unlike the ring/UDP echo
//! test — there is no returned value to corrupt. The anti-phantom proof is instead an
//! OUT-OF-BAND read-back of the durable file: [`FdatasyncProbe::committed_token`] reads
//! the 8 token bytes back from offset 0 of the scratch FILE (never on the timed path).
//! [`FdatasyncProbe::new`] seeds offset 0 with construction ZEROS, so a phantom no-op
//! `round_trip` (returns `Ok` without writing) leaves the durable bytes at 0 and is
//! detected; [`FdatasyncProbe::with_write_transform`] lets a test inject a corrupting
//! write transform so the durable bytes provably track `token + transform`, not a
//! constant.
//!
//! KNOWN LIMITATION (documented, not a gap): a read from the same handle hits the page
//! cache, so `committed_token` cannot prove `fdatasync` flushed to MEDIA (that needs
//! power-loss testing, out of scope). It proves `round_trip` performs a token-DEPENDENT
//! durable write; that `sync_data` is on the path and its error propagates is enforced by
//! the drift reviewer's code read and by the measured latency magnitude on the D10 box
//! being in the fdatasync range.

use std::fs::{File, OpenOptions};
use std::io;
use std::os::unix::fs::FileExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use crate::harness::{Probe, ProbeError};

/// The metric id this probe records under — the artifact `metric` and the drift
/// baseline filename stem.
pub const FDATASYNC_METRIC: &str = "fdatasync-page-write";

/// The fixed offered-rate grid (durable page-writes/sec) the fdatasync floor is swept
/// over, strictly ascending. Starting grid, tuned by the first two-stage D10 recording
/// on the AUTHORITATIVE environment (SPEC §8 D10, spec v1.3) exactly as the ring/UDP
/// grids were — an ephemeral pinned `c7g.xlarge`, NOT the darwin dev box (whose tails are
/// not reproducible within D4's 2×), N=7 boxes × M=3 runs. The committed baseline
/// `bench/baselines/fdatasync-page-write.json` is recorded there via
/// `just record-baseline fdatasync bench/baselines/fdatasync-page-write.json`, never a
/// local run.
///
/// A durable page-write is a `write` + an `fdatasync` all the way to (network-attached
/// EBS) storage — a ~100 µs–several-ms barrier, orders of magnitude slower than the
/// in-process ring or the loopback socket. Its sustainable rate therefore lives FAR below
/// D10's literal "grid begins ≥500 kHz" (which is a measured consequence of the fast ring
/// floor). S0.2's UDP floor already established the precedent of a sub-500 kHz grid
/// (`[10k, 50k, 400k, 800k]`) without a §8 amendment, treating ≥500 kHz as
/// ring-floor-specific; this floor follows that precedent with an even-lower grid:
///
/// - **25/sec (40 ms period)** — the lowest rate, set by the DEV BOX rather than the
///   Graviton: on macOS `File::sync_data` maps to `fcntl(F_FULLFSYNC)`, a real ~5 ms
///   serialized-but-coalescing drive-cache barrier (see the macOS caveat above), and the
///   e2e floor tests run 4 `floor` processes in parallel (deliverable, machine-line,
///   diffable, and scratch-dir-override), so the achievable aggregate is ~332
///   durable-writes/sec 4-way (measured). 4×25 = 100/sec ≪ ~332/sec ⇒ ~3.3× headroom, so
///   the lowest rate sustains reliably under that 4-way contention — which the e2e floor
///   tests REQUIRE (the lowest rate must keep the recorded curve non-empty so `floor`
///   exits 0). It sustains trivially on the (slower-per-op but single-tenant) D10 Graviton
///   too.
/// - **100/sec — the sustained committed edge; the reproducibility criterion for the
///   `[25, 100]` committed band.** The D10 bar (SPEC §8 D10 v1.5) is that the committed
///   TWO-STAGE median-of-medians VALUE — the number the drift gate actually compares —
///   reproduces within D4's 2× ACROSS independent recordings, NOT that any single
///   recording's raw across-box spread is under 2×. Both committed points clear it: across
///   two independent 7×3 recordings the median p99.9 moved 1.51→1.42 ms at 25/sec (1.06×)
///   and 1.14→1.58 ms at 100/sec (1.39×). The session-1 medians (1.51 ms / 1.14 ms) are
///   re-derivable for D3 audit from the pre-drop session-1 recording committed at
///   `bench/baselines/fdatasync-page-write.s0.3-session1-predrop.json` (run
///   `median-src-1-r1`); the committed `[25, 100]` baseline itself is session-2. Their RAW
///   across-box p99.9 spreads CAN exceed 2× on a noisy EBS (up to 2.69× at 25/sec and 2.41×
///   at 100/sec in the second recording, disclosed in `provenance.environment`), but the
///   two-stage median rejects the outlier boxes — which is exactly the method's job — so the
///   committed VALUE is stable even when a single session's spread is not.
/// - **500/sec DROPPED (conservatively; DEBT-2).** Its across-box per-box-median p99.9
///   spread is the WIDEST of the grid — **4.06× (966 µs–3.93 ms)** — with box-0's
///   within-box spread **3.4× (1.15–3.87 ms)**: 500/sec fdatasync sits at the ragged EBS
///   sustain edge where placement/co-tenancy noise dominates, and there is NO second-session
///   recording to confirm its median VALUE reproduces within D4's 2× (the D10 v1.5 bar
///   above), so it is left OUT of the committed curve (leaving `[25, 100]`). This is more
///   conservative than — and distinct from — the UDP-100k drop (DEBT-1), which was dropped
///   at a far-more-extreme 15× spread where the MEDIAN ITSELF was unstable; here the 500/sec
///   median may well be fine, but is unconfirmed. Per D3 (every recorded number names its
///   artifact), the spread was measured in the pre-drop session-1 recording, committed for
///   D3 re-verification at `bench/baselines/fdatasync-page-write.s0.3-session1-predrop.json`
///   (run `median-src-1-r1`), whose provenance carried `p99_9-spread[… 500:966143-3926015]`.
/// - **5000/sec (200 µs period)** — brackets the ceiling: UNSUSTAINABLE on real-fdatasync
///   EBS (a ~ms barrier cannot hold a 200 µs period), exercising the AC7 `RUN INVALID`
///   (Unsustainable) validity gate in the real baseline.
///
/// A fixed grid also guarantees the baseline and a future same-metric candidate share
/// offered rates by construction (the emitter side of the disjoint-grid guard).
pub const FDATASYNC_OFFERED_RATES_OPS_PER_SEC: &[u64] = &[25, 100, 5000];

/// Default scratch directory: `/var/tmp`. Durable block-backed storage on BOTH the
/// D10-authoritative AL2023 Graviton (EBS root fs) and the macOS dev box (APFS) — unlike
/// `/tmp`, which is a `tmpfs` (RAM) mount on AL2023 where `fdatasync` is a no-op. See the
/// module doc's "Why `/var/tmp`, NEVER `/tmp`" section.
const DEFAULT_SCRATCH_DIR: &str = "/var/tmp";

/// The scratch file's fixed size: one page. Overwritten in place every sample so the
/// file never grows and `fdatasync` never has to flush a size/block-map change.
const PAGE_BYTES: usize = 4096;

/// Process-wide counter making each probe's scratch path unique, so parallel probes in
/// one test run never collide on a filename.
static SCRATCH_COUNTER: AtomicU64 = AtomicU64::new(0);

/// A real durable page-cache write probe: overwrite one pre-allocated 4096-byte page in
/// place then `fdatasync`.
///
/// Owns an `O_RDWR` handle to a process-unique one-page scratch file plus the reused
/// write buffer. Dropping the probe removes the scratch file, so the many probes a test
/// run creates never leak files; the `File` handle closes on drop automatically.
pub struct FdatasyncProbe {
    /// The `O_RDWR` scratch file, pre-allocated to exactly one page.
    file: File,
    /// The scratch file's path, removed on `Drop`.
    path: PathBuf,
    /// Reused 4096-byte write buffer — pre-allocated once, so no per-sample heap
    /// allocation. Its first 8 bytes carry the token; the rest is fixed zero filler.
    page: [u8; PAGE_BYTES],
    /// Monotonic token stamped into the durable page each sample.
    next_token: u64,
    /// Applied to the token before its bytes are written. The production constructor
    /// installs the identity; the test seam installs a corrupting transform.
    write_transform: fn(u64) -> u64,
}

impl FdatasyncProbe {
    /// Production constructor: an identity write (the raw token bytes are written
    /// unchanged) with the scratch file in the durable default dir ([`DEFAULT_SCRATCH_DIR`],
    /// `/var/tmp`). This is what `floor --probe fdatasync` instantiates (absent a
    /// `--scratch-dir` override). Fallible because creating and pre-allocating the scratch
    /// file can fail (like [`super::udp::UdpProbe::new`]).
    pub fn new() -> io::Result<FdatasyncProbe> {
        Self::new_in(Path::new(DEFAULT_SCRATCH_DIR))
    }

    /// Production constructor with an explicit scratch directory (identity write). The dir
    /// MUST be durable block-backed storage — a `tmpfs`/RAM dir makes `fdatasync` a no-op
    /// (see the module doc). `floor --scratch-dir <path>` routes here; the default is
    /// `/var/tmp`.
    pub fn new_in(dir: &Path) -> io::Result<FdatasyncProbe> {
        Self::with_write_transform_in(dir, |token| token)
    }

    /// Test-seam constructor (durable default dir): the per-sample write applies
    /// `transform` to the token before serializing its bytes. A corrupting transform (e.g.
    /// `|t| t.wrapping_add(1)`) makes the durable bytes differ from the raw token, which
    /// the out-of-band [`committed_token`](FdatasyncProbe::committed_token) read-back
    /// detects — the anti-phantom proof that `round_trip` genuinely serialized the token to
    /// disk.
    pub fn with_write_transform(transform: fn(u64) -> u64) -> io::Result<FdatasyncProbe> {
        Self::with_write_transform_in(Path::new(DEFAULT_SCRATCH_DIR), transform)
    }

    /// Test-seam constructor with an explicit scratch directory and write transform — the
    /// one place construction actually happens; the other three constructors delegate here.
    pub fn with_write_transform_in(dir: &Path, transform: fn(u64) -> u64) -> io::Result<FdatasyncProbe> {
        let path = unique_scratch_path(dir);
        // `.create_new(true)` opens `O_CREAT|O_EXCL`: it fails closed on ANY pre-existing
        // path — including a symlink an attacker planted at the (process-unique) name — so
        // this can never be a confused deputy that truncates an arbitrary file on a shared
        // host. The name is process-unique + removed on Drop, so no legitimate collision
        // occurs within a run; a stale same-pid file surfaces as an io::Error → `floor`
        // FAILURE → re-run (fail-closed), never a silent overwrite.
        let file = OpenOptions::new().read(true).write(true).create_new(true).open(&path)?;

        // Pre-allocate: write one full zero page (positioned pwrite at offset 0) and fsync
        // ONCE so the file's SIZE and block allocation are durable (the metadata fdatasync
        // deliberately does not flush) and offset 0 holds the construction ZEROS a phantom
        // no-op is distinguishable from. This construction fsync is UNMEASURED.
        let page = [0u8; PAGE_BYTES];
        file.write_all_at(&page, 0)?;
        file.sync_all()?;

        Ok(FdatasyncProbe {
            file,
            path,
            page,
            next_token: 1,
            write_transform: transform,
        })
    }

    /// TEST-ONLY out-of-band observer (NEVER on the timed path): read the 8 token bytes
    /// back from offset 0 of the scratch FILE and decode them — the outside observer's
    /// view of durable state.
    ///
    /// This is a REAL file read (`read_exact_at` at offset 0), NOT an in-memory counter:
    /// a phantom `round_trip` that bumped the counter without writing would leave the
    /// construction zeros here and be detected. (Reading through the same handle hits the
    /// page cache, so this proves a token-dependent durable WRITE, not a media flush — see
    /// the module doc's known-limitation note.)
    pub fn committed_token(&self) -> io::Result<u64> {
        let mut bytes = [0u8; 8];
        self.file.read_exact_at(&mut bytes, 0)?;
        Ok(u64::from_ne_bytes(bytes))
    }

    /// TEST-ONLY: the last RAW (pre-transform) token the probe wrote — `next_token - 1`.
    /// Lets a test compare the durable bytes to intent without predicting the internal
    /// counter's start value. The corruption test asserts
    /// `committed_token() == last_written_token() + CORRUPTION`, so this is the raw token,
    /// never the transformed one.
    pub fn last_written_token(&self) -> u64 {
        self.next_token.wrapping_sub(1)
    }
}

impl Probe for FdatasyncProbe {
    fn metric(&self) -> &str {
        FDATASYNC_METRIC
    }

    fn round_trip(&mut self) -> Result<(), ProbeError> {
        let token = self.next_token;
        self.next_token = self.next_token.wrapping_add(1);

        // Serialize the (transformed) token into the first 8 bytes of the reused page
        // buffer; the rest stays fixed zero filler. No allocation, no copy a borrow
        // avoids — the write reads straight from this buffer.
        //
        // The `write_transform` fn-pointer indirect call is on the measured path (unlike
        // UDP, which offloads its transform to the echo thread). It is deliberately NOT
        // monomorphized: there is no peer thread to offload to here (the anti-phantom is an
        // out-of-band file read-back, not an echo), the indirect target is CONSTANT per
        // probe (branch-predicted, ~1–3 ns), i.e. ~0.001% of a ~ms fdatasync — genuine
        // noise at this layer, so a generic `<F: Fn(u64)->u64>` would be speculative
        // generality (SPEC §5) the ~ms floor does not justify. A FAST future durability
        // layer (ns-scale) should revisit this then (compile-time monomorphization),
        // measured at that time — not now.
        let written = (self.write_transform)(token);
        self.page[..8].copy_from_slice(&written.to_ne_bytes());

        // The ONE measured op: a positioned pwrite of the page at offset 0 (no lseek — the
        // offset is an argument) then the fdatasync barrier. Both `write_all_at` and
        // `sync_data` take `&File`, so no cursor and no `&mut` are needed. Any IO error
        // fails the sample closed → the engine records the rate as LostSample (a durability
        // floor with a failing write/fdatasync is unusable, never silently valid).
        self.file
            .write_all_at(&self.page, 0)
            .and_then(|()| self.file.sync_data())
            .map_err(|error| ProbeError::new(&format!("fdatasync durable page write failed: {error}")))
    }
}

impl Drop for FdatasyncProbe {
    fn drop(&mut self) {
        // Best-effort removal of the scratch file so the many probes a test run creates
        // never leak files. An error here (e.g. the file was already removed by a
        // co-located process) cannot be propagated out of Drop and is intentionally
        // discarded, as UdpProbe's Drop discards its join error. The File handle closes
        // automatically.
        let _ = std::fs::remove_file(&self.path);
    }
}

/// A process-unique scratch path in `dir`, keyed by pid + a per-process atomic counter so
/// parallel probes never collide. Dependency-free (no `tempfile`), like the tests'
/// `out_path`. `dir` must be durable block storage (see the module doc); the default is
/// [`DEFAULT_SCRATCH_DIR`].
fn unique_scratch_path(dir: &Path) -> PathBuf {
    let counter = SCRATCH_COUNTER.fetch_add(1, Ordering::Relaxed);
    dir.join(format!("conclave-fdatasync-{}-{counter}.dat", std::process::id()))
}
