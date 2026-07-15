//! Cross-binary serialization for the `floor` end-to-end probe tests (DEBT-3, Prong 2).
//!
//! `cargo test --all` runs the four `floor_*_probe` integration binaries — and
//! `fmt_units` — as SEPARATE processes, each with its own pool of parallel test threads.
//! Every one of their `run_floor*` helpers spawns the real `floor` binary, so without
//! coordination the box runs many `floor` processes at once. A `floor` sweep RECORDS a
//! tail-vs-offered-rate curve and marks a rate `RUN INVALID` when the box cannot sustain
//! it; under that self-inflicted oversubscription even the grids' lowest rates can miss,
//! flipping a would-be `RUN VALID` to `RUN INVALID` and a zero exit to non-zero. That is
//! the DEBT-3 flake: ENVIRONMENTAL contention, not a logic defect (the sweeps pass in
//! isolation and under normal load).
//!
//! [`floor_serial`] removes the contention at its ROOT by serializing every `floor` spawn
//! behind one process-wide, CROSS-BINARY advisory lock — an `O_EXCL` lockfile at a fixed
//! path in the system temp dir, which every test PROCESS contends on. At most one `floor`
//! runs at a time across the whole suite, so the tiny sweeps sustain reliably.
//!
//! This is test PARALLELISM control, NOT assertion weakening: it touches no assertion,
//! disables no test, and swallows no behavioral error. Every behavioral assertion still
//! runs and still means what it did. The accepted COST is that the `floor` e2e tests run
//! serially (a few extra seconds of wall-clock) — the deliberate trade for zero flake.
//!
//! ★ HOLD THE GUARD ACROSS A WHOLE MEASUREMENT, NOT PER SPAWN, WHERE THE SPAWN IS BRACKETED. ★
//! A `l3c-verify` cell is authenticated against a HOST-OBSERVED window (marks the `floor` child
//! stamps), and the gate REFUSES a bracket whose slack exceeds a fixed cap. If the lock is
//! acquired PER `floor` spawn — AFTER the pre-window host poll — then the time spent waiting on
//! this machine-global lock lands BETWEEN the poll and the window, i.e. INSIDE `slack_before`,
//! and a busy queue silently refuses an honest cell. A fixture that brackets its measurement
//! must therefore take ONE guard BEFORE its first pre-window poll and hold it across the whole
//! `poll → floor → poll` sequence, so the queue wait falls OUTSIDE the bracket. [`floor_serial`]
//! is REENTRANT per-thread precisely to make that safe when such a fixture nests a second one.
//!
//! Safety properties (all fail toward "run the test", never "wedge the suite"):
//!  * FAIL-OPEN — any lock error other than "already held" (an unwritable temp dir, a
//!    permission failure) returns a no-op guard, so the suite can never wedge on the lock;
//!    worst case a test runs unserialized, exactly as it did before this module existed.
//!  * STALE RECLAIM — a lockfile a CRASHED test left behind is stolen once it is older
//!    than [`STALE_AFTER`] (chosen well above the worst-case single `floor` run), so one
//!    crash cannot deadlock the rest of the suite. (With the bracketing hold above, a stale
//!    steal can no longer inflate a cell's `slack_before`: the wait it might cause is at the
//!    fixture's FIRST acquire, before its first poll — outside every bracket.)
//!  * OWNERSHIP-CHECKED RELEASE — the guard stamps its PID into the lockfile and, on Drop,
//!    removes the file ONLY if it still holds that PID, so a guard whose lock was
//!    stale-stolen by another process never deletes the new owner's fresh lock.
//!  * REENTRANT PER-THREAD — a nested acquire on the SAME thread (a test that builds a second
//!    fixture while the first is alive) does NOT re-touch the file; it bumps a thread-local
//!    depth and the file is released when the OUTERMOST guard drops. Different threads and
//!    other processes still contend on the file, so a single-spawn caller is unchanged.
//!
//! SAME-USER assumption: this is a same-user CI/dev serializer, not a cross-tenant security
//! boundary. The `O_EXCL` `create_new` + the sticky `/tmp` (or per-user temp dir) make it safe
//! against this suite's own processes; the shm `O_NOFOLLOW` symlink-refusal lesson does not
//! apply here because `create_new` never opens a pre-existing path (a planted symlink makes it
//! fail `AlreadyExists`, which fails open — never follows).

use std::cell::Cell;
use std::fs::{self, OpenOptions};
use std::io::{ErrorKind, Read, Write};
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

/// The single advisory lockfile every floor-e2e test PROCESS contends on. One fixed name
/// in the system temp dir makes the lock CROSS-BINARY (the four probe binaries + the
/// `fmt_units` binary all see it), not merely intra-binary.
fn lock_path() -> PathBuf {
    std::env::temp_dir().join("conclave-floor-e2e.lock")
}

/// A lockfile older than this is presumed abandoned by a crashed test and is stolen.
/// Chosen well ABOVE the worst-case single `floor` sweep in this suite (a couple of
/// seconds, even the F_FULLFSYNC fdatasync sweep) so a live-but-slow holder is never
/// robbed, and well BELOW a "hung forever" wedge so one crash cannot deadlock the suite.
const STALE_AFTER: Duration = Duration::from_secs(30);

/// Give up waiting and FAIL OPEN after this long. Longer than the whole serialized
/// floor-spawn queue could legitimately take, so a hit signals a genuine wedge (not normal
/// queueing); on hit the test proceeds UNSERIALIZED rather than hang forever.
const ACQUIRE_TIMEOUT: Duration = Duration::from_secs(300);

/// Poll interval while spinning for a held lock.
const SPIN: Duration = Duration::from_millis(25);

thread_local! {
    /// How many live [`FloorGuard`]s this thread holds. The FIRST (`0 → 1`) acquires the
    /// cross-process file lock; deeper acquisitions are REENTRANT no-ops that only bump the
    /// count, and the file lock is released when the count returns to `0`.
    ///
    /// WHY REENTRANCY: a caller may hold ONE fixture-scoped guard across a whole measurement
    /// sequence (so the acquisition WAIT falls OUTSIDE the host-observed window it brackets —
    /// otherwise the queue wait is charged to the gate's bracket-slack and refuses the cell),
    /// and some tests build a SECOND fixture while the first is still alive. Without
    /// reentrancy the nested acquire would deadlock on this process's own file lock until the
    /// 30 s stale reclaim stole it. This is THREAD-LOCAL, so different test threads (and other
    /// processes) still contend on the file exactly as before — a single-spawn caller sees the
    /// identical `0 → 1 → 0` behaviour this had before reentrancy existed.
    static GUARD_DEPTH: Cell<u32> = const { Cell::new(0) };
}

/// Cross-binary advisory lock guard (DEBT-3). While a held guard is alive, this process
/// owns the floor-e2e lock; on Drop it releases the lock IFF it is the OUTERMOST guard on
/// this thread AND still owns the file. A fail-open guard (`held == false`) owns nothing.
///
/// MUST be bound to a NAMED local (`let _serial = floor_serial();`) so it lives across the
/// `floor` spawn; `let _ = floor_serial();` would drop it immediately and defeat the
/// serialization.
#[must_use = "bind the guard to a named local; it must live across the floor spawn"]
pub struct FloorGuard {
    /// True IFF this is the OUTERMOST guard on the thread — the one that took the file lock and
    /// must release it. Reentrant (inner) guards and fail-open guards are `false`.
    owns_file: bool,
}

impl Drop for FloorGuard {
    fn drop(&mut self) {
        // Every guard decrements the thread's depth; only the outermost one that took the file
        // lock releases it, and only if this process still owns it (a stale-stolen lock is left
        // to its new owner).
        GUARD_DEPTH.with(|depth| depth.set(depth.get().saturating_sub(1)));
        if self.owns_file && lockfile_holds_our_pid() {
            let _ = fs::remove_file(lock_path());
        }
    }
}

/// Acquire the process-wide, cross-binary advisory lock that serializes `floor` spawns.
///
/// REENTRANT on this thread: if a guard is already held here (e.g. a fixture holds one across
/// its whole measurement), this returns a no-op inner guard that only bumps the depth — no
/// second file acquisition, so a nested fixture cannot deadlock on this process's own lock.
/// The outermost acquisition spins (stealing a stale lock, else sleeping [`SPIN`]) until it
/// wins the `O_EXCL` create, then stamps its PID and returns the file-owning guard. On any
/// non-contention error, or after [`ACQUIRE_TIMEOUT`], returns a no-op guard (fail-open).
pub fn floor_serial() -> FloorGuard {
    // Every returned guard bumps the depth exactly once and its Drop decrements exactly once,
    // so the count is always the number of live guards on this thread — independent of whether
    // any of them actually holds the file. `owns_file` is set on ONLY the guard that created it.
    let reentrant = GUARD_DEPTH.with(Cell::get) > 0;
    GUARD_DEPTH.with(|depth| depth.set(depth.get() + 1));

    // Reentrant fast path: this thread already holds a guard — nest without touching the file.
    if reentrant {
        return FloorGuard { owns_file: false };
    }

    let path = lock_path();
    let start = SystemTime::now();
    loop {
        match OpenOptions::new().write(true).create_new(true).open(&path) {
            Ok(mut file) => {
                // Best-effort PID stamp for ownership-checked release; a write failure is
                // harmless (Drop simply won't match, leaving the file to stale reclaim).
                let _ = write!(file, "{}", std::process::id());
                return FloorGuard { owns_file: true };
            }
            Err(e) if e.kind() == ErrorKind::AlreadyExists => {
                if lock_is_stale(&path) {
                    // A crashed test's abandoned lock — steal it and retry the create.
                    let _ = fs::remove_file(&path);
                    continue;
                }
                match start.elapsed() {
                    Ok(waited) if waited >= ACQUIRE_TIMEOUT => return FloorGuard { owns_file: false },
                    _ => {
                        std::thread::sleep(SPIN);
                        continue;
                    }
                }
            }
            // FAIL OPEN on any other error: never wedge the suite on the lock.
            Err(_) => return FloorGuard { owns_file: false },
        }
    }
}

/// Whether the lockfile is older than [`STALE_AFTER`]. If its mtime cannot be read (it was
/// removed out from under us, or the platform lacks mtime), treat it as NOT stale — never
/// steal a lock we cannot PROVE is abandoned.
fn lock_is_stale(path: &Path) -> bool {
    let Ok(modified) = fs::metadata(path).and_then(|meta| meta.modified()) else {
        return false;
    };
    modified.elapsed().is_ok_and(|age| age >= STALE_AFTER)
}

/// Whether the lockfile currently contains THIS process's PID — the ownership check for
/// release. A mismatch (or an unreadable file) means another process now owns the lock
/// (ours was stale-stolen), so we must NOT delete it.
fn lockfile_holds_our_pid() -> bool {
    let me = std::process::id().to_string();
    let mut contents = String::new();
    match OpenOptions::new().read(true).open(lock_path()) {
        Ok(mut file) => file.read_to_string(&mut contents).is_ok() && contents.trim() == me.as_str(),
        Err(_) => false,
    }
}
