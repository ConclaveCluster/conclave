//! L3.C-1 — the ENVIRONMENT-AUTHENTICITY capture: `floor` reads the quota, the throttling counters and
//! the sandbox marker FROM THE KERNEL and stamps them into the run artifact, additively.
//!
//! # The S0.3 lesson, generalised (design, "THE CO-EQUAL ORACLE IS ENVIRONMENT AUTHENTICITY")
//!
//! At S0.3, `/tmp`-on-tmpfs nearly published a RAM number labelled "EBS" — a perfectly plausible curve
//! that measured the wrong thing, and that every other gate would have passed. L3.C's version of that
//! trap is a cell labelled "0.5 CPU under gVisor" that ran under no quota at all, or that never
//! throttled. Hence:
//!
//! > **An L3.C number that cannot prove it ran under a quota, and actually throttled, is not evidence
//! > — it is a label.**
//!
//! So the facts must come from the KERNEL, not from a flag the operator typed, and they must travel
//! WITH the number into the artifact, where `l3c-verify` (see `l3c_verify_gate.rs`) can refuse a cell
//! whose measurement contradicts its label.
//!
//! # The injectable root — why these tests run on a macOS dev box
//!
//! cgroup v2 (`cpu.max`, `cpu.stat`) and `/proc/version` do not exist on darwin. A test that could only
//! run on Linux would be SKIPPED here and would prove nothing — a phantom test. So the capture reads
//! under an injectable ROOT: `floor --env-root <dir>` reads `<dir>/sys/fs/cgroup/cpu.max`,
//! `<dir>/sys/fs/cgroup/cpu.stat` and `<dir>/proc/version`; absent the flag the root is `/` and the real
//! kernel files are read. Every test below points it at a fixture tree it builds itself, so the capture
//! logic — including the ABSENT case, which is exactly what this dev box IS — is a first-class,
//! natively-executed outcome, not a skip.
//!
//! # THE ARTIFACT SCHEMA THIS SLICE ADDS (additive; the contract these tests pin)
//!
//! ```json
//! "provenance": {
//!   "harness": "...", "environment": "...", "run": "...",
//!   "env_facts": {                                  // #[serde(default)] — see the additivity test
//!     "cpu_max":        "50000 100000" | "max" | null,   // raw `cpu.max`; null ⇒ NOT CAPTURED
//!     "cpu_stat_delta": { "nr_periods": 0, "nr_throttled": 0, "throttled_usec": 0 } | null,
//!     "kernel_version": "Linux version ..." | null       // raw `/proc/version`
//!   }
//! }
//! ```
//!
//! `cpu_stat_delta` is the POST-sweep minus PRE-sweep difference, never the raw counters — a cell that
//! throttled during startup but not during the measurement must NOT look like it throttled.
//!
//! COMPILES TODAY (only `CARGO_BIN_EXE_floor`, `CARGO_BIN_EXE_drift-gate`, `drift::load` and
//! `serde_json::Value` — no new Rust API is named, so the implementer is free to structure the code as
//! it likes; the JSON above is the contract). Behaviourally INTENDED-RED until Step 3: `--env-root` is
//! an "unexpected argument" today and no artifact carries `env_facts`. Every `floor` spawn takes the
//! DEBT-3 cross-binary `floor_serial()` lock.

use std::path::{Path, PathBuf};
use std::process::Command;

use serde_json::Value;

#[path = "common/mod.rs"]
mod common;

/// The fixture quota: 50 ms of CPU per 100 ms period = 0.5 CPU — the L3.C matrix's tightest cell.
const FIXTURE_CPU_MAX: &str = "50000 100000\n";

/// The fixture `cpu.stat`. The counters are NON-ZERO on purpose: a static fixture cannot change between
/// the pre-sweep and post-sweep reads, so the DELTA must come out ZERO. A `floor` that stamps the raw
/// post-sweep counters instead of the difference would report 4242 throttled periods here — and would
/// then publish every naive cell as if the quota had bitten it.
const FIXTURE_CPU_STAT: &str = "usage_usec 123456\n\
                                user_usec 100000\n\
                                system_usec 23456\n\
                                nr_periods 9999\n\
                                nr_throttled 4242\n\
                                throttled_usec 7777777\n";

/// The fixture `/proc/version` — a plain runc-on-AL2023 kernel string (no gVisor marker).
const FIXTURE_PROC_VERSION: &str = "Linux version 6.1.176-221.360.amzn2023.aarch64 (mockbuild@ip-10-0-0-1) (gcc 11.4.1) #1 SMP Wed Jun 4 00:00:00 UTC 2025\n";

/// Build a fixture environment root: `<root>/sys/fs/cgroup/{cpu.max,cpu.stat}` and `<root>/proc/version`.
/// Any of the three may be omitted (`None`) to model a kernel that does not expose it — the ABSENT case.
fn env_root(tag: &str, cpu_max: Option<&str>, cpu_stat: Option<&str>, proc_version: Option<&str>) -> PathBuf {
    let root = std::env::temp_dir().join(format!("conclave-l3c-envroot-{}-{tag}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    let cgroup = root.join("sys/fs/cgroup");
    let proc_dir = root.join("proc");
    std::fs::create_dir_all(&cgroup).expect("fixture cgroup dir must be creatable");
    std::fs::create_dir_all(&proc_dir).expect("fixture proc dir must be creatable");
    if let Some(text) = cpu_max {
        std::fs::write(cgroup.join("cpu.max"), text).unwrap();
    }
    if let Some(text) = cpu_stat {
        std::fs::write(cgroup.join("cpu.stat"), text).unwrap();
    }
    if let Some(text) = proc_version {
        std::fs::write(proc_dir.join("version"), text).unwrap();
    }
    root
}

fn out_path(tag: &str) -> PathBuf {
    std::env::temp_dir().join(format!("conclave-l3c-prov-{}-{tag}.json", std::process::id()))
}

/// The sample ceiling and offered rate every sweep in this file pins, and why.
///
/// The sweep is SCAFFOLDING: this file's subject is the kernel-read ENVIRONMENT FACTS `floor` stamps into
/// the artifact's provenance, and nothing here reads the recorded curve. But the tests assert `success`,
/// and `floor`'s exit code is DERIVED from `artifact.valid` — so absent `--rates` they were also asserting
/// that this laptop sustains the ring probe's committed 500k, on **83 us** of sustain slack (a 4 ms window
/// at `--n 2000`). One scheduler preemption erases that: MEASURED, this file failed 1 of 8 runs under 12
/// CPU spinners on 10 cores, and its sibling seam file 6 of 8.
///
/// WRITE THE RATIO: a rate sustains iff the sweep overran its nominal window `n/R` by <= 2.04%, so measured
/// against the last intended send the absorbable overrun is `(0.0204*n + 1)/R` — a quantity dominated by
/// `1/R`, ONE INTER-SAMPLE GAP, whenever `n` is small. So this 5-sample sweep at 25 ops/s carries **44 ms**
/// of slack in a **200 ms** window (measured 0 failures in 12 runs of ring under 12 CPU spinners), where
/// reaching a comparable slack the long way (`--n 2000 --rates 1000`) would cost a 2 s window. A 5-sample
/// curve is meaningless as a MEASUREMENT and that is fine: nothing here reads it — these tests assert on
/// `provenance.env_facts`, never on the curve. (Same scaffolding anchor as `l3c_producer_consumer_seam.rs`;
/// these single-floor cells stamp no window, so they carry none of the seam's bracket-slack concern. The
/// general slack-vs-offered-rate derivation is in `floor_ring_probe.rs::PIPELINE_RATES`.)
const SCAFFOLD_N: u64 = 5;
/// The offered rate every scaffolding sweep in this file pins. See [`SCAFFOLD_N`].
const SCAFFOLD_RATE: &str = "25";

/// Run a ring sweep with the given extra flags; returns `(success, stdout+stderr)`.
fn run_floor(out: &Path, tag: &str, extra: &[&str]) -> (bool, String) {
    let _serial = common::floor_serial();
    let mut command = Command::new(env!("CARGO_BIN_EXE_floor"));
    command.args([
        "--probe",
        "ring",
        "--out",
        &out.to_string_lossy(),
        "--n",
        &SCAFFOLD_N.to_string(),
        "--rates",
        SCAFFOLD_RATE,
        "--env-note",
        &format!("l3c-1-provenance {tag}"),
        "--run",
        &format!("l3c-1-{tag}"),
    ]);
    command.args(extra);
    let output = command.output().expect("floor binary must be invocable");
    (
        output.status.success(),
        format!(
            "{}{}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        ),
    )
}

/// The artifact `floor` wrote, as raw JSON — read through `serde_json` rather than the typed
/// `RunArtifact`, so these tests pin the ON-DISK contract (which is what `l3c-verify` and the committed
/// baselines actually are) without naming a single Rust type the implementer has not written yet.
fn artifact_json(path: &Path) -> Value {
    let text = std::fs::read_to_string(path).unwrap_or_else(|e| panic!("floor must write {}: {e}", path.display()));
    serde_json::from_str(&text).unwrap_or_else(|e| panic!("floor's artifact must be valid JSON: {e}\n{text}"))
}

/// `provenance.env_facts` from an artifact, failing with the whole provenance object if it is missing —
/// the diagnostic an implementer needs when the capture is not wired at all.
fn env_facts(artifact: &Value) -> &Value {
    let provenance = &artifact["provenance"];
    let facts = &provenance["env_facts"];
    assert!(
        !facts.is_null(),
        "the artifact's provenance must carry `env_facts` — the kernel-read environment facts are what \
         let l3c-verify tell a real 0.5-CPU-under-gVisor cell from a label. Got provenance: {provenance:#}"
    );
    facts
}

/// PROVES (the capture, THE DELIVERABLE): `floor` READS the quota and the sandbox marker from the
/// filesystem the kernel exposes them on, and stamps the values it read — verbatim — into the artifact
/// it writes.
///
/// ANTI-FAKE: the fixture's values are arbitrary strings this test invented (`50000 100000`, a specific
/// AL2023 version line). A `floor` that hard-codes plausible facts, or that stamps what the operator
/// typed on the command line, cannot reproduce them; only a `floor` that actually opened and read
/// `<root>/sys/fs/cgroup/cpu.max` and `<root>/proc/version` can. The assertion is on the artifact —
/// the durable evidence that travels to ENVELOPE §1d — not on any in-process value.
#[test]
fn floor_stamps_the_kernel_read_quota_and_sandbox_marker_into_the_artifact() {
    let root = env_root(
        "captured",
        Some(FIXTURE_CPU_MAX),
        Some(FIXTURE_CPU_STAT),
        Some(FIXTURE_PROC_VERSION),
    );
    let out = out_path("captured");
    let (success, printed) = run_floor(&out, "captured", &["--env-root", &root.to_string_lossy()]);
    assert!(
        success,
        "floor --env-root <fixture> must still exit zero; printed:\n{printed}"
    );

    let artifact = artifact_json(&out);
    let facts = env_facts(&artifact);

    assert_eq!(
        facts["cpu_max"].as_str().map(str::trim),
        Some(FIXTURE_CPU_MAX.trim()),
        "floor must stamp the `cpu.max` it READ from the kernel ({:?}), verbatim — this is the fact that \
         separates a real quota'd cell from a label. Got env_facts: {facts:#}",
        FIXTURE_CPU_MAX.trim()
    );
    let kernel = facts["kernel_version"]
        .as_str()
        .unwrap_or_else(|| panic!("env_facts.kernel_version must carry the `/proc/version` string; got {facts:#}"));
    assert!(
        kernel.contains("6.1.176-221.360.amzn2023.aarch64"),
        "floor must stamp the `/proc/version` it READ (the sandbox marker: a gVisor sentry does not \
         report the host kernel); got kernel_version: {kernel:?}"
    );
    assert!(
        facts["cpu_stat_delta"].is_object(),
        "floor must stamp a cpu.stat DELTA object (nr_periods / nr_throttled / throttled_usec) when \
         cpu.stat is readable; got env_facts: {facts:#}"
    );

    let _ = std::fs::remove_file(&out);
    let _ = std::fs::remove_dir_all(&root);
}

/// PROVES (the delta, and it is load-bearing): the stamped `cpu_stat_delta` is the POST-sweep MINUS
/// PRE-sweep difference — **not** the raw counters.
///
/// The fixture's `cpu.stat` is static and carries LARGE counters (`nr_throttled 4242`,
/// `throttled_usec 7777777`). A `floor` that reads it before and after the sweep and subtracts must
/// therefore stamp ZERO on every axis. A `floor` that stamps the raw post-sweep values stamps 4242.
///
/// ANTI-FAKE: this is the difference between an authenticity gate that works and one that rubber-stamps.
/// `l3c-verify`'s single most important refusal — the NAIVE-CELL TRAP, a spin-under-quota cell that
/// recorded ZERO throttling — is decided entirely on `nr_throttled`. If that number is the container's
/// lifetime counter rather than the sweep's, then throttling that happened during image start-up (which
/// is essentially guaranteed under a 0.5-CPU quota) makes EVERY cell look like the quota bit it, the
/// trap never fires, and the gate silently becomes a rubber stamp while still looking green. Zero is
/// the only honest answer for a fixture that did not move, and this test is the only place it is
/// checked.
#[test]
fn floor_stamps_a_pre_post_delta_never_the_raw_cpu_stat_counters() {
    let root = env_root(
        "delta",
        Some(FIXTURE_CPU_MAX),
        Some(FIXTURE_CPU_STAT),
        Some(FIXTURE_PROC_VERSION),
    );
    let out = out_path("delta");
    let (success, printed) = run_floor(&out, "delta", &["--env-root", &root.to_string_lossy()]);
    assert!(
        success,
        "floor --env-root <fixture> must exit zero; printed:\n{printed}"
    );

    let artifact = artifact_json(&out);
    let facts = env_facts(&artifact);
    let delta = &facts["cpu_stat_delta"];

    for field in ["nr_periods", "nr_throttled", "throttled_usec"] {
        let value = delta[field].as_u64().unwrap_or_else(|| {
            panic!("env_facts.cpu_stat_delta.{field} must be an integer; got cpu_stat_delta: {delta:#}")
        });
        assert_eq!(
            value, 0,
            "cpu_stat_delta.{field} must be the POST-sweep MINUS PRE-sweep difference. This fixture's \
             cpu.stat never changes, so the honest delta is 0 — but it carries large lifetime counters \
             (nr_throttled 4242), and floor stamped {value}. Stamping the RAW counter makes every cell \
             that throttled during container start-up look like the quota bit it during the MEASUREMENT, \
             which turns l3c-verify's naive-cell trap into a rubber stamp. cpu_stat_delta: {delta:#}"
        );
    }

    let _ = std::fs::remove_file(&out);
    let _ = std::fs::remove_dir_all(&root);
}

/// PROVES (ABSENT is a first-class outcome, not a crash and not a lie): when the kernel exposes no
/// cgroup and no `/proc/version` — which is EXACTLY this macOS dev box, and also any run outside a
/// container — the run still SUCCEEDS and the facts are recorded as ABSENT (null), never invented and
/// never defaulted to something plausible.
///
/// Three roots, all natively executable here: an empty tree (no files at all), a tree with a `cpu.max`
/// of `max` (a cgroup with NO quota attached — the M5 trap, where `cpuManagerPolicy: static` removes
/// the quota and hands the pod exclusive cores), and a root that does not exist (an operator typo).
///
/// ANTI-FAKE: `floor` must NOT fail — a measurement harness that refuses to run outside a container
/// would break every existing floor test and the whole dev-box workflow. But it must also not fabricate:
/// `cpu_max` must be null when absent, and literally `"max"` when the cgroup says so. Downstream,
/// `l3c-verify` turns both into a REFUSAL (see `l3c_verify_gate.rs`) — that is where absence becomes a
/// mismatch. Here we only prove the capture is honest about what it did not find.
#[test]
fn floor_records_absent_environment_facts_honestly_without_failing_the_run() {
    // (a) Nothing at all — the dev box, and any un-containerised run.
    let empty = env_root("absent-empty", None, None, None);
    let out = out_path("absent-empty");
    let (success, printed) = run_floor(&out, "absent-empty", &["--env-root", &empty.to_string_lossy()]);
    assert!(
        success,
        "floor must still complete a run when the kernel exposes no cgroup (a harness that only works \
         inside a container is unusable on the dev box); printed:\n{printed}"
    );
    let artifact = artifact_json(&out);
    let facts = env_facts(&artifact);
    assert!(
        facts["cpu_max"].is_null(),
        "with no cgroup at all, env_facts.cpu_max must be null — never a fabricated plausible quota; \
         got: {facts:#}"
    );
    assert!(
        facts["cpu_stat_delta"].is_null(),
        "with no cpu.stat, env_facts.cpu_stat_delta must be null — a zeroed delta would be \
         indistinguishable from a real measurement that never throttled, and would slip the naive-cell \
         trap; got: {facts:#}"
    );
    assert!(
        facts["kernel_version"].is_null(),
        "with no /proc/version, env_facts.kernel_version must be null; got: {facts:#}"
    );
    let _ = std::fs::remove_file(&out);
    let _ = std::fs::remove_dir_all(&empty);

    // (b) A cgroup with NO QUOTA attached (the M5 trap) — `max` is a FACT, and must be recorded as one.
    let unquota = env_root(
        "absent-max",
        Some("max\n"),
        Some(FIXTURE_CPU_STAT),
        Some(FIXTURE_PROC_VERSION),
    );
    let out = out_path("absent-max");
    let (success, printed) = run_floor(&out, "absent-max", &["--env-root", &unquota.to_string_lossy()]);
    assert!(
        success,
        "floor must exit zero under an unquota'd cgroup; printed:\n{printed}"
    );
    let artifact = artifact_json(&out);
    assert_eq!(
        env_facts(&artifact)["cpu_max"].as_str().map(str::trim),
        Some("max"),
        "an unquota'd cgroup reports `max`, and floor must record that verbatim — it is the fact that \
         catches a kubelet with cpuManagerPolicy: static silently removing the quota (M5)"
    );
    let _ = std::fs::remove_file(&out);
    let _ = std::fs::remove_dir_all(&unquota);

    // (c) An --env-root that does not exist (an operator typo) — absent facts, not a crash.
    let missing = std::env::temp_dir().join(format!("conclave-l3c-envroot-{}-does-not-exist", std::process::id()));
    let _ = std::fs::remove_dir_all(&missing);
    let out = out_path("absent-missing");
    let (success, printed) = run_floor(&out, "absent-missing", &["--env-root", &missing.to_string_lossy()]);
    assert!(
        success,
        "an --env-root that does not exist must yield ABSENT facts (which l3c-verify then refuses), not \
         a failed run; printed:\n{printed}"
    );
    let artifact = artifact_json(&out);
    assert!(
        env_facts(&artifact)["cpu_max"].is_null(),
        "a non-existent --env-root must leave cpu_max null"
    );
    let _ = std::fs::remove_file(&out);
}

/// PROVES (THE ADDITIVITY ORACLE for the schema): every COMMITTED baseline — recorded before this slice
/// existed and carrying no `env_facts` at all — still deserializes through the SAME `drift::load` the
/// gate uses. This is what `#[serde(default)]` buys, and it is not optional: `just ci` loads all nine of
/// these files on every commit, and the D10 ruler is these files.
///
/// ANTI-FAKE: an implementer who adds the field WITHOUT a serde default (the natural way to write it)
/// makes every committed baseline fail to parse — `just ci` collapses, the whole D10 ruler is
/// unloadable, and this test names exactly which file and why. The loop reads the directory rather than
/// a hard-coded list, so a baseline added later is covered automatically.
#[test]
fn every_committed_baseline_still_loads_after_the_additive_provenance_schema() {
    let baselines = Path::new(env!("CARGO_MANIFEST_DIR")).join("baselines");
    let mut checked = 0usize;
    for entry in std::fs::read_dir(&baselines).expect("bench/baselines must exist") {
        let path = entry.expect("baseline dir entry must be readable").path();
        if path.extension().and_then(|e| e.to_str()) != Some("json") {
            continue;
        }
        let artifact = conclave_bench::drift::load(&path).unwrap_or_else(|e| {
            panic!(
                "the committed baseline {} must STILL load after the additive provenance schema — the \
                 new env_facts field must be #[serde(default)], or every D10 baseline in the ruler \
                 becomes unparseable and `just ci` collapses: {e:?}",
                path.display()
            )
        });
        assert!(
            !artifact.metric.is_empty(),
            "committed baseline {} must still name its metric",
            path.display()
        );
        checked += 1;
    }
    assert!(
        checked >= 9,
        "expected the committed D10 baselines to be loaded (found {checked}) — if this dropped, the test \
         is no longer covering the ruler"
    );
}

/// PROVES (the differ never reads provenance): a candidate carrying the new `env_facts` and the very
/// same candidate WITHOUT it produce a BYTE-IDENTICAL drift verdict from the real `drift-gate` binary.
/// Provenance is evidence for humans and for `l3c-verify`; it must never reach the D4/D12 arithmetic.
///
/// ANTI-FAKE: the two candidates are the SAME committed baseline, differing ONLY in the injected facts,
/// so any difference in the printed verdict is caused by provenance and nothing else. An implementer who
/// (say) keys the disjoint-grid or metric checks off provenance, or who lets an unknown field change the
/// parse, diverges here. GREEN at HEAD (today's differ ignores unknown JSON fields) — a lock, not a
/// red-until-built test: the point is that it STAYS green through the schema change.
#[test]
fn the_drift_differ_ignores_provenance_entirely() {
    let baselines = Path::new(env!("CARGO_MANIFEST_DIR")).join("baselines");
    let ring = baselines.join("inproc-ring-rt.json");
    let framed = baselines.join("framed-ring-rt.json");

    let mut with_facts: Value =
        serde_json::from_str(&std::fs::read_to_string(&framed).expect("the committed framed baseline must exist"))
            .expect("the committed framed baseline must be valid JSON");
    with_facts["provenance"]["env_facts"] = serde_json::json!({
        "cpu_max": "50000 100000",
        "cpu_stat_delta": { "nr_periods": 300, "nr_throttled": 297, "throttled_usec": 14_500_000u64 },
        "kernel_version": "Linux version 4.4.0 #1 SMP gVisor"
    });
    let spiked = out_path("differ-ignores-provenance");
    std::fs::write(&spiked, serde_json::to_string_pretty(&with_facts).unwrap()).unwrap();

    let run = |candidate: &Path| {
        let output = Command::new(env!("CARGO_BIN_EXE_drift-gate"))
            .args([
                "--prior-layer",
                &ring.to_string_lossy(),
                "--candidate",
                &candidate.to_string_lossy(),
            ])
            .output()
            .expect("drift-gate binary must be invocable");
        (
            output.status.success(),
            String::from_utf8_lossy(&output.stdout).into_owned(),
        )
    };

    let (plain_ok, plain_out) = run(&framed);
    let (spiked_ok, spiked_out) = run(&spiked);
    let _ = std::fs::remove_file(&spiked);

    assert!(
        plain_ok,
        "the committed framed baseline must still pass its L1 cross-layer diff"
    );
    assert_eq!(
        (spiked_ok, spiked_out.as_str()),
        (plain_ok, plain_out.as_str()),
        "provenance must not reach the drift arithmetic: the same curve with and without env_facts must \
         produce an identical verdict and identical output"
    );
}
