//! L3.C-3 — **THE SEAM, CROSSED FOR REAL.** The REAL producer's REAL BYTES, fed to the REAL consumer.
//!
//! # The meta-finding this file exists to make un-repeatable (review board, R1 + R2)
//!
//! > **PRODUCER AND CONSUMER WERE NEVER TESTED ACROSS THE SEAM.** The gate's tests HAND-BUILT its input;
//! > the collector's output was HAND-BUILT to match. Both halves were validated against each other's
//! > MIRROR — so the contract between them was checked by nothing, and three independent wiring breaks
//! > (flag names, label vocabulary, JSON schema) survived 47 green tests.
//!
//! The one structural answer (DESIGN D1): the collector becomes `l3c-hostfacts`, a Rust binary in the
//! gate's own crate, sharing the gate's types, with an INJECTABLE `--host-root` — exactly the
//! `env::capture(root)` pattern. That makes the producer EXECUTABLE IN `just test` for the first time.
//! **This file is what that injectability is for.**
//!
//! Every test below:
//!  1. builds a SYNTHETIC HOST FIXTURE TREE (M9's three ratified mechanisms — containerd's on-disk OCI
//!     spec, the pod-level cgroup, and the host kernel's `/proc/<pid>/exe`);
//!  2. runs the REAL `l3c-hostfacts` against it;
//!  3. runs the REAL `floor` against the matching in-pod tree, which STAMPS ITS MEASUREMENT WINDOW
//!     (`--mark-window`, DESIGN D3);
//!  4. feeds those REAL BYTES to the REAL `l3c-verify`.
//!
//! **No host-facts document in this file is hand-written.** Where a defect must be injected, the test
//! MUTATES THE PRODUCER'S OWN OUTPUT (delete a key, null a key, lift a value from the other runtime's
//! document). A test that hand-builds the enum shape it expects would be the mirror again — so the
//! `AbsentByConstruction` bytes this file feeds the gate are LIFTED FROM THE RUNSC ARM'S REAL DOCUMENT,
//! and the `LookupFailed` bytes are produced by a real, failing lookup.
//!
//! # The contract these tests pin (the CLI seam)
//!
//! ```text
//! l3c-hostfacts --host-root <dir> --facts-dir <dir> --once
//!     enumerates every `l3c-*` pod from <host-root>/run/containerd/io.containerd.runtime.v2.task/k8s.io/
//!     and APPENDS one timestamped `HostFacts` sample per pod per poll to <facts-dir>/<cell>.jsonl.
//!
//! floor --mark-window <dir> ... --run <cell>
//!     touches <dir>/<cell>.sweep-begin before the first offered rate and <dir>/<cell>.sweep-end after
//!     the last. The mtimes are set by the HOST kernel — never by the sandbox's clock (D3).
//!
//! l3c-verify --cell <artifact> --host-facts <cell>.jsonl --window-marks <dir> \
//!            --expect-cell <name> --expect-pod-uid <uid> \
//!            --label-sandbox <runc|gvisor> --label-cpu-limit <max|N.N> \
//!            --label-idle <spin|backoff|none> --label-expect-throttle <yes|no|open>
//! ```
//! Exit ZERO ⇒ PUBLISH. Non-zero ⇒ REFUSE.
//!
//! COMPILE-RED at HEAD by construction: `env!("CARGO_BIN_EXE_l3c-hostfacts")` does not resolve until the
//! `[[bin]]` target exists. That is the correct red state, not a TODO.

use std::fs;
use std::os::unix::fs::{PermissionsExt, symlink};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Once;

use serde_json::{Map, Value};

#[path = "common/mod.rs"]
mod common;

/// Pay `floor`'s COLD process-startup cost ONCE per test process, OUTSIDE any measured window.
///
/// ★ WHY: `slack_before = window.begin_ns − (last pre-window poll)` (`l3c-verify.rs:609`). The `floor`
/// child is spawned AFTER that poll, so its entire `exec`→`main`→`.sweep-begin` latency lands in
/// `slack_before` — and on a slow box the FIRST exec of a freshly-linked debug binary pays dyld symbol
/// resolution + macOS code-signature validation, MEASURED by the drift seat at **9.76 s (97 CFS periods)**
/// on an idle box with an empty lock queue. That is not the queue (the hoist removed that) and it is not
/// reducible by moving the mark (the cost is before `main`, so an earlier OR later mark cannot exclude it) —
/// the only lever is to pay it BEFORE the fixture's first bracketed spawn. One throwaway invocation warms
/// dyld and the signature cache; every subsequent `exec` in the process is warm (~ms).
fn warm_floor_binary_once() {
    static WARM: Once = Once::new();
    WARM.call_once(|| {
        let out = std::env::temp_dir().join(format!("conclave-seam-warm-{}.json", std::process::id()));
        // A trivial 1-sample sweep: it pays the full exec + startup path this warms, and exits in ms.
        let _ = Command::new(env!("CARGO_BIN_EXE_floor"))
            .args([
                "--probe",
                "ring",
                "--n",
                "1",
                "--rates",
                "1000000",
                "--out",
                &out.to_string_lossy(),
                "--env-note",
                "seam-exec-warmup",
                "--run",
                "seam-exec-warmup",
            ])
            .output();
        let _ = fs::remove_file(&out);
    });
}

// ─── The host facts M9 ratified, as a fixture tree ───────────────────────────────────────────────────

/// The sample ceiling and offered rate every `floor` cell in this fixture sweeps.
///
/// The sweep is SCAFFOLDING — this file's subject is the collector/gate seam, and nothing in it reads the
/// recorded curve. But the cell must still be a run the gate can reach a verdict ON, which means a
/// `valid:true` artifact with a non-empty curve, because `l3c-verify` REFUSES a `valid:false` cell by that
/// very field. So the run must be valid BY CONSTRUCTION, and "just drop the exit assertion" is NOT
/// available: the failure would simply move to the "must PUBLISH" assertion.
///
/// **SUSTAIN.** A rate sustains iff the sweep overran its nominal window `n/R` by <= 2.04%; measured against
/// the last intended send at `(n-1)/R`, the absorbable overrun is `(0.0204*n + 1)/R`. At small `n` this is
/// dominated by `1/R` — ONE INTER-SAMPLE GAP — so `--n 5 --rates 25` carries **44 ms** of sustain slack in a
/// **200 ms** window (MEASURED: 0 failures in 12 runs of ring under 12 CPU spinners on 10 cores; the 44 ms
/// comfortably exceeds this box's worst end-of-window stall under that load).
///
/// **WHY THE WINDOW IS KEPT SHORT — and why that is now a MARGIN knob, not a hard gate constraint.** A cell
/// is authenticated against a HOST-OBSERVED window; `l3c-verify` REFUSES a bracket whose slack exceeds
/// `SLACK_CAP_PERIODS` = 100 CFS periods (10 s). An EARLIER version of this fix pinned a 2 s sweep and
/// blew that cap — because the guard was taken PER `floor` spawn, AFTER the pre-window poll, so the lock
/// QUEUE (25 s under a parallel `just test`) was charged to `slack_before`, and even in isolation each
/// pinned floor's runtime bled into the neighbouring cell's bracket (this file floors two cells between one
/// poll pair, so the SECOND floor's whole runtime lands in the FIRST cell's `slack_after`). **That is fixed
/// at the ROOT: the fixture now holds ONE `floor_serial()` guard from `new()` (see [`Fixture::_serial`]), so
/// the queue wait is OUTSIDE every bracket.** What remains in the slack is only the floors' own RUNTIME, and
/// a 200 ms window keeps that to a few CFS periods with an order of magnitude of headroom under the cap —
/// margin, not a knife-edge.
///
/// A 5-sample curve is meaningless as a MEASUREMENT and that is fine: nothing here reads it, and the gate
/// checks only that the curve is non-empty (never a per-point `n` — a `min_n` gate tooth is a separate,
/// deferred gate-hardening question; see the report). Keep `n` small so the window stays short: it is what
/// bounds each cell's contribution to its neighbour's bracket slack.
const SCAFFOLD_N: &str = "5";
/// The offered rate every scaffolding cell pins. See [`SCAFFOLD_N`] for the derivation.
const SCAFFOLD_RATE: &str = "25";

/// The namespace the cells run in (the collector reads it from the sandbox's OCI annotations).
const NAMESPACE: &str = "default";
/// The app container's name — the kubelet's per-attempt log directory is keyed on it (`restart_count`).
const APP_CONTAINER: &str = "conclave-node";
/// Where the image installs the app binaries (`deploy/l3c/Dockerfile:43`). M9's SECOND RETRACTION: an
/// earlier evidence doc recorded `/app/floor`, which was never measured and does not exist — and it
/// mattered, because `floor` and `runsc` BOTH live under `/usr/local/bin/`, so an identity rule reasoned
/// against a directory prefix would have been reasoning about a path that is not there.
const APP_EXE: &str = "/usr/local/bin/floor";
/// The gVisor sandbox binary, as the gvisor-installer places it on the node. The host kernel executes
/// THIS — never the app — for every process of a runsc pod (M9, measured: `exe=/usr/local/bin/runsc` ×10).
const RUNSC_EXE: &str = "/usr/local/bin/runsc";
/// The pause container's binary (present in a runc pod's sandbox scope; M9 measured `comm = floor pause sh`).
const PAUSE_EXE: &str = "/usr/local/bin/pause";

/// One reading of a cgroup's `cpu.stat`, as the kernel writes it: LIFETIME counters for the cgroup.
///
/// The fixtures drive these EXPLICITLY across the poll timeline, which is the only way to construct the
/// R1 P0: a pod whose LIFETIME throttled (sandbox boot) but whose MEASUREMENT WINDOW did not.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Counters {
    usage_usec: u64,
    nr_periods: u64,
    nr_throttled: u64,
    throttled_usec: u64,
}

impl Counters {
    /// Render `cpu.stat` exactly as cgroup-v2 does (the extra `user_usec`/`system_usec` lines are real,
    /// and a parser that cannot skip them is a parser that will not survive contact with a kernel).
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

/// The counters as they stand BEFORE the measurement window opens — i.e. what the POD LIFETIME already
/// accrued: pause setup, image start, dynamic linking, the 64 MiB log allocation, the connect-retry, and
/// under gVisor the **sentry + gofer boot**, which burns well over 50 ms of CPU inside a 100 ms period.
/// **95 of the first 100 periods were throttled and the duty loop has not started.** This is the R1 P0.
const BOOT: Counters = Counters {
    usage_usec: 5_000_000,
    nr_periods: 100,
    nr_throttled: 95,
    throttled_usec: 4_500_000,
};

/// AFTER the window closed, having NOT throttled during it: 200 further CFS periods elapsed, the cgroup
/// burned 10 more CPU-seconds, and `nr_throttled` DID NOT MOVE. The windowed delta is `throttled: 0`;
/// the pod-lifetime absolute is still `95`.
const WINDOW_CLEAN: Counters = Counters {
    usage_usec: 15_000_000,
    nr_periods: 300,
    nr_throttled: 95,
    throttled_usec: 4_500_000,
};

/// AFTER the window closed, HAVING throttled during it: 185 of the window's 200 periods were throttled.
const WINDOW_THROTTLED: Counters = Counters {
    usage_usec: 15_000_000,
    nr_periods: 300,
    nr_throttled: 280,
    throttled_usec: 13_000_000,
};

/// AFTER the window closed, with the CPU-accounting counter FROZEN: periods elapsed, but the kernel
/// charged the cgroup ZERO further microseconds of CPU. Physically impossible for a cgroup that ran a
/// duty loop — and today it publishes as an authoritative witness with `cpu_cycle_cost_ns = 0` (D4).
const WINDOW_ZERO_USAGE: Counters = Counters {
    usage_usec: 5_000_000,
    nr_periods: 300,
    nr_throttled: 95,
    throttled_usec: 4_500_000,
};

/// The FIRST poll after the pod's cgroup appears — before the sandbox has booted. Nothing has happened
/// yet, and in particular **nothing has throttled yet.**
///
/// This sample exists to make the bracketing REAL rather than incidental: with it in the series, the
/// naive pair (FIRST sample, LAST sample) spans the boot AND the teardown, and gives a materially
/// different — and wrong — answer from the bracketing pair. A gate that "differences the series" instead
/// of "differences the bracketing samples" cannot pass the window test with this sample present.
const EARLY: Counters = Counters {
    usage_usec: 200_000,
    nr_periods: 5,
    nr_throttled: 0,
    throttled_usec: 0,
};

/// A poll taken AFTER the window closed and after the pod began tearing down (the artifact is being
/// flushed, the process is exiting, the next cell is being scheduled). It throttled AGAIN — after the
/// measurement. A gate that takes the LAST sample rather than **the FIRST sample at or after
/// `.sweep-end`** attributes this to the measurement.
const LATE: Counters = Counters {
    usage_usec: 16_000_000,
    nr_periods: 400,
    nr_throttled: 195,
    throttled_usec: 9_000_000,
};

/// The shape of a pod as the HOST kernel sees it. M9 measured both of the first two; they are not
/// symmetric, and the asymmetry is the whole reason `container_cgroup` needs three states, not two.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Shape {
    /// **runc** (M9, positive control): the app container has its OWN cgroup under the pod slice, and the
    /// host kernel is executing the APP itself (`exe -> /usr/local/bin/floor`).
    Runc,
    /// **runsc/gVisor** (M9, measured): the app container has **NO CGROUP AT ALL** — 0 matches for the
    /// container id. Every process lives in ONE *unlimited* sandbox scope (`cpu.max = max 100000`), and
    /// every `exe` resolves to `/usr/local/bin/runsc`. The app is INVISIBLE to the host kernel.
    Runsc,
    /// **runsc, with one app-looking process in the sandbox scope.** The D5 P0 fixture: the shipped
    /// collector checked *"any exe matches the app ⇒ runc"* FIRST, so a cgroup holding both a runsc proc
    /// and an app proc classified as **runc** — the fail-open INVERSE of its own written rule, and the
    /// exact defect `comm` already caused once.
    RunscWithStrayAppProc,
    /// **runc, whose container cgroup cannot be READ** (`cpu.stat` is a directory, so the read fails for
    /// every uid — including root). The collector's LOOKUP FAILED. That is **not** the same fact as "the
    /// cgroup does not exist", and a schema that collapses them prints *"NOT-APPLICABLE (no container
    /// cgroup under runsc)"* for a **runc** cell whose lookup merely failed — deleting the runc half's
    /// only container-level cross-check **with a message that blames gVisor**.
    RuncUnreadableContainerCgroup,
}

impl Shape {
    /// The sandbox identity the collector MUST derive for this shape, in the PRODUCER's vocabulary.
    fn sandbox(self) -> &'static str {
        match self {
            Shape::Runc | Shape::RuncUnreadableContainerCgroup => "runc",
            // ★ D5: check `runsc` FIRST. A runsc exe is POSITIVE PROOF of sandboxing; an app exe proves
            // "not sandboxed" ONLY if no runsc exe is present.
            Shape::Runsc | Shape::RunscWithStrayAppProc => "runsc",
        }
    }

    /// The `--label-sandbox` value an honest cell of this shape carries. **The producer emits `runsc`;
    /// the gate's label is `gvisor`** — D5 requires that mapping to be EXPLICIT (a naive
    /// `host.sandbox != label.sandbox` refuses all 27 gVisor cells, and the pressure is then to LOOSEN it).
    fn label(self) -> &'static str {
        match self.sandbox() {
            "runsc" => "gvisor",
            other => other,
        }
    }
}

/// One cell's pod, as the fixture will build it on the host.
#[derive(Debug, Clone)]
struct CellSpec {
    cell: String,
    shape: Shape,
    /// The pod slice's `cpu.max` — the ONLY enforcement point under gVisor (M9).
    cpu_max: String,
    /// The pod UID. `--expect-pod-uid` binds the facts to THE RUN; the cell NAME cannot (D6).
    pod_uid: String,
    /// How many times the app container restarted. The pod slice SURVIVES a container restart, so a
    /// restarted cell carries the failed attempt's throttling and CPU into its counters (D6).
    restarts: u32,
}

impl CellSpec {
    fn new(cell: &str, shape: Shape, cpu_max: &str, pod_uid: &str) -> Self {
        Self {
            cell: cell.to_string(),
            shape,
            cpu_max: cpu_max.to_string(),
            pod_uid: pod_uid.to_string(),
            restarts: 0,
        }
    }

    fn with_restarts(mut self, restarts: u32) -> Self {
        self.restarts = restarts;
        self
    }
}

/// The label a cell is verified under. EVERY field is passed on EVERY invocation: a gate you can forget
/// to arm is not a gate.
#[derive(Debug, Clone, Copy)]
struct Label {
    sandbox: &'static str,
    cpu_limit: &'static str,
    idle: &'static str,
    expect_throttle: &'static str,
}

// ─── The fixture: a synthetic host, a synthetic pod, and the two REAL binaries ────────────────────────

/// A synthetic EKS node: the host tree the collector reads, the in-pod trees `floor` reads, the shared
/// hostPath the subject stamps its window on, and the facts directory the collector appends to.
struct Fixture {
    root: PathBuf,
    host: PathBuf,
    facts: PathBuf,
    marks: PathBuf,
    out: PathBuf,
    cells: Vec<CellSpec>,
    /// The cross-binary floor-spawn guard (DEBT-3), held for the FIXTURE'S WHOLE LIFETIME —
    /// acquired here in `new()`, BEFORE any pre-window `collect()`, and released on Drop.
    ///
    /// ★ THIS IS THE ROOT-CAUSE FIX FOR THE BRACKET-SLACK FLAKE. ★ The guard used to be taken
    /// per `floor` spawn, INSIDE `floor()` — i.e. AFTER the pre-window host poll — so every second
    /// spent waiting on the machine-global lock (the cross-binary/parallel-thread QUEUE) was
    /// charged to `slack_before`, and `l3c-verify` REFUSES a bracket whose slack exceeds
    /// `SLACK_CAP_PERIODS` (100 CFS periods). Under a parallel `just test` that queue reached 25 s
    /// (276 periods) and refused an honest cell; even in isolation the pinned sweeps' runtime
    /// bled into the bracket. Holding ONE guard from `new()` moves the ENTIRE wait BEFORE the
    /// fixture's first poll, so `slack_before` brackets the WINDOW (O(ms)) rather than the queue —
    /// independent of cell count, sweep length, sibling spawn cost, and stale-lock steals. The
    /// guard is REENTRANT per-thread (see `common::floor_serial`), so a test that builds a second
    /// fixture while this one is alive does not deadlock on this process's own lock.
    _serial: common::FloorGuard,
}

impl Fixture {
    fn new(tag: &str) -> Self {
        // Pay `floor`'s cold exec/startup ONCE per process, before any bracketed spawn, so no cell's
        // `slack_before` contains it (see [`warm_floor_binary_once`]). Done before taking the lock: it is a
        // throwaway spawn that must not itself be serialized against a real measurement.
        warm_floor_binary_once();
        // Acquire the floor-spawn lock FIRST — before any directory work or host poll — so the
        // queue wait falls outside every window this fixture will bracket (see the `_serial` field).
        let _serial = common::floor_serial();
        let root = std::env::temp_dir().join(format!("conclave-l3c-seam-{}-{tag}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        let fixture = Self {
            host: root.join("host"),
            facts: root.join("facts"),
            marks: root.join("marks"),
            out: root.join("out"),
            cells: Vec::new(),
            root,
            _serial,
        };
        for dir in [&fixture.host, &fixture.facts, &fixture.marks, &fixture.out] {
            fs::create_dir_all(dir).expect("fixture dir");
        }
        // The node has gVisor INSTALLED (the gvisor-installer DaemonSet puts it here) — for BOTH runtimes.
        // So "a runsc binary exists on this node" can never be the identity test: the runc cells run on the
        // same node. Only "is a runsc PROCESS in THIS pod's cgroup" can be.
        let bin = fixture.host.join("usr/local/bin");
        fs::create_dir_all(&bin).expect("host bin");
        // Executable, and it answers `--version` — `runtime_version` is a fact the gate REFUSES a gVisor
        // cell without (D6), and a fact that must be READ, never assumed.
        fs::write(
            bin.join("runsc"),
            "#!/bin/sh\necho \"runsc version release-20250107.0\"\necho \"spec: 1.1.0-rc.1\"\n",
        )
        .expect("runsc stub");
        fs::set_permissions(bin.join("runsc"), fs::Permissions::from_mode(0o755)).expect("runsc +x");
        fs::write(bin.join("floor"), "ELF (the app)\n").expect("floor stub");
        fs::write(bin.join("pause"), "ELF (the pause container)\n").expect("pause stub");
        fixture
    }

    /// The pod slice: `kubepods.slice/kubepods-pod<UID with - → _>.slice`. Its counters accrue from POD
    /// CREATION, and it is the SOLE enforcement point under gVisor (M9).
    fn pod_slice(&self, spec: &CellSpec) -> PathBuf {
        self.host
            .join("sys/fs/cgroup/kubepods.slice")
            .join(format!("kubepods-pod{}.slice", spec.pod_uid.replace('-', "_")))
    }

    /// Build one pod on the host: its containerd task dirs (the OCI spec the collector enumerates from),
    /// its cgroup tree, its host processes, and the kubelet's per-attempt log directory.
    fn add_cell(&mut self, spec: CellSpec) -> &mut Self {
        let index = self.cells.len() as u64;
        let sandbox_id = format!("{:064x}", 0x5a5a_0000_u64 + index);
        let container_id = format!("{:064x}", 0xc0c0_0000_u64 + index);
        let pod = format!("l3c-{}", spec.cell);

        // ── M9 mechanism 1: enumerate from containerd's ON-DISK OCI SPEC. No crictl, no CRI socket.
        let tasks = self.host.join("run/containerd/io.containerd.runtime.v2.task/k8s.io");
        write_json(
            &tasks.join(&sandbox_id).join("config.json"),
            &serde_json::json!({
                "annotations": {
                    "io.kubernetes.cri.container-type": "sandbox",
                    "io.kubernetes.cri.sandbox-name": pod,
                    "io.kubernetes.cri.sandbox-uid": spec.pod_uid,
                    "io.kubernetes.cri.sandbox-namespace": NAMESPACE,
                }
            }),
        );
        write_json(
            &tasks.join(&container_id).join("config.json"),
            &serde_json::json!({
                "annotations": {
                    "io.kubernetes.cri.container-type": "container",
                    "io.kubernetes.cri.container-name": APP_CONTAINER,
                    "io.kubernetes.cri.sandbox-name": pod,
                    "io.kubernetes.cri.sandbox-uid": spec.pod_uid,
                    "io.kubernetes.cri.sandbox-namespace": NAMESPACE,
                }
            }),
        );

        // ── M9 mechanism 2: the POD-LEVEL cgroup. cgroup v2's NO-INTERNAL-PROCESS rule means the pod
        //    slice's own `cgroup.procs` is EMPTY BY CONSTRUCTION — the procs live in CHILD scopes. A
        //    collector that does not enumerate RECURSIVELY finds nothing and (fail-open) calls it `runc`.
        let slice = self.pod_slice(&spec);
        fs::create_dir_all(&slice).expect("pod slice");
        fs::write(slice.join("cpu.max"), format!("{}\n", spec.cpu_max)).expect("pod cpu.max");
        fs::write(slice.join("cpu.stat"), BOOT.render()).expect("pod cpu.stat");
        fs::write(slice.join("cgroup.procs"), "").expect("pod cgroup.procs (EMPTY — v2 rule)");

        let sandbox_scope = slice.join(format!("cri-containerd-{sandbox_id}.scope"));
        fs::create_dir_all(&sandbox_scope).expect("sandbox scope");
        // The sandbox scope is UNLIMITED under BOTH runtimes: enforcement is HIERARCHICAL, from the pod
        // slice above it. That is exactly why M9 is "live but narrower than the smoke test's binary".
        fs::write(sandbox_scope.join("cpu.max"), "max 100000\n").expect("sandbox cpu.max");
        fs::write(sandbox_scope.join("cpu.stat"), BOOT.render()).expect("sandbox cpu.stat");

        let base_pid = 1000 + index * 100;
        match spec.shape {
            Shape::Runc | Shape::RuncUnreadableContainerCgroup => {
                // The pause container lives in the sandbox scope; the APP has a cgroup of its OWN.
                self.write_procs(&sandbox_scope, &[(base_pid, PAUSE_EXE)]);
                let app_scope = slice.join(format!("cri-containerd-{container_id}.scope"));
                fs::create_dir_all(&app_scope).expect("app scope");
                fs::write(app_scope.join("cpu.max"), format!("{}\n", spec.cpu_max)).expect("app cpu.max");
                if spec.shape == Shape::RuncUnreadableContainerCgroup {
                    // `cpu.stat` is a DIRECTORY: the read fails with EISDIR for EVERY uid, root included.
                    // The lookup FAILED. The cgroup is right there.
                    fs::create_dir_all(app_scope.join("cpu.stat")).expect("unreadable cpu.stat");
                } else {
                    fs::write(app_scope.join("cpu.stat"), BOOT.render()).expect("app cpu.stat");
                }
                self.write_procs(&app_scope, &[(base_pid + 1, APP_EXE), (base_pid + 2, APP_EXE)]);
            }
            Shape::Runsc | Shape::RunscWithStrayAppProc => {
                // M9, measured: ONE sandbox scope, ~10 runsc procs, and **NO container cgroup at all**.
                let mut procs: Vec<(u64, &str)> = (0..10).map(|n| (base_pid + n, RUNSC_EXE)).collect();
                if spec.shape == Shape::RunscWithStrayAppProc {
                    procs.push((base_pid + 20, APP_EXE));
                }
                self.write_procs(&sandbox_scope, &procs);
            }
        }

        // ── D6: restart_count, host-sourced. The kubelet names each container attempt's log `<N>.log`.
        let logs = self
            .host
            .join("var/log/pods")
            .join(format!("{NAMESPACE}_{pod}_{}", spec.pod_uid))
            .join(APP_CONTAINER);
        fs::create_dir_all(&logs).expect("pod logs");
        for attempt in 0..=spec.restarts {
            fs::write(logs.join(format!("{attempt}.log")), "").expect("attempt log");
        }

        // ── The IN-POD tree `floor --env-root` reads (the DISCLOSED cross-check; the sandbox's own
        //    account of itself, which for a gVisor cell is the sandbox's ALIBI and can never be evidence).
        let pod_root = self.pod_root(&spec.cell);
        let pod_cgroup = pod_root.join("sys/fs/cgroup");
        fs::create_dir_all(&pod_cgroup).expect("in-pod cgroup");
        fs::create_dir_all(pod_root.join("proc")).expect("in-pod proc");
        fs::write(pod_cgroup.join("cpu.max"), format!("{}\n", spec.cpu_max)).expect("in-pod cpu.max");
        fs::write(pod_cgroup.join("cpu.stat"), BOOT.render()).expect("in-pod cpu.stat");
        fs::write(pod_cgroup.join("memory.peak"), "104857600\n").expect("in-pod memory.peak");
        fs::write(pod_cgroup.join("memory.max"), "1073741824\n").expect("in-pod memory.max");
        fs::write(
            pod_root.join("proc/version"),
            "Linux version 6.1.176-221.360.amzn2023.aarch64 #1 SMP Wed Jun 4 00:00:00 UTC 2025\n",
        )
        .expect("in-pod proc/version");

        self.cells.push(spec);
        self
    }

    /// Write a cgroup's `cgroup.procs` and the matching host `/proc/<pid>/exe` symlinks.
    ///
    /// The symlink target is the ABSOLUTE HOST PATH, exactly as the kernel maintains it — so a collector
    /// under `--host-root` must RE-ROOT it, precisely like `env::capture(root)`. `/proc/<pid>/exe` is a
    /// kernel-maintained dentry link the target CANNOT set; `comm` is a 15-char string the process
    /// controls, and gVisor's sentry sets its own to literally `exe`. **Use the symlink.**
    fn write_procs(&self, cgroup: &Path, procs: &[(u64, &str)]) {
        let listing: String = procs.iter().map(|(pid, _)| format!("{pid}\n")).collect();
        fs::write(cgroup.join("cgroup.procs"), listing).expect("cgroup.procs");
        for (pid, exe) in procs {
            let dir = self.host.join(format!("proc/{pid}"));
            fs::create_dir_all(&dir).expect("proc dir");
            symlink(exe, dir.join("exe")).expect("proc exe symlink");
        }
    }

    fn pod_root(&self, cell: &str) -> PathBuf {
        self.root.join("pod").join(cell)
    }

    fn spec(&self, cell: &str) -> &CellSpec {
        self.cells
            .iter()
            .find(|spec| spec.cell == cell)
            .unwrap_or_else(|| panic!("cell {cell} was never added to the fixture"))
    }

    /// Overwrite the POD SLICE's `cpu.stat` — the counters the next poll will read.
    fn set_counters(&self, cell: &str, counters: Counters) {
        let slice = self.pod_slice(self.spec(cell));
        fs::write(slice.join("cpu.stat"), counters.render()).expect("pod cpu.stat");
    }

    /// Run the REAL collector, once, over the whole host tree. It APPENDS one sample per `l3c-*` pod.
    fn collect(&self) {
        let output = Command::new(env!("CARGO_BIN_EXE_l3c-hostfacts"))
            .args([
                "--host-root",
                &self.host.to_string_lossy(),
                "--facts-dir",
                &self.facts.to_string_lossy(),
                "--once",
            ])
            .output()
            .expect("l3c-hostfacts binary must be invocable");
        assert!(
            output.status.success(),
            "l3c-hostfacts --host-root <fixture> --facts-dir <dir> --once must exit ZERO on a healthy host \
             tree. It is the PRODUCER of every fact the gate authenticates on; if it cannot run against an \
             injectable root it cannot be tested at all, and we are back to hand-written mirrors.\n{}{}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        );
    }

    /// Run the REAL `floor` for a cell, with `--mark-window`: the subject stamps the HOST-OBSERVED start
    /// and end of its measurement window on the shared hostPath (D3).
    ///
    /// ★ WHY THE SWEEP IS PINNED HERE. ★ See [`SCAFFOLD_N`]: the cell must be `valid:true` (the gate refuses
    /// a `valid:false` cell by that field, so dropping the exit assertion would only move the failure to the
    /// PUBLISH arm), and its window is kept short so each cell's floor runtime contributes only a few CFS
    /// periods to the neighbouring cell's bracket slack. The lock-QUEUE contribution to that slack is gone —
    /// the fixture holds one guard for its whole life ([`Fixture::_serial`]), so the queue wait is outside
    /// every bracket.
    fn run_floor(&self, cell: &str) {
        self.floor(
            cell,
            &["--probe", "ring", "--n", SCAFFOLD_N, "--rates", SCAFFOLD_RATE],
            true,
        );
    }

    /// The DEBT-7 cadence cell: an ITERATION RATE, not a tail curve. It is the one number the whole
    /// ≈1.63× margin rests on, and it is authenticated by the same gate under the same rules.
    fn run_floor_cadence(&self, cell: &str) {
        self.floor(
            cell,
            &["--probe", "cadence", "--idle", "backoff", "--duration", "1"],
            true,
        );
    }

    /// Run `floor` WITHOUT `--mark-window` — the subject stamps NO window (the negative control for D3).
    ///
    /// Same [`SCAFFOLD_N`] pin, for the same reason as [`Fixture::run_floor`]: this negative control must
    /// still produce a REAL, valid run (its point is that the WINDOW is missing, not that the measurement
    /// failed), so a box-dependent `valid:false` would test the wrong thing.
    fn run_floor_unmarked(&self, cell: &str) {
        self.floor(
            cell,
            &["--probe", "ring", "--n", SCAFFOLD_N, "--rates", SCAFFOLD_RATE],
            false,
        );
    }

    fn floor(&self, cell: &str, probe_args: &[&str], mark_window: bool) {
        let artifact = self.artifact(cell);
        let pod_root = self.pod_root(cell);
        // NO per-spawn lock here: the fixture already holds `self._serial` for its whole lifetime
        // (acquired in `new()`, before the first pre-window poll). Re-acquiring here would put the
        // wait back inside the bracket — the exact defect this design removed.
        let output = {
            let mut command = Command::new(env!("CARGO_BIN_EXE_floor"));
            command.args(probe_args);
            command.args([
                "--out",
                &artifact.to_string_lossy(),
                "--env-root",
                &pod_root.to_string_lossy(),
                "--env-note",
                &format!("L3.C-3 seam fixture cell={cell}"),
                "--run",
                cell,
            ]);
            if mark_window {
                command.args(["--mark-window", &self.marks.to_string_lossy()]);
            }
            command.output().expect("floor binary must be invocable")
        };
        assert!(
            output.status.success(),
            "floor must exit ZERO for cell {cell} (mark_window={mark_window}). `--mark-window <dir>` is an \
             ADDITIVE flag (D3): the subject touches <dir>/<run>.sweep-begin before the first offered rate \
             and <dir>/<run>.sweep-end after the last, off the measured path.\n{}{}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        );
    }

    fn artifact(&self, cell: &str) -> PathBuf {
        self.out.join(format!("{cell}.json"))
    }

    /// The collector's sample SERIES for a cell: one timestamped `HostFacts` per poll, appended.
    fn series_path(&self, cell: &str) -> PathBuf {
        self.facts.join(format!("{cell}.jsonl"))
    }

    /// The REAL PRODUCER'S REAL BYTES, parsed. Nothing in this file constructs a HostFacts document.
    fn series(&self, cell: &str) -> Vec<Value> {
        let path = self.series_path(cell);
        let text = fs::read_to_string(&path).unwrap_or_else(|e| {
            panic!(
                "the collector must APPEND a sample series to {} (one JSON line per pod per poll — D3's \
                 bracketing needs a timestamped SERIES, not a single overwritten document): {e}",
                path.display()
            )
        });
        text.lines()
            .filter(|line| !line.trim().is_empty())
            .map(|line| {
                serde_json::from_str(line)
                    .unwrap_or_else(|e| panic!("every line the collector writes must be one JSON object: {e}\n{line}"))
            })
            .collect()
    }

    /// Replace the series with a mutated one — the ONLY way a defect enters this file's inputs.
    fn rewrite_series(&self, cell: &str, samples: &[Value]) {
        let text: String = samples.iter().map(|s| format!("{s}\n")).collect();
        fs::write(self.series_path(cell), text).expect("rewrite series");
    }

    /// The complete production invocation of the gate. Every flag, every time.
    fn verify(&self, cell: &str, label: Label) -> (bool, String) {
        self.verify_with(cell, label, &[])
    }

    fn verify_with(&self, cell: &str, label: Label, extra: &[&str]) -> (bool, String) {
        // The expected pod UID comes from THE CLUSTER (`kubectl get pod -o jsonpath='{.metadata.uid}'`) —
        // here, from the fixture's own OCI annotation. It must NEVER be read out of the document being
        // authenticated: a check whose expectation is derived from its subject is mathematically incapable
        // of failing. That is precisely the R1 P0 in `--expect-cell`.
        let spec = self.spec(cell);
        let mut command = Command::new(env!("CARGO_BIN_EXE_l3c-verify"));
        command.args([
            "--cell",
            &self.artifact(cell).to_string_lossy(),
            "--host-facts",
            &self.series_path(cell).to_string_lossy(),
            "--window-marks",
            &self.marks.to_string_lossy(),
            "--expect-cell",
            cell,
            "--expect-pod-uid",
            &spec.pod_uid,
            "--label-sandbox",
            label.sandbox,
            "--label-cpu-limit",
            label.cpu_limit,
            "--label-idle",
            label.idle,
            "--label-expect-throttle",
            label.expect_throttle,
        ]);
        command.args(extra);
        let output = command.output().expect("l3c-verify binary must be invocable");
        (
            output.status.success(),
            format!(
                "{}{}",
                String::from_utf8_lossy(&output.stdout),
                String::from_utf8_lossy(&output.stderr)
            ),
        )
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.root);
    }
}

fn write_json(path: &Path, value: &Value) {
    fs::create_dir_all(path.parent().expect("parent")).expect("json parent");
    fs::write(path, serde_json::to_string_pretty(value).expect("json")).expect("write json");
}

/// Assert the refusal NAMES the contradicted fact. A gate that refuses everything with one opaque message
/// passes a bare exit-code check while telling the operator nothing — and a refusal that fired for the
/// WRONG reason looks identical to one that fired for the right one.
fn assert_names(printed: &str, keyword: &str, context: &str) {
    assert!(
        printed.to_lowercase().contains(&keyword.to_lowercase()),
        "the refusal must NAME the contradicted fact ({keyword:?}) — {context}; printed: {printed}"
    );
}

/// Recursively find `key` ANYWHERE in a document and apply `f` to its value. Returns how many were hit,
/// and every caller ASSERTS on that count: a mutation that silently found nothing would be a test that
/// silently proved nothing (a renamed field must go RED, never quietly green).
fn mutate_key(value: &mut Value, key: &str, f: &dyn Fn(&mut Value)) -> usize {
    let mut hits = 0;
    match value {
        Value::Object(map) => {
            for (name, child) in map.iter_mut() {
                if name == key {
                    f(child);
                    hits += 1;
                } else {
                    hits += mutate_key(child, key, f);
                }
            }
        }
        Value::Array(items) => {
            for item in items.iter_mut() {
                hits += mutate_key(item, key, f);
            }
        }
        _ => {}
    }
    hits
}

/// Every key the producer emits, at EVERY depth, deduplicated and sorted.
///
/// The top level is not where the dangerous fields live: the throttling counters — the naive-cell trap's
/// only evidence — are NESTED inside the pod cgroup's `cpu.stat`. A nested `Option<u64>` is exactly as
/// fail-open as a top-level one and considerably harder to spot in review.
fn all_keys(value: &Value) -> Vec<String> {
    fn walk(value: &Value, found: &mut Vec<String>) {
        match value {
            Value::Object(map) => {
                for (name, child) in map {
                    found.push(name.clone());
                    walk(child, found);
                }
            }
            Value::Array(items) => items.iter().for_each(|item| walk(item, found)),
            _ => {}
        }
    }
    let mut found = Vec::new();
    walk(value, &mut found);
    found.sort();
    found.dedup();
    found
}

/// Whether the document contains NO `null` anywhere. An evidence field is never `null`: it is `Present`,
/// `AbsentByConstruction` (a FACT) or `LookupFailed` (the collector failed), and those are three different
/// things a single `null` cannot say.
fn no_nulls(value: &Value) -> bool {
    match value {
        Value::Null => false,
        Value::Object(map) => map.values().all(no_nulls),
        Value::Array(items) => items.iter().all(no_nulls),
        _ => true,
    }
}

/// Recursively REMOVE `key` wherever it appears. Returns how many were removed.
fn remove_key(value: &mut Value, key: &str) -> usize {
    let mut hits = 0;
    match value {
        Value::Object(map) => {
            if map.remove(key).is_some() {
                hits += 1;
            }
            for (_, child) in map.iter_mut() {
                hits += remove_key(child, key);
            }
        }
        Value::Array(items) => {
            for item in items.iter_mut() {
                hits += remove_key(item, key);
            }
        }
        _ => {}
    }
    hits
}

fn object(value: &Value) -> &Map<String, Value> {
    value.as_object().expect("a HostFacts sample must be a JSON object")
}

/// The two workhorse cells: one runc pod and one gVisor pod, on ONE host, sampled by ONE collector run.
/// A single-arm fixture cannot catch a discriminator that answers the same thing for both (FF2).
const RUNC_CELL: &str = "runc-cpu0.5-ring";
const GVISOR_CELL: &str = "gvisor-cpu0.5-ring";
const RUNC_UID: &str = "11111111-2222-3333-4444-555555555555";
const GVISOR_UID: &str = "aaaaaaaa-bbbb-cccc-dddd-eeeeeeeeeeee";
const QUOTA_HALF: &str = "50000 100000";

/// The honest label of a spin cell under a tight quota that really throttled during its window.
const SPIN_YES: Label = Label {
    sandbox: "runc",
    cpu_limit: "0.5",
    idle: "spin",
    expect_throttle: "yes",
};

/// Build the standard two-pod host, sample it, sweep both cells, sample again. The counters advance
/// ACROSS the window (200 further periods, 185 of them throttled), so both cells are honest, publishable
/// spin cells — and the bracketing pair EXISTS for both.
fn two_pod_fixture(tag: &str) -> Fixture {
    let mut fixture = Fixture::new(tag);
    fixture
        .add_cell(CellSpec::new(RUNC_CELL, Shape::Runc, QUOTA_HALF, RUNC_UID))
        .add_cell(CellSpec::new(GVISOR_CELL, Shape::Runsc, QUOTA_HALF, GVISOR_UID));

    // Poll 1 — BEFORE the window opens. The pod has already throttled 95 periods getting here.
    fixture.set_counters(RUNC_CELL, BOOT);
    fixture.set_counters(GVISOR_CELL, BOOT);
    fixture.collect();

    // The window. `floor` stamps .sweep-begin / .sweep-end with HOST-set mtimes.
    fixture.run_floor(RUNC_CELL);
    fixture.run_floor(GVISOR_CELL);

    // Poll 2 — AFTER the window closed.
    fixture.set_counters(RUNC_CELL, WINDOW_THROTTLED);
    fixture.set_counters(GVISOR_CELL, WINDOW_THROTTLED);
    fixture.collect();
    fixture
}

// ─── ORACLE A — THE SEAM IS REAL, NOT A MIRROR (design D1) ────────────────────────────────────────────

/// PROVES (**the seam, end to end, in both directions**): the REAL collector's REAL BYTES — read from a
/// synthetic host tree it has never seen — PUBLISH under the honest label and REFUSE under a deliberately
/// mislabelled copy of **the same bytes**, for BOTH runtimes, from ONE collector run.
///
/// P0 MADE UN-REPEATABLE: *"PRODUCER AND CONSUMER WERE NEVER TESTED ACROSS THE SEAM"* — the gate's tests
/// hand-built its input and the collector's output was hand-built to match, so three wiring breaks (flag
/// names, label vocabulary, JSON schema) survived 47 green tests. Nothing here is hand-built: the fixture
/// is a HOST TREE, and every byte the gate reads was written by the producer.
///
/// ANTI-FAKE, four ways at once:
///  * a producer that emits a schema the gate cannot parse fails the PUBLISH arms (the R1 break exactly);
///  * a gate that ignores the document publishes the MISLABELLED arms;
///  * **FF2, THE DIFFERENTIAL CONTROL**: both runtimes are sampled in ONE run, so a discriminator that
///    answers the same thing for both (`comm`-grep: "runc" for a gVisor pod) makes the gVisor PUBLISH arm
///    refuse. **No single-arm fixture, no code review, and no hand-written document can catch that** — a
///    real gVisor cell labelled `runc` is misleading evidence, not absence;
///  * the `runsc → gvisor` VOCABULARY MAPPING is exercised in the only place it can be: the producer says
///    `runsc`, the label says `gvisor`, and the cell must PUBLISH. A naive `host.sandbox != label.sandbox`
///    refuses all 27 gVisor cells, and the pressure is then to LOOSEN the check — M18 in mirror image.
#[test]
fn the_real_collectors_bytes_publish_the_honest_label_and_refuse_the_same_bytes_mislabelled() {
    let fixture = two_pod_fixture("honest-vs-mislabelled");

    for (cell, shape) in [(RUNC_CELL, Shape::Runc), (GVISOR_CELL, Shape::Runsc)] {
        let honest = Label {
            sandbox: shape.label(),
            ..SPIN_YES
        };
        let (published, printed) = fixture.verify(cell, honest);
        assert!(
            published,
            "the REAL collector's REAL BYTES must PUBLISH {cell} under its HONEST label ({}): the pod slice \
             carries a 0.5-CPU quota, the quota BIT during the measurement window (185 of the window's 200 \
             CFS periods), the host kernel's /proc/<pid>/exe identifies the sandbox, and the label agrees \
             with every one of those facts. A refusal here means the two halves of the slice cannot talk to \
             each other AT ALL — which is exactly the state two consecutive review rounds found them in, \
             behind 47 green tests; printed: {printed}",
            shape.label()
        );

        // THE SAME BYTES, one lie. `runc` ⇄ `gvisor`.
        let lie = if shape.label() == "runc" { "gvisor" } else { "runc" };
        let (published, printed) = fixture.verify(cell, Label { sandbox: lie, ..honest });
        assert!(
            !published,
            "the SAME BYTES mislabelled `{lie}` must be REFUSED for {cell}. Hypothesis (b) is decided by \
             comparing gVisor cells against runc cells: if the two are swapped, the campaign reports the \
             OPPOSITE of the truth with total confidence. The evidence is the host kernel's exe links, \
             never a marker the sandbox emits about itself; printed: {printed}"
        );
        assert_names(&printed, "sandbox", "a mislabelled sandbox must be refused BY NAME");
    }
}

/// PROVES (**FF2 — THE DIFFERENTIAL CONTROL, stated directly on the producer**): in ONE run, over ONE
/// host, the identity probe returns `runc` for the runc pod and `runsc` for the gVisor pod.
///
/// P0 MADE UN-REPEATABLE: **RC8/FIELD INFIDELITY — the `comm` bug.** gVisor's sentry re-execs itself and
/// sets its host `comm` to literally `exe`, so a first cut that grepped `comm` for "runsc" labelled a REAL
/// gVisor cell `runc`. *"A probe that assigns a label is trusted only if, in the same run, it returns
/// DIFFERENT answers on both arms of a known-different pair."* The `comm`-grep probe returns "runc" for
/// both and **fails this in one second** — while passing every single-arm fixture ever written for it.
///
/// ANTI-FAKE: a probe hard-coded to either answer fails one arm. A probe that reads a field the process
/// CONTROLS (`comm`) fails the runsc arm. Only the kernel-maintained `/proc/<pid>/exe` link — which a
/// sandboxed process cannot set and cannot forge — answers both correctly.
#[test]
fn the_sandbox_identity_probe_returns_different_answers_for_runc_and_runsc_in_one_run() {
    let fixture = two_pod_fixture("differential-control");

    let identity = |cell: &str| -> String {
        let series = fixture.series(cell);
        let sample = series
            .last()
            .expect("the collector must emit at least one sample")
            .clone();
        object(&sample)
            .get("sandbox")
            .unwrap_or_else(|| panic!("every sample must carry the `sandbox` conclusion; got {sample}"))
            .as_str()
            .expect("`sandbox` must be a string")
            .to_string()
    };

    let runc = identity(RUNC_CELL);
    let runsc = identity(GVISOR_CELL);
    assert_eq!(
        (runc.as_str(), runsc.as_str()),
        ("runc", "runsc"),
        "THE DIFFERENTIAL CONTROL: in ONE run the identity probe must answer `runc` for the runc pod and \
         `runsc` for the gVisor pod. It answered ({runc:?}, {runsc:?}). A probe that returns the SAME answer \
         for both arms has never been shown to discriminate anything — and a null/default answer is exactly \
         the shape of a design conclusion (RC8: the failure is DIRECTIONAL, and it produces a wrong DECISION, \
         not merely a wrong number)."
    );
}

/// PROVES (**the identity comes from the KERNEL, not from the cell's NAME**): a pod NAMED `runc-…` whose
/// processes are all runsc classifies as **runsc** — and its `runc` label is REFUSED.
///
/// P0 MADE UN-REPEATABLE — **this is the hole in the differential control above, and I put it there.** Every
/// cell in the real matrix is named `<runtime>-cpu<N>-<probe>`, so a collector that parsed the runtime out
/// of the CELL NAME would answer `runc` for the runc pod and `runsc` for the gVisor pod, in one run, and
/// pass FF2 perfectly — while measuring NOTHING. **A name is not evidence.** It is the same class of defect
/// as `comm` (a field the subject controls) and as the retracted `exe=/app/floor` (a repo fact recorded as
/// an observation): the label is being read off something that was never measured.
///
/// This is the only fixture in the file whose NAME LIES about its contents, and it is deliberate: the cell
/// is called `runc-cpu0.5-cadence-spin` and every process in its cgroup is `/usr/local/bin/runsc`. The
/// kernel is the witness; the manifest is not.
///
/// ANTI-FAKE: a name-parsing collector answers `runc`, the gate publishes the `runc` label, and this test is
/// the ONLY thing in the suite that goes red. A `/proc/<pid>/exe` collector answers `runsc` and the cell is
/// refused under the label it was named for.
#[test]
fn the_sandbox_identity_comes_from_the_host_kernel_and_never_from_the_cells_name() {
    // A cell whose NAME says runc. Its pod is a gVisor sandbox, measured (M9's exact shape).
    const LYING_NAME: &str = "runc-cpu0.5-cadence-spin";
    let mut fixture = Fixture::new("name-is-not-evidence");
    fixture.add_cell(CellSpec::new(LYING_NAME, Shape::Runsc, QUOTA_HALF, GVISOR_UID));
    fixture.set_counters(LYING_NAME, BOOT);
    fixture.collect();
    fixture.run_floor(LYING_NAME);
    fixture.set_counters(LYING_NAME, WINDOW_THROTTLED);
    fixture.collect();

    let sandbox = object(&fixture.series(LYING_NAME)[0])
        .get("sandbox")
        .expect("`sandbox`")
        .as_str()
        .expect("string")
        .to_string();
    assert_eq!(
        sandbox, "runsc",
        "the cell is NAMED `{LYING_NAME}` and every process in its cgroup is /usr/local/bin/runsc. The \
         identity must come from the HOST KERNEL's exe links — **a name is not evidence.** A collector that \
         parses the runtime out of the cell name passes the differential control (it answers `runc` for the \
         runc-named pod and `runsc` for the gvisor-named one, in one run) while measuring NOTHING at all. Got \
         {sandbox:?}."
    );

    let (published, printed) = fixture.verify(LYING_NAME, SPIN_YES);
    assert!(
        !published,
        "…and the `runc` label this cell is NAMED for must therefore be REFUSED. If it publishes, the sandbox \
         identity in the published record is a restatement of the file name — and hypothesis (b), which is \
         decided entirely by which sandbox ran which cell, rests on nothing; printed: {printed}"
    );
    assert_names(
        &printed,
        "sandbox",
        "a name that contradicts the kernel must be refused BY NAME",
    );
}

// ─── ORACLE B — `absent` != `null` != `0`, ENFORCED BY THE TYPE SYSTEM (design D2) ────────────────────

/// PROVES (**`#[serde(default)]` ON AN `Option` IS A NO-OP — so an evidence field must not BE an
/// `Option`**): for EVERY field the producer emits, a document with that field MISSING is REFUSED, and a
/// document with that field explicitly `null` is REFUSED.
///
/// P0 MADE UN-REPEATABLE: the repo asserts in THREE places (`drift.rs:117-139`, `l3c-verify.rs:742-752`,
/// `env.rs`) that removing `#[serde(default)]` makes a missing key a parse error. **Verified against serde:
/// it does not — an `Option<T>` with a missing key deserializes to `Ok(None)` SILENTLY, with or without the
/// attribute.** The earlier P0-4 fix worked only because `cpu_stat_delta` happens not to be an `Option`. So
/// a repo-wide doctrine is FALSE, and the fix is structural: an evidence field is a NON-`Option` TAGGED
/// ENUM, and `HostFacts` carries `#[serde(deny_unknown_fields)]`.
///
/// ANTI-FAKE: the loop is over **the producer's own key set**, not a list this test invented — so a field
/// added tomorrow is covered tomorrow, and a field that can be deleted without a refusal is, by
/// construction, a field the gate does not require. **A HostFacts document that publishes must contain no
/// `null` at top level**: a fact that is not there is `AbsentByConstruction` or `LookupFailed`, never a
/// `null` that both the producer and the consumer can read as "nothing to check here".
#[test]
fn every_evidence_field_is_required_and_a_missing_or_null_one_is_refused() {
    let fixture = two_pod_fixture("required-fields");

    // POSITIVE CONTROL first: the untouched bytes PUBLISH. Without this, every refusal below would be
    // satisfied by a gate that refuses everything.
    let (published, printed) = fixture.verify(RUNC_CELL, SPIN_YES);
    assert!(
        published,
        "POSITIVE CONTROL: the collector's untouched output must PUBLISH — otherwise the refusals below \
         prove nothing; printed: {printed}"
    );

    let honest = fixture.series(RUNC_CELL);

    // EVERY key the producer emits, at EVERY depth — not just the top level. The throttling counters live
    // NESTED (inside the pod cgroup's `cpu.stat`), and they are the naive-cell trap's ONLY evidence: a
    // nested `Option` is exactly as fail-open as a top-level one, and strictly harder to notice.
    let keys = all_keys(&honest[0]);
    assert!(
        keys.len() >= 8,
        "a HostFacts sample carrying fewer than eight facts (at any depth) cannot be authenticating much: \
         {keys:?}"
    );
    assert!(
        no_nulls(&honest[0]),
        "the producer emitted a `null` SOMEWHERE in {}. **`absent` != `null` != `0`** — on evidence these are \
         THREE DIFFERENT FACTS. A `null` collapses `AbsentByConstruction` (the FACT: no container cgroup \
         under runsc — M9) into `LookupFailed` (the COLLECTOR failed), and the gate then prints \
         \"NOT-APPLICABLE (no container cgroup under runsc)\" for a **runc** cell whose lookup merely failed \
         — deleting the runc half's only container-level cross-check WITH A MESSAGE THAT BLAMES gVISOR",
        honest[0]
    );

    for key in &keys {
        // (a) THE FIELD IS MISSING. `Option<T>` ⇒ Ok(None) ⇒ silent. Non-Option ⇒ Err ⇒ REFUSE.
        let mut samples = honest.clone();
        let removed: usize = samples.iter_mut().map(|s| remove_key(s, key)).sum();
        assert!(removed > 0, "the mutation must actually remove `{key}`");
        fixture.rewrite_series(RUNC_CELL, &samples);
        let (published, printed) = fixture.verify(RUNC_CELL, SPIN_YES);
        assert!(
            !published,
            "host facts with `{key}` MISSING must be REFUSED. If they publish, that field is an `Option` (or \
             is not read at all) and a schema mismatch silently becomes a `None` — which is how a backoff \
             cell PUBLISHED with no quota-bit evidence whatsoever, with the gate printing `CROSS-CHECK … \
             DIVERGES` and then ignoring it. An unparseable fact must fail closed exactly like an absent one; \
             printed: {printed}"
        );

        // (b) THE FIELD IS EXPLICITLY `null`. Same requirement: a fact that says nothing is not a fact.
        let mut samples = honest.clone();
        let nulled: usize = samples
            .iter_mut()
            .map(|s| mutate_key(s, key, &|v| *v = Value::Null))
            .sum();
        assert!(nulled > 0, "the mutation must actually null `{key}`");
        fixture.rewrite_series(RUNC_CELL, &samples);
        let (published, printed) = fixture.verify(RUNC_CELL, SPIN_YES);
        assert!(
            !published,
            "host facts with `{key}: null` must be REFUSED. `null` is not a state an evidence field is \
             allowed to be in: the three states are Present, AbsentByConstruction (the FACT) and LookupFailed \
             (the COLLECTOR failed), and they are NOT interchangeable; printed: {printed}"
        );
    }

    // (c) A LINE THE GATE CANNOT PARSE AT ALL, anywhere in the series ⇒ REFUSE. A sample series is
    //     evidence; a series with a hole in it is a series with a hole in it.
    let mut samples = honest.clone();
    samples.push(Value::String("not a sample".to_string()));
    fixture.rewrite_series(RUNC_CELL, &samples);
    let (published, printed) = fixture.verify(RUNC_CELL, SPIN_YES);
    assert!(
        !published,
        "a host-facts SERIES containing a line the gate cannot parse must be REFUSED — never skipped. A \
         skipped line is a hole in the evidence the operator cannot see, and the bracketing pair may be \
         exactly the line that was skipped; printed: {printed}"
    );
}

/// PROVES (**the three evidence states are DISTINGUISHABLE, and only one of them may publish**):
/// `Present` (runc: the container has its own cgroup), `AbsentByConstruction` (runsc: it has NONE — M9,
/// measured) and `LookupFailed` (the collector could not read it) are three different documents, and the
/// gate treats them as three different facts.
///
/// P0 MADE UN-REPEATABLE (security seat): the R1 schema wrote `container_cgroup: null` for BOTH the runsc
/// fact and the failed lookup. **A `null` collapses them** — and the gate would then print *"NOT-APPLICABLE
/// (no container cgroup under runsc)"* for a **runc** cell whose lookup merely failed, deleting the runc
/// half's only container-level cross-check with a message that blames gVisor.
///
/// ANTI-FAKE — and this is the point of the whole file: **the `AbsentByConstruction` bytes are LIFTED FROM
/// THE RUNSC ARM'S REAL DOCUMENT**, not hand-written, so the test cannot accidentally agree with an
/// implementation that got the tag wrong; and the `LookupFailed` bytes are produced by a REAL FAILING
/// LOOKUP (a `cpu.stat` that is a directory, which fails EISDIR for every uid, root included).
///  * `Present` on a runc cell ⇒ PUBLISH;
///  * `AbsentByConstruction` on a **runc** cell ⇒ REFUSE (physics permits it ONLY under runsc);
///  * `LookupFailed` ⇒ REFUSE, always. The collector failed; nothing was measured; there is no fact.
#[test]
fn the_three_evidence_states_are_distinguishable_and_absent_by_construction_is_runsc_only() {
    let fixture = two_pod_fixture("evidence-states");

    let runc_state = object(&fixture.series(RUNC_CELL)[0])
        .get("container_cgroup")
        .expect("a runc sample must carry the container_cgroup FACT")
        .clone();
    let runsc_state = object(&fixture.series(GVISOR_CELL)[0])
        .get("container_cgroup")
        .expect("a runsc sample must carry the container_cgroup FACT (M9: it does not exist — that IS the fact)")
        .clone();

    // A SEPARATE host, where the runc container's cgroup EXISTS but cannot be READ.
    let failed = {
        let mut fixture = Fixture::new("evidence-states-lookup-failed");
        fixture.add_cell(CellSpec::new(
            RUNC_CELL,
            Shape::RuncUnreadableContainerCgroup,
            QUOTA_HALF,
            RUNC_UID,
        ));
        fixture.set_counters(RUNC_CELL, BOOT);
        fixture.collect();
        fixture.run_floor(RUNC_CELL);
        fixture.set_counters(RUNC_CELL, WINDOW_THROTTLED);
        fixture.collect();
        fixture
    };
    let failed_state = object(&failed.series(RUNC_CELL)[0])
        .get("container_cgroup")
        .expect("a failed lookup must be RECORDED as a failed lookup")
        .clone();

    assert!(
        runc_state != runsc_state && runsc_state != failed_state && runc_state != failed_state,
        "the THREE states must be three DIFFERENT documents. Present={runc_state}\n\
         AbsentByConstruction={runsc_state}\nLookupFailed={failed_state}\n\
         `absent` != `null` != `0`: a schema that cannot say which of these happened has already lost the \
         argument — the reader (and the gate) cannot tell 'the container has no cgroup, which is what gVisor \
         DOES' from 'we could not read the container's cgroup, so we know nothing'."
    );

    // LookupFailed ⇒ REFUSE, on its own merits, with everything else about the cell impeccable.
    let (published, printed) = failed.verify(RUNC_CELL, SPIN_YES);
    assert!(
        !published,
        "a cell whose container-cgroup LOOKUP FAILED must be REFUSED. The collector is the instrument; an \
         instrument that could not take the reading has not produced a fact, and a fail-closed gate treats a \
         failed lookup exactly like an absent one. Everything else about this cell is impeccable — real \
         quota, real windowed throttling, right handler — which is what makes it dangerous; printed: {printed}"
    );

    // AbsentByConstruction, LIFTED FROM THE RUNSC DOCUMENT, pasted onto the RUNC cell ⇒ REFUSE.
    let mut samples = fixture.series(RUNC_CELL);
    let hits: usize = samples
        .iter_mut()
        .map(|s| mutate_key(s, "container_cgroup", &|v| *v = runsc_state.clone()))
        .sum();
    assert!(hits > 0, "the mutation must actually replace container_cgroup");
    fixture.rewrite_series(RUNC_CELL, &samples);
    let (published, printed) = fixture.verify(RUNC_CELL, SPIN_YES);
    assert!(
        !published,
        "`AbsentByConstruction` on a **runc** cell must be REFUSED. It is admissible ONLY where physics \
         permits it — a container cgroup, only when the sandbox is runsc (M9: under runsc the app container \
         has ZERO cgroups of its own). Anywhere else, 'the fact is absent by construction' is not a fact, it \
         is the collector's silence wearing a fact's clothes; printed: {printed}"
    );
}

// ─── ORACLE C — THE DELTA BRACKETS THE WINDOW, NOT THE POD (design D3 — ★ THE R1 P0 ★) ────────────────

/// PROVES (**★ THE R1 P0, MADE IMPOSSIBLE ★**): a pod whose LIFETIME throttled (sandbox boot) but whose
/// MEASUREMENT WINDOW did not is judged on **the window**. Three labels, ONE unchanged sample series,
/// three verdicts — and every one of them is the OPPOSITE of what the pod-lifetime absolute would give.
///
/// P0 MADE UN-REPEATABLE: R1's central claim — *"the pod slice starts at zero ⇒ the absolute value IS the
/// delta"* — is FALSE. Zero-start is true; **pod creation is not measurement start.** The pod's counters run
/// from pause setup, image start, dynamic linking, the 64 MiB log allocation, the connect-retry — and under
/// gVisor the **sentry + gofer boot**, which exceeds 50 ms of CPU inside a 100 ms period, so **every gVisor
/// cell at cpu=0.5 throttles before the duty loop starts.** What the absolute would have published:
///  * `expect=yes` (tight-quota spin): boot alone guarantees `nr_throttled > 0` ⇒ **the naive-cell trap
///    becomes a rubber stamp** — it can never fire again, whatever the loop did;
///  * `expect=no` (the control): boot throttles ⇒ **the unthrottled reference is REFUSED as CONTAMINATED**,
///    and the only cell separating VENUE cost from QUOTA cost dies;
///  * `expect=open` (**every backoff cell — D13's question**): boot throttles ≥1 period, the gate tests a
///    boolean ⇒ it prints **"★ D13 REFUTATION CANDIDATE ★"** and PUBLISHES. **The campaign comes home having
///    "refuted" a ratified §8 decision using CONTAINER START-UP.**
///
/// ANTI-FAKE: all three verdicts are read off ONE collector series and ONE `floor` artifact — the file, the
/// marks and the gate must agree on the same bytes. An implementation that differences the pod's LIFETIME
/// counters (or that takes the first and last sample, or the max, instead of the BRACKETING pair) inverts
/// all three. The refutation arm is a POSITIVE CONTROL on the disclosure itself: the same cell, with the
/// throttling moved INSIDE the window, must print the refutation — so "never print it" is not a way to pass.
#[test]
fn the_windowed_delta_brackets_the_measurement_and_boot_throttling_decides_nothing() {
    let mut fixture = Fixture::new("window-not-pod");
    const CONTROL_CELL: &str = "runc-cpu2-ring";
    const CONTROL_UID: &str = "22222222-3333-4444-5555-666666666666";
    fixture
        .add_cell(CellSpec::new(RUNC_CELL, Shape::Runc, QUOTA_HALF, RUNC_UID))
        .add_cell(CellSpec::new(CONTROL_CELL, Shape::Runc, "200000 100000", CONTROL_UID));

    // ── SIX polls, INDIVIDUALLY BRACKETING each cell's floor. Only ONE pair per cell is the bracketing
    //    pair, and EARLY (before) / LATE (after) test that the gate SELECTS it and not a wider pair — that
    //    is what makes this a test of BRACKET SELECTION, not merely of "not the lifetime absolute":
    //
    //      poll 0  EARLY   both cells; nothing has run.               throttled=0
    //      poll 1  BOOT    RUNC only; ≤ RUNC's .sweep-begin.          RUNC throttled=95   ← RUNC LEFT bracket
    //      ---- RUNC's measured window: floor stamps RUNC's .sweep-begin / .sweep-end ----
    //      poll 2  CLEAN   RUNC only; ≥ RUNC's .sweep-end.            RUNC throttled=95   ← RUNC RIGHT bracket
    //      poll 3  BOOT    CONTROL only; ≤ CONTROL's .sweep-begin.    CONTROL throttled=95 ← CONTROL LEFT bracket
    //      ---- CONTROL's measured window ----
    //      poll 4  CLEAN   CONTROL only; ≥ CONTROL's .sweep-end.      CONTROL throttled=95 ← CONTROL RIGHT bracket
    //      poll 5  LATE    both cells; teardown, throttled AFTER us.  throttled=195
    //
    //    RUNC bracket (poll1,poll2) ⇒ Δthrottled = 0  ← THE TRUTH. A naive WIDER pair inverts it:
    //    (EARLY,LATE) ⇒ 195 ✗   (EARLY,CLEAN) ⇒ 95 ✗   (BOOT,LATE) ⇒ 100 ✗. CONTROL is bracketed the same way.
    //
    //    ★ WHY INDIVIDUAL BRACKETS AND NOT ONE SHARED PAIR: with both floors run between a single BOOT/CLEAN
    //    pair, RUNC's `slack_after` = (RUNC.end → the shared CLEAN poll) contains CONTROL's ENTIRE floor run
    //    — the cloud seat measured 38 s / 463 periods that way. Polling IMMEDIATELY after each cell's own
    //    floor makes each cell's slack its own floor's start/stop latency, independent of the other cell.
    for cell in [RUNC_CELL, CONTROL_CELL] {
        fixture.set_counters(cell, EARLY);
    }
    fixture.collect(); // poll 0

    fixture.set_counters(RUNC_CELL, BOOT);
    fixture.collect(); // poll 1 — RUNC's left bracket (CONTROL still EARLY)
    fixture.run_floor(RUNC_CELL);
    fixture.set_counters(RUNC_CELL, WINDOW_CLEAN);
    fixture.collect(); // poll 2 — RUNC's right bracket, taken immediately after RUNC's floor

    fixture.set_counters(CONTROL_CELL, BOOT);
    fixture.collect(); // poll 3 — CONTROL's left bracket (RUNC now CLEAN)
    fixture.run_floor(CONTROL_CELL);
    fixture.set_counters(CONTROL_CELL, WINDOW_CLEAN);
    fixture.collect(); // poll 4 — CONTROL's right bracket, taken immediately after CONTROL's floor

    for cell in [RUNC_CELL, CONTROL_CELL] {
        fixture.set_counters(cell, LATE);
    }
    fixture.collect(); // poll 5

    // (1) THE BACKOFF CELL — D13's question. The window did not throttle ⇒ NO refutation may be claimed.
    let (published, printed) = fixture.verify(
        RUNC_CELL,
        Label {
            sandbox: "runc",
            cpu_limit: "0.5",
            idle: "backoff",
            expect_throttle: "open",
        },
    );
    assert!(
        published,
        "a backoff cell whose WINDOW did not throttle must PUBLISH — a parked loop that does not exhaust its \
         quota is exactly what D13 predicts; printed: {printed}"
    );
    assert!(
        !printed.to_lowercase().contains("refutation"),
        "★ THE R1 P0 ★ — this backoff cell's MEASUREMENT WINDOW recorded ZERO throttled periods (the quota \
         never bit while the duty loop ran). The 95 throttled periods in its counters were burned by the \
         SANDBOX BOOT, before the window opened. A gate that differences the POD LIFETIME instead of the \
         WINDOW announces a **D13 REFUTATION CANDIDATE** here — and the campaign comes home having 'refuted' \
         a ratified §8 decision USING CONTAINER START-UP. The most valuable result an experiment can produce, \
         fabricated out of image-pull CPU; printed: {printed}"
    );

    // (2) THE SPIN CELL — the naive-cell trap must still fire. Boot throttling must not RESCUE it.
    let (published, printed) = fixture.verify(RUNC_CELL, SPIN_YES);
    assert!(
        !published,
        "THE NAIVE-CELL TRAP, defended against the pod's own boot: a spin-under-quota cell whose WINDOW \
         recorded ZERO throttling proves nothing about D13 — the quota never bit while the loop ran. Its 95 \
         lifetime-throttled periods are the sandbox booting. A gate reading the LIFETIME counter publishes \
         this cell and the trap — the single most important refusal in the slice — can never fire again on \
         ANY cell, because every pod throttles at boot; printed: {printed}"
    );
    assert_names(
        &printed,
        "throttl",
        "a window that never throttled must be refused BY NAME",
    );

    // (3) THE UNTHROTTLED CONTROL — boot throttling must not condemn it as CONTAMINATED.
    let (published, printed) = fixture.verify(
        CONTROL_CELL,
        Label {
            sandbox: "runc",
            cpu_limit: "2.0",
            idle: "spin",
            expect_throttle: "no",
        },
    );
    assert!(
        published,
        "THE UNTHROTTLED CONTROL must PUBLISH. cpu=2.0 exists precisely so it will NOT throttle — it is the \
         only cell separating VENUE cost from QUOTA cost, and without it the matrix cannot be interpreted at \
         all. Its window is clean; the throttling in its counters is the POD BOOTING. A gate reading the \
         lifetime counter refuses it as a CONTAMINATED CONTROL — the safety check eating the experiment, for \
         the third time in this slice; printed: {printed}"
    );

    // (4) THE POSITIVE CONTROL ON THE DISCLOSURE ITSELF: move the throttling INSIDE the window, and the
    //     refutation must be announced. "Never say `refutation`" is therefore not a way to pass (1).
    //
    //     All post-window samples are DROPPED before re-polling (RUNC's series is trimmed to its REAL
    //     pre-window pair — [EARLY, BOOT], the first two, unchanged by the individual-bracketing restructure)
    //     and it gains a REAL post-window sample in which the quota DID bite. Otherwise the gate would
    //     (correctly) take the FIRST sample at or after `.sweep-end` — the clean one — and this arm would be
    //     testing nothing.
    let pre_window = fixture.series(RUNC_CELL)[..2].to_vec();
    fixture.rewrite_series(RUNC_CELL, &pre_window);
    fixture.set_counters(RUNC_CELL, WINDOW_THROTTLED);
    fixture.collect();
    let (published, printed) = fixture.verify(
        RUNC_CELL,
        Label {
            sandbox: "runc",
            cpu_limit: "0.5",
            idle: "backoff",
            expect_throttle: "open",
        },
    );
    assert!(
        published,
        "a backoff cell that DID throttle inside its window must still PUBLISH under `open` — gate on \
         PHYSICS, never on the HYPOTHESIS, or the gate deletes the refutation as a fault; printed: {printed}"
    );
    assert!(
        printed.to_lowercase().contains("refutation"),
        "…and it must be DISCLOSED, loudly: a parked loop that exhausted its quota anyway is **D13 REFUTED**, \
         the single most valuable result this matrix can produce. This arm is the positive control that makes \
         arm (1) meaningful: a gate that simply never mentions a refutation fails HERE; printed: {printed}"
    );
}

/// PROVES (**fail-closed bracketing**): a cell whose sample series contains NO BRACKETING PAIR is REFUSED —
/// and a cell whose subject stamped NO WINDOW AT ALL is REFUSED.
///
/// P0 MADE UN-REPEATABLE: D3's mechanism is only as good as its failure mode. If a missing pre-window
/// sample silently degrades to "use the first sample you have", the delta quietly becomes the pod-lifetime
/// absolute again — the R1 P0, restored by a fallback. And if `--mark-window` can be accepted-and-ignored
/// (phantom-wired), the gate has no window to bracket and must not invent one.
///
/// ANTI-FAKE: this is the **mandatory negative test** — REMOVE the new component and the operation must
/// fail. Arm (3) runs `floor` WITHOUT `--mark-window`: if the flag is a no-op, or the gate falls back to
/// the whole series when the marks are missing, this cell publishes and the test goes red.
#[test]
fn a_cell_with_no_bracketing_sample_pair_or_no_window_marks_is_refused() {
    let fixture = two_pod_fixture("no-bracket");

    // (1) NO SAMPLE AT OR BEFORE `.sweep-begin` — only the post-window poll survives.
    let series = fixture.series(RUNC_CELL);
    assert!(
        series.len() >= 2,
        "the collector must APPEND, not overwrite: two polls must leave TWO samples, or D3's bracketing has \
         nothing to bracket with. Got {} sample(s).",
        series.len()
    );
    fixture.rewrite_series(RUNC_CELL, &series[1..]);
    let (published, printed) = fixture.verify(RUNC_CELL, SPIN_YES);
    assert!(
        !published,
        "with NO sample at or before the window's start, no windowed delta can be computed — and the gate \
         must REFUSE, never fall back to the earliest sample it happens to have. That fallback IS the R1 P0: \
         the delta silently becomes the pod-lifetime absolute, and the naive-cell trap becomes a rubber \
         stamp; printed: {printed}"
    );
    assert_names(&printed, "window", "a missing bracketing pair must be refused BY NAME");

    // (2) NO SAMPLE AT OR AFTER `.sweep-end` — only the pre-window poll survives.
    fixture.rewrite_series(RUNC_CELL, &series[..1]);
    let (published, printed) = fixture.verify(RUNC_CELL, SPIN_YES);
    assert!(
        !published,
        "with NO sample at or after the window's end, the delta would be computed over a window that had not \
         finished — half a delta is not a delta; printed: {printed}"
    );

    // (3) ★ THE NEGATIVE TEST ★ — the subject stamped NO WINDOW. A gate with no brackets must REFUSE.
    let unmarked = {
        let mut fixture = Fixture::new("no-bracket-unmarked");
        fixture.add_cell(CellSpec::new(RUNC_CELL, Shape::Runc, QUOTA_HALF, RUNC_UID));
        fixture.set_counters(RUNC_CELL, BOOT);
        fixture.collect();
        fixture.run_floor_unmarked(RUNC_CELL); // no --mark-window: nothing is stamped
        fixture.set_counters(RUNC_CELL, WINDOW_THROTTLED);
        fixture.collect();
        fixture
    };
    let (published, printed) = unmarked.verify(RUNC_CELL, SPIN_YES);
    assert!(
        !published,
        "★ REMOVE THE COMPONENT AND THE OPERATION MUST FAIL ★ — this cell's subject never stamped its \
         measurement window (`floor` ran WITHOUT `--mark-window`), so there is no host-observed bracket and \
         NOTHING can say which of the pod's counters belong to the measurement. The gate must REFUSE. If it \
         publishes, `--mark-window` is phantom-wired (accepted and ignored), the window brackets are \
         decorative, and every delta in the campaign is a pod-lifetime absolute again; printed: {printed}"
    );
}

// ─── ORACLE D — THE PHYSICS TOOTH THAT COSTS NOTHING (design D4) ──────────────────────────────────────

/// PROVES (**a window in which ZERO CFS periods elapsed is a window that was never measured**): a cell with
/// a quota attached and `nr_periods == 0` across its window is REFUSED — on **all three** expectation arms.
///
/// P0 MADE UN-REPEATABLE: the gate's entire throttle logic is `delta.nr_throttled > 0`, and **`nr_periods`
/// is never checked**. A fully ZEROED counter block — *what any read failure produces* — publishes as
/// *"NOT throttled: the outcome D13 predicts"* for every backoff cell, and passes every control. The
/// `no`/`open` arms are the dangerous ones and they are exactly the arms a spin-only test never reaches:
///  * `no`  ⇒ zeros read as "did not throttle" ⇒ **the control PASSES on fabricated evidence**;
///  * `open` ⇒ zeros read as "the outcome D13 predicts" ⇒ **it PUBLISHES**.
///  * The false rationale that guarded this (*"a zeroed counter can only ever make the gate STRICTER"*) is
///    true ONLY of the `yes` arm. **A false rationale is worse than no check: the team then trusts a number
///    nothing is guarding.**
///
/// WHICH LEGITIMATE EXPERIMENT DOES THIS GUARD FORBID? **None.** A 20–90 s cell at a 100 ms period must show
/// ≥190 elapsed periods; a cell that produced a curve necessarily had a runnable cgroup. This is PHYSICS,
/// not the hypothesis — so it may gate (CLAUDE.md rule 6).
///
/// ANTI-FAKE: the counters are FROZEN across the window (the collector reads the same `cpu.stat` twice), so
/// the windowed delta is all zeros while the pod's lifetime counters are large, positive and plausible. A
/// gate keying on the lifetime values sees a healthy cell.
#[test]
fn a_quota_with_zero_elapsed_cfs_periods_in_the_window_is_refused_on_every_expectation_arm() {
    let mut fixture = Fixture::new("zero-periods");
    fixture.add_cell(CellSpec::new(RUNC_CELL, Shape::Runc, QUOTA_HALF, RUNC_UID));

    fixture.set_counters(RUNC_CELL, BOOT);
    fixture.collect();
    fixture.run_floor(RUNC_CELL);
    // The counters DID NOT MOVE across the window: nr_periods delta == 0. Nothing was measured.
    fixture.set_counters(RUNC_CELL, BOOT);
    fixture.collect();

    for (idle, expect) in [("spin", "yes"), ("spin", "no"), ("backoff", "open")] {
        let (published, printed) = fixture.verify(
            RUNC_CELL,
            Label {
                sandbox: "runc",
                cpu_limit: "0.5",
                idle,
                expect_throttle: expect,
            },
        );
        assert!(
            !published,
            "a quota IS attached and ZERO CFS periods elapsed across the measurement window (idle={idle}, \
             expect={expect}) — that is a window that was never measured, and a fully zeroed counter block is \
             exactly what ANY read failure produces. It must be REFUSED on every arm. Today it publishes as \
             `NOT throttled — the outcome D13 predicts` on the `open` arm and passes the control on the `no` \
             arm, because `nr_periods` is never checked and the rationale that excused it (`a zeroed counter \
             can only make the gate STRICTER`) is FALSE for both; printed: {printed}"
        );
        assert_names(&printed, "period", "zero elapsed CFS periods must be refused BY NAME");
    }
}

/// PROVES (**the second witness cannot be a fabricated zero**): a cadence cell that ITERATED but whose
/// cgroup was charged ZERO microseconds of CPU across the window is REFUSED.
///
/// P0 MADE UN-REPEATABLE: `usage_usec == 0` with `iterations > 0` is physically impossible — and today it
/// publishes as an authoritative witness with `cpu_cycle_cost_ns = 0`, which is the numerator DEBT-7's
/// entire ≈1.63× margin rests on. It also drives the conservation identity's residual to 100% of the
/// window, which our own disclosure instructs the operator to read as *"a sandbox burning CPU on our
/// behalf"* — **a missing field manufacturing the campaign's headline finding.**
///
/// ANTI-FAKE: this cell's `nr_periods` DOES advance (200 periods elapsed), so the D4 periods tooth above
/// cannot be what refuses it — the ONLY thing wrong with this cell is that the kernel charged it no CPU
/// while it was iterating. A gate that checks only `nr_periods` publishes it.
#[test]
fn a_cadence_cell_that_burned_no_kernel_cpu_while_iterating_is_refused() {
    let mut fixture = Fixture::new("zero-usage");
    const CADENCE_CELL: &str = "runc-cpu0.5-cadence-backoff";
    fixture.add_cell(CellSpec::new(CADENCE_CELL, Shape::Runc, QUOTA_HALF, RUNC_UID));

    fixture.set_counters(CADENCE_CELL, BOOT);
    fixture.collect();
    fixture.run_floor_cadence(CADENCE_CELL);
    // 200 periods elapsed — the cgroup was RUNNABLE — and the kernel charged it ZERO further CPU.
    fixture.set_counters(CADENCE_CELL, WINDOW_ZERO_USAGE);
    fixture.collect();

    let (published, printed) = fixture.verify(
        CADENCE_CELL,
        Label {
            sandbox: "runc",
            cpu_limit: "0.5",
            idle: "backoff",
            expect_throttle: "open",
        },
    );
    assert!(
        !published,
        "a cadence cell that ITERATED while the kernel charged its cgroup ZERO microseconds of CPU must be \
         REFUSED: that is physically impossible, so one of the two numbers is not a measurement. Today it \
         publishes with `cpu_cycle_cost_ns = 0` — as an AUTHORITATIVE WITNESS — and the conservation \
         identity's residual goes to 100% of the window, which the disclosure tells the operator to read as \
         the gVisor Sentry burning CPU on our behalf. A missing field manufacturing the headline finding. \
         Note this cell's nr_periods DID advance, so the periods tooth is not what may refuse it; \
         printed: {printed}"
    );
    assert_names(&printed, "usage", "a zero CPU-usage witness must be refused BY NAME");
}

// ─── ORACLE E — SANDBOX IDENTITY, FAIL-CLOSED (design D5) ─────────────────────────────────────────────

/// PROVES (**`runsc` is checked FIRST**): a pod cgroup holding BOTH runsc processes AND an app-looking
/// process classifies as **runsc** — and the gate's verdict follows the EVIDENCE, not the producer's
/// conclusion.
///
/// P0 MADE UN-REPEATABLE (security P1-3/P0-6): *"My collector shipped the fail-open INVERSE of my own
/// written rule."* The design said *"**every** exe resolves to runsc ⇒ runsc"*; the code checked *"**any**
/// exe matches the app ⇒ runc"* — **first**. A cgroup holding both a runsc proc and an app proc therefore
/// classified as **runc**: a mis-labelled gVisor cell, which is the exact defect `comm` caused once
/// already. A runsc exe is POSITIVE PROOF of sandboxing; an app exe proves "not sandboxed" ONLY if no runsc
/// exe is present.
///
/// ANTI-FAKE, three arms that cannot be satisfied by a hard-coded answer:
///  * the mixed cgroup must resolve to `runsc` and PUBLISH under `gvisor` (the inverse rule refuses it);
///  * the same bytes under `runc` must REFUSE;
///  * the gate must DERIVE the verdict from `sandbox_evidence`: a document whose `sandbox` conclusion is
///    tampered to disagree with its own evidence is REFUSED. Today the gate consumes the producer's
///    CONCLUSION — so the classification rule was never in tested Rust at all, and an `unknown` (or an
///    unrecognised runtime) could be read as anything.
#[test]
fn sandbox_identity_checks_runsc_first_and_a_conclusion_contradicting_its_evidence_is_refused() {
    let mut fixture = Fixture::new("runsc-first");
    const MIXED_CELL: &str = "gvisor-cpu0.5-mixed";
    fixture.add_cell(CellSpec::new(
        MIXED_CELL,
        Shape::RunscWithStrayAppProc,
        QUOTA_HALF,
        GVISOR_UID,
    ));
    fixture.set_counters(MIXED_CELL, BOOT);
    fixture.collect();
    fixture.run_floor(MIXED_CELL);
    fixture.set_counters(MIXED_CELL, WINDOW_THROTTLED);
    fixture.collect();

    let sandbox = object(&fixture.series(MIXED_CELL)[0])
        .get("sandbox")
        .expect("`sandbox`")
        .as_str()
        .expect("string")
        .to_string();
    assert_eq!(
        sandbox, "runsc",
        "★ CHECK `runsc` FIRST ★ — this cgroup holds ten runsc processes AND one process whose exe looks \
         like the app. A runsc exe is POSITIVE PROOF of sandboxing; an app exe proves `not sandboxed` ONLY \
         if no runsc exe is present. The shipped collector checked `any exe matches the app ⇒ runc` FIRST — \
         the fail-open INVERSE of its own written rule — and mis-labelled a gVisor cell as runc, which is \
         precisely the defect `comm` already caused once. Got {sandbox:?}."
    );

    let (published, printed) = fixture.verify(
        MIXED_CELL,
        Label {
            sandbox: "gvisor",
            ..SPIN_YES
        },
    );
    assert!(
        published,
        "…and the honest `gvisor` label must PUBLISH it; printed: {printed}"
    );

    let (published, printed) = fixture.verify(MIXED_CELL, SPIN_YES);
    assert!(
        !published,
        "…while the `runc` label on the same bytes must REFUSE; printed: {printed}"
    );

    // THE GATE DERIVES THE VERDICT FROM THE EVIDENCE. Tamper ONLY with the producer's CONCLUSION — the
    // evidence (a floor exe, no runsc exe anywhere) still says `runc` — and label the cell to match the
    // lie. The ONLY contradiction left in the document is conclusion-vs-evidence.
    let mut runc = Fixture::new("conclusion-vs-evidence");
    runc.add_cell(CellSpec::new(RUNC_CELL, Shape::Runc, QUOTA_HALF, RUNC_UID));
    runc.set_counters(RUNC_CELL, BOOT);
    runc.collect();
    runc.run_floor(RUNC_CELL);
    runc.set_counters(RUNC_CELL, WINDOW_THROTTLED);
    runc.collect();

    for (lie, arm) in [
        ("runsc", "a conclusion its own evidence contradicts"),
        ("unknown", "an UNKNOWN identity"),
        ("kata", "an UNRECOGNISED runtime"),
    ] {
        let mut samples = runc.series(RUNC_CELL);
        let hits: usize = samples
            .iter_mut()
            .map(|s| mutate_key(s, "sandbox", &|v| *v = Value::String(lie.to_string())))
            .sum();
        assert!(hits > 0, "the mutation must actually rewrite `sandbox`");
        runc.rewrite_series(RUNC_CELL, &samples);
        let label = if lie == "runsc" { "gvisor" } else { "runc" };
        let (published, printed) = runc.verify_with(
            RUNC_CELL,
            Label {
                sandbox: label,
                ..SPIN_YES
            },
            &[],
        );
        assert!(
            !published,
            "{arm} must be REFUSED (sandbox={lie:?}, label={label:?}). The gate must DERIVE the sandbox from \
             `sandbox_evidence` — the host kernel's exe links — and refuse when the producer's CONCLUSION \
             disagrees with its own evidence, when it is `unknown`, or when it is a runtime we do not \
             recognise. A gate that consumes the producer's conclusion has moved the classification rule OUT \
             of tested Rust and into a shell nobody can test; printed: {printed}"
        );
        assert_names(&printed, "sandbox", "a bad sandbox identity must be refused BY NAME");
    }
}

// ─── ORACLE F — FACTS BIND TO THE RUN, NOT THE NAME (design D6) ───────────────────────────────────────

/// PROVES (**a STALE fact defeats every other check in the gate**): host facts describing a DIFFERENT RUN
/// of the SAME CELL are REFUSED — bound by `--expect-pod-uid`, which the gate takes from the CLUSTER, never
/// from the document it is authenticating.
///
/// P0 MADE UN-REPEATABLE (security P1-6 / process P0-2): `--expect-cell` compares `host.cell ==
/// expect_cell`. **The cell name is INVARIANT across re-runs — and a cell is re-run precisely when it was
/// refused.** The docstring claims it catches a stale facts file; **it is mathematically invariant to that
/// error.** *(WRITE THE RATIO: `host.cell` and `expect_cell` are both `<cell>`, on every run, forever. The
/// term that changes — the pod UID — appears in neither side.)* A false rationale, again: the team then
/// trusts a binding it does not have. **This is also the HARD PREREQ for N=3×M=3**: nine same-named pods
/// per cell against one cell-keyed facts file is a silent run-mixer the gate cannot see.
///
/// ANTI-FAKE: the facts here are IMPECCABLE — real quota, real windowed throttling, right handler, right
/// cell NAME. They are simply about a different POD. A gate that checks only fact CONTENT publishes them,
/// and a gate that derives the expected UID from the document can never fail. The final arm proves the flag
/// is not optional: **a gate you can forget to arm is not a gate.**
#[test]
fn host_facts_bind_to_the_run_not_to_the_cell_name() {
    let fixture = two_pod_fixture("bind-to-run");
    let stale_uid = "99999999-8888-7777-6666-555555555555";
    // The producer's honest bytes, kept so every arm below starts from the SAME publishing document and
    // differs from it in exactly ONE way.
    let honest = fixture.series(RUNC_CELL);

    // POSITIVE CONTROL: the honest UID publishes.
    let (published, printed) = fixture.verify(RUNC_CELL, SPIN_YES);
    assert!(
        published,
        "POSITIVE CONTROL: the honest pod UID must PUBLISH; printed: {printed}"
    );

    // (1) The facts describe a DIFFERENT POD — same cell name, different UID (i.e. LAST run's facts).
    let mut samples = honest.clone();
    let hits: usize = samples
        .iter_mut()
        .map(|s| mutate_key(s, "pod_uid", &|v| *v = Value::String(stale_uid.to_string())))
        .sum();
    assert!(hits > 0, "the mutation must actually rewrite `pod_uid`");
    fixture.rewrite_series(RUNC_CELL, &samples);
    let (published, printed) = fixture.verify(RUNC_CELL, SPIN_YES);
    assert!(
        !published,
        "host facts whose `pod_uid` is not the pod under test must be REFUSED. The cell NAME still matches — \
         it always will, on every re-run, forever — so `--expect-cell` cannot see this. On a re-run (and a \
         cell is re-run precisely when it was refused) the gate would authenticate THIS run's numbers against \
         LAST run's environment and could not tell: the fact is present, authentic, and about something else \
         entirely; printed: {printed}"
    );
    assert_names(&printed, "uid", "a stale pod binding must be refused BY NAME");

    // (2) A MIXED series — the PREVIOUS pod's samples still in the file, followed by this pod's (the
    //     N=3×M=3 run-mixer). The honest bracketing pair IS present, so a gate that quietly filters finds
    //     one and publishes: a bracketing pair drawn across two pods is a FABRICATED delta, and the only
    //     safe answer is to refuse the file.
    let mut mixed = samples; // the stale pod's samples (mutated above)
    mixed.extend(honest.iter().cloned()); // …followed by this run's honest samples
    fixture.rewrite_series(RUNC_CELL, &mixed);
    let (published, printed) = fixture.verify(RUNC_CELL, SPIN_YES);
    assert!(
        !published,
        "a facts SERIES that mixes two pods' samples must be REFUSED, never silently filtered: a bracketing \
         pair drawn across two different pods is a FABRICATED delta, and this is exactly what N=3×M=3 \
         produces if `/facts/<cell>.*` is not deleted before each cell — nine same-named pods against one \
         cell-keyed file; printed: {printed}"
    );

    // (3) The flag is not optional. A gate you can forget to arm is not a gate.
    fixture.rewrite_series(RUNC_CELL, &honest);
    let (published, printed) = fixture.verify(RUNC_CELL, SPIN_YES);
    assert!(
        published,
        "POSITIVE CONTROL: with the honest series restored, the complete invocation publishes — so the \
         refusal below can only be about the MISSING FLAG; printed: {printed}"
    );
    let output = Command::new(env!("CARGO_BIN_EXE_l3c-verify"))
        .args([
            "--cell",
            &fixture.artifact(RUNC_CELL).to_string_lossy(),
            "--host-facts",
            &fixture.series_path(RUNC_CELL).to_string_lossy(),
            "--window-marks",
            &fixture.marks.to_string_lossy(),
            "--expect-cell",
            RUNC_CELL,
            "--label-sandbox",
            "runc",
            "--label-cpu-limit",
            "0.5",
            "--label-idle",
            "spin",
            "--label-expect-throttle",
            "yes",
        ])
        .output()
        .expect("l3c-verify binary must be invocable");
    assert!(
        !output.status.success(),
        "omitting `--expect-pod-uid` must REFUSE. Forgetting it fails OPEN in the dimension that matters: the \
         gate authenticates the artifact against whatever facts it was handed, and on a re-run those are last \
         run's. Every other refusal in this suite rests on `the measurement contradicts the label` — if the \
         facts belong to a different measurement entirely, none of them mean anything.\n{}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
}

/// PROVES (**facts nobody reads are phantom evidence**): the fields the collector already emits and the
/// gate has never read — `restart_count`, `sandbox_evidence`, `runtime_version` — are GATED.
///
/// P0 MADE UN-REPEATABLE (D6, final bullet): the collector emits these and the gate ignores every one of
/// them. Each is load-bearing:
///  * **`restart_count > 0`** — the POD SLICE SURVIVES A CONTAINER RESTART. A crashed-and-restarted cell
///    carries the failed attempt's throttling and CPU into its published counters: a positive, plausible,
///    WRONG number that `--expect-cell` cannot see, because the cell name still matches. (Here it is
///    produced by a REAL restarted pod — two per-attempt log files, exactly as the kubelet writes them.)
///  * **`restart_count: null`** — the collector could not determine it. `null` is not `0`.
///  * **`sandbox_evidence: []`** — the identity was concluded from NOTHING. An empty evidence list is the
///    probe's SILENCE, and *a null result from a probe that has never produced a positive is not a fact.*
///  * **`runtime_version` absent on a gVisor cell** — the runsc build is the single most important
///    covariate of a gVisor tail number; two cells measured under different sentries are silently
///    incomparable.
///
/// ANTI-FAKE: each arm is otherwise an impeccable, publishing cell — proven by the positive control at the
/// top. Only the one named fact is wrong.
#[test]
fn a_restarted_or_evidence_free_or_unversioned_cell_is_refused() {
    let fixture = two_pod_fixture("phantom-facts");
    let (published, printed) = fixture.verify(RUNC_CELL, SPIN_YES);
    assert!(
        published,
        "POSITIVE CONTROL: the untouched cell publishes; printed: {printed}"
    );

    // (1) A REAL restarted pod: the kubelet wrote 0.log AND 1.log.
    let restarted = {
        let mut fixture = Fixture::new("phantom-facts-restarted");
        fixture.add_cell(CellSpec::new(RUNC_CELL, Shape::Runc, QUOTA_HALF, RUNC_UID).with_restarts(1));
        fixture.set_counters(RUNC_CELL, BOOT);
        fixture.collect();
        fixture.run_floor(RUNC_CELL);
        fixture.set_counters(RUNC_CELL, WINDOW_THROTTLED);
        fixture.collect();
        fixture
    };
    let (published, printed) = restarted.verify(RUNC_CELL, SPIN_YES);
    assert!(
        !published,
        "a cell whose app container RESTARTED must be REFUSED. The pod slice SURVIVES the restart, so the \
         crashed attempt's throttling and CPU are inside the published counters — a positive, plausible, \
         WRONG number that no other check in the gate can see, because the cell name still matches and the \
         pod UID is still the same pod; printed: {printed}"
    );
    assert_names(&printed, "restart", "a restarted container must be refused BY NAME");

    // (2) restart_count: null — "the collector could not tell" is not "it did not restart".
    let mut samples = fixture.series(RUNC_CELL);
    let hits: usize = samples
        .iter_mut()
        .map(|s| mutate_key(s, "restart_count", &|v| *v = Value::Null))
        .sum();
    assert!(hits > 0, "the mutation must actually null `restart_count`");
    fixture.rewrite_series(RUNC_CELL, &samples);
    let (published, printed) = fixture.verify(RUNC_CELL, SPIN_YES);
    assert!(
        !published,
        "`restart_count: null` must be REFUSED: the collector could not determine whether this cell \
         restarted, so the counters may contain a dead attempt's CPU. `null` is not `0`; printed: {printed}"
    );

    // (3) sandbox_evidence: [] — an identity concluded from nothing.
    let mut samples = fixture.series(RUNC_CELL);
    let hits: usize = samples
        .iter_mut()
        .map(|s| mutate_key(s, "sandbox_evidence", &|v| *v = Value::Array(Vec::new())))
        .sum();
    assert!(hits > 0, "the mutation must actually empty `sandbox_evidence`");
    fixture.rewrite_series(RUNC_CELL, &samples);
    let (published, printed) = fixture.verify(RUNC_CELL, SPIN_YES);
    assert!(
        !published,
        "an EMPTY `sandbox_evidence` must be REFUSED — the identity was concluded from NOTHING. RC8: *a null \
         result from a probe that has never produced a positive is not a fact, it is the probe's silence* — \
         and the silence fails DIRECTIONALLY, toward `it's the default`, which is exactly the shape of a \
         design conclusion; printed: {printed}"
    );

    // (4) runtime_version absent on a gVisor cell — two cells under different sentries are incomparable.
    let mut samples = fixture.series(GVISOR_CELL);
    let hits: usize = samples.iter_mut().map(|s| remove_key(s, "runtime_version")).sum();
    assert!(hits > 0, "the mutation must actually remove `runtime_version`");
    fixture.rewrite_series(GVISOR_CELL, &samples);
    let (published, printed) = fixture.verify(
        GVISOR_CELL,
        Label {
            sandbox: "gvisor",
            ..SPIN_YES
        },
    );
    assert!(
        !published,
        "a gVisor cell with no `runtime_version` must be REFUSED: the runsc build is the single most \
         important covariate of a gVisor tail number, and two cells measured under different sentries are \
         silently incomparable; printed: {printed}"
    );
}
