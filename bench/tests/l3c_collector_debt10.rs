//! DEBT-10b / DEBT-10c fix oracles for the HOST-FACTS COLLECTOR (`l3c-hostfacts`), driven the way
//! production drives it — the REAL binary against a synthetic host tree it has never seen, its REAL bytes
//! read back through the shared `HostFacts` type (so a schema change is a compile error). Each RED-at-HEAD
//! oracle fails for the RIGHT reason (missing behaviour, not a typo); the negative-cache half is a robustness
//! guard whose un-testable perf claim is named in the report.
//!
//!  * **DEBT-10b — ROOTED SEARCH.** `read_pod_cgroup` searches for the pod slice from the CGROUP ROOT
//!    (`sys/fs/cgroup`), descending `system.slice`/`user.slice` to depth 6 on every FAILURE tick (~200-500
//!    dirs ⇒ ~200-250 mc vs the 100m quota ⇒ the instrument throttles and MISSES samples). The fix roots the
//!    search at `.../kubepods.slice`. This oracle pins the behavioural CONSEQUENCE of the scope: a decoy
//!    pod-slice leaf placed OUTSIDE kubepods.slice (which only a cgroup-root search reaches) must not be
//!    seen. The negative-cache half (re-search ≤1 Hz) is a robustness guard here + a code-review note.
//!  * **DEBT-10c — TEARDOWN LATCH: NotFound-ONLY + UNION.** (1) the container-cgroup latch masks ANY
//!    `!Present`, so a mid-run READ FAILURE (EACCES/EIO class — the scope is there, its `cpu.stat` is not
//!    readable) is masked as a stale `Present`, weakening a fail-closed guard; the fix latches ONLY a
//!    teardown-shaped (scope-gone) result. (2) a one-at-a-time two-container reap OVERWRITES the
//!    container-set latch to the surviving subset, undercounting a driver restart; the fix UNIONs it.

use std::path::{Path, PathBuf};
use std::process::{Child, Command};
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::{Duration, Instant};

// Included for `process_tag` alone — the one place this suite's "a scratch root must be unique per
// INVOCATION, and digit-free" rule is implemented; duplicating the encoder is how two would diverge.
#[path = "common/hostfacts.rs"]
mod hostfacts;

use conclave_bench::hostfacts::HostFacts;

const NS: &str = "default";
const PAUSE_EXE: &str = "/usr/local/bin/pause";
const APP_EXE: &str = "/usr/local/bin/floor";

// ─── A synthetic EKS host tree the real collector reads ────────────────────────────────────────────────

/// A cgroup-v2 `cpu.stat` reading, rendered as the kernel writes it (extra lines the parser skips).
#[derive(Clone, Copy)]
struct Counters {
    usage_usec: u64,
    nr_periods: u64,
    nr_throttled: u64,
    throttled_usec: u64,
}

impl Counters {
    fn render(&self) -> String {
        format!(
            "usage_usec {}\nuser_usec {}\nsystem_usec {}\nnr_periods {}\nnr_throttled {}\nthrottled_usec {}\n",
            self.usage_usec,
            self.usage_usec * 3 / 4,
            self.usage_usec / 4,
            self.nr_periods,
            self.nr_throttled,
            self.throttled_usec,
        )
    }
}

/// The pod slice's own counters (mostly boot throttling — irrelevant to these tests, which read only the
/// FACT STATE, not the delta).
const POD_COUNTERS: Counters = Counters {
    usage_usec: 5_000_000,
    nr_periods: 100,
    nr_throttled: 95,
    throttled_usec: 4_500_000,
};

/// One application container: its OCI name, its containerd id, and how many kubelet attempt logs it has
/// (`attempts = 1` ⇒ `0.log` and `1.log` ⇒ restart_count contribution 1).
#[derive(Clone)]
struct AppContainer {
    name: &'static str,
    id: String,
    attempts: u32,
}

/// A synthetic host under a fresh temp root: `<root>/host` is `--host-root`, `<root>/facts` is `--facts-dir`.
struct Host {
    root: PathBuf,
    host: PathBuf,
    facts: PathBuf,
}

impl Drop for Host {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

/// Fresh, collision-free host PIDs across every pod in a tree (each becomes a `/proc/<pid>/exe` link).
fn next_pid() -> u32 {
    static NEXT: AtomicU32 = AtomicU32::new(1000);
    NEXT.fetch_add(1, Ordering::Relaxed)
}

/// A 64-hex containerd id from a short prefix (containerd names the cgroup scope after it).
fn cid(prefix: &str) -> String {
    let mut id: String = prefix.chars().filter(char::is_ascii_hexdigit).collect();
    id.truncate(64);
    while id.len() < 64 {
        id.push('0');
    }
    id
}

impl Host {
    fn new(tag: &str) -> Host {
        // Process-scoped for the reason `common/hostfacts.rs::process_tag` states: a package-shared
        // CARGO_TARGET_TMPDIR plus a `remove_dir_all` is a cross-INVOCATION delete race.
        let root =
            PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!("l3c-debt10-{}-{tag}", hostfacts::process_tag()));
        let _ = std::fs::remove_dir_all(&root);
        let host = root.join("host");
        let facts = root.join("facts");
        for dir in [&host, &facts] {
            std::fs::create_dir_all(dir).expect("host dir");
        }
        // gVisor is INSTALLED on every node, so `runsc --version` answers (the collector execs it once).
        let bin = host.join("usr/local/bin");
        std::fs::create_dir_all(&bin).expect("bin");
        std::fs::write(
            bin.join("runsc"),
            "#!/bin/sh\necho \"runsc version release-20250107.0\"\n",
        )
        .expect("runsc");
        set_executable(&bin.join("runsc"));
        std::fs::write(bin.join("floor"), "ELF\n").expect("floor stub");
        std::fs::write(bin.join("pause"), "ELF\n").expect("pause stub");
        Host { root, host, facts }
    }

    fn tasks(&self) -> PathBuf {
        self.host.join("run/containerd/io.containerd.runtime.v2.task/k8s.io")
    }

    /// The Guaranteed pod slice: `sys/fs/cgroup/kubepods.slice/kubepods-pod<uid_>.slice`.
    fn pod_slice(&self, uid: &str) -> PathBuf {
        self.host
            .join("sys/fs/cgroup/kubepods.slice")
            .join(format!("kubepods-pod{}.slice", uid.replace('-', "_")))
    }

    /// The sandbox (pause) task — makes containerd report the pod (`l3c-<cell>`), independent of any cgroup.
    fn write_sandbox_task(&self, cell: &str, uid: &str) {
        let sandbox_id = cid(&uid.replace('-', ""));
        write_json(
            &self.tasks().join(&sandbox_id).join("config.json"),
            &serde_json::json!({"annotations": {
                "io.kubernetes.cri.container-type": "sandbox",
                "io.kubernetes.cri.sandbox-name": format!("l3c-{cell}"),
                "io.kubernetes.cri.sandbox-uid": uid,
                "io.kubernetes.cri.sandbox-namespace": NS,
            }}),
        );
    }

    /// Write the Guaranteed pod slice cgroup (the thing `read_pod_cgroup` finds and reads).
    fn write_pod_slice(&self, uid: &str, cpu_max: &str, counters: Counters) {
        let slice = self.pod_slice(uid);
        write_cgroup(&slice, cpu_max, counters);
        std::fs::write(slice.join("cgroup.procs"), "").expect("pod cgroup.procs EMPTY (v2 rule)");
        // The pause scope holds the pause process (positive proof this pod is NOT sandboxed → runc identity).
        let sandbox_scope = slice.join(format!("cri-containerd-{}.scope", cid(&uid.replace('-', ""))));
        write_cgroup(&sandbox_scope, "max 100000", counters);
        self.write_procs(&sandbox_scope, &[PAUSE_EXE]);
    }

    /// Write one app container: its containerd task, its cgroup scope (with an app proc), and its kubelet
    /// per-attempt log directory (`0.log` .. `<attempts>.log`, which SURVIVES teardown).
    fn write_container(&self, cell: &str, uid: &str, c: &AppContainer, cpu_max: &str) {
        let pod = format!("l3c-{cell}");
        write_json(
            &self.tasks().join(&c.id).join("config.json"),
            &serde_json::json!({"annotations": {
                "io.kubernetes.cri.container-type": "container",
                "io.kubernetes.cri.container-name": c.name,
                "io.kubernetes.cri.sandbox-name": pod,
                "io.kubernetes.cri.sandbox-uid": uid,
                "io.kubernetes.cri.sandbox-namespace": NS,
            }}),
        );
        let scope = self.pod_slice(uid).join(format!("cri-containerd-{}.scope", c.id));
        write_cgroup(&scope, cpu_max, POD_COUNTERS);
        self.write_procs(&scope, &[APP_EXE]);
        let log_dir = self.host.join(format!("var/log/pods/{NS}_{pod}_{uid}/{}", c.name));
        std::fs::create_dir_all(&log_dir).expect("pod log dir");
        for attempt in 0..=c.attempts {
            std::fs::write(log_dir.join(format!("{attempt}.log")), "").expect("attempt log");
        }
    }

    /// A whole runc pod: sandbox task, pod slice + pause scope, and every app container.
    fn add_runc_pod(&self, cell: &str, uid: &str, cpu_max: &str, containers: &[AppContainer]) {
        self.write_sandbox_task(cell, uid);
        self.write_pod_slice(uid, cpu_max, POD_COUNTERS);
        for c in containers {
            self.write_container(cell, uid, c, cpu_max);
        }
    }

    /// A DECOY pod-slice leaf with the SAME `kubepods-pod<uid_>.slice` name, placed OUTSIDE `kubepods.slice`
    /// (under `system.slice`). Only a search rooted at the cgroup ROOT descends `system.slice` and reaches it.
    fn add_decoy_pod_slice(&self, uid: &str, cpu_max: &str) {
        let decoy = self
            .host
            .join("sys/fs/cgroup/system.slice")
            .join(format!("kubepods-pod{}.slice", uid.replace('-', "_")));
        write_cgroup(&decoy, cpu_max, POD_COUNTERS);
    }

    fn write_procs(&self, cgroup: &Path, exes: &[&str]) {
        let mut listing = String::new();
        for exe in exes {
            let pid = next_pid();
            listing.push_str(&format!("{pid}\n"));
            let dir = self.host.join(format!("proc/{pid}"));
            std::fs::create_dir_all(&dir).expect("proc dir");
            std::os::unix::fs::symlink(exe, dir.join("exe")).expect("exe link");
        }
        std::fs::write(cgroup.join("cgroup.procs"), listing).expect("cgroup.procs");
    }

    /// Reap one app container: remove its containerd task dir AND its cgroup scope (teardown), but KEEP its
    /// kubelet log dir (which survives a real reap).
    fn reap_container(&self, uid: &str, container_id: &str) {
        std::fs::remove_dir_all(self.tasks().join(container_id)).expect("reap the container task dir");
        std::fs::remove_dir_all(self.pod_slice(uid).join(format!("cri-containerd-{container_id}.scope")))
            .expect("reap the container cgroup scope");
    }

    /// Make one app container's `cpu.stat` UNREADABLE while its scope stays PRESENT — a genuine read failure
    /// (`Fact::LookupFailed`, the EACCES/EIO class), NOT a teardown. Atomic (rename over the file), so a
    /// concurrent poll only ever sees the old valid file or the new unreadable one, never a spurious NotFound.
    fn corrupt_container_cpu_stat(&self, uid: &str, container_id: &str) {
        let scope = self.pod_slice(uid).join(format!("cri-containerd-{container_id}.scope"));
        let corrupt = scope.join("cpu.stat.corrupt");
        std::fs::write(&corrupt, "this cpu.stat exposes none of the four counters\n").expect("write corrupt");
        std::fs::rename(&corrupt, scope.join("cpu.stat")).expect("atomically replace cpu.stat");
    }

    /// Run the REAL collector once and return this cell's samples.
    fn collect_once(&self, cell: &str) -> Vec<HostFacts> {
        let output = Command::new(env!("CARGO_BIN_EXE_l3c-hostfacts"))
            .args([
                "--host-root",
                &self.host.to_string_lossy(),
                "--facts-dir",
                &self.facts.to_string_lossy(),
                "--once",
            ])
            .output()
            .expect("l3c-hostfacts must be invocable");
        assert!(
            output.status.success(),
            "l3c-hostfacts --once must exit 0 on a healthy host tree; stderr: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        self.read_series(cell)
    }

    /// Spawn the REAL collector in interval mode (it appends until killed).
    fn spawn(&self, interval_ms: u32) -> Child {
        Command::new(env!("CARGO_BIN_EXE_l3c-hostfacts"))
            .args([
                "--host-root",
                &self.host.to_string_lossy(),
                "--facts-dir",
                &self.facts.to_string_lossy(),
                "--interval-ms",
                &interval_ms.to_string(),
            ])
            .spawn()
            .expect("l3c-hostfacts must be invocable")
    }

    /// This cell's series, parsed STRICTLY (every line must parse) — use only when the collector is stopped.
    fn read_series(&self, cell: &str) -> Vec<HostFacts> {
        let path = self.facts.join(format!("{cell}.jsonl"));
        std::fs::read_to_string(&path)
            .unwrap_or_else(|e| panic!("the collector must APPEND {}: {e}", path.display()))
            .lines()
            .filter(|line| !line.trim().is_empty())
            .map(|line| serde_json::from_str(line).expect("every line is a HostFacts"))
            .collect()
    }

    /// This cell's series, parsed LENIENTLY (a partial line still being appended is skipped) — safe to call
    /// while the collector is running.
    fn parsed_while_running(&self, cell: &str) -> Vec<HostFacts> {
        let path = self.facts.join(format!("{cell}.jsonl"));
        std::fs::read_to_string(&path)
            .unwrap_or_default()
            .lines()
            .filter_map(|line| serde_json::from_str(line).ok())
            .collect()
    }
}

fn write_json(path: &Path, value: &serde_json::Value) {
    std::fs::create_dir_all(path.parent().expect("parent")).expect("json parent");
    std::fs::write(path, serde_json::to_string_pretty(value).expect("json")).expect("write json");
}

fn write_cgroup(dir: &Path, cpu_max: &str, counters: Counters) {
    std::fs::create_dir_all(dir).expect("cgroup dir");
    std::fs::write(dir.join("cpu.max"), format!("{cpu_max}\n")).expect("cpu.max");
    std::fs::write(dir.join("cpu.stat"), counters.render()).expect("cpu.stat");
}

fn set_executable(path: &Path) {
    use std::os::unix::fs::PermissionsExt;
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755)).expect("chmod +x");
}

/// Wait (against a 10 s deadline) until the series file holds at least `want` non-empty lines; returns how
/// many it holds. Counts lines (does not parse), so a partial in-flight write is never mistaken for a fault.
fn wait_for(series: &Path, want: usize) -> usize {
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        let lines = std::fs::read_to_string(series)
            .map(|t| t.lines().filter(|l| !l.trim().is_empty()).count())
            .unwrap_or(0);
        if lines >= want {
            return lines;
        }
        assert!(
            Instant::now() < deadline,
            "waited 10s for {want} samples in {}, saw {lines}",
            series.display()
        );
        std::thread::sleep(Duration::from_millis(20));
    }
}

// ─── DEBT-10b — the pod-slice search is ROOTED at kubepods.slice, not the cgroup root ──────────────────

/// PROVES (**DEBT-10b, rooted search**): the collector finds a pod slice's REAL `kubepods.slice` leaf and is
/// NOT confused by a decoy leaf of the same name placed under `system.slice` — because a search rooted at
/// `.../kubepods.slice` never descends `system.slice`.
///
/// RED AT HEAD: `read_pod_cgroup` roots at the cgroup ROOT (`sys/fs/cgroup`) and walks to depth 6, so it
/// DESCENDS `system.slice`, matches the decoy leaf too, sees TWO matches, and returns `LookupFailed`
/// (ambiguous). The pod's real slice is then unbrackettable and DEBT-7's coefficient cell is refused. Rooting
/// at kubepods.slice makes the decoy unreachable ⇒ one match ⇒ `Present`.
///
/// ANTI-FAKE: the decoy is NOT a production scenario; it is the MINIMAL input that makes the search SCOPE
/// observable (a match outside kubepods.slice is reachable ONLY by a cgroup-root walk). The decoy carries a
/// DISTINCT `cpu.max`, so a fix that "resolves" the ambiguity by preferring a match — while still walking
/// system.slice, i.e. NOT fixing the P1-3 throttle — would have to pick the real leaf's cpu.max to pass, and
/// the report names the perf property (fewer dirs walked) that only code review can confirm.
#[test]
fn the_pod_slice_search_is_rooted_at_kubepods_slice_not_the_cgroup_root() {
    let host = Host::new("rooted-search");
    let cell = "runc-cpu05-ring";
    let uid = "11111111-2222-3333-4444-555555555555";
    let real_cpu_max = "50000 100000";
    host.add_runc_pod(
        cell,
        uid,
        real_cpu_max,
        &[AppContainer {
            name: "conclave-node",
            id: cid("c0c0"),
            attempts: 0,
        }],
    );
    // A decoy leaf of the SAME name, OUTSIDE kubepods.slice, with a DISTINCT cpu.max.
    host.add_decoy_pod_slice(uid, "99999 100000");

    let sample = host.collect_once(cell).into_iter().next().expect("one sample");
    let cgroup = sample.pod_cgroup.present().unwrap_or_else(|| {
        panic!(
            "★ DEBT-10b ★ the collector returned `{}` for the pod slice. A decoy `kubepods-pod<uid_>.slice` \
             under `system.slice` is reachable ONLY by a search rooted at the cgroup ROOT (`sys/fs/cgroup`), \
             which descends system.slice/user.slice to depth 6 — finding TWO matches (ambiguous ⇒ \
             LookupFailed) AND walking ~200-500 dirs at 20 Hz, throttling the 100m instrument (P1-3). Root the \
             search at `.../kubepods.slice`: the decoy is then unreachable and only the real leaf matches.",
            sample.pod_cgroup.state()
        )
    });
    assert_eq!(
        cgroup.cpu_max, real_cpu_max,
        "the found slice must be the REAL kubepods.slice leaf ({real_cpu_max:?}), never the system.slice \
         decoy (\"99999 100000\"). Got {:?}",
        cgroup.cpu_max
    );
}

/// PROVES (**DEBT-10b, negative-cache robustness**): an absent pod slice is a STABLE `LookupFailed` across
/// consecutive polls, and once the slice APPEARS a later poll FINDS it — a negative cache must re-search
/// (≤1 Hz) and must NEVER permanently mask a slice that later exists.
///
/// This is a ROBUSTNESS GUARD (green now and after the fix), NOT a RED-at-HEAD oracle: the perf property the
/// fix delivers — that a FAILURE tick does not re-walk the whole tree, re-searching at most ~1 Hz — is not
/// observable offline without a call-count the collector does not emit, so it is named in the report as
/// code-review-only. What IS pinned: the negative cache the fix introduces must not corrupt the negative
/// result (stability) nor deadlock a slice that appears (liveness).
#[test]
fn a_missing_pod_slice_is_stable_lookup_failed_and_found_once_it_appears() {
    let host = Host::new("neg-cache");
    let cell = "runc-cpu05-ring";
    let uid = "22222222-2222-2222-2222-222222222222";
    // The pod is ENUMERATED (its sandbox task exists) but has NO cgroup slice yet — the collector starts
    // before the slice is created.
    host.write_sandbox_task(cell, uid);

    let mut collector = host.spawn(20);
    let series = host.facts.join(format!("{cell}.jsonl"));

    // STABILITY: several consecutive polls of a genuinely-absent slice are ALL lookup-failed.
    wait_for(&series, 3);
    for sample in host.parsed_while_running(cell) {
        assert_eq!(
            sample.pod_cgroup.state(),
            "lookup-failed",
            "an absent pod slice must be a STABLE lookup-failed across ticks — a negative cache must not flap \
             it or crash the poll"
        );
    }

    // LIVENESS: once the slice APPEARS, a later poll must find it. Today (no cache) it is found on the next
    // poll; a negative cache must still re-search (≤1 Hz) and NEVER permanently mask it.
    host.write_pod_slice(uid, "50000 100000", POD_COUNTERS);
    let deadline = Instant::now() + Duration::from_secs(10);
    let found = loop {
        if host
            .parsed_while_running(cell)
            .iter()
            .any(|sample| sample.pod_cgroup.present().is_some())
        {
            break true;
        }
        if Instant::now() >= deadline {
            break false;
        }
        std::thread::sleep(Duration::from_millis(20));
    };
    let _ = collector.kill();
    let _ = collector.wait();
    assert!(
        found,
        "after the pod slice APPEARED, no later poll ever found it within 10s. A negative-cached lookup \
         failure must be re-searched (~1 Hz), never permanently masked (DEBT-10b liveness)."
    );
}

// ─── DEBT-10c — the teardown latch: NotFound-ONLY, and UNION not replace ───────────────────────────────

/// PROVES (**DEBT-10c, NotFound-only latch**): a mid-run READ FAILURE on the container cgroup (the scope is
/// PRESENT but its `cpu.stat` is unreadable) is NOT masked by the teardown latch — the fact is `LookupFailed`
/// (fail-closed) — while a genuine TEARDOWN (the scope reaped) STILL restores the latched `Present`.
///
/// RED AT HEAD: `read_container_cgroup` latches the last `Present` and emits it on ANY `!Present`, so the
/// read-failure `LookupFailed` is masked as a stale `Present` — weakening the guard that the gate refuses a
/// container cgroup the collector could not read. The fix latches ONLY a teardown-shaped (scope-gone /
/// `AbsentByConstruction`) result.
///
/// ANTI-FAKE: two pods in ONE collector run. Pod X (read failure) must be `lookup-failed`; pod Y (real
/// teardown) is the POSITIVE CONTROL and must stay `present`. A fix that keeps masking everything fails X; a
/// fix that just STOPS latching fails Y. Only "latch on teardown, pass a read failure" satisfies both. The
/// read failure is atomic and scope-preserving, so it can never be mistaken for a teardown (NotFound).
#[test]
fn a_mid_run_container_read_failure_is_not_masked_but_teardown_still_latches() {
    let host = Host::new("cgroup-latch-guard");
    let cpu_max = "50000 100000";

    let x_cell = "runc-readfail";
    let x_uid = "33333333-3333-3333-3333-333333333333";
    let x_id = cid("cccc");
    host.add_runc_pod(
        x_cell,
        x_uid,
        cpu_max,
        &[AppContainer {
            name: "conclave-node",
            id: x_id.clone(),
            attempts: 0,
        }],
    );

    let y_cell = "runc-teardown";
    let y_uid = "44444444-4444-4444-4444-444444444444";
    let y_id = cid("dddd");
    host.add_runc_pod(
        y_cell,
        y_uid,
        cpu_max,
        &[AppContainer {
            name: "conclave-node",
            id: y_id.clone(),
            attempts: 0,
        }],
    );

    let mut collector = host.spawn(20);
    let x_series = host.facts.join(format!("{x_cell}.jsonl"));
    let y_series = host.facts.join(format!("{y_cell}.jsonl"));
    let x_before = wait_for(&x_series, 2);
    let y_before = wait_for(&y_series, 2);

    // POSITIVE CONTROLS: both container cgroups are Present before any mutation (the latch is established).
    assert_eq!(
        host.read_series(x_cell)[0].container_cgroup.state(),
        "present",
        "POSITIVE CONTROL: pod X's container cgroup must be Present before its cpu.stat is corrupted"
    );
    assert_eq!(
        host.read_series(y_cell)[0].container_cgroup.state(),
        "present",
        "POSITIVE CONTROL: pod Y's container cgroup must be Present before teardown"
    );

    // Pod X: a READ FAILURE (scope stays present, cpu.stat becomes unreadable). Pod Y: a real TEARDOWN.
    host.corrupt_container_cpu_stat(x_uid, &x_id);
    host.reap_container(y_uid, &y_id);

    wait_for(&x_series, x_before + 2);
    wait_for(&y_series, y_before + 2);
    let _ = collector.kill();
    let _ = collector.wait();

    let x_last = host.read_series(x_cell);
    let x_last = x_last.last().expect("a post-corruption sample for pod X");
    assert_eq!(
        x_last.container_cgroup.state(),
        "lookup-failed",
        "★ DEBT-10c (NotFound-only) ★ pod X's container scope is PRESENT but its cpu.stat is unreadable — a \
         genuine read failure (EACCES/EIO class), NOT a teardown. This LookupFailed must fail CLOSED and reach \
         the gate, never be MASKED by a stale latched `Present`. Today the latch emits on ANY !Present, so it \
         reads `present` (masked). Latch ONLY on a teardown-shaped (scope-gone) result. Got {:?}",
        x_last.container_cgroup.state()
    );

    let y_last = host.read_series(y_cell);
    let y_last = y_last.last().expect("a post-teardown sample for pod Y");
    assert_eq!(
        y_last.container_cgroup.state(),
        "present",
        "POSITIVE CONTROL: pod Y's container scope was REAPED (teardown) — the latch MUST still restore the \
         latched Present (existing P0-2 behaviour). A fix that stops masking by simply not latching would fail \
         here. Got {:?}",
        y_last.container_cgroup.state()
    );
}

/// PROVES (**DEBT-10c, UNION latch**): after a ONE-AT-A-TIME two-container reap
/// (`[driver, node] -> [node] -> []`), the final full-teardown sample's `restart_count` STILL reflects the
/// driver's restart — the container-set latch is the UNION of every set seen, never overwritten to the
/// surviving subset.
///
/// RED AT HEAD: on the `[node]`-only poll, `container_latches` is OVERWRITTEN from `{driver, node}` to
/// `{node}`, so when the set later empties and is restored from the latch, the driver is FORGOTTEN and its
/// restart is undercounted to 0. UNION the latch instead.
///
/// ANTI-FAKE: the driver carries a real restart (`0.log` + `1.log`). The POSITIVE CONTROL — restart_count is
/// 1 while both containers are live — proves the restart is real and counted, so the drop to 0 after a
/// one-at-a-time reap is specifically the driver being forgotten. The driver's kubelet log dir SURVIVES the
/// reap (as on a real node), so the restart is still countable IFF the driver is remembered.
#[test]
fn the_container_set_latch_is_unioned_across_a_one_at_a_time_reap() {
    let host = Host::new("union-latch");
    let cell = "runc-cpumax-session1pod-spin";
    let uid = "55555555-5555-5555-5555-555555555555";
    let driver_id = cid("aaaa");
    let node_id = cid("bbbb");
    host.add_runc_pod(
        cell,
        uid,
        "50000 100000",
        &[
            AppContainer {
                name: "driver",
                id: driver_id.clone(),
                attempts: 1, // 0.log + 1.log ⇒ RESTARTED once
            },
            AppContainer {
                name: "conclave-node",
                id: node_id.clone(),
                attempts: 0,
            },
        ],
    );

    let mut collector = host.spawn(20);
    let series = host.facts.join(format!("{cell}.jsonl"));
    let after_a = wait_for(&series, 2);

    // POSITIVE CONTROL: with driver (0.log + 1.log) and node both live, restart_count is 1.
    assert_eq!(
        host.read_series(cell)[0].restart_count.present(),
        Some(&1),
        "POSITIVE CONTROL: while the driver (0.log + 1.log) and the node are both live, restart_count must be \
         1 — the driver's restart is real and counted"
    );

    // Reap the DRIVER only; KEEP its kubelet log dir. The collector will poll the [node]-only live set.
    host.reap_container(uid, &driver_id);
    let after_b = wait_for(&series, after_a + 2);

    // Reap the NODE too: the live set is now EMPTY, so it is restored from the container-set latch.
    host.reap_container(uid, &node_id);
    wait_for(&series, after_b + 2);
    let _ = collector.kill();
    let _ = collector.wait();

    let last = host.read_series(cell);
    let last = last.last().expect("a post-teardown sample");
    assert_eq!(
        last.restart_count.present(),
        Some(&1),
        "★ DEBT-10c (union) ★ after a ONE-AT-A-TIME reap ([driver,node] -> [node] -> []), the final \
         full-teardown sample's restart_count must STILL be 1. Today the container-set latch is OVERWRITTEN to \
         the surviving {{node}} on the [node] poll, so the driver is forgotten and its restart is undercounted \
         to 0 once the set empties and is restored. UNION the container-set latch, never replace. Got {:?}",
        last.restart_count
    );
}
