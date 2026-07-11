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
//! Safety properties (all fail toward "run the test", never "wedge the suite"):
//!  * FAIL-OPEN — any lock error other than "already held" (an unwritable temp dir, a
//!    permission failure) returns a no-op guard, so the suite can never wedge on the lock;
//!    worst case a test runs unserialized, exactly as it did before this module existed.
//!  * STALE RECLAIM — a lockfile a CRASHED test left behind is stolen once it is older
//!    than [`STALE_AFTER`] (chosen well above the worst-case single `floor` run), so one
//!    crash cannot deadlock the rest of the suite.
//!  * OWNERSHIP-CHECKED RELEASE — the guard stamps its PID into the lockfile and, on Drop,
//!    removes the file ONLY if it still holds that PID, so a guard whose lock was
//!    stale-stolen by another process never deletes the new owner's fresh lock.
//!
//! SAME-USER assumption: this is a same-user CI/dev serializer, not a cross-tenant security
//! boundary. The `O_EXCL` `create_new` + the sticky `/tmp` (or per-user temp dir) make it safe
//! against this suite's own processes; the shm `O_NOFOLLOW` symlink-refusal lesson does not
//! apply here because `create_new` never opens a pre-existing path (a planted symlink makes it
//! fail `AlreadyExists`, which fails open — never follows).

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

/// Cross-binary advisory lock guard (DEBT-3). While a held guard is alive, this process
/// owns the floor-e2e lock; on Drop it releases the lock IFF it still owns it. A fail-open
/// guard (`held == false`) owns nothing and releases nothing.
///
/// MUST be bound to a NAMED local (`let _serial = floor_serial();`) so it lives across the
/// `floor` spawn; `let _ = floor_serial();` would drop it immediately and defeat the
/// serialization.
#[must_use = "bind the guard to a named local; it must live across the floor spawn"]
pub struct FloorGuard {
    held: bool,
}

impl Drop for FloorGuard {
    fn drop(&mut self) {
        if self.held && lockfile_holds_our_pid() {
            let _ = fs::remove_file(lock_path());
        }
    }
}

/// Acquire the process-wide, cross-binary advisory lock that serializes `floor` spawns.
/// Spins (stealing a stale lock, else sleeping [`SPIN`]) until it wins the `O_EXCL`
/// create, then stamps its PID into the file and returns a held guard. On any
/// non-contention error, or after [`ACQUIRE_TIMEOUT`], returns a no-op guard (fail-open).
pub fn floor_serial() -> FloorGuard {
    let path = lock_path();
    let start = SystemTime::now();
    loop {
        match OpenOptions::new().write(true).create_new(true).open(&path) {
            Ok(mut file) => {
                // Best-effort PID stamp for ownership-checked release; a write failure is
                // harmless (Drop simply won't match, leaving the file to stale reclaim).
                let _ = write!(file, "{}", std::process::id());
                return FloorGuard { held: true };
            }
            Err(e) if e.kind() == ErrorKind::AlreadyExists => {
                if lock_is_stale(&path) {
                    // A crashed test's abandoned lock — steal it and retry the create.
                    let _ = fs::remove_file(&path);
                    continue;
                }
                match start.elapsed() {
                    Ok(waited) if waited >= ACQUIRE_TIMEOUT => return FloorGuard { held: false },
                    _ => {
                        std::thread::sleep(SPIN);
                        continue;
                    }
                }
            }
            // FAIL OPEN on any other error: never wedge the suite on the lock.
            Err(_) => return FloorGuard { held: false },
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
