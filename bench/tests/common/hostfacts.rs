//! Test-side builder for the L3.C HOST-FACTS SERIES and the subject's WINDOW MARKS (design D2/D3).
//!
//! # What this is, and what it deliberately is NOT
//!
//! It builds the gate's input **through the REAL shared type** (`conclave_bench::hostfacts::HostFacts`),
//! never as hand-written JSON. That is the D1 point applied to the tests themselves: a schema change is a
//! COMPILE ERROR here, not a green test against a stale mirror.
//!
//! It is NOT the anti-mirror oracle. **`l3c_producer_consumer_seam.rs` is** — there the REAL
//! `l3c-hostfacts` binary reads a synthetic HOST TREE and its REAL BYTES are fed to the REAL gate. This
//! builder exists for the tests whose subject is the GATE'S LOGIC (which label refuses which measurement),
//! where the input must be *constructed* to isolate one contradiction at a time. Both are needed, and only
//! one of them can be the seam.
//!
//! # Why the window is at a FIXED, ABSOLUTE instant
//!
//! The gate DISCLOSES the numbers it reasoned from — the window it observed, the bracketing slack, the
//! accounted-periods ratio. If those were derived from `SystemTime::now()`, every one of them would be an
//! arbitrary 19-digit string in the gate's output, and a test that greps that output for a digit substring
//! (`the_second_witness_is_host_derived_and_absent_is_not_zero` asserts the in-pod-derived `179` never
//! appears) would become a coin-flip that eventually lands wrong. **A fixed window makes every printed
//! number deterministic**, so those assertions mean exactly what they say, forever. `File::set_times` (std,
//! since 1.75) pins the marks' MTIME — which is the timestamp the gate reads, because the HOST kernel sets
//! it and the sandbox cannot.
//!
//! `dead_code` is allowed HERE and nowhere else: this module is `#[path]`-included into SEVERAL test
//! binaries, and each of them legitimately uses a different subset of it (the gate tests bracket marks a
//! real `floor` stamped; the seam tests mutate the producer's bytes). Rust's reachability analysis runs
//! per-binary, so an item every OTHER binary uses still reads as dead in this one. It suppresses nothing
//! about production code and no assertion depends on it.
#![allow(dead_code)]

use std::fs::{self, File, FileTimes};
use std::path::{Path, PathBuf};
use std::time::{Duration, UNIX_EPOCH};

use conclave_bench::hostfacts::{
    CgroupCounters, CgroupSample, Fact, HOST_FACTS_SCHEMA_VERSION, HostFacts, ProcEvidence, SANDBOX_RUNC,
    SANDBOX_RUNSC, WindowMark, window_mark_path, window_mark_unix_ns,
};
use serde_json::Value;

/// The instant the measurement window OPENS (ns since the epoch). Fixed, so every number the gate prints
/// is deterministic. Chosen to contain no digit sequence any assertion in this suite greps for.
pub const WINDOW_BEGIN_NS: u64 = 2_000_000_000_000_000_000;

/// How long the window lasts (20 s — the L3.C cell's sweep).
pub const WINDOW_LEN_NS: u64 = 20_000_000_000;

/// How far outside the window the bracketing samples were taken (1 s). The collector polls at 10 Hz, so a
/// real slack is ≤100 ms; 1 s is deliberately generous and, being exact, keeps the disclosed slack a round
/// number.
pub const SAMPLE_SLACK_NS: u64 = 1_000_000_000;

/// The pod-LIFETIME counters ALREADY ACCRUED when the window opens: image start, dynamic linking, the log
/// allocation — and, under gVisor, the sentry+gofer boot, which exceeds 50 ms of CPU inside a 100 ms
/// period. **95 of the first 100 periods were throttled and the duty loop has not started.**
///
/// Every fixture below carries it, so every one of these tests ALSO proves that the pod's boot decides
/// nothing: the gate reads the WINDOWED DELTA, and if it ever went back to reading the lifetime absolute,
/// the naive-cell trap would become a rubber stamp and every unthrottled control would be refused.
pub const BOOT: CgroupCounters = CgroupCounters {
    usage_usec: 5_000_000,
    nr_periods: 100,
    nr_throttled: 95,
    throttled_usec: 4_500_000,
};

/// One cell's host facts: the pod, its quota, and what its POD SLICE accrued ACROSS the window.
#[derive(Debug, Clone)]
pub struct Host {
    /// The cell name (the window marks are keyed on it).
    pub cell: &'static str,
    /// The pod UID — what `--expect-pod-uid` binds the facts to THE RUN with.
    pub pod_uid: &'static str,
    /// The sandbox the HOST KERNEL's exe links prove (`runc` | `runsc`). The evidence is generated to
    /// match, because the gate DERIVES the identity from the evidence and refuses a conclusion its own
    /// evidence contradicts.
    pub sandbox: &'static str,
    /// The pod slice's raw `cpu.max` (`"50000 100000"`, or `"max"` — NO QUOTA, the M5 trap).
    pub cpu_max: &'static str,
    /// What the pod slice accrued ACROSS the measurement window (the ONLY thing the gate gates on).
    pub delta: CgroupCounters,
    /// How many times the app container restarted (the pod slice survives a restart).
    pub restarts: u32,
}

impl Host {
    /// A cell whose pod slice accrued `delta` across the window.
    pub fn new(cell: &'static str, sandbox: &'static str, cpu_max: &'static str, delta: CgroupCounters) -> Host {
        Host {
            cell,
            pod_uid: "11111111-2222-3333-4444-555555555555",
            sandbox,
            cpu_max,
            delta,
            restarts: 0,
        }
    }

    /// The host kernel's exe links for this pod — the sandbox identity's ONLY evidence.
    ///
    /// A runsc pod shows ~10 runsc processes and the app is INVISIBLE to the host kernel (M9, measured);
    /// a runc pod shows the app itself, next to the pause container.
    fn evidence(&self) -> Vec<ProcEvidence> {
        let exes: &[&str] = if self.sandbox == SANDBOX_RUNSC {
            &["/usr/local/bin/runsc", "/usr/local/bin/runsc"]
        } else {
            &["/usr/local/bin/pause", "/usr/local/bin/floor"]
        };
        exes.iter()
            .enumerate()
            .map(|(index, exe)| ProcEvidence {
                pid: 1000 + index as u32,
                exe: (*exe).to_string(),
                cmdline: Vec::new(),
            })
            .collect()
    }

    /// The app container's own cgroup: PRESENT under runc; **ABSENT BY CONSTRUCTION under runsc** — M9
    /// measured ZERO matches for the container id, because every process lives in one unlimited sandbox
    /// scope and the pod slice is the sole enforcement point.
    fn container_cgroup(&self, counters: CgroupCounters) -> Fact<CgroupSample> {
        if self.sandbox == SANDBOX_RUNSC {
            return Fact::AbsentByConstruction {
                why: "no cgroup directory for the container id exists under the pod slice (0 matches) — M9".to_string(),
            };
        }
        Fact::Present(CgroupSample {
            path: format!(
                "sys/fs/cgroup/kubepods.slice/kubepods-pod{}.slice/app.scope",
                self.pod_uid
            ),
            cpu_max: self.cpu_max.to_string(),
            cpu_stat: counters,
        })
    }

    /// One sample of this pod, at `sampled_at_unix_ns`, with the pod slice at `counters`.
    fn sample(&self, sampled_at_unix_ns: u64, counters: CgroupCounters) -> HostFacts {
        let evidence = self.evidence();
        let platform = if self.sandbox == SANDBOX_RUNSC {
            Fact::LookupFailed {
                detail: "no runsc process has a readable cmdline in this fixture".to_string(),
            }
        } else {
            Fact::AbsentByConstruction {
                why: "this pod is not sandboxed, so there is no sandbox platform".to_string(),
            }
        };
        HostFacts {
            schema_version: HOST_FACTS_SCHEMA_VERSION,
            sampled_at_unix_ns,
            cell: self.cell.to_string(),
            pod_name: format!("l3c-{}", self.cell),
            pod_uid: self.pod_uid.to_string(),
            pod_namespace: "default".to_string(),
            sandbox: self.sandbox.to_string(),
            sandbox_evidence: Fact::Present(evidence),
            runtime_version: Fact::Present("runsc version release-20250107.0".to_string()),
            sandbox_platform: platform,
            restart_count: Fact::Present(self.restarts),
            pod_cgroup: Fact::Present(CgroupSample {
                path: format!("sys/fs/cgroup/kubepods.slice/kubepods-pod{}.slice", self.pod_uid),
                cpu_max: self.cpu_max.to_string(),
                cpu_stat: counters,
            }),
            container_cgroup: self.container_cgroup(counters),
        }
    }

    /// The two samples that BRACKET a window running from `begin_ns` to `end_ns`: the pod as it stood
    /// [`SAMPLE_SLACK_NS`] before it opened (already carrying its BOOT counters), and the same after it
    /// closed (BOOT + the window's own delta).
    fn bracketing_series(&self, begin_ns: u64, end_ns: u64) -> Vec<HostFacts> {
        let after = CgroupCounters {
            usage_usec: BOOT.usage_usec + self.delta.usage_usec,
            nr_periods: BOOT.nr_periods + self.delta.nr_periods,
            nr_throttled: BOOT.nr_throttled + self.delta.nr_throttled,
            throttled_usec: BOOT.throttled_usec + self.delta.throttled_usec,
        };
        vec![
            self.sample(begin_ns - SAMPLE_SLACK_NS, BOOT),
            self.sample(end_ns + SAMPLE_SLACK_NS, after),
        ]
    }
}

/// A temp directory holding one cell's window marks and its host-facts series.
pub struct HostFixture {
    root: PathBuf,
}

impl Drop for HostFixture {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.root);
    }
}

impl HostFixture {
    /// A fresh fixture. `tag` must be UNIQUE among the fixtures of THIS process and must contain **no
    /// digits** — see below.
    ///
    /// The root is scoped by [`process_tag`] as well as by `tag`, because the invariant this fixture
    /// actually needs is uniqueness per INVOCATION, not per test: `CARGO_TARGET_TMPDIR` is package-shared
    /// and stable across invocations, and both `new` and `Drop` `remove_dir_all` the root, so two
    /// concurrent `cargo test` processes sharing a root delete each other's fixtures mid-write. That
    /// scope covers a literal `tag` exactly as it covers a [`unique_tag`] one — the process-local counter
    /// cannot supply it, since it restarts at `a` in every process.
    ///
    /// It lives under `CARGO_TARGET_TMPDIR`, not the system temp dir, and for the same reason the window is
    /// at a fixed instant: **the gate PRINTS the paths it refuses**, and on macOS the system temp dir is
    /// `/var/folders/<random>/<random>/T/` — an arbitrary digit string this suite cannot control. A test
    /// that greps the gate's output for a digit substring (and one must:
    /// `the_second_witness_is_host_derived_and_absent_is_not_zero` asserts the in-pod-derived `179` never
    /// appears in it) would then be a coin flip decided by the OS's choice of temp directory. The process
    /// scope is in the same digit-free alphabet for exactly that reason.
    pub fn new(tag: &str) -> HostFixture {
        assert!(
            !tag.chars().any(|c| c.is_ascii_digit()),
            "a HostFixture tag must contain no digits: the gate prints the paths it refuses, and the digit \
             assertions in this suite must not be decided by a directory name; got {tag:?}"
        );
        let root = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!("l3c-hostfacts-{}-{tag}", process_tag()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(root.join("marks")).expect("marks dir");
        fs::create_dir_all(root.join("facts")).expect("facts dir");
        HostFixture { root }
    }

    /// The directory the SUBJECT stamped its window marks into (`--window-marks`).
    pub fn marks(&self) -> PathBuf {
        self.root.join("marks")
    }

    /// The cell's host-facts series (`--host-facts`).
    pub fn facts(&self, cell: &str) -> PathBuf {
        self.root.join("facts").join(format!("{cell}.jsonl"))
    }

    /// Write the cell's WINDOW MARKS (with pinned, HOST-SET mtimes) and its bracketing sample SERIES.
    pub fn write(&self, host: &Host) {
        self.write_mutated(host, |_| {});
    }

    /// The same, with the producer's bytes MUTATED before the gate sees them — the only way a defect enters
    /// a fixture in this suite (delete a key, null a key), so a schema the gate cannot parse is a REFUSAL
    /// rather than a silently-defaulted `None`.
    pub fn write_mutated(&self, host: &Host, mutate: impl Fn(&mut Value)) {
        stamp(&self.marks(), host.cell, WindowMark::Begin, WINDOW_BEGIN_NS);
        stamp(
            &self.marks(),
            host.cell,
            WindowMark::End,
            WINDOW_BEGIN_NS + WINDOW_LEN_NS,
        );
        self.write_series(host, WINDOW_BEGIN_NS, WINDOW_BEGIN_NS + WINDOW_LEN_NS, mutate);
    }

    /// Write ONLY the series, bracketing marks that ALREADY EXIST — the ones the REAL `floor --mark-window`
    /// just stamped.
    ///
    /// This is the one place a test does not invent the window: it reads the MTIMES the HOST kernel set when
    /// the production binary touched the files. If `--mark-window` were accepted-and-ignored (phantom-wired),
    /// there would be no marks to read and this panics — which is the point.
    pub fn write_around_stamped_marks(&self, host: &Host) {
        let begin = window_mark_unix_ns(&self.marks(), host.cell, WindowMark::Begin).expect(
            "the SUBJECT must have stamped <cell>.sweep-begin (`floor --mark-window <dir> --run <cell>`): \
             without a host-observed window there is nothing to bracket the counter samples against",
        );
        let end = window_mark_unix_ns(&self.marks(), host.cell, WindowMark::End)
            .expect("the SUBJECT must have stamped <cell>.sweep-end after its last offered rate");
        self.write_series(host, begin, end, |_| {});
    }

    fn write_series(&self, host: &Host, begin_ns: u64, end_ns: u64, mutate: impl Fn(&mut Value)) {
        let text: String = host
            .bracketing_series(begin_ns, end_ns)
            .iter()
            .map(|sample| {
                let mut value: Value = serde_json::to_value(sample).expect("a HostFacts must serialize");
                mutate(&mut value);
                format!("{value}\n")
            })
            .collect();
        fs::write(self.facts(host.cell), text).expect("write the host-facts series");
    }
}

/// Touch a window mark and PIN its mtime to `unix_ns`.
///
/// The gate reads the file's MTIME — set by the HOST kernel (through the gofer, under gVisor) — and never
/// anything the subject writes INTO the file. A sandbox-written timestamp would be the sandbox's own
/// account of when it started: the M6 alibi problem in the TIME dimension.
fn stamp(marks: &Path, cell: &str, mark: WindowMark, unix_ns: u64) {
    let path = window_mark_path(marks, cell, mark);
    let file = File::create(&path).expect("create the window mark");
    let when = UNIX_EPOCH + Duration::from_nanos(unix_ns);
    file.set_times(FileTimes::new().set_accessed(when).set_modified(when))
        .expect("pin the window mark's mtime — the gate reads the MTIME, not the file's contents");
}

/// A cell whose pod slice really THROTTLED across its measurement window (the D13 spin cell).
pub fn throttled(cell: &'static str, cpu_max: &'static str) -> Host {
    Host::new(
        cell,
        SANDBOX_RUNC,
        cpu_max,
        CgroupCounters {
            usage_usec: 9_900_000,
            nr_periods: 301,
            nr_throttled: 297,
            throttled_usec: 14_500_000,
        },
    )
}

/// A cell whose pod slice did NOT throttle across its window (the parked node D13 predicts, and the
/// naive-cell trap when it is labelled `spin`).
pub fn unthrottled(cell: &'static str, cpu_max: &'static str) -> Host {
    Host::new(
        cell,
        SANDBOX_RUNC,
        cpu_max,
        CgroupCounters {
            usage_usec: 19_800_000,
            nr_periods: 300,
            nr_throttled: 0,
            throttled_usec: 0,
        },
    )
}

/// The same shape, under gVisor: the identity comes from the HOST kernel's exe links, so this pod's
/// processes are all `runsc` and the app is invisible.
pub fn gvisor(host: Host) -> Host {
    Host {
        sandbox: SANDBOX_RUNSC,
        pod_uid: "aaaaaaaa-bbbb-cccc-dddd-eeeeeeeeeeee",
        ..host
    }
}

/// The producer's spelling of a stock OCI sandbox (re-exported so a test can name it without importing the
/// crate path).
pub const RUNC: &str = SANDBOX_RUNC;

/// A DIGIT-FREE fixture tag, unique among the callers IN THIS PROCESS (`a`, `b`, … `z`, `aa`, …).
///
/// Uniqueness across CONCURRENT PROCESSES is not this counter's job and cannot be — it restarts at `a` in
/// every process. [`HostFixture::new`] adds the [`process_tag`] scope that supplies it, so every fixture
/// root is unique per INVOCATION whether its tag came from here or is a literal.
///
/// Digit-free because [`HostFixture::new`] insists on it: the gate prints the paths it refuses, and the
/// digit assertions in this suite must not be decided by a directory name.
pub fn unique_tag() -> String {
    use std::sync::atomic::{AtomicU32, Ordering};
    static NEXT: AtomicU32 = AtomicU32::new(0);
    base26(NEXT.fetch_add(1, Ordering::Relaxed))
}

/// A DIGIT-FREE token unique to this OS PROCESS — the scope EVERY scratch root under
/// `CARGO_TARGET_TMPDIR` in this suite must carry.
///
/// `CARGO_TARGET_TMPDIR` is PACKAGE-shared and stable across invocations, so a scratch root keyed only on
/// a process-local counter (which restarts at `a` in every process) or on a hard-coded name is the SAME
/// path in two concurrent `cargo test` invocations — and these fixtures `remove_dir_all` their root both
/// at creation and on `Drop`, so the two delete each other's directories mid-write. The invariant the
/// helpers need is therefore uniqueness per INVOCATION, not per test, and a live pid is exactly that:
/// pids are unique among running processes, while a crashed run's leftover directory is still reclaimed
/// by the `remove_dir_all` at creation, which can no longer race a live peer.
///
/// Rendered in the SAME bijective base-26 alphabet as [`unique_tag`] rather than in decimal, because
/// [`HostFixture::new`] forbids digits: the gate PRINTS the paths it refuses, and
/// `the_second_witness_is_host_derived_and_absent_is_not_zero` asserts the in-pod-derived `179` never
/// appears in that output. A decimal pid would put an uncontrolled digit string into every refused path
/// and turn that assertion into a coin flip.
pub fn process_tag() -> String {
    base26(std::process::id())
}

/// Render `n` in a bijective base-26 alphabet (`a`, `b`, … `z`, `aa`, `ab`, …): digit-free by
/// construction, and injective, so two different numbers never render to the same string.
fn base26(mut n: u32) -> String {
    let mut tag = String::new();
    loop {
        tag.insert(0, char::from(b'a' + (n % 26) as u8));
        n /= 26;
        if n == 0 {
            return tag;
        }
        n -= 1;
    }
}
