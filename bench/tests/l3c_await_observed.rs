//! L3.C-4 BUCKET 1 — the container-cgroup PRE-WINDOW RACE, closed by an OBSERVED RENDEZVOUS.
//!
//! # The defect these tests defend against (proven live, a coin flip)
//!
//! The gate's pre-window bracket is the LAST collector sample at-or-before `.sweep-begin`. The subject
//! container's scope cgroup becomes host-observable a few ms AFTER `.sweep-begin` (kubelet makes the pod
//! slice before containerd makes the container scope; the collector polls at ~20 Hz). When the
//! container-present transition lands after `begin_ns`, the pre-window bracket is a
//! `container_cgroup: lookup-failed` sample and the gate FAIL-CLOSES — correctly (rule 5:
//! `lookup-failed ≠ absent ≠ 0`). Measured: a passing cell present −9 ms vs a failing cell +15 ms.
//!
//! THE FIX under test: `floor` must not write `.sweep-begin` until it has OBSERVED, in the collector's OWN
//! output file, ≥1 sample that is BRACKET-ELIGIBLE — where "eligible" is the EXACT predicate the gate uses
//! (`conclave_bench::hostfacts::is_bracket_eligible`, ONE shared function, so it cannot drift from the gate).
//!
//! # Why these tests cannot be faked
//!
//!  * **The eligibility predicate cannot silently diverge from the gate.** `is_bracket_eligible` is checked
//!    against the REAL `l3c-verify` binary's per-sample pre-bracket verdict over a curated set of samples
//!    built in the SHAPES the real collector emits (extracted from `deploy/l3c/smoke-results/*.hostfacts.jsonl`).
//!    A predicate that accepts a sample the gate refuses (the race SURVIVES) OR rejects one the gate accepts
//!    (a needless ~60 s timeout on every cell) turns this test RED. This is claim 7 of L3C-4-FIX-DESIGN.md.
//!  * **The `--await-observed` wait cannot be a no-op.** An ineligible-only facts file must make `floor`
//!    BLOCK to its timeout and REFUSE without ever stamping `.sweep-begin`; an await that never blocks (or
//!    that keys on "the file is non-empty") stamps `.sweep-begin` and turns the fail-closed test RED.
//!  * **The wait cannot be silent.** A satisfied rendezvous must PRINT `observed-rendezvous satisfied after
//!    N ms` — an RC8 positive control: a silent no-op wait is the probe's silence, and the smoke grep on
//!    that line would pass against a `floor` that never waited.
//!
//! COMPILE-RED at HEAD by construction: `is_bracket_eligible` and the `--await-observed` /
//! `--await-observed-timeout` flags do not exist yet, so this file does not compile (predicate) and the
//! floor tests refuse the unknown flag. That is the correct RED state, not a TODO.

use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, Instant, UNIX_EPOCH};

use conclave_bench::hostfacts::{
    CgroupCounters, CgroupSample, Fact, HOST_FACTS_SCHEMA_VERSION, HostFacts, ProcEvidence, SANDBOX_RUNC,
    SANDBOX_RUNSC, SandboxIdentity, WindowMark, derive_sandbox, is_bracket_eligible, is_instrument_bracket_eligible,
    select_after, select_before, window_mark_path, window_mark_unix_ns,
};

#[path = "common/mod.rs"]
mod common;

/// Wall-clock now, in ns since the epoch — the domain the `.sweep-begin`/`.sweep-end` mtimes (host kernel
/// clock) and the collector's `sampled_at` share. The BEGIN-RENDEZVOUS fix exists because those two clocks
/// differ by µs–ms, so a fixture must place its before-bracket sample safely on the correct side of the
/// begin/end mtimes `floor` stamps at runtime.
fn now_ns() -> u64 {
    std::time::SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .expect("the clock must be after the UNIX epoch")
        .as_nanos() as u64
}

// ─── Fixed, deterministic window for the gate biconditional (mtimes are pinned; see `stamp`) ───────────

/// ★ Monotonic scratch-root discriminator — the fix for the L5.0-era parallel-collision flake. ★
///
/// `gate_pre_bracket_accepts` and `gate_instrument_bracket_accepts` used to key their scratch root on
/// `sample.cell`, a value read out of the SHARED CURATED FIXTURE. That name is not unique to a test
/// invocation: the fixture reuses cell names across cases (`instr-peer` appears in every instrument case),
/// and FOUR `#[test]` fns iterate the same fixtures on libtest's parallel threads — so one helper's
/// `remove_dir_all` deleted a directory another was mid-write in. Two symptoms, one cause: a vanished
/// directory surfacing as `InvalidInput`/`NotFound` on the very next `create_dir_all`/write, and a spawned
/// `floor --await-observed` child burning its FULL 30 s deadline polling a rendezvous file that had been
/// deleted underneath it — the second of which reads exactly like a slow box and sends you chasing load.
///
/// The rule this encodes: **a scratch path must be keyed on something unique to the TEST INVOCATION**
/// (this counter), never on a value read out of shared fixture data — "the cell name is unique" is a
/// property of the fixture, not of the schedule. The `AwaitFixture` in this same file always did it
/// correctly via a per-call `tag`, which is exactly what made the bug invisible on a skim.
static SCRATCH_SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

/// A scratch root unique to THIS call, keeping `cell` in the name for debuggability. See [`SCRATCH_SEQ`].
///
/// The pid is in the key as well as the counter, and it is load-bearing for the SAME reason the counter
/// is: [`SCRATCH_SEQ`] restarts at 0 in every process while `CARGO_TARGET_TMPDIR` is package-shared and
/// stable across invocations, so the counter alone makes two concurrent `cargo test` runs agree on
/// `{prefix}-{cell}-0` — and every caller `remove_dir_all`s this root. That is the cross-PROCESS form of
/// the very collision the counter fixes across THREADS; uniqueness has to be per INVOCATION, not merely
/// per test. (`common/hostfacts.rs::process_tag` carries the same rule for the fixture roots, in a
/// digit-free encoding those tests additionally need; here the paths are never grepped for digits, so the
/// pid goes in as-is.)
fn unique_scratch_root(prefix: &str, cell: &str) -> PathBuf {
    let seq = SCRATCH_SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let pid = std::process::id();
    PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!("{prefix}-{cell}-{pid}-{seq}"))
}

/// The instant the measurement window OPENS (ns since the epoch). Fixed so the gate's output is
/// deterministic (it prints the numbers it reasoned from), exactly as `common/hostfacts.rs` does.
const WINDOW_BEGIN_NS: u64 = 2_000_000_000_000_000_000;
/// The window length (20 s — the shortest L3.C sweep).
const WINDOW_LEN_NS: u64 = 20_000_000_000;
/// How far outside the window the bracketing samples sit (1 s).
const SLACK_NS: u64 = 1_000_000_000;

/// A runc pod's UID (from the real `runc-cpumax-tcp-pod2pod` smoke evidence).
const RUNC_UID: &str = "e36ecfb2-d9fa-48cc-90c0-a31cac07c977";
/// A gVisor pod's UID.
const GVISOR_UID: &str = "aaaaaaaa-bbbb-cccc-dddd-eeeeeeeeeeee";
/// A `cpu: max` pod slice's raw `cpu.max` line (the real smoke shape — a Burstable pod with no quota).
const POD_MAX: &str = "max 100000";

// ─── HostFacts builders, in the SHAPES the real collector emits (rule 3: no hand-invented shape) ───────

fn proc_evidence(pid: u32, exe: &str) -> ProcEvidence {
    ProcEvidence {
        pid,
        exe: exe.to_string(),
        cmdline: vec![exe.to_string()],
    }
}

fn zero_counters() -> CgroupCounters {
    CgroupCounters {
        usage_usec: 0,
        nr_periods: 0,
        nr_throttled: 0,
        throttled_usec: 0,
    }
}

fn cgroup_sample(path: &str) -> CgroupSample {
    CgroupSample {
        path: path.to_string(),
        cpu_max: POD_MAX.to_string(),
        cpu_stat: zero_counters(),
    }
}

/// A fully BRACKET-ELIGIBLE runc sample — the shape of the FIRST healthy sample in the real race file
/// (`runc-cpumax-tcp-pod2pod-n1-r1.hostfacts.jsonl`, sample 3): pod_cgroup Present, the app's own exe links
/// present (so the host-derived sandbox is `runc`), `restart_count: Present(0)`, container cgroup Present.
fn eligible_runc(cell: &str) -> HostFacts {
    HostFacts {
        schema_version: HOST_FACTS_SCHEMA_VERSION,
        sampled_at_unix_ns: 0,
        cell: cell.to_string(),
        pod_name: format!("l3c-{cell}"),
        pod_uid: RUNC_UID.to_string(),
        pod_namespace: "default".to_string(),
        sandbox: SANDBOX_RUNC.to_string(),
        sandbox_evidence: Fact::Present(vec![
            proc_evidence(9119, "/pause"),
            proc_evidence(9160, "/usr/local/bin/floor"),
        ]),
        runtime_version: Fact::Present("runsc version release-20260706.0".to_string()),
        sandbox_platform: Fact::AbsentByConstruction {
            why: "this pod is not sandboxed, so there is no sandbox platform to record".to_string(),
        },
        restart_count: Fact::Present(0),
        pod_cgroup: Fact::Present(cgroup_sample(
            "sys/fs/cgroup/kubepods.slice/kubepods-burstable.slice/kubepods-burstable-podRUNC.slice",
        )),
        container_cgroup: Fact::Present(cgroup_sample(
            "sys/fs/cgroup/kubepods.slice/kubepods-burstable.slice/kubepods-burstable-podRUNC.slice/cri-containerd-abc.scope",
        )),
    }
}

/// A fully BRACKET-ELIGIBLE gVisor sample — the shape of a healthy sample in the real gVisor file
/// (`gvisor-cpumax-tcp-n1-r1.hostfacts.jsonl`): every host exe link is `runsc` (the app is invisible), and
/// the container cgroup is `AbsentByConstruction` because under runsc the app container has ZERO cgroups of
/// its own (M9, measured). This is bracket-eligible EXACTLY BECAUSE the derived sandbox is runsc.
fn eligible_gvisor(cell: &str) -> HostFacts {
    HostFacts {
        schema_version: HOST_FACTS_SCHEMA_VERSION,
        sampled_at_unix_ns: 0,
        cell: cell.to_string(),
        pod_name: format!("l3c-{cell}"),
        pod_uid: GVISOR_UID.to_string(),
        pod_namespace: "default".to_string(),
        sandbox: SANDBOX_RUNSC.to_string(),
        sandbox_evidence: Fact::Present(vec![
            proc_evidence(700, "/usr/local/bin/runsc"),
            proc_evidence(701, "/usr/local/bin/runsc"),
        ]),
        runtime_version: Fact::Present("runsc version release-20260706.0".to_string()),
        sandbox_platform: Fact::Present(
            "unspecified (no --platform flag on the runsc-sandbox command line)".to_string(),
        ),
        restart_count: Fact::Present(0),
        pod_cgroup: Fact::Present(cgroup_sample(
            "sys/fs/cgroup/kubepods.slice/kubepods-burstable.slice/kubepods-burstable-podGVISOR.slice",
        )),
        container_cgroup: Fact::AbsentByConstruction {
            why: "no cgroup directory for the container id exists under the pod slice (0 matches). Under \
                  runsc the app container has ZERO cgroups of its own (M9, measured)."
                .to_string(),
        },
    }
}

/// A leading RACE sample, exactly as the real collector emits it before the app container resolves
/// (`runc-cpumax-tcp-pod2pod` sample 1): the pod slice is already Present, but the container has no scope
/// yet (`container_cgroup: lookup-failed`), no attempt log dir exists yet (`restart_count: lookup-failed`),
/// and only the pause process (or nothing) is visible (`sandbox: unknown` / empty evidence). INELIGIBLE.
fn race_pre_container(cell: &str) -> HostFacts {
    let mut s = eligible_runc(cell);
    s.sandbox = "unknown".to_string();
    s.sandbox_evidence = Fact::Present(vec![]);
    s.sandbox_platform = Fact::LookupFailed {
        detail: "the sandbox identity is unknown, so no platform can be attributed to it".to_string(),
    };
    s.restart_count = Fact::LookupFailed {
        detail: "containerd reports no application container for this pod yet".to_string(),
    };
    s.container_cgroup = Fact::LookupFailed {
        detail: "no `conclave-node` container in this pod (containers: []) yet".to_string(),
    };
    s
}

// ─── (A) THE ELIGIBILITY ↔ GATE CONSISTENCY TEST (claim 7 — the load-bearing inference) ────────────────

/// One curated sample and the verdict a HUMAN reading the six BUCKET-1 rules assigns it.
struct Case {
    /// What makes this sample interesting, for a failure message.
    name: &'static str,
    /// The sample, in a real collector shape.
    sample: HostFacts,
    /// Whether a human classifies it BRACKET-ELIGIBLE.
    eligible: bool,
}

/// The curated samples. Covers the six enumerated BUCKET-1 cases plus the physically-adjacent ones the
/// same predicate must get right, EACH in a shape the real collector emits.
fn cases() -> Vec<Case> {
    let mut v = Vec::new();

    // (i) everything present ⇒ ELIGIBLE, both runtimes.
    v.push(Case {
        name: "eligible_runc",
        sample: eligible_runc("runc-cpumax-tcp"),
        eligible: true,
    });
    // (iii) gVisor: container AbsentByConstruction under a runsc-derived sandbox ⇒ ELIGIBLE.
    v.push(Case {
        name: "eligible_gvisor",
        sample: eligible_gvisor("gvisor-cpumax-tcp"),
        eligible: true,
    });

    // (ii) container_cgroup LookupFailed ⇒ INELIGIBLE — THE RACE SAMPLE.
    let mut s = eligible_runc("runc-cpumax-tcp");
    s.container_cgroup = Fact::LookupFailed {
        detail: "no `conclave-node` container in this pod (containers: []) yet".to_string(),
    };
    v.push(Case {
        name: "container_lookup_failed",
        sample: s,
        eligible: false,
    });

    // (iv) container AbsentByConstruction under a RUNC-derived sandbox ⇒ INELIGIBLE (a runc pod MUST have a
    // container cgroup; absent is a lookup problem, not physics — the gate refuses it off-runsc).
    let mut s = eligible_runc("runc-cpumax-tcp");
    s.container_cgroup = Fact::AbsentByConstruction {
        why: "no cgroup directory for the container id exists (0 matches)".to_string(),
    };
    v.push(Case {
        name: "container_absent_under_runc",
        sample: s,
        eligible: false,
    });

    // (v) pod_cgroup not Present ⇒ INELIGIBLE (the pod slice is the SOLE enforcement point; a bracket
    // without it has measured nothing).
    let mut s = eligible_runc("runc-cpumax-tcp");
    s.pod_cgroup = Fact::LookupFailed {
        detail: "the pod slice was not found under kubepods.slice".to_string(),
    };
    v.push(Case {
        name: "pod_cgroup_missing",
        sample: s,
        eligible: false,
    });

    // (vi) restart_count LookupFailed ⇒ INELIGIBLE (`we could not tell` is not `it did not restart`).
    let mut s = eligible_runc("runc-cpumax-tcp");
    s.restart_count = Fact::LookupFailed {
        detail: "containerd reports no application container for this pod yet".to_string(),
    };
    v.push(Case {
        name: "restart_lookup_failed",
        sample: s,
        eligible: false,
    });

    // restart_count Present but NON-ZERO ⇒ INELIGIBLE (the pod slice survives a restart; the dead attempt's
    // CPU is inside the counters). A predicate that only checked `restart.is_present()` would wrongly accept
    // this and burn the whole sweep before the gate refuses it — so eligibility must require Present(0).
    let mut s = eligible_runc("runc-cpumax-tcp");
    s.restart_count = Fact::Present(2);
    v.push(Case {
        name: "restart_nonzero",
        sample: s,
        eligible: false,
    });

    // (vi) sandbox_evidence Present-but-EMPTY ⇒ INELIGIBLE (an identity concluded from NOTHING — the real
    // race sample 1 shape). `Present([])` is NOT the same as `LookupFailed`, and both must refuse.
    let mut s = eligible_runc("runc-cpumax-tcp");
    s.sandbox = "unknown".to_string();
    s.sandbox_evidence = Fact::Present(vec![]);
    v.push(Case {
        name: "evidence_empty",
        sample: s,
        eligible: false,
    });

    // sandbox_evidence LookupFailed ⇒ INELIGIBLE (/proc unreadable; nothing establishes the sandbox).
    let mut s = eligible_runc("runc-cpumax-tcp");
    s.sandbox = "unknown".to_string();
    s.sandbox_evidence = Fact::LookupFailed {
        detail: "/proc/<pid>/exe unreadable (EACCES)".to_string(),
    };
    v.push(Case {
        name: "evidence_lookup_failed",
        sample: s,
        eligible: false,
    });

    // sandbox_evidence Present but derives to NO recognised sandbox (exe links are neither runsc nor an app
    // binary) ⇒ INELIGIBLE. An unrecognisable identity is a collector failure, not a runc cell.
    let mut s = eligible_runc("runc-cpumax-tcp");
    s.sandbox = "unknown".to_string();
    s.sandbox_evidence = Fact::Present(vec![proc_evidence(1, "/usr/bin/dash")]);
    v.push(Case {
        name: "evidence_unknown_exe",
        sample: s,
        eligible: false,
    });

    // TAMPERED CLAIM: runsc evidence, but the producer's `sandbox` string says `runc`. The gate refuses a
    // conclusion that contradicts its own evidence, so — for the strict `iff` — eligibility must too. The
    // honest collector never emits this (it derives both the claim and the evidence from ONE function), so
    // requiring claim-consistency never rejects an honest sample; it only keeps the biconditional total.
    // ★ This is CONDITION 5 of is_bracket_eligible: LOAD-BEARING, not over-coupling. The gate-agreement test
    // below refuses this sample `REFUSE sandbox`, so an eligibility predicate that dropped condition 5 would
    // turn that test RED — the biconditional enforces the condition, it is not merely asserted here.
    let mut s = eligible_gvisor("gvisor-cpumax-tcp");
    s.sandbox = SANDBOX_RUNC.to_string();
    v.push(Case {
        name: "tampered_claim_runc_over_runsc_evidence",
        sample: s,
        eligible: false,
    });

    v
}

/// PROVES `is_bracket_eligible` assigns each curated real-shaped sample the verdict a human reading the six
/// BUCKET-1 rules assigns it. Fast, no subprocess — the readable SPEC of the shared predicate.
///
/// ANTI-FAKE: a `-> true` stub fails every ineligible case; a `-> false` stub fails both eligible cases. A
/// predicate that keys on `container_cgroup.is_present()` alone fails `eligible_gvisor` (AbsentByConstruction)
/// or `container_absent_under_runc`. A predicate that ignores `restart_count == 0` fails `restart_nonzero`.
#[test]
fn is_bracket_eligible_matches_the_six_bucket_one_rules() {
    for case in cases() {
        assert_eq!(
            is_bracket_eligible(&case.sample),
            case.eligible,
            "case {}: is_bracket_eligible disagreed with the hand classification (expected eligible={})",
            case.name,
            case.eligible
        );
    }
}

/// PROVES the shared predicate is IN LOCKSTEP with the gate's per-sample pre-bracket acceptance: for every
/// curated sample, `is_bracket_eligible(&s)` is TRUE **iff** the REAL `l3c-verify` binary raises NO
/// pre-bracket refusal when `s` is the bracket. This is claim 7's ratio, enforced by construction.
///
/// ★ THE RATIO (the wrong impl this kills) ★ If the waiter's predicate diverged from the gate's, then either
/// a sample the waiter ACCEPTS is still REFUSED by the gate — so `floor` stamps `.sweep-begin` on a sample
/// the gate will reject and THE RACE SURVIVES — or a sample the waiter REJECTS is gate-ACCEPTABLE, so `floor`
/// waits out its ~60 s timeout and needlessly refuses a good cell. Feeding the SAME sample to BOTH halves and
/// asserting they agree forbids both, and is why the predicate MUST be one shared function, not two.
///
/// The sample is placed at BOTH brackets of a fixed window (so the gate reads it as both `before` and
/// `after`), the label is set to the sample's own host-derived sandbox (so an ELIGIBLE sample cannot be
/// refused for a label mismatch that has nothing to do with bracket-eligibility), and only the four
/// pre-bracket refusal kinds are inspected — the downstream quota/physics/throttling verdicts are label
/// business, not the waiter's, and are deliberately ignored.
#[test]
fn is_bracket_eligible_agrees_with_the_real_gate_per_sample_pre_bracket_verdict() {
    for case in cases() {
        let (gate_accepts, printed) = gate_pre_bracket_accepts(&case.sample);
        assert_eq!(
            is_bracket_eligible(&case.sample),
            gate_accepts,
            "case {}: the waiter's eligibility predicate and the gate's per-sample pre-bracket verdict \
             DISAGREE. is_bracket_eligible={}, gate_accepts={gate_accepts}. If these two booleans are not \
             ONE shared function, either the container-cgroup race survives (waiter too lenient) or a good \
             cell times out (waiter too strict). Gate said:\n{printed}",
            case.name,
            is_bracket_eligible(&case.sample),
        );
    }
}

/// Run the REAL `l3c-verify` with `sample` placed at both brackets of the fixed window; return whether the
/// gate raised ANY of the four per-sample PRE-BRACKET refusals (`window` = pod-cgroup/bracket existence,
/// `sandbox`, `restart`, `container-cgroup`), and its printed output.
fn gate_pre_bracket_accepts(sample: &HostFacts) -> (bool, String) {
    let root = unique_scratch_root("l3c-await-gate", &sample.cell);
    let _ = std::fs::remove_dir_all(&root);
    let marks = root.join("marks");
    std::fs::create_dir_all(&marks).expect("marks dir");
    let facts_path = root.join("facts.jsonl");

    write_bracketing(&facts_path, sample);
    stamp(&marks, &sample.cell, WindowMark::Begin, WINDOW_BEGIN_NS);
    stamp(&marks, &sample.cell, WindowMark::End, WINDOW_BEGIN_NS + WINDOW_LEN_NS);

    let cell_fixture = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/l3c_cell_spin_throttled.json");
    let output = Command::new(env!("CARGO_BIN_EXE_l3c-verify"))
        .args([
            "--cell",
            &cell_fixture.to_string_lossy(),
            "--label-sandbox",
            label_for(sample),
            "--label-cpu-limit",
            "max",
            "--label-idle",
            "backoff",
            "--label-expect-throttle",
            "open",
            "--expect-cell",
            &sample.cell,
            "--expect-pod-uid",
            &sample.pod_uid,
            "--host-facts",
            &facts_path.to_string_lossy(),
            "--window-marks",
            &marks.to_string_lossy(),
        ])
        .output()
        .expect("l3c-verify binary must be invocable");
    let printed = format!(
        "{}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    // The four per-sample PRE-BRACKET refusal kinds. `l3c-verify` prints `REFUSE <fact> — <detail>` per
    // contradiction; the DOWNSTREAM quota/physics/throttling refusals are label business and are ignored.
    let pre_bracket_refused = printed.contains("REFUSE window ")
        || printed.contains("REFUSE sandbox ")
        || printed.contains("REFUSE restart ")
        || printed.contains("REFUSE container-cgroup ");
    let _ = std::fs::remove_dir_all(&root);
    (!pre_bracket_refused, printed)
}

/// The `--label-sandbox` value matching a sample's own HOST-DERIVED sandbox, so an eligible sample is never
/// refused for a label mismatch orthogonal to bracket-eligibility. A sample with no derivable identity is
/// already ineligible, so the label is arbitrary (`runc`).
fn label_for(sample: &HostFacts) -> &'static str {
    match &sample.sandbox_evidence {
        Fact::Present(evidence) if derive_sandbox(evidence) == SandboxIdentity::Runsc => "gvisor",
        _ => "runc",
    }
}

/// Touch a window mark and PIN its mtime — the gate reads the MTIME (set by the HOST kernel), never the
/// file's contents.
fn stamp(marks: &Path, cell: &str, mark: WindowMark, unix_ns: u64) {
    use std::fs::{File, FileTimes};
    let path = window_mark_path(marks, cell, mark);
    let file = File::create(&path).expect("create the window mark");
    let when = UNIX_EPOCH + Duration::from_nanos(unix_ns);
    file.set_times(FileTimes::new().set_accessed(when).set_modified(when))
        .expect("pin the window mark's mtime");
}

// ─── (B) THE `--await-observed` FLOOR TEST (fixture-driven, $0) ─────────────────────────────────────────

/// The scaffolding sweep every `framed` cell here pins — thread-based, no network peer, sustains reliably
/// at small `n` (`floor_ring_probe.rs::PIPELINE_RATES` derives the slack; the same anchor as every other
/// scaffolding fixture in this crate).
const SCAFFOLD_N: &str = "5";
/// The offered rate the scaffolding cell pins — the DEBT-13 ROBUST ANCHOR. At `n=5` the framed sustain slack
/// is `(0.0204·n + 1)/R` (`floor_ring_probe.rs::PIPELINE_RATES`): rate 10 ⇒ 110 ms, which holds under the
/// concurrent full-suite CPU load; rate 25 ⇒ only 44 ms, which goes `RUN INVALID reason=Unsustainable` under
/// load (measured 15/16, DEBT-13). **Do NOT bump this back up** — the sweep only needs to produce a window,
/// and rate 10 does that flake-free; no rendezvous assertion depends on the rate.
const SCAFFOLD_RATE: &str = "10";
/// The `--await-observed-timeout` (seconds) the fail-closed test overrides the ~60 s production bound to, so
/// a blocked wait costs a few seconds, not a minute. NEEDS the implementer to add this seam (see the report).
const AWAIT_TIMEOUT_SECS: &str = "3";

/// A sample timestamp safely in the PAST relative to any wall-clock the test runs at (`1e18` ns ≈ 2001). The
/// live `.sweep-end` mark `floor` stamps carries the HOST clock's NOW (~`1.77e18` in 2026), so a sample at
/// this instant can NEVER satisfy the END await's `sampled_at >= end_ns` — which is exactly what makes the
/// `>= end_ns` conjunct DECIDE (F5). Unconditionally past-dated ⇒ deterministic with no sleep and no race.
const PAST_DATED_NS: u64 = 1_000_000_000_000_000_000;

/// A fresh temp root for one floor-await cell: a `marks/` dir and a `facts.jsonl` the collector would write.
struct AwaitFixture {
    root: PathBuf,
}

impl Drop for AwaitFixture {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

impl AwaitFixture {
    /// `tag` makes the root unique among the fixtures of THIS process; the pid makes it unique per
    /// INVOCATION, which is what `CARGO_TARGET_TMPDIR` (package-shared, stable across runs) plus the
    /// `remove_dir_all` below actually require — see [`unique_scratch_root`].
    fn new(tag: &str) -> AwaitFixture {
        let root =
            PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!("l3c-await-floor-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(root.join("marks")).expect("marks dir");
        AwaitFixture { root }
    }
    fn marks(&self) -> PathBuf {
        self.root.join("marks")
    }
    fn out(&self) -> PathBuf {
        self.root.join("cell.json")
    }
    /// Write the collector's OWN output file as a TWO-SIDED SETTLED BRACKET for the verify-and-re-stamp
    /// begin/end (L3C-4 BEGIN-RENDEZVOUS fix): the `samples` sequence at PAST timestamps (≤ the begin mtime
    /// `floor` re-stamps to NOW, so the gate's before-bracket — the LAST sample ≤ begin — is the FINAL
    /// sample), plus the final sample once more at a FUTURE timestamp (≥ end, so the after-bracket — the
    /// FIRST sample ≥ end — exists too). A "proceeds" fixture ends with its eligible sample, so both brackets
    /// are eligible and floor proceeds; an ineligible-only fixture's final past sample is ineligible, so the
    /// begin verify fails closed exactly as before. (Adjusted for the settled-bracket requirement the fix
    /// introduced — flagged in the report. The old existence-await only needed an eligible sample to EXIST,
    /// which this file still provides, so the old behaviour is unchanged.)
    fn write_facts(&self, samples: &[HostFacts]) -> PathBuf {
        let past_base = now_ns() - 10_000_000_000; // 10 s ago — safely ≤ the begin mtime floor stamps next.
        let mut stamped: Vec<HostFacts> = samples
            .iter()
            .enumerate()
            .map(|(i, sample)| {
                let mut s = sample.clone();
                s.sampled_at_unix_ns = past_base + i as u64 * 50_000_000;
                s
            })
            .collect();
        if let Some(last) = samples.last() {
            let mut future = last.clone();
            future.sampled_at_unix_ns = WINDOW_BEGIN_NS; // far future ⇒ ≥ any runtime .sweep-end mtime.
            stamped.push(future);
        }
        self.write_raw(&stamped)
    }
    /// The same, but timestamping the samples from `base_ns` (no future after-bracket copy) — so a test can
    /// make them PAST-DATED relative to the live `.sweep-end` mtime (F5: the END verify then has NO sample ≥
    /// end and must fail closed).
    fn write_facts_at(&self, base_ns: u64, samples: &[HostFacts]) -> PathBuf {
        let stamped: Vec<HostFacts> = samples
            .iter()
            .enumerate()
            .map(|(i, sample)| {
                let mut s = sample.clone();
                s.sampled_at_unix_ns = base_ns + i as u64 * 50_000_000;
                s
            })
            .collect();
        self.write_raw(&stamped)
    }
    /// Write pre-stamped samples verbatim (each already carries its own `sampled_at_unix_ns`).
    fn write_raw(&self, samples: &[HostFacts]) -> PathBuf {
        let path = self.root.join("facts.jsonl");
        let text: String = samples
            .iter()
            .map(|s| format!("{}\n", serde_json::to_string(s).expect("a HostFacts must serialize")))
            .collect();
        std::fs::write(&path, text).expect("write the facts file");
        path
    }
    /// The rendezvous facts-file path (`write_raw` writes here) — for a test that STREAMS a >memory-cap file
    /// into it directly rather than building a `Vec` in the test process (task #59).
    #[cfg_attr(not(target_os = "linux"), allow(dead_code))]
    fn facts_path(&self) -> PathBuf {
        self.root.join("facts.jsonl")
    }
    /// Where `floor --mark-window <marks>` would stamp `.sweep-begin` for this cell.
    fn begin_mark(&self, cell: &str) -> PathBuf {
        window_mark_path(&self.marks(), cell, WindowMark::Begin)
    }
}

/// Run `floor --probe framed` with the given extra args. Returns (exit-success, combined stdout+stderr,
/// elapsed). Serialized behind the cross-binary floor lock (DEBT-3).
fn run_floor(fixture: &AwaitFixture, cell: &str, extra: &[&str]) -> (bool, String, Duration) {
    let _serial = common::floor_serial();
    let out = fixture.out();
    let marks = fixture.marks();
    let mut command = Command::new(env!("CARGO_BIN_EXE_floor"));
    command.args([
        "--probe",
        "framed",
        "--out",
        &out.to_string_lossy(),
        "--n",
        SCAFFOLD_N,
        "--rates",
        SCAFFOLD_RATE,
        "--mark-window",
        &marks.to_string_lossy(),
        "--env-note",
        cell,
        "--run",
        cell,
    ]);
    command.args(extra);
    let started = Instant::now();
    let output = command.output().expect("floor binary must be invocable");
    let elapsed = started.elapsed();
    (
        output.status.success(),
        format!(
            "{}{}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        ),
        elapsed,
    )
}

/// CONTROL (B0): with NO `--await-observed`, `floor` stamps `.sweep-begin` and completes. This is the
/// positive control that makes the fail-closed test below meaningful — it proves the framed sweep works and
/// CAN stamp `.sweep-begin`, so B1's absence of the mark is caused by the await, not a broken sweep. The
/// CONTRAST (mark stamped here, NOT stamped in B1) is the negative test: the await is load-bearing — remove
/// it and the observable (begin stamped) changes.
#[test]
fn without_await_observed_floor_stamps_the_begin_mark_and_completes() {
    const CELL: &str = "runc-cpumax-framed-control";
    let fixture = AwaitFixture::new("control");
    let (ok, printed, _elapsed) = run_floor(&fixture, CELL, &[]);
    assert!(
        fixture.begin_mark(CELL).exists(),
        "with no --await-observed, floor must stamp <cell>.sweep-begin around the sweep as it always has (the \
         control for B1's absence-of-mark); printed: {printed}"
    );
    // Decoupled from sweep-sustain like the rendezvous proceed tests: this control has NO await, so its
    // observable is the stamped mark above; a `reason=Unsustainable` scaffolding clip is tolerated, any other
    // non-zero exit is not.
    assert!(
        ok || printed.contains(SWEEP_UNSUSTAINABLE),
        "a framed sweep with no rendezvous may exit non-zero ONLY for a `{SWEEP_UNSUSTAINABLE}` scaffolding \
         clip (orthogonal to the stamp under test); a panic or other error FAILS; printed: {printed}"
    );
}

/// PROVES (B1, FAIL-CLOSED): an `--await-observed` file that carries ONLY ineligible samples (all
/// `container_cgroup: lookup-failed` — the race that never resolves) makes `floor` BLOCK to its timeout and
/// REFUSE, and it NEVER stamps `.sweep-begin`.
///
/// ★ THE RATIO (the wrong impl this kills) ★
///  * An await that NEVER BLOCKS (a no-op that returns immediately) — or one that keys on "the file is
///    non-empty" — would stamp `.sweep-begin` and run the sweep. `begin_mark().exists()` would be TRUE ⇒ RED.
///  * An await that scans the file ONCE and refuses instantly (instead of POLLING for an eligible sample to
///    appear — the whole point, since the container resolves a few ms LATER) would return in ~0 ms. The
///    `elapsed >= timeout/2` lower bound catches that ⇒ RED. (Same shape as the socket-deadline lesson: the
///    wall clock proves the wait actually happened.)
///  * An await that IGNORES the timeout override and uses the ~60 s default would take ~60 s. The
///    `elapsed < 30 s` upper bound catches that ⇒ RED.
///
/// RED AT HEAD: `--await-observed` does not exist, so `floor` refuses the flag ("unexpected argument") — the
/// refusal does NOT name the rendezvous, and the run returns instantly, so both the named-refusal and the
/// lower-bound assertions fail. A bare `!ok` check would be green at HEAD for the wrong reason; the named
/// refusal + the positive control (B2) are what make this test have teeth.
#[test]
fn await_observed_fails_closed_and_does_not_stamp_begin_when_no_eligible_sample_ever_appears() {
    const CELL: &str = "runc-cpumax-framed-ineligible";
    let fixture = AwaitFixture::new("ineligible");
    // Two leading race samples and NOTHING that ever resolves — the container scope never becomes visible.
    let facts = fixture.write_facts(&[race_pre_container(CELL), race_pre_container(CELL)]);

    let (ok, printed, elapsed) = run_floor(
        &fixture,
        CELL,
        &[
            "--await-observed",
            &facts.to_string_lossy(),
            "--await-observed-timeout",
            AWAIT_TIMEOUT_SECS,
        ],
    );

    assert!(
        !ok,
        "an ineligible-only rendezvous file must make floor REFUSE (exit non-zero); printed: {printed}"
    );
    // ★ STRICT NEGATIVE (pairs with the proceed tests' `satisfied` assertion to catch a false-positive
    //   satisfied bug) ★ floor must emit the REFUSAL-SPECIFIC marker and must NOT print the satisfied line.
    //   (A bare `contains("rendezvous")` is too weak — the `awaiting-rendezvous` line always carries it.)
    assert!(
        printed.contains(RENDEZVOUS_TIMEOUT_REFUSAL),
        "the refusal must NAME the await timeout (`{RENDEZVOUS_TIMEOUT_REFUSAL}`) so an operator knows what \
         failed, and so this test is not satisfied by the HEAD `unexpected argument` refusal; printed: {printed}"
    );
    assert!(
        !printed.contains(RENDEZVOUS_SATISFIED_PREFIX),
        "floor must NOT print the satisfied line on an ineligible-only file — a satisfied print here would be \
         a false positive the proceed/fail-closed pairing exists to catch; printed: {printed}"
    );
    assert!(
        !fixture.begin_mark(CELL).exists(),
        "floor must FAIL CLOSED BEFORE stamping .sweep-begin — a begin mark written before an eligible \
         sample was observed is exactly the race this fix removes; printed: {printed}"
    );
    let timeout = Duration::from_secs(AWAIT_TIMEOUT_SECS.parse::<u64>().unwrap());
    assert!(
        elapsed >= timeout / 2,
        "floor returned in {elapsed:?}, faster than half the {timeout:?} await timeout: the await must POLL \
         for an eligible sample to appear, not scan once and refuse — the container resolves a few ms after \
         the pod slice, and a scan-once await would refuse every real cell; printed: {printed}"
    );
    assert!(
        elapsed < Duration::from_secs(30),
        "floor took {elapsed:?} — far beyond the {timeout:?} override: --await-observed-timeout was ignored \
         and the ~60 s production default was used, so the override seam is not wired; printed: {printed}"
    );
}

/// PROVES (B2, PROCEEDS on the runc race shape): a file whose LEADING samples are the ineligible race
/// (`container_cgroup: lookup-failed`) and whose LATER samples are eligible (`container_cgroup: present`) —
/// the EXACT real race shape — makes `floor` proceed PAST the await: it stamps `.sweep-begin`, prints the
/// `observed-rendezvous satisfied after N ms` line, and completes the sweep.
///
/// ★ THE RATIO ★ A SILENT no-op await proceeds but prints NOTHING ⇒ the satisfied-line assertion is RED
/// (RC8: a silent wait is the probe's silence, and the smoke grep would pass against a floor that never
/// waited). An await that requires the container to be literally PRESENT would still accept this runc shape,
/// so B3 (gVisor AbsentByConstruction) is the companion that forbids that shortcut.
///
/// NEGATIVE MUTATION: B1 is this fixture MINUS its eligible sample (ineligible-only) and it fail-closes, and
/// test #1 asserts an ineligible SELECTED before-bracket directly — so the eligible bracket here is
/// load-bearing, not a vacuous pass (this is the mutation-proof for the two-sided straddle adjustment).
#[test]
fn await_observed_proceeds_and_stamps_begin_on_the_runc_race_shape() {
    const CELL: &str = "runc-cpumax-framed-race";
    let fixture = AwaitFixture::new("runc-race");
    let facts = fixture.write_facts(&[
        race_pre_container(CELL),
        race_pre_container(CELL),
        eligible_runc(CELL),
        eligible_runc(CELL),
    ]);
    assert_proceeds(
        &fixture,
        CELL,
        &facts,
        "the leading lookup-failed then container-present runc shape",
    );
}

/// PROVES (B3, PROCEEDS on the gVisor shape): a file whose eligible samples carry
/// `container_cgroup: absent-by-construction` under a runsc-derived sandbox makes `floor` proceed — mirroring
/// case (iii) end to end through the real binary.
///
/// ★ THE RATIO ★ An await that naively required `container_cgroup` to be `Present` would REJECT every gVisor
/// cell (its container has no cgroup by construction, M9) and time out — the M18-in-mirror trap. This test
/// forbids that shortcut: the gVisor eligible shape must proceed exactly as the runc one does.
///
/// NEGATIVE MUTATION: as with B2, B1 (ineligible-only) is this fixture minus its eligible bracket and
/// fail-closes; test #1 pins the ineligible-selected-bracket case — the eligible bracket is load-bearing.
#[test]
fn await_observed_proceeds_on_the_gvisor_absent_by_construction_shape() {
    const CELL: &str = "gvisor-cpumax-framed-race";
    let fixture = AwaitFixture::new("gvisor-race");
    let facts = fixture.write_facts(&[race_pre_container(CELL), eligible_gvisor(CELL), eligible_gvisor(CELL)]);
    assert_proceeds(
        &fixture,
        CELL,
        &facts,
        "the gVisor absent-by-construction eligible shape",
    );
}

/// The fail-closed rendezvous refusal marker `floor` prints when an await/verify times out — a PROCEED test
/// must NOT see it, a fail-closed test MUST. Refusal-specific by construction: this exact phrase is in the
/// phase-1 existence-await refusal, the phase-2 begin-verify refusal, AND the end-verify refusal, but NOT in
/// the `awaiting-rendezvous …(timeout …)` line or the `observed-rendezvous satisfied` line — so it cannot be
/// matched by a false-positive satisfied/awaiting print (unlike a bare `"rendezvous"`, which those lines carry).
const RENDEZVOUS_TIMEOUT_REFUSAL: &str = "within the --await-observed timeout";
/// The scaffolding sweep's ONLY tolerated non-zero-exit cause: the framed sweep clipped its offered rate under
/// concurrent CPU contention (`harness.rs` prints `RUN INVALID … reason=Unsustainable …`). The sweep is
/// INFRASTRUCTURE — it exists only to produce a begin/end window, not to sustain a rate — so this outcome is
/// orthogonal to the await/verify BEHAVIOUR under test (DEBT-3/DEBT-13). Any OTHER non-zero exit (a panic, a
/// wrong-reason error) is NOT tolerated.
const SWEEP_UNSUSTAINABLE: &str = "reason=Unsustainable";

/// Assert `floor` PROCEEDED past the await — decoupled from the scaffolding sweep's rate-sustain (the
/// team-lead-authorised fix for the sustain-coupling flake class). The true observable of "proceeded" is the
/// `observed-rendezvous satisfied` line, printed BEFORE the sweep: (1) it is present, (2) NO fail-closed
/// rendezvous refusal appears (a begin/end verify timed out), and (3) any non-zero exit is SPECIFICALLY the
/// orthogonal `Unsustainable` sweep clip — a panic or any other error still FAILS. Asserting `ok` (floor's
/// exit code) instead coupled the rendezvous claim to whether the framed sweep sustained its rate under
/// contention, which is not what these tests prove and was itself the latent flake.
fn assert_rendezvous_proceeded(ok: bool, printed: &str) {
    assert!(
        printed.contains(RENDEZVOUS_SATISFIED_PREFIX),
        "the begin rendezvous must be SATISFIED — floor proceeded past the await (the satisfied line, printed \
         BEFORE the scaffolding sweep, is the true observable of proceeding); printed: {printed}"
    );
    assert!(
        !printed.contains(RENDEZVOUS_TIMEOUT_REFUSAL),
        "floor must NOT fail-closed on the await (no begin/end rendezvous-timeout refusal); printed: {printed}"
    );
    assert!(
        ok || printed.contains(SWEEP_UNSUSTAINABLE),
        "floor may exit non-zero ONLY for a `{SWEEP_UNSUSTAINABLE}` scaffolding sweep (orthogonal to the await \
         under test — DEBT-3/13 contention, not a rendezvous defect); a panic or any OTHER non-zero exit \
         FAILS here; printed: {printed}"
    );
}

/// Drive `floor` at a facts file whose later samples ARE eligible and assert it proceeds past the await: the
/// rendezvous satisfied + `.sweep-begin` stamped, decoupled from the scaffolding sweep's sustain.
fn assert_proceeds(fixture: &AwaitFixture, cell: &str, facts: &Path, shape: &str) {
    let (ok, printed, _elapsed) = run_floor(
        fixture,
        cell,
        &[
            "--await-observed",
            &facts.to_string_lossy(),
            "--await-observed-timeout",
            "30",
        ],
    );
    assert_rendezvous_proceeded(ok, &printed);
    assert!(
        fixture.begin_mark(cell).exists(),
        "floor must stamp .sweep-begin once an eligible sample is observed on {shape}; printed: {printed}"
    );
}

// ─── (C) THE RENDEZVOUS-SATISFIED LINE IS A STABLE, GREPPABLE CONTRACT FOR THE SMOKE ───────────────────

/// The stable prefix every rendezvous-satisfied transcript line begins with. The smoke's gated verdict will
/// grep every cell's floor log for it, so it is a CONTRACT: the string is pinned HERE and must not drift.
const RENDEZVOUS_SATISFIED_PREFIX: &str = "observed-rendezvous satisfied after";

/// PROVES the satisfied line has the exact greppable shape the smoke depends on:
/// `observed-rendezvous satisfied after <N> ms`, where `<N>` is a real elapsed count (RC8: a hardcoded
/// string with no number would be a wait that never measured anything). Pins the string contract only — the
/// smoke's deploy-side verdict is not this test's business.
///
/// NEGATIVE MUTATION: this fixture also straddles the window; B1 (ineligible-only) is its no-eligible-bracket
/// mutation and fail-closes, and test #1 pins the ineligible-selected-bracket case.
#[test]
fn the_rendezvous_satisfied_line_has_a_stable_greppable_contract() {
    const CELL: &str = "runc-cpumax-framed-contract";
    let fixture = AwaitFixture::new("contract");
    let facts = fixture.write_facts(&[race_pre_container(CELL), eligible_runc(CELL), eligible_runc(CELL)]);
    let (ok, printed, _elapsed) = run_floor(
        &fixture,
        CELL,
        &[
            "--await-observed",
            &facts.to_string_lossy(),
            "--await-observed-timeout",
            "30",
        ],
    );
    assert_rendezvous_proceeded(ok, &printed);
    let line = printed
        .lines()
        .find(|l| l.contains(RENDEZVOUS_SATISFIED_PREFIX))
        .unwrap_or_else(|| panic!("no `{RENDEZVOUS_SATISFIED_PREFIX}` line; printed: {printed}"));
    // `… satisfied after <digits> ms` — the number and the `ms` unit must be present, so the smoke can grep
    // the prefix AND a human can read a real duration (not a hardcoded placeholder).
    let tail = line
        .split_once(RENDEZVOUS_SATISFIED_PREFIX)
        .map(|(_, tail)| tail.trim())
        .unwrap_or_default();
    let digits: String = tail.chars().take_while(|c| c.is_ascii_digit()).collect();
    assert!(
        !digits.is_empty() && tail.contains("ms"),
        "the satisfied line must read `{RENDEZVOUS_SATISFIED_PREFIX} <N> ms` with a real elapsed count; got \
         line: {line:?}"
    );
}

// ─── (D) THE LIVE-APPEND TEST — the production timing path, race-free via the awaiting-rendezvous seam ──

/// The stable prefix `floor` prints to STDOUT the moment it BEGINS polling the rendezvous file (before its
/// first poll returns). Two jobs: it is the smoke's "floor entered the wait" observable (RC8), and it is the
/// synchronization point that makes the live-append test below deterministic with NO fixed sleep — we do not
/// append the eligible sample until `floor` has PROVABLY begun polling.
///
/// It MUST go to STDOUT via `println!` (Rust's stdout is line-buffered, so the newline flushes it to a piped
/// reader immediately — a manually block-buffered writer would strand it and break both the smoke and this
/// test). Pinned here like [`RENDEZVOUS_SATISFIED_PREFIX`], so `floor` and the smoke cannot drift.
const AWAITING_RENDEZVOUS_PREFIX: &str = "awaiting-rendezvous";

/// A `floor --probe framed --await-observed <facts>` spawned with piped I/O, blocked at the moment it PROVES
/// it is polling (it printed `awaiting-rendezvous`) — the race-free point at which the caller appends to the
/// facts file. [`finish`](FloorRun::finish) drains the rest and reaps it.
struct FloorRun {
    child: std::process::Child,
    reader: std::io::BufReader<std::process::ChildStdout>,
    stderr_handle: std::thread::JoinHandle<String>,
    stdout_seen: String,
    /// Whether the `awaiting-rendezvous` line was seen before EOF (false ⇒ floor exited without polling).
    saw_awaiting: bool,
    /// Held across the whole spawn→append→finish sequence (DEBT-3, reentrant-safe).
    _serial: common::FloorGuard,
}

impl FloorRun {
    /// Drain the rest of stdout (satisfied line + SUMMARY) and reap floor; return (success, combined output).
    fn finish(mut self) -> (bool, String) {
        let rest = std::io::read_to_string(self.reader).unwrap_or_default();
        let status = self.child.wait().expect("floor must exit");
        let stderr_text = self.stderr_handle.join().unwrap_or_default();
        (status.success(), format!("{}{rest}{stderr_text}", self.stdout_seen))
    }
}

/// Spawn floor against `facts` and block until it prints `awaiting-rendezvous` (proving it is polling), so the
/// caller can append race-free — NO sleep, the ordering is enforced by the seam. Drains stderr on a thread so
/// a full pipe cannot deadlock the stdout read; on EOF-before-awaiting, `saw_awaiting` is false.
fn spawn_floor_awaiting(fixture: &AwaitFixture, cell: &str, facts: &Path, timeout: &str) -> FloorRun {
    use std::io::BufRead;
    use std::process::Stdio;
    let _serial = common::floor_serial();
    let mut child = Command::new(env!("CARGO_BIN_EXE_floor"))
        .args([
            "--probe",
            "framed",
            "--out",
            &fixture.out().to_string_lossy(),
            "--n",
            SCAFFOLD_N,
            "--rates",
            SCAFFOLD_RATE,
            "--mark-window",
            &fixture.marks().to_string_lossy(),
            "--env-note",
            cell,
            "--run",
            cell,
            "--await-observed",
            &facts.to_string_lossy(),
            "--await-observed-timeout",
            timeout,
        ])
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("floor binary must be invocable");
    let mut stderr = child.stderr.take().expect("piped stderr");
    let stderr_handle = std::thread::spawn(move || {
        let mut buf = String::new();
        let _ = std::io::Read::read_to_string(&mut stderr, &mut buf);
        buf
    });
    let mut reader = std::io::BufReader::new(child.stdout.take().expect("piped stdout"));
    let mut stdout_seen = String::new();
    let mut saw_awaiting = false;
    loop {
        let mut line = String::new();
        match reader.read_line(&mut line) {
            Ok(0) => break, // EOF — floor exited without ever announcing the wait
            Ok(_) => {
                stdout_seen.push_str(&line);
                if line.contains(AWAITING_RENDEZVOUS_PREFIX) {
                    saw_awaiting = true;
                    break;
                }
            }
            Err(_) => break,
        }
    }
    FloorRun {
        child,
        reader,
        stderr_handle,
        stdout_seen,
        saw_awaiting,
        _serial,
    }
}

/// `sample` re-stamped to `ts` (a stamped fixture sample).
fn at(mut sample: HostFacts, ts: u64) -> HostFacts {
    sample.sampled_at_unix_ns = ts;
    sample
}

/// Append `samples` (each carrying its own `sampled_at`) to a rendezvous file the collector is "growing".
fn append_samples(facts: &Path, samples: &[HostFacts]) {
    use std::io::Write;
    let mut file = std::fs::OpenOptions::new()
        .append(true)
        .open(facts)
        .expect("open the rendezvous file for append");
    for s in samples {
        writeln!(
            file,
            "{}",
            serde_json::to_string(s).expect("a HostFacts must serialize")
        )
        .expect("append a sample");
    }
    file.flush().expect("flush the appended samples");
}

/// Parse a rendezvous file back into samples (for a postcondition that re-runs the gate's selection offline).
fn read_facts(facts: &Path) -> Vec<HostFacts> {
    std::fs::read_to_string(facts)
        .expect("read the facts file")
        .lines()
        .filter_map(|l| serde_json::from_str::<HostFacts>(l.trim()).ok())
        .collect()
}

/// ★ #1 CORE PIN (the exact re-smoke failure, pinned offline) ★ PROVES the gate's before-bracket SELECTION
/// rejects an eligible sample whose `sampled_at` lands just AFTER the `.sweep-begin` mtime — the cross-clock
/// race: the collector's `CLOCK_REALTIME` sample can be µs–ms ahead of the mark's coarse filesystem mtime.
///
/// ★ THE RATIO (fails on the OLD design) ★ The OLD begin-await checked `is_bracket_eligible` over ANY sample,
/// so it ACCEPTS this file (the eligible sample EXISTS) and floor opens a window the gate then REFUSES,
/// because the gate's pre-bracket — the LAST sample ≤ begin — is the PREVIOUS, ineligible one. The fix (and
/// this test) SELECT that bracket first via the shared `select_before` — the SLICE adapter of the ONE tie-break
/// `before_bracket_wins` that `floor`'s STREAMING verify (`fold_series`→`fold_before_bracket`→`is_bracket_eligible`,
/// so it never materializes the ~297 MiB `${key}.jsonl`) and the gate both bracket with. `select_before` and
/// `fold_before_bracket` are SIBLING ADAPTERS over that one predicate ⇒ byte-identical selection, so an eligible
/// sample after the mark cannot satisfy either. Calling the shared selector (not a hand-inlined `max_by_key`) is
/// what binds the gate's precondition rather than my own arithmetic.
#[test]
fn the_before_bracket_selection_rejects_an_eligible_sample_that_lands_after_the_begin_mark() {
    const CELL: &str = "core-pin";
    let m1: u64 = 1_800_000_000_000_000_000; // a fixed .sweep-begin mtime (ns since epoch)
    let series = [
        at(race_pre_container(CELL), m1 - 10_000_000), // 10 ms BEFORE the mark — ineligible
        at(eligible_runc(CELL), m1 + 1_000_000),       // 1 ms AFTER the mark — the race, eligible
    ];
    let selected = select_before(&series, m1).expect("a sample at or before the mark exists (the ineligible one)");
    assert_eq!(
        selected.sampled_at_unix_ns,
        m1 - 10_000_000,
        "the before-bracket must be the LAST sample ≤ begin — the INELIGIBLE one — NOT the eligible sample \
         that landed 1 ms after the mark's coarse mtime"
    );
    assert!(
        !is_bracket_eligible(selected),
        "ONE verification pass must return NOT-SATISFIED: the gate's pre-window bracket (last ≤ begin) is the \
         ineligible sample, even though an eligible sample EXISTS just after the mark — this is exactly the \
         re-smoke cell that PUBLISHED pre-rendezvous under the old existence-await"
    );
}

/// ★ #4 END-SIDE ALIGNMENT ★ PROVES the gate's after-bracket SELECTION (FIRST sample ≥ end, via the shared
/// [`select_after`]) picks the ineligible first-post-end sample, NOT a later eligible one — so the END verify
/// must BLOCK, closing the one asymmetry with the gate (which brackets the FIRST ≥ end via `min_by_key`).
///
/// ★ THE RATIO ★ An end-await that accepts ANY eligible sample ≥ end would find the LATER eligible one and
/// proceed — but the gate's after-bracket is the FIRST ≥ end (the ineligible one), so the gate would REFUSE.
/// Selecting first-then-checking (the shared `select_after` + eligibility) is what keeps floor and the gate
/// on ONE shape.
#[test]
fn the_after_bracket_selection_is_the_first_sample_at_or_after_end_not_a_later_eligible_one() {
    const CELL: &str = "end-align";
    let end_ns: u64 = 1_800_000_000_000_000_000;
    let series = [
        at(race_pre_container(CELL), end_ns + 1_000_000), // FIRST ≥ end — ineligible
        at(eligible_runc(CELL), end_ns + 500_000_000),    // later, eligible
    ];
    let selected = select_after(&series, end_ns).expect("a sample at or after end exists");
    assert_eq!(
        selected.sampled_at_unix_ns,
        end_ns + 1_000_000,
        "the after-bracket must be the FIRST sample ≥ end — the ineligible one — NOT the later eligible sample"
    );
    assert!(
        !is_bracket_eligible(selected),
        "the END verify must BLOCK: the gate's after-bracket (first ≥ end) is ineligible, so accepting a \
         LATER eligible sample would open a window the gate then refuses on the post-bracket"
    );
}

/// ★ #2 CONVERGENCE + POSTCONDITION ★ PROVES the verify-and-re-stamp loop, driven through the REAL floor,
/// CONVERGES when the collector appends a settled bracket mid-wait, AND that when floor proceeds the file is
/// left in a state the GATE will accept — the postcondition IS the gate's precondition.
///
/// Race-free: floor starts on an ineligible-only file (begin verify cannot pass), we wait for
/// `awaiting-rendezvous`, then append a before-bracket sample ≤ begin AND an after-bracket sample ≥ end.
/// POSTCONDITION: the SHARED `select_before` over the FINAL file at the FINAL begin mtime returns an eligible
/// sample — exactly what the gate will select and admit, so the smoke publishes.
#[test]
fn verify_rendezvous_converges_on_a_mid_wait_settled_bracket_and_leaves_a_gate_acceptable_file() {
    const CELL: &str = "converge";
    let fixture = AwaitFixture::new("converge");
    let base = now_ns();
    // Ineligible-only at startup (past-dated, so once we append a valid before-bracket the LAST ≤ begin is it).
    let facts = fixture.write_raw(&[
        at(race_pre_container(CELL), base - 20_000_000_000),
        at(race_pre_container(CELL), base - 19_000_000_000),
    ]);

    let run = spawn_floor_awaiting(&fixture, CELL, &facts, "30");
    assert!(
        run.saw_awaiting,
        "floor must announce the wait; stdout: {}",
        run.stdout_seen
    );

    // The collector's settled bracket arriving mid-wait: an eligible before-bracket ≤ begin (a moment in the
    // past, so it is ≤ the begin mtime floor re-stamps to now) and an eligible after-bracket ≥ end.
    append_samples(
        &facts,
        &[
            at(eligible_runc(CELL), now_ns() - 1_000_000_000),
            at(eligible_runc(CELL), WINDOW_BEGIN_NS),
        ],
    );

    let (ok, printed) = run.finish();
    assert_rendezvous_proceeded(ok, &printed);

    // ★ THE POSTCONDITION = THE GATE'S PRECONDITION ★ the gate's before-bracket over the FINAL file at the
    // FINAL begin mtime is eligible — so l3c-verify will select an eligible pre-bracket and publish.
    let final_begin =
        window_mark_unix_ns(&fixture.marks(), CELL, WindowMark::Begin).expect("floor stamped .sweep-begin");
    let final_samples = read_facts(&facts);
    let selected =
        select_before(&final_samples, final_begin).expect("the gate's before-bracket must exist over the final file");
    assert!(
        is_bracket_eligible(selected),
        "POSTCONDITION FAILED: the gate's before-bracket (last ≤ the final begin mtime {final_begin}) over the \
         file floor left behind is INELIGIBLE — floor proceeded on a window the gate will refuse. The loop's \
         exit condition must BE the gate's precondition; printed: {printed}"
    );
}

/// ★ #3 EXISTENCE IS NOT SUFFICIENCY (end-to-end, through the real floor) ★ An eligible sample that EXISTS but
/// sits at an extreme forward skew (a FIXED far-future instant, `WINDOW_BEGIN_NS` ≈ 2033) does NOT let floor
/// proceed: it is never ≤ any begin mtime floor stamps, so floor re-stamps and BLOCKS to a short timeout,
/// failing closed. Then a settled before-bracket appended mid-wait makes it converge.
///
/// ★ THE RATIO (fails on the OLD design) ★ The OLD existence-await sees the skewed eligible sample EXISTS and
/// proceeds immediately (exit 0). The fix SELECTS the before-bracket (last ≤ begin), which the skewed sample
/// never is, so floor blocks. The re-stamp `restamps=N` in the eventual satisfied transcript is the race being
/// caught and absorbed (RC8).
///
/// ★ WHY AN ABSOLUTE FAR-FUTURE INSTANT, NOT `now+5s` (DEBT-13-adjacent, root-caused under load) ★ `floor`'s
/// begin mtime is stamped when `floor` actually starts — which, under the concurrent suite, is delayed
/// SECONDS past this fixture's write by the cross-binary `floor_serial` queue. A `now+5s` skew captured at
/// fixture-write time is then eroded by that queue wait: `floor`'s begin RE-STAMPS toward wall-clock now
/// across the 3 s timeout, and once `queue_wait + timeout ≥ 5 s` it catches the skewed sample and floor
/// PROCEEDS — a 3/6-under-load flake (this test alone is 6/6; only the suite's contention triggers it). An
/// ABSOLUTE instant years ahead cannot be caught by any realistic delay, so the block is truly deterministic.
#[test]
fn an_eligible_sample_at_extreme_forward_skew_blocks_then_converges_on_a_settled_bracket() {
    const CELL: &str = "skew";

    // ── PHASE A (deterministic): a file whose ONLY eligible sample is a fixed far-future instant. EXISTS, but
    //    never ≤ begin ⇒ floor FAILS CLOSED. The old existence-await would proceed (exit 0) here.
    let fixture_a = AwaitFixture::new("skew-blocks");
    let facts_a = fixture_a.write_raw(&[at(eligible_runc(CELL), WINDOW_BEGIN_NS)]);
    let (ok_a, printed_a, elapsed_a) = run_floor(
        &fixture_a,
        CELL,
        &[
            "--await-observed",
            &facts_a.to_string_lossy(),
            "--await-observed-timeout",
            AWAIT_TIMEOUT_SECS,
        ],
    );
    assert!(
        !ok_a,
        "a far-future eligible sample EXISTS but is never the before-bracket (never ≤ begin) — floor must \
         FAIL CLOSED, not proceed on mere existence; printed: {printed_a}"
    );
    // STRICT NEGATIVE: floor must NOT print the satisfied line AND must emit the refusal-specific marker
    // (it re-stamps and blocks because the skewed sample is never the before-bracket). Was a weak `A || B`.
    assert!(
        !printed_a.contains(RENDEZVOUS_SATISFIED_PREFIX),
        "floor must NOT print the satisfied line on the forward-skewed sample; printed: {printed_a}"
    );
    assert!(
        printed_a.contains(RENDEZVOUS_TIMEOUT_REFUSAL),
        "floor must emit the await-timeout refusal (`{RENDEZVOUS_TIMEOUT_REFUSAL}`); printed: {printed_a}"
    );
    let timeout = Duration::from_secs(AWAIT_TIMEOUT_SECS.parse::<u64>().unwrap());
    assert!(
        elapsed_a >= timeout / 2,
        "floor must BLOCK (re-stamp) on the skewed sample, not scan once and proceed; took {elapsed_a:?}"
    );

    // ── PHASE B (convergence): the same far-future skew, but a settled before-bracket appended mid-wait makes
    //    floor proceed — and the satisfied transcript carries `restamps=` (RC8: the race caught + absorbed).
    let fixture_b = AwaitFixture::new("skew-converges");
    let facts_b = fixture_b.write_raw(&[at(eligible_runc(CELL), WINDOW_BEGIN_NS)]);
    let run = spawn_floor_awaiting(&fixture_b, CELL, &facts_b, "30");
    assert!(
        run.saw_awaiting,
        "floor must announce the wait; stdout: {}",
        run.stdout_seen
    );
    append_samples(
        &facts_b,
        &[
            at(eligible_runc(CELL), now_ns() - 1_000_000_000),
            at(eligible_runc(CELL), WINDOW_BEGIN_NS),
        ],
    );
    let (ok_b, printed_b) = run.finish();
    assert_rendezvous_proceeded(ok_b, &printed_b);
    assert!(
        printed_b.contains("restamps="),
        "the satisfied transcript must carry `restamps=` (RC8: the re-stamp count makes the race visible in \
         every log); printed: {printed_b}"
    );
}

// ─── (E) THE SYMMETRIC END AWAIT — the `>= end_ns` ordering conjunct must DECIDE (F5) ──────────────────

/// PROVES the END await's `sampled_at >= end_ns` conjunct is REAL, not vacuous: with eligible samples that
/// are all PAST-DATED relative to the live `.sweep-end` mtime, `floor` passes the BEGIN await (those samples
/// ARE eligible, and BEGIN has no timestamp clause) but the END await BLOCKS to its timeout and FAILS CLOSED,
/// because no sample is dated at-or-after the window closed — so no POST-window bracket can ever exist.
///
/// ★ THE RATIO (the wrong impl this kills) ★ WITH the `>= end_ns` conjunct, no past-dated sample can satisfy
/// the END await ⇒ fail-closed. DROP the conjunct (a mutant that awaits merely `is_bracket_eligible`) and a
/// past-dated eligible sample satisfies it ⇒ `floor` proceeds and exits ⇒ the collector may never emit a
/// post-`end_ns` sample before teardown ⇒ the gate has no POST bracket ⇒ the post-window race reopens. Every
/// other test in this file uses `sampled_at = WINDOW_BEGIN_NS` (~2033), which is `>= end_ns(now)` for free, so
/// the conjunct never decides there — this is the one test that makes it decide.
///
/// Deterministic with no sleep: [`PAST_DATED_NS`] (~2001) is unconditionally less than any wall clock the
/// test runs at, so no sample can ever race across `end_ns`.
#[test]
fn end_await_fails_closed_when_no_sample_is_dated_at_or_after_the_sweep_end_mark() {
    const CELL: &str = "runc-cpumax-framed-past-dated";
    let fixture = AwaitFixture::new("past-dated-end");
    // Eligible samples, but PAST-dated — safely before the live `.sweep-end` mtime that `floor` stamps at the
    // host clock's NOW. They satisfy the BEGIN await; NONE satisfies the END await's `sampled_at >= end_ns`.
    let facts = fixture.write_facts_at(PAST_DATED_NS, &[eligible_runc(CELL), eligible_runc(CELL)]);

    let (ok, printed, elapsed) = run_floor(
        &fixture,
        CELL,
        &[
            "--await-observed",
            &facts.to_string_lossy(),
            "--await-observed-timeout",
            AWAIT_TIMEOUT_SECS,
        ],
    );

    assert!(
        !ok,
        "with no sample dated at-or-after `.sweep-end`, the END await must FAIL CLOSED (exit non-zero); \
         printed: {printed}"
    );
    // BEGIN passed: the past-dated samples ARE eligible and BEGIN has no timestamp clause, so `.sweep-begin`
    // IS stamped. That is what proves the refusal below is the END await (the `>= end_ns` conjunct), not the
    // BEGIN await — the two failure sites are distinguished by which mark exists.
    assert!(
        fixture.begin_mark(CELL).exists(),
        "the BEGIN await must have PASSED (past-dated samples are eligible; BEGIN has no timestamp clause), so \
         `.sweep-begin` is stamped and the refusal is unambiguously the END await; printed: {printed}"
    );
    // REFUSAL-SPECIFIC marker, NOT a bare `contains("rendezvous")`: the BEGIN satisfied line (present here,
    // since begin passed) ALSO carries "rendezvous", so the weak check could pass without a real END refusal.
    // The timeout marker appears only in a refusal, so this proves the END actually failed closed.
    assert!(
        printed.contains(RENDEZVOUS_TIMEOUT_REFUSAL),
        "the END-await refusal must NAME the await timeout (`{RENDEZVOUS_TIMEOUT_REFUSAL}`) (and not be the HEAD `unexpected \
         argument`); printed: {printed}"
    );
    let timeout = Duration::from_secs(AWAIT_TIMEOUT_SECS.parse::<u64>().unwrap());
    assert!(
        elapsed >= timeout / 2,
        "floor returned in {elapsed:?}, faster than half the {timeout:?} timeout: the END await must BLOCK \
         (poll for a post-`end_ns` eligible sample), not scan once and refuse; printed: {printed}"
    );
    assert!(
        elapsed < Duration::from_secs(30),
        "floor took {elapsed:?} — far beyond the {timeout:?} override: the END await ignored \
         --await-observed-timeout and used the production default; printed: {printed}"
    );
}

// ─── (F) THE INSTRUMENT-ROLE LOCKSTEP — claim 7 is PER-ROLE (F1) ───────────────────────────────────────

/// One curated INSTRUMENT (peer) sample and whether the gate's INSTRUMENT bracket accepts it.
struct InstrCase {
    name: &'static str,
    sample: HostFacts,
    /// Whether the sample is usable as an INSTRUMENT bracket — i.e. `pod_cgroup` is Present, the ONLY
    /// per-sample requirement `check_instrument_facts`'s `bracket()` imposes.
    instrument_eligible: bool,
}

/// The curated INSTRUMENT samples. The instrument bracket needs ONLY `pod_cgroup` Present — deliberately
/// including samples that are SUBJECT-ineligible (container/restart/sandbox unresolved) but instrument-
/// eligible, because that DIVERGENCE is the whole point of a second predicate (FIND-1-1: applying subject
/// eligibility to the peer file over-constrains it).
fn instrument_cases() -> Vec<InstrCase> {
    let mut v = Vec::new();

    // pod_cgroup Present + everything else eligible ⇒ instrument-eligible.
    v.push(InstrCase {
        name: "pod_present_fully_eligible",
        sample: eligible_runc("instr-peer"),
        instrument_eligible: true,
    });
    v.push(InstrCase {
        name: "pod_present_gvisor",
        sample: eligible_gvisor("instr-peer"),
        instrument_eligible: true,
    });

    // ★ THE DIVERGENCE ★ subject-INELIGIBLE (container lookup-failed), but pod_cgroup Present ⇒ instrument-ELIGIBLE.
    let mut s = eligible_runc("instr-peer");
    s.container_cgroup = Fact::LookupFailed {
        detail: "no container scope for the peer yet".to_string(),
    };
    v.push(InstrCase {
        name: "subject_ineligible_container_lookup_failed",
        sample: s,
        instrument_eligible: true,
    });

    // The real peer RACE sample: sandbox unknown + restart/container lookup-failed, yet pod_cgroup Present.
    v.push(InstrCase {
        name: "peer_race_sample_pod_present",
        sample: race_pre_container("instr-peer"),
        instrument_eligible: true,
    });

    // pod_cgroup LookupFailed ⇒ instrument-INELIGIBLE (the bracket has no pod cgroup to window).
    let mut s = eligible_runc("instr-peer");
    s.pod_cgroup = Fact::LookupFailed {
        detail: "the pod slice was not found".to_string(),
    };
    v.push(InstrCase {
        name: "pod_lookup_failed",
        sample: s,
        instrument_eligible: false,
    });

    // pod_cgroup AbsentByConstruction ⇒ instrument-INELIGIBLE (not Present; a peer pod slice always exists).
    let mut s = eligible_runc("instr-peer");
    s.pod_cgroup = Fact::AbsentByConstruction {
        why: "absent".to_string(),
    };
    v.push(InstrCase {
        name: "pod_absent_by_construction",
        sample: s,
        instrument_eligible: false,
    });

    v
}

/// PROVES `is_instrument_bracket_eligible` is exactly "pod_cgroup Present" — mirroring the ONE per-sample
/// requirement the gate's `bracket()` imposes inside `check_instrument_facts`, and NOT the subject's five.
///
/// ANTI-FAKE: an implementer who reused the subject predicate for the peer fails every subject-ineligible-but-
/// pod-present case (the over-constraint FIND-1-1 found); a `-> true` stub fails both pod-missing cases.
#[test]
fn is_instrument_bracket_eligible_is_pod_cgroup_present_only() {
    for case in instrument_cases() {
        assert_eq!(
            is_instrument_bracket_eligible(&case.sample),
            case.instrument_eligible,
            "case {}: is_instrument_bracket_eligible disagreed with pod_cgroup-Present (expected {})",
            case.name,
            case.instrument_eligible
        );
    }
}

/// PROVES the instrument predicate is IN LOCKSTEP with the gate's INSTRUMENT-role bracket acceptance: for
/// every curated peer sample, `is_instrument_bracket_eligible(&s)` is TRUE **iff** the REAL `l3c-verify`
/// raises no `instrument-facts` bracket refusal when `s` is fed via `--instrument-facts`. Claim 7, per-role.
///
/// ★ THE RATIO ★ Same shape as the subject biconditional, but the ROLE is the peer: if the instrument
/// predicate diverged from `check_instrument_facts`, either the peer file is over-constrained (a valid
/// two-pod cell times out) or under-constrained (a peer with no pod slice is awaited-through and the gate
/// then refuses the cell). The delta is held at zero (same sample at both brackets), so the ONLY thing that
/// can refuse is the bracket itself — isolating per-sample instrument eligibility from the throttle check.
#[test]
fn is_instrument_bracket_eligible_agrees_with_the_real_gate_instrument_bracket_verdict() {
    for case in instrument_cases() {
        let (gate_accepts, printed) = gate_instrument_bracket_accepts(&case.sample);
        assert_eq!(
            is_instrument_bracket_eligible(&case.sample),
            gate_accepts,
            "case {}: the peer's instrument-eligibility predicate and the gate's INSTRUMENT bracket verdict \
             DISAGREE. is_instrument_bracket_eligible={}, gate_accepts={gate_accepts}. Gate said:\n{printed}",
            case.name,
            is_instrument_bracket_eligible(&case.sample),
        );
    }
}

/// PROVES the subject and instrument predicates DIVERGE exactly where the peer file was over-constrained: a
/// mid-race peer sample is SUBJECT-ineligible (its container/sandbox have not resolved) yet INSTRUMENT-
/// eligible (its pod slice is Present, which is all `check_instrument_facts` needs) — so the peer file MUST
/// be awaited with the weaker predicate, or a valid two-pod cell fail-closes on a good peer. And they AGREE
/// on the one axis they share: a sample with no pod slice is ineligible for BOTH roles.
///
/// ANTI-FAKE: if the two predicates were the same function (the FIND-1-1 bug), the first two assertions could
/// not both hold — this test is RED unless there really are two role-specific predicates.
#[test]
fn subject_and_instrument_predicates_diverge_where_the_peer_file_was_over_constrained() {
    let peer_mid_race = race_pre_container("instr-peer");
    assert!(
        !is_bracket_eligible(&peer_mid_race),
        "the mid-race peer sample is SUBJECT-ineligible (container lookup-failed, sandbox unknown, restart \
         lookup-failed) — the subject predicate is strict for the race the SUBJECT is subject to"
    );
    assert!(
        is_instrument_bracket_eligible(&peer_mid_race),
        "...but it is INSTRUMENT-eligible: `check_instrument_facts` brackets only on pod_cgroup Present, and \
         the peer is NOT subject to the container-cgroup race (its pod slice appears early). Applying the \
         subject predicate to the peer file over-constrains it and times out a valid two-pod cell"
    );

    // The one axis both roles share: no pod slice ⇒ ineligible for BOTH (the pod slice is the sole comparand).
    let mut no_pod = eligible_runc("instr-peer");
    no_pod.pod_cgroup = Fact::LookupFailed {
        detail: "the pod slice was not found".to_string(),
    };
    assert!(
        !is_bracket_eligible(&no_pod),
        "a sample with no pod slice is SUBJECT-ineligible"
    );
    assert!(
        !is_instrument_bracket_eligible(&no_pod),
        "a sample with no pod slice is INSTRUMENT-ineligible too — the pod cgroup is the one thing the \
         instrument bracket cannot do without"
    );
}

/// Run the REAL `l3c-verify` with a VALID subject series (so the gate reaches `check_instrument_facts`) and
/// `sample` placed at both INSTRUMENT brackets via `--instrument-facts`; return whether the gate raised the
/// `instrument-facts` bracket refusal, and its printed output.
fn gate_instrument_bracket_accepts(sample: &HostFacts) -> (bool, String) {
    let root = unique_scratch_root("l3c-await-instr", &sample.cell);
    let _ = std::fs::remove_dir_all(&root);
    let marks = root.join("marks");
    std::fs::create_dir_all(&marks).expect("marks dir");

    // A VALID SUBJECT series + window, so the gate reaches step (2b) `check_instrument_facts`. The subject is
    // a DIFFERENT pod from the peer — exactly as a two-pod cell is (subject cgroup quota'd, pacer generous).
    const SUBJECT_CELL: &str = "instr-subject";
    let subject = eligible_runc(SUBJECT_CELL);
    let subject_path = root.join("subject.jsonl");
    write_bracketing(&subject_path, &subject);
    stamp(&marks, SUBJECT_CELL, WindowMark::Begin, WINDOW_BEGIN_NS);
    stamp(&marks, SUBJECT_CELL, WindowMark::End, WINDOW_BEGIN_NS + WINDOW_LEN_NS);

    // The INSTRUMENT (peer) sample at both brackets — identical, so the windowed delta is ZERO and no
    // `instrument-throttled` refusal can fire. The ONLY thing left that can refuse is the bracket itself
    // (pod_cgroup Present), which is exactly the per-sample instrument eligibility under test.
    let instr_path = root.join("instrument.jsonl");
    write_bracketing(&instr_path, sample);

    let cell_fixture = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/l3c_cell_spin_throttled.json");
    let output = Command::new(env!("CARGO_BIN_EXE_l3c-verify"))
        .args([
            "--cell",
            &cell_fixture.to_string_lossy(),
            "--label-sandbox",
            "runc",
            "--label-cpu-limit",
            "max",
            "--label-idle",
            "backoff",
            "--label-expect-throttle",
            "open",
            "--expect-cell",
            SUBJECT_CELL,
            "--expect-pod-uid",
            &subject.pod_uid,
            "--host-facts",
            &subject_path.to_string_lossy(),
            "--window-marks",
            &marks.to_string_lossy(),
            "--instrument-facts",
            &instr_path.to_string_lossy(),
        ])
        .output()
        .expect("l3c-verify binary must be invocable");
    let printed = format!(
        "{}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    // The gate's INSTRUMENT bracket refusal — a peer series that could not be windowed (pod_cgroup missing).
    // `instrument-throttled` is a DELTA property (held at zero here), not per-sample bracket eligibility.
    let instrument_bracket_refused = printed.contains("REFUSE instrument-facts ");
    let _ = std::fs::remove_dir_all(&root);
    (!instrument_bracket_refused, printed)
}

/// Write `sample` at BOTH bracket timestamps of the fixed window to `path` (so the gate reads it as both the
/// `before` and the `after` bracket).
fn write_bracketing(path: &Path, sample: &HostFacts) {
    let mut before = sample.clone();
    before.sampled_at_unix_ns = WINDOW_BEGIN_NS - SLACK_NS;
    let mut after = sample.clone();
    after.sampled_at_unix_ns = WINDOW_BEGIN_NS + WINDOW_LEN_NS + SLACK_NS;
    let series = format!(
        "{}\n{}\n",
        serde_json::to_string(&before).expect("a HostFacts must serialize"),
        serde_json::to_string(&after).expect("a HostFacts must serialize"),
    );
    std::fs::write(path, series).expect("write the host-facts series");
}

// ─── (G) THE FLOOR-SIDE `--await-observed-instrument` PROOF — F1 through the real binary (rule 2) ───────

/// PROVES F1 through `floor` itself (not the gate): the PEER file is awaited with the WEAKER instrument
/// predicate, so a peer that is INSTRUMENT-eligible but SUBJECT-INELIGIBLE makes `floor` PROCEED under
/// `--await-observed-instrument` — while the SAME file under `--await-observed` (the subject predicate)
/// FAILS CLOSED. The two arms feed one identical peer file to the two flags and get opposite outcomes.
///
/// The peer sample is the real two-pod peer shape mid-race ([`race_pre_container`]): `pod_cgroup: Present`
/// (all `check_instrument_facts` brackets on) but `container_cgroup`/`restart_count`/`sandbox` unresolved —
/// SUBJECT-ineligible, INSTRUMENT-eligible. Because the peer runs `floor`/`tcp-echo` (unsandboxed, its pod
/// slice appears early), it is NOT subject to the container-cgroup race the subject predicate guards against.
///
/// ★ THE RATIO (what this kills, and the rule-2 gap it closes) ★
///  * If `floor` held the peer file to the SUBJECT predicate (the FIND-1-1 over-constraint), the first arm
///    would TIME OUT and a valid two-pod cell would fail-close on a good peer ⇒ RED here.
///  * `--await-observed-instrument` rides `run-matrix`'s `$peer_await` VARIABLE, so `shell_invocations.rs`
///    (the static flag scanner) cannot extract it — this test is the automated proof that the flag actually
///    PARSES against `floor`'s real parser and routes to the instrument predicate, the coverage the static
///    scanner cannot give a variable-borne flag.
///
/// NEGATIVE MUTATION: arm 3 (a pod-slice-missing peer under `--await-observed-instrument`) is arm 1 minus its
/// instrument-eligible bracket and fail-closes — so arm 1's eligible bracket is load-bearing, not vacuous
/// (the instrument-role analogue of the B1/B2 pairing, self-contained in this test).
#[test]
fn await_observed_instrument_proceeds_on_a_peer_the_subject_predicate_would_reject() {
    const CELL: &str = "runc-cpumax-framed-peer";

    // ARM 1 — the PEER file under `--await-observed-instrument`: the weaker predicate ⇒ PROCEED. Samples are
    // future-dated (via `write_facts`) so any symmetric END await is satisfied too.
    let peer = AwaitFixture::new("instrument-peer-proceeds");
    let peer_facts = peer.write_facts(&[race_pre_container(CELL), race_pre_container(CELL)]);
    let (ok, printed, _elapsed) = run_floor(
        &peer,
        CELL,
        &[
            "--await-observed-instrument",
            &peer_facts.to_string_lossy(),
            "--await-observed-timeout",
            "30",
        ],
    );
    // The peer is INSTRUMENT-eligible (pod_cgroup Present is all check_instrument_facts needs), and
    // --await-observed-instrument holds it to that weaker predicate ⇒ floor PROCEEDS. Decoupled from
    // sweep-sustain (the satisfied line is the observable of proceeding, not floor's exit code).
    assert_rendezvous_proceeded(ok, &printed);
    assert!(
        peer.begin_mark(CELL).exists(),
        "floor must stamp .sweep-begin once the peer is observed instrument-eligible; printed: {printed}"
    );

    // ARM 2 — the SAME peer file under `--await-observed` (the SUBJECT predicate): the peer does NOT meet the
    // subject's bar (container/restart/sandbox unresolved) ⇒ FAIL CLOSED. This is F1's whole point: holding
    // the peer to the subject predicate would time out a valid two-pod cell on a perfectly good peer.
    let subject = AwaitFixture::new("instrument-peer-contrast");
    let subject_facts = subject.write_facts(&[race_pre_container(CELL), race_pre_container(CELL)]);
    let (ok2, printed2, elapsed2) = run_floor(
        &subject,
        CELL,
        &[
            "--await-observed",
            &subject_facts.to_string_lossy(),
            "--await-observed-timeout",
            AWAIT_TIMEOUT_SECS,
        ],
    );
    assert!(
        !ok2,
        "the SAME peer file under --await-observed (the SUBJECT predicate) must FAIL CLOSED — the peer is \
         subject-ineligible, which is exactly why the peer file must be awaited with the instrument \
         predicate; printed: {printed2}"
    );
    assert!(
        !subject.begin_mark(CELL).exists(),
        "under the subject predicate floor must NOT stamp .sweep-begin for the ineligible peer; printed: {printed2}"
    );
    assert!(
        printed2.contains(RENDEZVOUS_TIMEOUT_REFUSAL) && !printed2.contains(RENDEZVOUS_SATISFIED_PREFIX),
        "the subject-predicate arm must emit the await-timeout refusal and NOT print satisfied; printed: {printed2}"
    );
    let timeout = Duration::from_secs(AWAIT_TIMEOUT_SECS.parse::<u64>().unwrap());
    assert!(
        elapsed2 >= timeout / 2,
        "the subject-predicate arm returned in {elapsed2:?}, faster than half the {timeout:?} timeout: it \
         must BLOCK (the race sample never becomes subject-eligible), not scan once; printed: {printed2}"
    );

    // ARM 3 — an INSTRUMENT-INELIGIBLE peer (its pod slice is missing) under --await-observed-instrument must
    // FAIL CLOSED. This proves the instrument await actually GATES on `is_instrument_bracket_eligible` rather
    // than proceeding on any non-empty file — a fake arm 1 can't distinguish "instrument predicate accepted
    // the peer" from "the flag was ignored", so without this the proceed in arm 1 could pass for that wrong
    // reason. (Arm 1's satisfied-line assertion already proves the await RAN; this proves it GATES.)
    let mut no_pod = race_pre_container(CELL);
    no_pod.pod_cgroup = Fact::LookupFailed {
        detail: "the pod slice was not found".to_string(),
    };
    let ineligible = AwaitFixture::new("instrument-peer-ineligible");
    let ineligible_facts = ineligible.write_facts(&[no_pod.clone(), no_pod]);
    let (ok3, printed3, elapsed3) = run_floor(
        &ineligible,
        CELL,
        &[
            "--await-observed-instrument",
            &ineligible_facts.to_string_lossy(),
            "--await-observed-timeout",
            AWAIT_TIMEOUT_SECS,
        ],
    );
    assert!(
        !ok3,
        "an instrument-INELIGIBLE peer (no pod slice) under --await-observed-instrument must FAIL CLOSED — \
         the instrument await must GATE on is_instrument_bracket_eligible, not proceed on any non-empty file; \
         printed: {printed3}"
    );
    assert!(
        !ineligible.begin_mark(CELL).exists(),
        "an instrument-ineligible peer must not get .sweep-begin stamped; printed: {printed3}"
    );
    assert!(
        printed3.contains(RENDEZVOUS_TIMEOUT_REFUSAL) && !printed3.contains(RENDEZVOUS_SATISFIED_PREFIX),
        "the instrument-ineligible arm must emit the await-timeout refusal and NOT print satisfied; printed: {printed3}"
    );
    assert!(
        elapsed3 >= timeout / 2,
        "the instrument-ineligible arm returned in {elapsed3:?}, faster than half the {timeout:?} timeout: \
         the instrument await must BLOCK on an ineligible peer, not scan once and proceed; printed: {printed3}"
    );
}

// ─── (H) THE RLIMIT STREAMING GUARD — floor STREAMS the rendezvous series, never materializes it (#59) ──

/// PROVES (Linux venue, `RLIMIT_AS`) that `floor`'s begin-rendezvous verify STREAMS the collector's
/// `${key}.jsonl` (`fold_series` → `fold_before_bracket`, O(1) memory) rather than MATERIALIZING it — the
/// executable guard against the materialize regression that was proposed twice this slice. Under an
/// address-space cap SMALLER than the series' raw bytes, a streaming floor reaches phase-2, selects the
/// before-bracket, and prints the satisfied line; a materialize (`read_to_string` / a `Vec<HostFacts>` of the
/// whole file) aborts under the cap (SIGABRT) before it can.
///
/// ★ THE FIXTURE MUST CARRY AN ELIGIBLE SAMPLE (empirically proven by impl) ★ Phase-1 (`await_rendezvous_begin`
/// → `scan_for_eligible`) is a SEPARATE streaming `.any()` scan; on an ineligible-only file it short-circuits
/// and fails closed BEFORE phase-2 (`verify_rendezvous_begin` → `select_before_eligible` → `fold_series`, the
/// materialized function) ever runs — so an ineligible-only fixture is FALSELY GREEN (a materialize floor
/// survives it). So the fixture has the eligible before-bracket + after-bracket: phase-1 finds the eligible
/// sample and passes, and phase-2's `fold_series` then runs over the big file to select the before-bracket.
///
/// ★ THE ASSERTION IS SIGNAL-VS-CODE (probe-flake immune) ★ `status.code().is_some()` is TRUE for exit 0
/// (proceed) OR a benign `Unsustainable` probe exit — it goes false ONLY on a killing SIGNAL — so it does NOT
/// inherit the scaffold-sustainability flake the decouple removed. The satisfied line proves phase-2 completed
/// while STREAMING. MUTATION-PROOF (impl ran it in a Linux container): reintroduce a `Vec<HostFacts>`
/// materialize in `fold_series` ⇒ floor aborts (exit 134 SIGABRT, "memory allocation … failed", NO satisfied
/// line, `.sweep-begin` present but no `.sweep-end`) ⇒ both assertions RED.
///
/// LINUX-ONLY: `RLIMIT_AS` is the mechanism; macOS's `setrlimit(RLIMIT_AS)` SUCCEEDS but is a NO-OP
/// (unenforced), so an ungated guard would pass HOLLOW on a macOS dev box (a materialize floor is never killed
/// there — the worst outcome). Mirrors `l3c_verify_streaming`'s `RLIMIT_AS` test exactly.
#[test]
fn floor_streams_the_rendezvous_series_under_a_tight_address_space_cap() {
    #[cfg(not(target_os = "linux"))]
    {
        eprintln!(
            "l3c_await_observed: the floor-streams-under-RLIMIT_AS guard is Linux-only (macOS does not enforce \
             RLIMIT_AS — the cap would be a no-op and the guard falsely green); skipped on this platform"
        );
    }

    #[cfg(target_os = "linux")]
    {
        use std::io::Write;
        use std::os::unix::process::{CommandExt, ExitStatusExt};

        const CELL: &str = "runc-cpumax-framed-rlimit";
        // Fixed instants ⇒ no clock read (valid while now ∈ ~2023..2033, like WINDOW_BEGIN_NS). begin ≈ now ≈
        // 1.784e18: the ineligible >cap bulk (≤ begin), the eligible before-bracket (MAX ≤ begin), and the
        // eligible after-bracket (≥ end, reusing WINDOW_BEGIN_NS ≈ 2e18).
        const BULK_TS: u64 = 1_500_000_000_000_000_000;
        const BEFORE_TS: u64 = 1_700_000_000_000_000_000;
        const RLIMIT_AS_BYTES: u64 = 128 * 1024 * 1024;
        // impl's MUTATION-PROVEN size: 228 MiB file ⇒ materialized `Vec<HostFacts>` >300 MiB ≫ the 128 MiB cap
        // (streaming baseline measured <64 MiB) — ~2× margin both sides. (Kept at the proven value rather than
        // shrunk, since the mutation proof cannot be re-run on this macOS box to re-validate a smaller size.)
        const HUGE_TARGET_BYTES: u64 = 228 * 1024 * 1024;

        /// Spawn `floor` with `RLIMIT_AS` set on the child before exec; return its exit status + combined output.
        fn floor_under_rlimit(
            fixture: &AwaitFixture,
            cell: &str,
            facts: &Path,
            rlimit_bytes: u64,
        ) -> (std::process::ExitStatus, String) {
            let mut cmd = Command::new(env!("CARGO_BIN_EXE_floor"));
            cmd.args([
                "--probe",
                "framed",
                "--out",
                &fixture.out().to_string_lossy(),
                "--n",
                SCAFFOLD_N,
                "--rates",
                SCAFFOLD_RATE,
                "--mark-window",
                &fixture.marks().to_string_lossy(),
                "--env-note",
                cell,
                "--run",
                cell,
                "--await-observed",
                &facts.to_string_lossy(),
                "--await-observed-timeout",
                "30",
            ]);
            // SAFETY: `setrlimit` is async-signal-safe and touches only the forked child, before exec.
            unsafe {
                cmd.pre_exec(move || {
                    let limit = libc::rlimit {
                        rlim_cur: rlimit_bytes as libc::rlim_t,
                        rlim_max: rlimit_bytes as libc::rlim_t,
                    };
                    if libc::setrlimit(libc::RLIMIT_AS, &limit) != 0 {
                        return Err(std::io::Error::last_os_error());
                    }
                    Ok(())
                });
            }
            let output = cmd.output().expect("spawn floor under an address-space rlimit");
            (
                output.status,
                format!(
                    "{}{}",
                    String::from_utf8_lossy(&output.stdout),
                    String::from_utf8_lossy(&output.stderr)
                ),
            )
        }

        /// Stream the fixture straight to disk (NEVER a `Vec` in the test process): the eligible before/after
        /// brackets, then ineligible race samples until the file exceeds `target_bytes`. Returns bytes written.
        fn write_streaming_fixture(path: &Path, cell: &str, target_bytes: u64) -> u64 {
            let mut w = std::io::BufWriter::new(std::fs::File::create(path).expect("create the huge series"));
            let mut written = 0u64;
            for sample in [
                at(eligible_runc(cell), BEFORE_TS),
                at(eligible_runc(cell), WINDOW_BEGIN_NS),
            ] {
                let mut b = serde_json::to_string(&sample).expect("serialize a bracket sample");
                b.push('\n');
                w.write_all(b.as_bytes()).expect("write a bracket sample");
                written += b.len() as u64;
            }
            let mut race = serde_json::to_string(&at(race_pre_container(cell), BULK_TS)).expect("serialize race");
            race.push('\n');
            let race_bytes = race.as_bytes();
            while written < target_bytes {
                w.write_all(race_bytes).expect("write the >cap bulk");
                written += race_bytes.len() as u64;
            }
            w.flush().expect("flush the huge series");
            written
        }

        let _serial = common::floor_serial();

        // POSITIVE CONTROL (RC8: authenticate the instrument) — a SMALL fixture under the SAME cap must PROCEED
        // (a clean exit code + the satisfied line), proving the cap is not so tight floor cannot run at all.
        let ctrl = AwaitFixture::new("rlimit-control");
        let ctrl_facts = ctrl.write_raw(&[
            at(eligible_runc(CELL), BEFORE_TS),
            at(eligible_runc(CELL), WINDOW_BEGIN_NS),
        ]);
        let (cstatus, cout) = floor_under_rlimit(&ctrl, CELL, &ctrl_facts, RLIMIT_AS_BYTES);
        assert!(
            cstatus.code().is_some() && cout.contains(RENDEZVOUS_SATISFIED_PREFIX),
            "POSITIVE CONTROL: a SMALL series under a {} MiB address-space cap must PROCEED (a clean exit code + \
             the satisfied line) — if not, the cap is wrong, not the guard (RC8). status={cstatus:?}; printed:\n{cout}",
            RLIMIT_AS_BYTES >> 20
        );

        // THE BITE: a series whose raw bytes exceed the cap. A streaming floor selects the before-bracket and
        // prints satisfied; a materialize aborts (SIGABRT) before it can.
        let huge = AwaitFixture::new("rlimit-huge");
        let bytes = write_streaming_fixture(&huge.facts_path(), CELL, HUGE_TARGET_BYTES);
        assert!(
            bytes > RLIMIT_AS_BYTES,
            "SIZE PRECONDITION: the huge series ({bytes} B) must exceed the {RLIMIT_AS_BYTES} B cap so a \
             materialize cannot fit — else a streaming pass would be an accident of a too-small file"
        );
        let (status, out) = floor_under_rlimit(&huge, CELL, &huge.facts_path(), RLIMIT_AS_BYTES);
        assert!(
            status.code().is_some(),
            "floor was SIGNAL-KILLED (code None, signal={:?}) reading a {} MiB series under a {} MiB \
             address-space cap — a materialize (`read_to_string` / a `Vec<HostFacts>` of the whole file) aborts \
             here; STREAMING must not. This is the executable guard against the materialize regression.\n{out}",
            status.signal(),
            HUGE_TARGET_BYTES >> 20,
            RLIMIT_AS_BYTES >> 20
        );
        assert!(
            out.contains(RENDEZVOUS_SATISFIED_PREFIX),
            "floor's phase-2 verify must COMPLETE while STREAMING the >cap series — the satisfied line proves it \
             reached phase-2 (`fold_series`) and selected the before-bracket WITHOUT materializing the file:\n{out}"
        );
    }
}
