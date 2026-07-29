//! L3.C-3 R2 fix oracles for the HOST-FACTS COLLECTOR (`l3c-hostfacts`), driven the way production drives
//! it — the REAL binary against a synthetic host tree it has never seen. Three findings the R2 board
//! reproduced, each RED at HEAD for the RIGHT reason:
//!
//!  * **A — P0-1 Burstable finder.** `read_pod_cgroup` searches for the exact leaf `kubepods-pod<uid_>.slice`
//!    (the GUARANTEED name). Under the systemd driver a Burstable pod's leaf is
//!    `kubepods-burstable-pod<uid_>.slice` — **the driver renames the LEAF, not just the parent** — so every
//!    `cpu: max` (unquota'd, Burstable) cell, including DEBT-7's coefficient cell, returns `LookupFailed` and
//!    is REFUSED. 117 of 315 executions. This pins: the collector FINDS a Burstable / BestEffort leaf, and
//!    the gate PUBLISHES a `cpu: max` cadence cell built on it.
//!  * **B — P0-2 teardown latch.** When the app container's task dir DISAPPEARS after the window, the next
//!    poll's `container_cgroup` and `restart_count` fall to `LookupFailed`, and a bracket that lands on that
//!    sample refuses a good cell. Identity is already latched; this pins the same latch for those two facts.
//!  * **G — P2-7 container-by-name.** `read_container_cgroup` picks `containers.first()` (hex-sorted =
//!    arbitrary), so on a two-container session pod the host `container_cgroup` is a coin flip between the
//!    driver and the node. This pins selection of the `conclave-node` container.
//!
//! Every host-facts document here is written by the REAL producer; the tests read the shared `HostFacts`
//! type back, so a schema change is a compile error.

use std::path::{Path, PathBuf};
use std::process::Command;

use conclave_bench::hostfacts::HostFacts;

#[path = "common/mod.rs"]
mod common;
// Included for `process_tag` alone — the one place this suite's "a scratch root must be unique per
// INVOCATION, and digit-free" rule is implemented; duplicating the encoder is how two would diverge.
#[path = "common/hostfacts.rs"]
mod hostfacts;

// ─── A synthetic EKS host tree the real collector reads ────────────────────────────────────────────────

/// A cgroup-v2 `cpu.stat` reading. Rendered exactly as the kernel writes it (extra lines the parser skips).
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

/// The Kubernetes QoS class — which determines WHERE the pod slice lives and HOW ITS LEAF IS NAMED. This is
/// the whole of P0-1: the systemd cgroup driver renames the LEAF, not just the parent.
#[derive(Clone, Copy)]
enum Qos {
    /// `kubepods.slice/kubepods-pod<uid_>.slice` — an integer/decimal CPU limit (requests == limits).
    Guaranteed,
    /// `kubepods.slice/kubepods-burstable.slice/kubepods-burstable-pod<uid_>.slice` — a `cpu: max` cell is
    /// Burstable BY CONSTRUCTION (there is no way to express "no CFS quota" in a Guaranteed pod).
    Burstable,
    /// `kubepods.slice/kubepods-besteffort.slice/kubepods-besteffort-pod<uid_>.slice`.
    BestEffort,
}

/// One application container: its OCI name, its containerd id, and the counters on its own cgroup scope.
#[derive(Clone, Copy)]
struct AppContainer {
    name: &'static str,
    id: &'static str,
    counters: Counters,
}

const NS: &str = "default";
const SANDBOX_ID: &str = "5a5a000000000000000000000000000000000000000000000000000000000000";
const PAUSE_EXE: &str = "/usr/local/bin/pause";
const APP_EXE: &str = "/usr/local/bin/floor";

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

impl Host {
    fn new(tag: &str) -> Host {
        // Process-scoped: `CARGO_TARGET_TMPDIR` is package-shared and `tag` is per-process STABLE, so two
        // concurrent `cargo test` invocations would share this root and `remove_dir_all` each other's
        // fixtures (`common/hostfacts.rs::process_tag` carries the rule and the digit-free encoding).
        let root =
            PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!("l3c-finder-{}-{tag}", hostfacts::process_tag()));
        let _ = std::fs::remove_dir_all(&root);
        let host = root.join("host");
        let facts = root.join("facts");
        for dir in [&host, &facts] {
            std::fs::create_dir_all(dir).expect("host dir");
        }
        // gVisor is INSTALLED on every node (both runtimes) — so `runsc --version` answers, which the gate
        // requires present on EVERY cell.
        let bin = host.join("usr/local/bin");
        std::fs::create_dir_all(&bin).expect("bin");
        std::fs::write(
            bin.join("runsc"),
            "#!/bin/sh\necho \"runsc version release-20250107.0\"\n",
        )
        .expect("runsc stub");
        set_executable(&bin.join("runsc"));
        std::fs::write(bin.join("floor"), "ELF\n").expect("floor stub");
        std::fs::write(bin.join("pause"), "ELF\n").expect("pause stub");
        Host { root, host, facts }
    }

    fn tasks(&self) -> PathBuf {
        self.host.join("run/containerd/io.containerd.runtime.v2.task/k8s.io")
    }

    fn pod_slice(&self, qos: Qos, uid: &str) -> PathBuf {
        let cg = self.host.join("sys/fs/cgroup/kubepods.slice");
        let u = uid.replace('-', "_");
        match qos {
            Qos::Guaranteed => cg.join(format!("kubepods-pod{u}.slice")),
            Qos::Burstable => cg
                .join("kubepods-burstable.slice")
                .join(format!("kubepods-burstable-pod{u}.slice")),
            Qos::BestEffort => cg
                .join("kubepods-besteffort.slice")
                .join(format!("kubepods-besteffort-pod{u}.slice")),
        }
    }

    /// Build a runc pod: containerd OCI specs, the QoS-appropriate pod slice, the sandbox scope (pause) and
    /// one scope per app container, host `/proc/<pid>/exe` links, and the kubelet's per-attempt logs.
    fn add_runc_pod(
        &self,
        cell: &str,
        uid: &str,
        qos: Qos,
        cpu_max: &str,
        pod_counters: Counters,
        containers: &[AppContainer],
    ) {
        let pod = format!("l3c-{cell}");
        write_json(
            &self.tasks().join(SANDBOX_ID).join("config.json"),
            &serde_json::json!({"annotations": {
                "io.kubernetes.cri.container-type": "sandbox",
                "io.kubernetes.cri.sandbox-name": pod,
                "io.kubernetes.cri.sandbox-uid": uid,
                "io.kubernetes.cri.sandbox-namespace": NS,
            }}),
        );
        let slice = self.pod_slice(qos, uid);
        write_cgroup(&slice, cpu_max, pod_counters);
        std::fs::write(slice.join("cgroup.procs"), "").expect("pod cgroup.procs EMPTY (v2 rule)");

        // The sandbox scope holds the pause process (positive proof this pod is NOT sandboxed).
        let sandbox_scope = slice.join(format!("cri-containerd-{SANDBOX_ID}.scope"));
        write_cgroup(&sandbox_scope, "max 100000", pod_counters);
        self.write_procs(&sandbox_scope, &[(900, PAUSE_EXE)]);

        for (index, c) in containers.iter().enumerate() {
            write_json(
                &self.tasks().join(c.id).join("config.json"),
                &serde_json::json!({"annotations": {
                    "io.kubernetes.cri.container-type": "container",
                    "io.kubernetes.cri.container-name": c.name,
                    "io.kubernetes.cri.sandbox-name": pod,
                    "io.kubernetes.cri.sandbox-uid": uid,
                    "io.kubernetes.cri.sandbox-namespace": NS,
                }}),
            );
            let scope = slice.join(format!("cri-containerd-{}.scope", c.id));
            write_cgroup(&scope, cpu_max, c.counters);
            self.write_procs(&scope, &[(1000 + index as u32, APP_EXE)]);
            std::fs::create_dir_all(self.host.join(format!("var/log/pods/{NS}_{pod}_{uid}/{}", c.name)))
                .expect("pod log dir");
            std::fs::write(
                self.host
                    .join(format!("var/log/pods/{NS}_{pod}_{uid}/{}/0.log", c.name)),
                "",
            )
            .expect("attempt log");
        }
    }

    fn write_procs(&self, cgroup: &Path, procs: &[(u32, &str)]) {
        let listing: String = procs.iter().map(|(pid, _)| format!("{pid}\n")).collect();
        std::fs::write(cgroup.join("cgroup.procs"), listing).expect("cgroup.procs");
        for (pid, exe) in procs {
            let dir = self.host.join(format!("proc/{pid}"));
            std::fs::create_dir_all(&dir).expect("proc dir");
            std::os::unix::fs::symlink(exe, dir.join("exe")).expect("exe link");
        }
    }

    /// Run the REAL collector once and return this cell's samples, parsed as the shared type.
    fn collect(&self, cell: &str) -> Vec<HostFacts> {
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

    fn read_series(&self, cell: &str) -> Vec<HostFacts> {
        let path = self.facts.join(format!("{cell}.jsonl"));
        std::fs::read_to_string(&path)
            .unwrap_or_else(|e| panic!("the collector must APPEND {}: {e}", path.display()))
            .lines()
            .filter(|line| !line.trim().is_empty())
            .map(|line| serde_json::from_str(line).expect("every line is a HostFacts"))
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

// ─── A — P0-1: the Burstable / BestEffort leaf must be FOUND ───────────────────────────────────────────

const UNQUOTAD: Counters = Counters {
    usage_usec: 5_000_000,
    nr_periods: 0,
    nr_throttled: 0,
    throttled_usec: 0,
};

/// PROVES (**P0-1**): the REAL collector finds the pod slice of a Burstable (`cpu: max`) cell AND of a
/// BestEffort cell — not only the Guaranteed leaf it was hard-coded to.
///
/// P0 MADE UN-REPEATABLE: `read_pod_cgroup` builds the leaf name `kubepods-pod<uid_>.slice` and searches for
/// exactly THAT. Under the systemd driver a Burstable pod's leaf is `kubepods-burstable-pod<uid_>.slice` and
/// a BestEffort pod's is `kubepods-besteffort-pod<uid_>.slice` — the driver renames the LEAF, not just the
/// parent — so the search finds ZERO matches and the pod cgroup is `LookupFailed`. Every `cpu: max` cell is
/// Burstable by construction, so DEBT-7's coefficient cell can never be authenticated.
///
/// ANTI-FAKE: the Guaranteed arm is the POSITIVE CONTROL — it is found TODAY, so the machinery is sound and
/// the Burstable/BestEffort failures are about the LEAF NAME alone. All three are read from the REAL
/// producer's bytes; a collector hard-coded to either QoS silently loses the other.
#[test]
fn the_collector_finds_a_burstable_and_besteffort_pod_slice_not_only_the_guaranteed_one() {
    for (tag, qos, cell, uid, cpu_max) in [
        (
            "guaranteed",
            Qos::Guaranteed,
            "runc-cpu05-ring",
            "11111111-1111-1111-1111-111111111111",
            "50000 100000",
        ),
        (
            "burstable",
            Qos::Burstable,
            "runc-cpumax-cadence-spin",
            "22222222-2222-2222-2222-222222222222",
            "max 100000",
        ),
        (
            "besteffort",
            Qos::BestEffort,
            "runc-besteffort-ring",
            "33333333-3333-3333-3333-333333333333",
            "max 100000",
        ),
    ] {
        let host = Host::new(tag);
        host.add_runc_pod(
            cell,
            uid,
            qos,
            cpu_max,
            UNQUOTAD,
            &[AppContainer {
                name: "conclave-node",
                id: "c0c0000000000000000000000000000000000000000000000000000000000000",
                counters: UNQUOTAD,
            }],
        );
        let sample = host.collect(cell).into_iter().next().expect("one sample");
        let cgroup = sample.pod_cgroup.present().unwrap_or_else(|| {
            panic!(
                "the collector could not find the {tag} pod slice ({}). The systemd driver renames the LEAF, \
                 not just the parent: a Burstable pod's leaf is `kubepods-burstable-pod<uid_>.slice` and a \
                 BestEffort pod's is `kubepods-besteffort-pod<uid_>.slice`, but the finder searches for the \
                 GUARANTEED `kubepods-pod<uid_>.slice`. Every `cpu: max` cell is Burstable by construction, so \
                 DEBT-7's coefficient cell — the unquota'd spin cadence cell — is REFUSED (P0-1).",
                sample.pod_cgroup.state()
            )
        });
        assert_eq!(
            cgroup.cpu_max, cpu_max,
            "the found slice's cpu.max must be the {tag} cell's"
        );
    }
}

/// PROVES (**P0-1, end to end — the deliverable**): a `cpu: max` (Burstable) runc cadence-spin cell,
/// authenticated on the REAL collector's output, PUBLISHES; the same flow on a Guaranteed cell also
/// publishes (the positive control that keeps the Burstable RED honest).
///
/// This is the full campaign path against a Burstable pod: sample before the window, run the REAL `floor`
/// (which stamps the host-observed window and writes the cadence artifact against the in-pod tree), sample
/// after, then run the REAL gate. Today the collector cannot find the Burstable pod slice, so the gate has no
/// pod cgroup to bracket and REFUSES.
#[test]
fn a_cpu_max_burstable_cadence_cell_authenticates_end_to_end() {
    for (tag, qos, cell, uid) in [
        (
            "e2e-guaranteed",
            Qos::Guaranteed,
            "runc-cpumax-cadence-spin",
            "44444444-4444-4444-4444-444444444444",
        ),
        (
            "e2e-burstable",
            Qos::Burstable,
            "runc-cpumax-cadence-spin",
            "55555555-5555-5555-5555-555555555555",
        ),
    ] {
        let host = Host::new(tag);
        // A `cpu: max` cell is UNQUOTA'D: cpu.max = "max 100000", nr_periods stays 0 (physics), usage grows.
        let container = AppContainer {
            name: "conclave-node",
            id: "c0c0000000000000000000000000000000000000000000000000000000000000",
            counters: UNQUOTAD,
        };
        host.add_runc_pod(cell, uid, qos, "max 100000", UNQUOTAD, &[container]);

        // Sample BEFORE the window.
        host.collect(cell);

        // The REAL floor: run the cadence probe against an in-pod tree, stamping the host-observed window.
        let marks = host.root.join("marks");
        std::fs::create_dir_all(&marks).expect("marks");
        let pod_tree = host.root.join("pod");
        write_in_pod_tree(&pod_tree, "max 100000");
        let artifact = host.root.join("cadence.json");
        run_floor_cadence(cell, &artifact, &pod_tree, &marks);

        // Advance the pod-slice usage across the window (an unquota'd cell burns a full core), then sample
        // AFTER the window.
        let slice = host.pod_slice(qos, uid);
        write_cgroup(
            &slice,
            "max 100000",
            Counters {
                usage_usec: 25_000_000,
                ..UNQUOTAD
            },
        );
        host.collect(cell);

        let output = Command::new(env!("CARGO_BIN_EXE_l3c-verify"))
            .args([
                "--cell",
                &artifact.to_string_lossy(),
                "--host-facts",
                &host.facts.join(format!("{cell}.jsonl")).to_string_lossy(),
                "--window-marks",
                &marks.to_string_lossy(),
                "--expect-cell",
                cell,
                "--expect-pod-uid",
                uid,
                "--label-sandbox",
                "runc",
                "--label-cpu-limit",
                "max",
                "--label-idle",
                "spin",
                "--label-expect-throttle",
                "no",
            ])
            .output()
            .expect("l3c-verify must be invocable");
        let printed = format!(
            "{}{}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        );
        assert!(
            output.status.success(),
            "the {tag} `cpu: max` cadence cell must PUBLISH. It is unquota'd (cpu.max `max 100000`, \
             nr_periods 0 — physics, so D4's periods tooth does not fire), it burned CPU, and its idle=spin \
             matches. For the Burstable arm this fails TODAY because the collector cannot find the \
             `kubepods-burstable-pod<uid_>.slice` leaf, so the gate has no pod cgroup to bracket and refuses \
             DEBT-7's own coefficient cell (P0-1); printed: {printed}"
        );
    }
}

/// The in-pod cgroupfs `floor --env-root` reads (its own account of itself — the disclosed cross-check).
fn write_in_pod_tree(pod_tree: &Path, cpu_max: &str) {
    let cg = pod_tree.join("sys/fs/cgroup");
    std::fs::create_dir_all(&cg).expect("in-pod cgroup");
    std::fs::create_dir_all(pod_tree.join("proc")).expect("in-pod proc");
    std::fs::write(cg.join("cpu.max"), format!("{cpu_max}\n")).expect("in-pod cpu.max");
    std::fs::write(cg.join("cpu.stat"), UNQUOTAD.render()).expect("in-pod cpu.stat");
    std::fs::write(cg.join("memory.peak"), "104857600\n").expect("memory.peak");
    std::fs::write(cg.join("memory.max"), "max\n").expect("memory.max");
    std::fs::write(pod_tree.join("proc/version"), "Linux version 6.1.176 aarch64\n").expect("proc/version");
}

/// Run the REAL `floor --probe cadence --idle spin`, stamping the window and writing the cadence artifact.
fn run_floor_cadence(cell: &str, artifact: &Path, pod_tree: &Path, marks: &Path) {
    let _serial = common::floor_serial();
    let output = Command::new(env!("CARGO_BIN_EXE_floor"))
        .args([
            "--probe",
            "cadence",
            "--idle",
            "spin",
            "--duration",
            "1",
            "--mark-window",
            &marks.to_string_lossy(),
            "--env-root",
            &pod_tree.to_string_lossy(),
            "--env-note",
            "L3.C-3 burstable finder oracle",
            "--run",
            cell,
            "--out",
            &artifact.to_string_lossy(),
        ])
        .output()
        .expect("floor must be invocable");
    assert!(
        output.status.success(),
        "floor --probe cadence must exit 0; stderr: {}",
        String::from_utf8_lossy(&output.stderr)
    );
}

// ─── B — P0-2: latch container_cgroup and restart_count across teardown ────────────────────────────────

/// Wait (against a deadline) until the series holds at least `want` samples; returns how many it holds.
fn wait_for(series: &Path, want: usize) -> usize {
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
    loop {
        let lines = std::fs::read_to_string(series)
            .map(|t| t.lines().filter(|l| !l.trim().is_empty()).count())
            .unwrap_or(0);
        if lines >= want {
            return lines;
        }
        assert!(
            std::time::Instant::now() < deadline,
            "waited 10s for {want} samples in {}, saw {lines}",
            series.display()
        );
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
}

/// PROVES (**P0-2**): after the app container's task dir DISAPPEARS mid-run (teardown), the collector's next
/// sample still carries the LATCHED `container_cgroup: Present` and `restart_count: Present(0)` — not
/// `LookupFailed` — so a bracket landing on a post-teardown poll does not refuse a good cell.
///
/// P0 MADE UN-REPEATABLE: `floor` stamps `.sweep-end` then exits; containerd reaps the app task dir O(10–500
/// ms) later; the collector's first sample `>= end` can land after the reap. With the container task gone,
/// `pod.containers` is empty, so `read_container_cgroup` and `read_restart_count` both return `LookupFailed`
/// — both HARD refusals. The implementer built an `IdentityLatch` for exactly this race and applied it to
/// identity ONLY; this extends the same idea to the other two teardown-sensitive facts.
///
/// ANTI-FAKE: the teardown is REAL (the container's task dir and cgroup scope are removed while the collector
/// polls in-process). The pre-teardown sample is the POSITIVE CONTROL — both facts are `Present` there — so a
/// collector that latched nothing fails the post-teardown assertion, and one that "latches" by never reading
/// the facts fails the positive control.
#[test]
fn container_cgroup_and_restart_count_are_latched_across_teardown() {
    let host = Host::new("teardown-latch");
    let cell = "runc-cpu05-ring";
    let uid = "66666666-6666-6666-6666-666666666666";
    let container = AppContainer {
        name: "conclave-node",
        id: "c0c0000000000000000000000000000000000000000000000000000000000000",
        counters: Counters {
            usage_usec: 9_900_000,
            nr_periods: 301,
            nr_throttled: 297,
            throttled_usec: 14_500_000,
        },
    };
    host.add_runc_pod(
        cell,
        uid,
        Qos::Guaranteed,
        "50000 100000",
        Counters {
            usage_usec: 5_000_000,
            nr_periods: 100,
            nr_throttled: 95,
            throttled_usec: 4_500_000,
        },
        &[container],
    );

    let mut collector = Command::new(env!("CARGO_BIN_EXE_l3c-hostfacts"))
        .args([
            "--host-root",
            &host.host.to_string_lossy(),
            "--facts-dir",
            &host.facts.to_string_lossy(),
            "--interval-ms",
            "20",
        ])
        .spawn()
        .expect("l3c-hostfacts must be invocable");

    let series = host.facts.join(format!("{cell}.jsonl"));
    let before = wait_for(&series, 2);

    // ── TEARDOWN, AFTER the window: containerd reaps the app container. Its task dir and its cgroup scope go;
    //    the SANDBOX task remains, so the pod is still enumerated and still sampled.
    std::fs::remove_dir_all(host.tasks().join(container.id)).expect("reap the container task dir");
    let slice = host.pod_slice(Qos::Guaranteed, uid);
    std::fs::remove_dir_all(slice.join(format!("cri-containerd-{}.scope", container.id)))
        .expect("reap the container cgroup scope");

    let after = wait_for(&series, before + 2);
    let _ = collector.kill();
    let _ = collector.wait();

    let samples = host.read_series(cell);
    assert!(samples.len() >= after, "the collector must APPEND, not overwrite");

    // The pre-teardown sample is the positive control; the post-teardown one is the finding.
    let first = &samples[0];
    assert_eq!(
        first.container_cgroup.state(),
        "present",
        "POSITIVE CONTROL: before teardown the container cgroup must be Present"
    );
    assert_eq!(
        first.restart_count.present(),
        Some(&0),
        "POSITIVE CONTROL: restart_count 0 before teardown"
    );

    let last = samples.last().expect("a post-teardown sample");
    assert_eq!(
        last.container_cgroup.state(),
        "present",
        "after the container's task dir was REAPED, the post-teardown sample's container_cgroup must carry the \
         LATCHED value, not `{}`. `floor` stamps .sweep-end then exits and containerd reaps the task dir \
         O(10-500 ms) later, so the first sample at-or-after the window's end can land after the reap. With \
         pod.containers empty the fact falls to LookupFailed — a HARD refusal — and a good cell dies. Identity \
         is already latched; latch this the same way (P0-2).",
        last.container_cgroup.state()
    );
    assert_eq!(
        last.restart_count.present(),
        Some(&0),
        "…and restart_count must stay Present(0) across teardown, not fall to LookupFailed — it too is a hard \
         refusal, and `we could not tell` is not `it did not restart`. Got: {:?}",
        last.restart_count
    );
}

// ─── G — P2-7: the host container_cgroup is the conclave-node container's, never the driver's ─────────────

/// PROVES (**P2-7**): on a two-container session pod (driver + node) the host `container_cgroup` is the
/// `conclave-node` container's cgroup, never the driver's.
///
/// P0 MADE UN-REPEATABLE: `read_container_cgroup` picks `pod.containers.first()`, and `pod.containers` is
/// sorted by containerd id (hex) — so which container's cgroup becomes the host `container_cgroup` is a coin
/// flip, and `cross_check` then prints a fabricated AGREES/DIVERGES against whichever it happened to pick.
///
/// ANTI-FAKE: the DRIVER's id is arranged to sort FIRST, and the two containers carry DISTINCT counters, so a
/// `containers.first()` collector emits the DRIVER's numbers — which is exactly the wrong subject. The
/// assertion keys on the node's distinctive `usage_usec`, which only a select-by-name collector can produce.
#[test]
fn the_host_container_cgroup_is_the_conclave_node_container_not_the_driver() {
    let host = Host::new("container-by-name");
    let cell = "runc-cpumax-session1pod-spin";
    let uid = "77777777-7777-7777-7777-777777777777";

    // The DRIVER's id sorts BEFORE the node's, so `containers.first()` (hex-sorted) picks the DRIVER.
    let driver = AppContainer {
        name: "driver",
        id: "aaaa000000000000000000000000000000000000000000000000000000000000",
        counters: Counters {
            usage_usec: 1_111_111,
            nr_periods: 10,
            nr_throttled: 0,
            throttled_usec: 0,
        },
    };
    let node = AppContainer {
        name: "conclave-node",
        id: "bbbb000000000000000000000000000000000000000000000000000000000000",
        counters: Counters {
            usage_usec: 7_777_777,
            nr_periods: 20,
            nr_throttled: 0,
            throttled_usec: 0,
        },
    };
    host.add_runc_pod(cell, uid, Qos::Guaranteed, "50000 100000", UNQUOTAD, &[driver, node]);

    let sample = host.collect(cell).into_iter().next().expect("one sample");
    let cgroup = sample
        .container_cgroup
        .present()
        .expect("a runc two-container pod must carry a container cgroup");
    assert_eq!(
        cgroup.cpu_stat.usage_usec, node.counters.usage_usec,
        "the host `container_cgroup` must be the `conclave-node` container's (usage_usec {}), never the \
         driver's ({}). `read_container_cgroup` picks `containers.first()` after a hex sort, so the DRIVER — \
         whose id sorts first here — is chosen, and the cross-check then compares the cell's own capture \
         against the WRONG container and prints a fabricated AGREES/DIVERGES. Select by name `conclave-node`; \
         refuse if absent (P2-7). Got scope {:?}.",
        node.counters.usage_usec, driver.counters.usage_usec, cgroup.path
    );
    assert!(
        cgroup.path.contains(&node.id[..12]),
        "…and the scope path must be the node container's ({}): {:?}",
        node.id,
        cgroup.path
    );
}
