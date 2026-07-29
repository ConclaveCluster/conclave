//! L3.C — **THE PRODUCER→GATE SEAM.** The one thing the rest of the suite never crossed.
//!
//! # The gap this file exists to close (Step-4.6 security seat, BLOCKER)
//!
//! > **A fail-closed gate validated only against hand-written fixtures is not validated. The
//! > load-bearing test is the one that feeds the REAL PRODUCER's output to the gate.**
//!
//! Every other `l3c-verify` test in this suite constructs the gate's input BY HAND, in the shape the gate
//! happens to want. Both ends of the contract were therefore written by the same hand, and **three
//! independent wiring breaks survived 47 green tests**: flag names, label vocabulary, and — the worst —
//! the JSON SCHEMA.
//!
//! # What changed at R2, and what it means for this file
//!
//! The producer is no longer a bash+jq heredoc inside a DaemonSet manifest. **It is `l3c-hostfacts`, a Rust
//! binary in the gate's own crate, emitting the SAME TYPE the gate deserializes** (design D1) — so the
//! schema half of this seam is now held by the COMPILER, and the byte-level half is held by
//! `l3c_producer_consumer_seam.rs`, where the REAL collector reads a synthetic HOST TREE and its REAL BYTES
//! are fed to the REAL gate. Neither of those existed when this file was written; both are strictly stronger
//! than a `grep` over a YAML file, which is what the first test here used to be.
//!
//! What remains here — and it is not redundant — is **the GATE'S LOGIC**: which label refuses which
//! measurement. That needs inputs constructed to isolate ONE contradiction at a time, which a real host tree
//! cannot do. The inputs are still built through the REAL SHARED TYPE (`common/hostfacts.rs`), never as
//! hand-written JSON: a schema change is a compile error here too.
//!
//! # The CLI contract (R2)
//!
//! ```text
//! l3c-verify --cell <artifact> --host-facts <cell>.jsonl --window-marks <dir> \
//!            --expect-cell <name> --expect-pod-uid <uid> --label-* …
//! ```
//! `--host-facts` is a SAMPLE SERIES and `--window-marks` names the directory the SUBJECT stamped its
//! host-observed window into: the gate brackets the window with two samples and DIFFERENCES them (design
//! D3). Every fixture below therefore carries the pod's BOOT counters as well — so every test in this file
//! now ALSO proves that container start-up decides nothing.

use std::path::{Path, PathBuf};
use std::process::Command;

use conclave_bench::hostfacts::HostFacts;
use serde_json::Value;

#[path = "common/hostfacts.rs"]
mod hostfacts;

use hostfacts::{Host, HostFixture, gvisor, process_tag, throttled, unthrottled};

/// The pod UID every fixture here uses. `--expect-pod-uid` takes it from the CLUSTER, never from the
/// document being authenticated — a check whose expectation is derived from its subject cannot fail.
const POD_UID: &str = "11111111-2222-3333-4444-555555555555";

fn fixture(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures").join(name)
}

/// The `--label-expect-throttle` value a cell of this shape pre-registers.
///
/// **GATE ONLY ON PHYSICS, NEVER ON THE HYPOTHESIS** (CLAUDE.md rule 6):
///  * a SPIN loop (and a `none` cell, whose driver's pacer busy-spins) wants a whole core, so a TIGHT
///    quota MUST throttle it and a generous one CANNOT — that is physics, and `yes`/`no` may gate on it;
///  * a BACKOFF loop's throttling IS D13's hypothesis. Gating it `no` would REFUSE a backoff cell that
///    throttled — i.e. **delete the D13 refutation as a fault.** Such a cell must be `open`: disclose
///    loudly, never gate.
fn expectation(idle: &str, cpu_limit: &str) -> &'static str {
    match (idle, cpu_limit) {
        ("backoff", _) => "open",
        (_, "2.0") | (_, "max") => "no",
        _ => "yes",
    }
}

/// Run `l3c-verify` with the COMPLETE production invocation — every flag, every time, nothing derived and
/// nothing defaulted. `--expect-cell` and `--expect-pod-uid` identify the pod the facts must describe;
/// `--label-expect-throttle` comes from [`expectation`] unless the caller overrides it in `extra`.
fn verify(cell: &Path, idle: &str, cpu_limit: &str, host: &HostFixture, of: &Host, extra: &[&str]) -> (bool, String) {
    verify_labelled(cell, "runc", idle, cpu_limit, host, of, extra)
}

/// The same, with an explicit `--label-sandbox`.
fn verify_labelled(
    cell: &Path,
    sandbox: &str,
    idle: &str,
    cpu_limit: &str,
    host: &HostFixture,
    of: &Host,
    extra: &[&str],
) -> (bool, String) {
    let mut command = Command::new(env!("CARGO_BIN_EXE_l3c-verify"));
    command.args([
        "--cell",
        &cell.to_string_lossy(),
        "--label-sandbox",
        sandbox,
        "--label-cpu-limit",
        cpu_limit,
        "--label-idle",
        idle,
        "--host-facts",
        &host.facts(of.cell).to_string_lossy(),
        "--window-marks",
        &host.marks().to_string_lossy(),
    ]);
    if !extra.contains(&"--label-expect-throttle") {
        command.args(["--label-expect-throttle", expectation(idle, cpu_limit)]);
    }
    if !extra.contains(&"--expect-cell") {
        command.args(["--expect-cell", of.cell]);
    }
    if !extra.contains(&"--expect-pod-uid") {
        command.args(["--expect-pod-uid", of.pod_uid]);
    }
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

/// PROVES (**the seam, from the PRODUCER's end**): the collector emits exactly the facts the gate consumes
/// — the windowed cgroup counters (INCLUDING `usage_usec`), the sandbox EVIDENCE, the pod UID, the restart
/// count and the runtime version.
///
/// It used to `grep` the DaemonSet's YAML for those key names, because the producer WAS a bash heredoc and
/// nothing else could be checked. **Design D1 deleted that producer.** The seam is now held in two much
/// stronger places, and this test is retargeted onto the first of them:
///  * **the COMPILER** — one `HostFacts` type, emitted by `l3c-hostfacts` and deserialized by `l3c-verify`.
///    A renamed key is a build failure, not a silent `None`.
///  * **`l3c_producer_consumer_seam.rs`** — the REAL collector's REAL BYTES, read from a synthetic host
///    tree, fed to the REAL gate.
///
/// So this asserts against the REAL BINARY's real output: every fact the gate reads is in the document the
/// producer writes, and it PARSES AS THE SHARED TYPE. A `grep` for `"cpu_stat_delta"` could never have said
/// that — and, as the R1 review found, it did not: the string was present and the field was never subtracted.
///
/// ANTI-FAKE: the assertions are on the PARSED document (through the shared type), so a producer that
/// printed the right words in the wrong shape fails, and a producer that emitted a plausible zero for a
/// counter it never read fails the `usage_usec` arm — which is checked against a value only the fixture's
/// `cpu.stat` could have supplied.
#[test]
fn the_collector_emits_the_exact_host_facts_the_gate_consumes() {
    // `process_tag()`: CARGO_TARGET_TMPDIR is package-shared, so a fixed root is the SAME path in two
    // concurrent `cargo test` invocations — and the `remove_dir_all` below would wipe the other's tree
    // mid-run (see `common/hostfacts.rs::process_tag`).
    let root = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!("l3c-collector-emits-{}", process_tag()));
    let _ = std::fs::remove_dir_all(&root);
    let host = root.join("host");
    let facts = root.join("facts");
    let uid = "11111111-2222-3333-4444-555555555555";
    let pod = "l3c-runc-cpu0.5-ring";

    // A minimal, REAL host tree: containerd's OCI spec, the pod-level cgroup (whose own cgroup.procs is
    // EMPTY — cgroup v2's no-internal-process rule), one child scope holding the app, and the host kernel's
    // exe link. Every path the collector reads is under `--host-root`.
    let tasks = host.join("run/containerd/io.containerd.runtime.v2.task/k8s.io");
    write_json(
        &tasks.join("sandboxid").join("config.json"),
        &serde_json::json!({"annotations": {
            "io.kubernetes.cri.container-type": "sandbox",
            "io.kubernetes.cri.sandbox-name": pod,
            "io.kubernetes.cri.sandbox-uid": uid,
            "io.kubernetes.cri.sandbox-namespace": "default",
        }}),
    );
    write_json(
        &tasks.join("containerid").join("config.json"),
        &serde_json::json!({"annotations": {
            "io.kubernetes.cri.container-type": "container",
            "io.kubernetes.cri.container-name": "conclave-node",
            "io.kubernetes.cri.sandbox-name": pod,
            "io.kubernetes.cri.sandbox-uid": uid,
            "io.kubernetes.cri.sandbox-namespace": "default",
        }}),
    );
    let slice = host
        .join("sys/fs/cgroup/kubepods.slice")
        .join(format!("kubepods-pod{}.slice", uid.replace('-', "_")));
    let scope = slice.join("cri-containerd-containerid.scope");
    std::fs::create_dir_all(&scope).expect("cgroup tree");
    for dir in [&slice, &scope] {
        std::fs::write(dir.join("cpu.max"), "50000 100000\n").expect("cpu.max");
        std::fs::write(
            dir.join("cpu.stat"),
            "usage_usec 9900000\nuser_usec 7000000\nsystem_usec 2900000\nnr_periods 301\nnr_throttled 297\nthrottled_usec 14500000\n",
        )
        .expect("cpu.stat");
    }
    std::fs::write(slice.join("cgroup.procs"), "").expect("the pod slice's own procs are EMPTY (v2 rule)");
    std::fs::write(scope.join("cgroup.procs"), "4242\n").expect("the app's procs");
    let proc_dir = host.join("proc/4242");
    std::fs::create_dir_all(&proc_dir).expect("proc dir");
    std::os::unix::fs::symlink("/usr/local/bin/floor", proc_dir.join("exe")).expect("exe link");
    std::fs::create_dir_all(host.join(format!("var/log/pods/default_{pod}_{uid}/conclave-node"))).expect("pod log dir");
    std::fs::write(
        host.join(format!("var/log/pods/default_{pod}_{uid}/conclave-node/0.log")),
        "",
    )
    .expect("attempt log");

    let output = Command::new(env!("CARGO_BIN_EXE_l3c-hostfacts"))
        .args([
            "--host-root",
            &host.to_string_lossy(),
            "--facts-dir",
            &facts.to_string_lossy(),
            "--once",
        ])
        .output()
        .expect("the l3c-hostfacts binary must be invocable");
    assert!(
        output.status.success(),
        "the REAL producer must run against an injectable host root — that is what makes the seam testable \
         at all (design D1); stderr: {}",
        String::from_utf8_lossy(&output.stderr)
    );

    let line = std::fs::read_to_string(facts.join("runc-cpu0.5-ring.jsonl"))
        .expect("the collector must APPEND a sample series per cell");
    let sample: HostFacts = serde_json::from_str(line.trim()).expect(
        "the producer's bytes must deserialize AS THE GATE'S OWN TYPE. This is the seam: one type, two \
         binaries, so a renamed key is a BUILD failure instead of a silent None — which is exactly how \
         three wiring breaks survived 47 green tests",
    );

    let cgroup = sample
        .pod_cgroup
        .present()
        .expect("the POD-level cgroup is the sole enforcement point under runsc (M9) and must be PRESENT");
    assert_eq!(
        cgroup.cpu_stat.usage_usec, 9_900_000,
        "the collector must READ `usage_usec` from cpu.stat — it is the second witness's only input (the \
         kernel's own CPU accounting). A document that declares the field but never collects it emits a \
         plausible ZERO, and a plausible zero manufactures the campaign's headline finding"
    );
    assert_eq!(cgroup.cpu_stat.nr_periods, 301);
    assert_eq!(cgroup.cpu_stat.nr_throttled, 297);
    assert_eq!(cgroup.cpu_stat.throttled_usec, 14_500_000);
    assert_eq!(cgroup.cpu_max, "50000 100000");
    assert_eq!(sample.cell, "runc-cpu0.5-ring");
    assert_eq!(
        sample.pod_uid, uid,
        "the pod UID is the ONLY thing that binds these facts to a RUN — the cell name is invariant across \
         re-runs, and a cell is re-run precisely when it was refused"
    );
    assert_eq!(sample.sandbox, "runc");
    assert!(
        !sample
            .sandbox_evidence
            .present()
            .expect("the identity evidence must be PRESENT")
            .is_empty(),
        "the sandbox conclusion must SHIP THE EVIDENCE it was drawn from: the gate re-derives the identity \
         from the host kernel's exe links and refuses a producer whose conclusion contradicts them"
    );
    assert!(
        sample.restart_count.present() == Some(&0),
        "restart_count is host-sourced (the kubelet's per-attempt logs): the pod slice SURVIVES a container \
         restart, so a restarted cell carries the dead attempt's CPU"
    );
    let _ = std::fs::remove_dir_all(&root);
}

fn write_json(path: &Path, value: &Value) {
    std::fs::create_dir_all(path.parent().expect("parent")).expect("json parent");
    std::fs::write(path, serde_json::to_string_pretty(value).expect("json")).expect("write json");
}

/// PROVES (**the IN-PROCESS poll loop, and the identity LATCH that never downgrades**): with
/// `--interval-ms`, the collector APPENDS a growing series from ONE process — and when the pod's last
/// classifiable process is gone, its identity does **not** fall back to `unknown`.
///
/// Two defects, one test:
///
/// **(1) THE LOOP MUST BE IN-PROCESS.** A `while true; do l3c-hostfacts --once; sleep 0.05; done` wrapper is
/// a process spawn plus a full re-parse of every containerd OCI spec, 20 times a second, inside the 100
/// milli-CPU limit the collector was given precisely so it would NOT perturb the node whose p99.9 we are
/// measuring. **A collector that throttles MISSES SAMPLES; a missed sample is a MISSING BRACKET; the gate
/// then (correctly) refuses the cell** — and the instrument is defeated by the budget meant to protect the
/// subject.
///
/// **(2) IDENTITY IS A PROPERTY OF THE POD, NOT OF THE INSTANT.** A pod tears down: its app exits, and a
/// poll taken at that moment can classify nothing. If that sample said `sandbox: unknown`, and if it were
/// the FIRST sample at-or-after the window's end mark, it would be the gate's right BRACKET — and the gate
/// would refuse a perfectly good cell for an identity we HAD established, seconds earlier, from the host
/// kernel's own exe links. So the identity is LATCHED write-once, and the latched EVIDENCE travels with it,
/// so the gate's re-derivation still supports the conclusion.
///
/// ANTI-FAKE: the teardown is REAL — the pod's `cgroup.procs` is emptied and its `/proc/<pid>` entries are
/// removed, exactly as the kernel does when the processes exit. A collector that re-derived the identity per
/// poll answers `unknown` and fails; a collector that latched only the ANSWER (not the evidence) emits a
/// conclusion its own evidence no longer supports, and the GATE then refuses it — which is why the last
/// assertion is that the evidence is still there.
#[test]
fn the_collector_polls_in_process_and_latches_the_identity_it_established() {
    // Process-scoped for the reason `common/hostfacts.rs::process_tag` states (a package-shared
    // CARGO_TARGET_TMPDIR plus a `remove_dir_all` is a cross-invocation delete race).
    let root = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!("l3c-latch-{}", process_tag()));
    let _ = std::fs::remove_dir_all(&root);
    let host = root.join("host");
    let facts = root.join("facts");
    let uid = "11111111-2222-3333-4444-555555555555";
    let pod = "l3c-runc-cpu0.5-ring";

    let tasks = host.join("run/containerd/io.containerd.runtime.v2.task/k8s.io");
    write_json(
        &tasks.join("sandboxid").join("config.json"),
        &serde_json::json!({"annotations": {
            "io.kubernetes.cri.container-type": "sandbox",
            "io.kubernetes.cri.sandbox-name": pod,
            "io.kubernetes.cri.sandbox-uid": uid,
            "io.kubernetes.cri.sandbox-namespace": "default",
        }}),
    );
    write_json(
        &tasks.join("containerid").join("config.json"),
        &serde_json::json!({"annotations": {
            "io.kubernetes.cri.container-type": "container",
            "io.kubernetes.cri.container-name": "conclave-node",
            "io.kubernetes.cri.sandbox-name": pod,
            "io.kubernetes.cri.sandbox-uid": uid,
            "io.kubernetes.cri.sandbox-namespace": "default",
        }}),
    );
    let slice = host
        .join("sys/fs/cgroup/kubepods.slice")
        .join(format!("kubepods-pod{}.slice", uid.replace('-', "_")));
    let scope = slice.join("cri-containerd-containerid.scope");
    std::fs::create_dir_all(&scope).expect("cgroup tree");
    for dir in [&slice, &scope] {
        std::fs::write(dir.join("cpu.max"), "50000 100000\n").expect("cpu.max");
        std::fs::write(
            dir.join("cpu.stat"),
            "usage_usec 5000000\nnr_periods 100\nnr_throttled 95\nthrottled_usec 4500000\n",
        )
        .expect("cpu.stat");
    }
    std::fs::write(slice.join("cgroup.procs"), "").expect("the pod slice's own procs are EMPTY (v2 rule)");
    std::fs::write(scope.join("cgroup.procs"), "4242\n").expect("the app's procs");
    let proc_dir = host.join("proc/4242");
    std::fs::create_dir_all(&proc_dir).expect("proc dir");
    std::os::unix::fs::symlink("/usr/local/bin/floor", proc_dir.join("exe")).expect("exe link");
    std::fs::create_dir_all(host.join(format!("var/log/pods/default_{pod}_{uid}/conclave-node"))).expect("pod log dir");
    std::fs::write(
        host.join(format!("var/log/pods/default_{pod}_{uid}/conclave-node/0.log")),
        "",
    )
    .expect("attempt log");

    // The DAEMON: one process, polling in-process at 20 Hz.
    let mut collector = Command::new(env!("CARGO_BIN_EXE_l3c-hostfacts"))
        .args([
            "--host-root",
            &host.to_string_lossy(),
            "--facts-dir",
            &facts.to_string_lossy(),
            "--interval-ms",
            "20",
        ])
        .spawn()
        .expect("l3c-hostfacts must be invocable");

    let series = facts.join("runc-cpu0.5-ring.jsonl");
    let identified = wait_for(&series, 2, "the in-process loop must APPEND a growing series");

    // ── THE POD TEARS DOWN. Its processes exit: `cgroup.procs` empties and /proc/<pid> disappears. The
    //    cgroup itself is still there (the kubelet removes it later), so the collector keeps sampling it.
    std::fs::write(scope.join("cgroup.procs"), "").expect("the app exits");
    std::fs::remove_dir_all(&proc_dir).expect("its /proc entry goes with it");

    let after = wait_for(
        &series,
        identified + 2,
        "the collector must keep sampling a pod that is exiting",
    );
    let _ = collector.kill();
    let _ = collector.wait();

    let samples: Vec<HostFacts> = std::fs::read_to_string(&series)
        .expect("the series")
        .lines()
        .filter(|line| !line.trim().is_empty())
        .map(|line| serde_json::from_str(line).expect("every line the collector writes is a HostFacts"))
        .collect();
    assert!(
        samples.len() >= after,
        "the collector must APPEND, never overwrite: D3's bracketing needs a SERIES"
    );

    for (index, sample) in samples.iter().enumerate() {
        assert_eq!(
            sample.sandbox, "runc",
            "sample {index} says sandbox={:?}. Identity is a property of the POD, not of the instant: once \
             the host kernel's exe links have established it, a later poll that can classify NOTHING (the \
             app has exited; the pod is tearing down) must NOT downgrade it to `unknown`. That sample can \
             be the FIRST one at-or-after the window's end mark — the gate's right BRACKET — and the cell \
             would then be refused for an identity we had already measured.",
            sample.sandbox
        );
        let evidence = sample
            .sandbox_evidence
            .present()
            .unwrap_or_else(|| panic!("sample {index} must carry the evidence its conclusion rests on"));
        assert!(
            !evidence.is_empty() && evidence.iter().any(|proc| proc.exe.ends_with("/floor")),
            "sample {index} must carry the LATCHED EVIDENCE the identity was established from. Latching only \
             the ANSWER would emit a conclusion the sample's own evidence no longer supports — and the gate \
             REFUSES exactly that (it re-derives the identity from `sandbox_evidence` and refuses a producer \
             whose conclusion contradicts it). Got: {evidence:?}"
        );
    }
    let _ = std::fs::remove_dir_all(&root);
}

/// Wait (against a deadline) until the series holds at least `want` samples; returns how many it holds.
fn wait_for(series: &Path, want: usize, why: &str) -> usize {
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
    loop {
        let lines = std::fs::read_to_string(series)
            .map(|text| text.lines().filter(|line| !line.trim().is_empty()).count())
            .unwrap_or(0);
        if lines >= want {
            return lines;
        }
        assert!(
            std::time::Instant::now() < deadline,
            "{why}: waited 10s for {want} sample(s) in {}, saw {lines}",
            series.display()
        );
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
}

/// PROVES (**the seam, from the GATE's end — THE ROOT-CAUSE TOOTH**): host facts the gate cannot FULLY
/// parse are REFUSED, under EVERY label. A fact it does not understand must fail closed exactly like a
/// fact that is absent.
///
/// The input is the EXACT JSON the OLD collector wrote (`{pre, post}`, no delta, no evidence, no pod UID).
/// The gate's `#[serde(default)]` silently turned the missing `cpu_stat_delta` into `None`, and — because
/// the throttle evidence was only consulted on the spin path — **a backoff cell PUBLISHED on an alibi of
/// nothing**. Confirmed against the built binary: exit 0, with a `CROSS-CHECK … DIVERGES` line printed and
/// then ignored.
///
/// ANTI-FAKE — and note the BACKOFF arm is the one that matters:
///  * the SPIN arm already refused (that path consulted the delta), so a test with only a spin arm would
///    have been GREEN and would have proved nothing;
///  * the BACKOFF arm is the whole finding.
///
/// Both must refuse. A gate that "handles" an unknown schema by defaulting it is not fail-closed — it is
/// fail-open with a comment. **The R2 schema makes this structural**: every evidence field is a non-`Option`
/// tagged enum and `HostFacts` denies unknown fields, so the old document cannot even deserialize.
#[test]
fn l3c_verify_refuses_host_facts_it_cannot_fully_parse() {
    let host = HostFixture::new("cannot-parse");
    let of = throttled("runc-cpu0.5-session-spin", "50000 100000");
    host.write(&of);
    // The OLD producer's document, verbatim, as a line of the series. It is not a HostFacts and must not be
    // read as one.
    let stale = std::fs::read_to_string(fixture("l3c_host_collector_prepost.json")).expect("the stale fixture");
    let one_line: String = stale.split_whitespace().collect::<Vec<_>>().join("");
    std::fs::write(host.facts(of.cell), format!("{one_line}\n")).expect("write the stale-shaped series");

    for (idle, cell) in [
        ("backoff", "l3c_cell_unthrottled.json"),
        ("spin", "l3c_cell_spin_throttled.json"),
    ] {
        let (published, printed) = verify(&fixture(cell), idle, "0.5", &host, &of, &[]);
        assert!(
            !published,
            "host facts the gate cannot fully parse must be REFUSED (idle={idle}). This is the EXACT JSON \
             the old collector wrote — `pre`/`post` samples, no `cpu_stat_delta`. A `#[serde(default)]` \
             turns that into None, and on the backoff path it PUBLISHES a cell with NO quota-bit evidence at \
             all. An unparseable fact must fail closed exactly like an absent one; printed: {printed}"
        );
    }
}

/// PROVES (**a STALE fact defeats the whole gate**): host facts that describe a DIFFERENT CELL are
/// REFUSED. `--expect-cell <name>` pairs the two files.
///
/// ANTI-FAKE: the host facts here are IMPECCABLE — a real quota, real windowed throttling, the right
/// evidence. They are simply about a different cell. A gate that only ever checks fact CONTENT publishes them.
///
/// **And `--expect-cell` is NOT what catches a stale RE-RUN** — see
/// `l3c_producer_consumer_seam.rs::host_facts_bind_to_the_run_not_to_the_cell_name`. WRITE THE RATIO: both
/// sides of this comparison are the cell name, on every run, forever, so it is mathematically invariant to
/// the term that changes (the pod UID). That is what `--expect-pod-uid` is for, and it is a separate flag
/// with a separate test.
#[test]
fn l3c_verify_refuses_host_facts_that_belong_to_a_different_cell() {
    let host = HostFixture::new("different-cell");
    let of = throttled("runc-cpu0.5-session-spin", "50000 100000");
    host.write(&of);

    let (published, printed) = verify(
        &fixture("l3c_cell_spin_throttled.json"),
        "spin",
        "0.5",
        &host,
        &of,
        &["--expect-cell", "gvisor-cpu1.0-session-backoff"],
    );
    assert!(
        !published,
        "host facts naming cell `runc-cpu0.5-session-spin` must be REFUSED when the gate was told to \
         expect `gvisor-cpu1.0-session-backoff`. The facts are impeccable — real quota, real throttling, \
         right evidence — they are just about a DIFFERENT MEASUREMENT; printed: {printed}"
    );
    assert!(
        printed.to_lowercase().contains("cell"),
        "the refusal must NAME the cell mismatch; printed: {printed}"
    );

    // The matching case must still PUBLISH — otherwise the flag is just a way to refuse everything.
    let (published, printed) = verify(&fixture("l3c_cell_spin_throttled.json"), "spin", "0.5", &host, &of, &[]);
    assert!(
        published,
        "the same cell with MATCHING host facts must PUBLISH — a gate that refuses regardless of the \
         binding is not checking the binding; printed: {printed}"
    );
}

/// PROVES (the collector's REAL output actually WORKS through the gate, and the evidence in it is really
/// CONSULTED): a host-facts series carrying the collector's exact key set is consumed, and the throttle
/// evidence inside it decides the verdict.
///
/// This is the positive half of the seam. Without it, "refuse what you cannot parse" could be satisfied by
/// a gate that refuses the collector's output too — which would be fail-closed and useless.
///
/// ANTI-FAKE: two series differing ONLY in the WINDOWED `nr_throttled` must produce OPPOSITE verdicts for
/// the same spin cell. That is what proves the gate reads the delta out of the document rather than parsing
/// it and ignoring it. **Both series carry the SAME pod-lifetime BOOT counters (95 throttled periods before
/// the window even opened)**, so a gate reading the LIFETIME absolute would publish BOTH — and the
/// naive-cell trap would be a rubber stamp.
#[test]
fn the_gate_consumes_the_collectors_real_output_and_reads_the_evidence_in_it() {
    let cell = fixture("l3c_cell_spin_throttled.json");

    let bit = HostFixture::new("evidence-read-bit");
    let of_bit = throttled("runc-cpu0.5-session-spin", "50000 100000");
    bit.write(&of_bit);
    let (published, printed) = verify(&cell, "spin", "0.5", &bit, &of_bit, &[]);
    assert!(
        published,
        "the collector's REAL output — every key it emits, including the ones the gate does not gate on — \
         must parse and PUBLISH an authentic cell. If this refuses, the gate is fail-closed against its own \
         producer and nothing can ever ship; printed: {printed}"
    );

    let never = HostFixture::new("evidence-read-never");
    let of_never = unthrottled("runc-cpu0.5-session-spin", "50000 100000");
    never.write(&of_never);
    let (published, printed) = verify(&cell, "spin", "0.5", &never, &of_never, &[]);
    assert!(
        !published,
        "…and the evidence INSIDE that document must really be CONSULTED. The only difference between this \
         series and the one above is the WINDOWED `nr_throttled` (0 instead of 297) — the pod-lifetime \
         counters are identical, and both pods throttled 95 periods AT BOOT. Same cell, same label, opposite \
         verdict: the naive-cell trap must fire from the collector's OWN windowed delta. If this publishes, \
         the gate parsed the document and then ignored what it said; printed: {printed}"
    );
}

/// PROVES (**P0 — THE GATE KILLS ITS OWN CONTROL CELL**): the cpu=2.0 UNTHROTTLED CONTROL publishes, and
/// a CONTAMINATED control is refused. `--label-expect-throttle <yes|no>` pre-registers what the cell is
/// FOR, and the gate refuses a CONTRADICTION — symmetrically.
///
/// The bug this closes: the naive-cell trap refuses ANY spin cell that recorded zero throttling. But
/// **cpu=2.0 IS the unthrottled control** — it was added to the matrix deliberately so that it would NOT
/// throttle, because it is the only thing that separates VENUE cost (the container itself) from QUOTA cost
/// (the CFS limit). Every 2.0-CPU spin cell would have died, and with them the control that makes the
/// entire matrix interpretable. The safety check ate the experiment.
///
/// The fix makes the gate STRONGER, not weaker, because it is symmetric:
///  * `expect=yes` + zero throttling ⇒ REFUSE (the naive-cell trap: the quota never bit).
///  * `expect=no` + throttling observed ⇒ REFUSE. **The control was CONTAMINATED.**
///  * agreement ⇒ PUBLISH.
///
/// ANTI-FAKE: all three arms use the SAME 2.0-CPU cell artifact; only the host evidence and the
/// pre-registered expectation move. A gate that hard-codes "zero throttling is always suspicious" fails the
/// control arm; a gate that hard-codes "2.0 cells are exempt" fails the contaminated arm.
///
/// **And every arm's pod THROTTLED 95 PERIODS AT BOOT** (the D3 fixture carries the real BOOT counters), so
/// a gate reading the pod-LIFETIME counter refuses the control as contaminated and the experiment dies
/// anyway — for a completely different reason. That is the R1 P0, and this test now covers it too.
#[test]
fn l3c_verify_publishes_the_unthrottled_control_and_refuses_a_contaminated_one() {
    let control = fixture("l3c_cell_control_2cpu.json");

    // (a) THE CONTROL, doing exactly what a control is for: 2.0 CPU, spin, and it never throttled.
    let clean = HostFixture::new("control-clean");
    let of_clean = unthrottled("runc-cpu2.0-session-spin", "200000 100000");
    clean.write(&of_clean);
    let (published, printed) = verify(
        &control,
        "spin",
        "2.0",
        &clean,
        &of_clean,
        &["--label-expect-throttle", "no"],
    );
    assert!(
        published,
        "THE UNTHROTTLED CONTROL MUST PUBLISH. cpu=2.0 exists precisely so it will NOT throttle — it is \
         what separates VENUE cost from QUOTA cost, and without it the matrix cannot be interpreted at \
         all. The naive-cell trap would refuse every spin cell with zero throttling, and a LIFETIME-reading \
         gate would refuse it as CONTAMINATED (its pod throttled 95 periods at boot): the safety check eats \
         the experiment, twice; printed: {printed}"
    );

    // (b) THE CONTAMINATED CONTROL — the new direction. It was supposed to run free; something throttled it
    //     DURING THE WINDOW.
    let dirty = HostFixture::new("control-contaminated");
    let mut of_dirty = Host::new(
        "runc-cpu2.0-session-spin",
        hostfacts::RUNC,
        "200000 100000",
        conclave_bench::hostfacts::CgroupCounters {
            usage_usec: 19_100_000,
            nr_periods: 300,
            nr_throttled: 37,
            throttled_usec: 410_000,
        },
    );
    of_dirty.pod_uid = POD_UID;
    dirty.write(&of_dirty);
    let (published, printed) = verify(
        &control,
        "spin",
        "2.0",
        &dirty,
        &of_dirty,
        &["--label-expect-throttle", "no"],
    );
    assert!(
        !published,
        "a CONTAMINATED control must be REFUSED: this cell pre-registered `expect-throttle no`, and the \
         host observed 37 throttled periods INSIDE ITS MEASUREMENT WINDOW. Something took CPU from a cell \
         that was supposed to run free, so it is NOT a control — and subtracting venue cost using it would \
         silently corrupt every comparison in the matrix; printed: {printed}"
    );
    assert!(
        printed.to_lowercase().contains("throttl"),
        "the refusal must NAME the contaminated throttling; printed: {printed}"
    );

    // (c) The naive-cell trap itself, now stated as a pre-registered expectation rather than a guess.
    let trap = HostFixture::new("control-trap");
    let of_trap = unthrottled("runc-cpu0.5-session-spin", "50000 100000");
    trap.write(&of_trap);
    let (published, printed) = verify(
        &fixture("l3c_cell_unthrottled.json"),
        "spin",
        "0.5",
        &trap,
        &of_trap,
        &["--label-expect-throttle", "yes"],
    );
    assert!(
        !published,
        "and the original trap must still fire: a 0.5-CPU spin cell that pre-registered `expect-throttle \
         yes` and recorded ZERO throttling ACROSS ITS WINDOW is refused — the quota never bit while the loop \
         ran; printed: {printed}"
    );
}

/// PROVES (**a junk curve is not a measurement**): a cell whose curve elements are not curve points is
/// REFUSED at PARSE — not counted as evidence.
///
/// The security seat made the gate PUBLISH `curve: [null, "not a measurement", {"lol": 1}]`, because the
/// curve was typed `Vec<serde_json::Value>` and "has a measurement" meant `!curve.is_empty()`. Three junk
/// elements counted as three data points and the cell exited 0.
///
/// ANTI-FAKE: this fixture is byte-identical to the authentic publishing cell except for the curve, so
/// nothing but the curve can be responsible for the refusal.
#[test]
fn l3c_verify_refuses_a_cell_whose_curve_is_not_a_measurement() {
    let host = HostFixture::new("junk-curve");
    let of = throttled("runc-cpu0.5-session-spin", "50000 100000");
    host.write(&of);

    let (published, printed) = verify(&fixture("l3c_cell_junk_curve.json"), "spin", "0.5", &host, &of, &[]);
    assert!(
        !published,
        "a curve of `[null, \"not a measurement\", {{\"lol\": 1}}]` is not three data points — it is no \
         data at all, and the cell must be REFUSED at parse. A gate whose measurement test is \
         `!curve.is_empty()` counts junk as evidence: length is not a measure of meaning; printed: {printed}"
    );
}

/// PROVES (**`--label-idle none` is a LABEL, not a BYPASS**): the 18 ring/framed/tcp cells have no duty
/// loop, so spin-vs-park is meaningless for them — but every OTHER check must still run at full strength.
///
/// This is the shape of hole that a new enum value quietly opens: `none` is added so the throttle trap can
/// be skipped, and the quota check, the sandbox check and the measurement check get skipped with it,
/// because they all live behind the same match arm. Then a third of the matrix is authenticated by a label
/// that means "don't look".
///
/// ANTI-FAKE, three arms, each a different check:
///  * an authentic `none` cell ⇒ PUBLISH (otherwise `none` is just a way to refuse everything);
///  * NO QUOTA ATTACHED under `none` ⇒ still REFUSE (the M5 trap does not care about duty loops);
///  * a SANDBOX MISMATCH under `none` ⇒ still REFUSE (hypothesis (b) needs the sandbox identity of EVERY
///    cell, including the ring cells that isolate the syscall-free control).
#[test]
fn l3c_verify_treats_label_idle_none_as_a_label_not_a_bypass() {
    let ring = fixture("l3c_cell_ring_no_idle.json");

    let ok = HostFixture::new("idle-none-authentic");
    let of_ok = throttled("runc-cpu0.5-ring", "50000 100000");
    ok.write(&of_ok);
    let (published, printed) = verify(&ring, "none", "0.5", &ok, &of_ok, &[]);
    assert!(
        published,
        "an authentic ring cell (no duty loop ⇒ `--label-idle none`) must PUBLISH — the spin-vs-park trap \
         does not apply to a probe that has no duty loop; printed: {printed}"
    );

    // NO QUOTA ATTACHED: the M5 trap. Note nr_periods is 0 across the window — which is PHYSICS when there
    // is no quota (no CFS accounting period exists), so the D4 periods tooth correctly does not fire and the
    // refusal below can only be about the quota.
    let unquotad = HostFixture::new("idle-none-no-quota");
    let mut of_unquotad = Host::new(
        "runc-cpu0.5-ring",
        hostfacts::RUNC,
        "max",
        conclave_bench::hostfacts::CgroupCounters {
            usage_usec: 19_800_000,
            nr_periods: 0,
            nr_throttled: 0,
            throttled_usec: 0,
        },
    );
    of_unquotad.pod_uid = POD_UID;
    unquotad.write(&of_unquotad);
    let (published, printed) = verify(&ring, "none", "0.5", &unquotad, &of_unquotad, &[]);
    assert!(
        !published,
        "`none` must not switch off the QUOTA check: a cell labelled cpu=0.5 whose host cpu.max is `max` \
         has no quota attached (the M5 trap) and must be REFUSED whatever its idle strategy. `none` means \
         `this probe has no duty loop`, not `do not look`; printed: {printed}"
    );

    let sandboxed = HostFixture::new("idle-none-sandbox");
    let of_sandboxed = gvisor(throttled("runc-cpu0.5-ring", "50000 100000"));
    sandboxed.write(&of_sandboxed);
    let (published, printed) = verify(&ring, "none", "0.5", &sandboxed, &of_sandboxed, &[]);
    assert!(
        !published,
        "`none` must not switch off the SANDBOX check either: this cell is labelled runc and the HOST \
         KERNEL's exe links say every process in its cgroup is /usr/local/bin/runsc. Hypothesis (b) is \
         decided by knowing which sandbox ran EVERY cell — including the ring cells, which are the \
         syscall-free control for exactly that comparison; printed: {printed}"
    );
}

/// PROVES (**P2-8 — the coverage hole that hid a fabricated finding**): the second witness is derived from
/// the **HOST's** `usage_usec`, never the pod's — and the gate can tell **"the kernel said ZERO"** from
/// **"the kernel said NOTHING."**
///
/// Two distinct holes, one test:
///
/// **(1) HOST-DERIVED, NEVER POD-SUBSTITUTED.** The in-pod `usage_usec` was read from inside the sandbox,
/// so for a gVisor cell it is the alibi again — and it CANCELS as evidence. The witness must be re-derived
/// from the host's figure. The two numbers are rigged so the arithmetic tells them apart: the host's
/// 19 800 000 µs over 55 091 200 iterations derives **359 ns**; the pod's 9 900 000 µs derives **179 ns**. A
/// gate that quietly falls back to the pod's number prints 179 and fails. Nothing but the arithmetic can
/// produce 359 — it cannot be pattern-matched or defaulted into existence.
///
/// **(2) ABSENT ≠ ZERO.** `usage_usec: 0` means the kernel accounted NO CPU to this cgroup across the
/// window — for a SPIN cell that is a screaming anomaly (the loop ran; where did the CPU go?). A MISSING
/// `usage_usec` means the kernel was never asked, or never answered. Collapsing the two — the classic
/// `unwrap_or(0)` — turns "we have no evidence" into "we have evidence of nothing", and the anomaly vanishes
/// into a plausible-looking zero.
///
/// ANTI-FAKE, and it is deliberately FORMAT-INDEPENDENT: the zero arm and the absent arm differ ONLY in
/// whether `usage_usec` is present. If the gate conflates them, **its output for the two is byte-identical**
/// — and that is exactly what this test asserts cannot happen. It does not care HOW the gate words the
/// distinction, only that it makes one.
///
/// (R2: the absent arm is now a PARSE REFUSAL — `usage_usec` is a non-`Option` field of a
/// `deny_unknown_fields` struct — while the zero arm is a PHYSICS refusal that names the impossible number.
/// Two different refusals, which is exactly what "these are two different facts" means.)
#[test]
fn the_second_witness_is_host_derived_and_absent_is_not_zero() {
    let cell = fixture("l3c_cell_cadence_witness.json");
    let cadence_cell = "runc-cpu0.5-cadence-spin";
    let witness = conclave_bench::hostfacts::CgroupCounters {
        usage_usec: 19_800_000,
        nr_periods: 300,
        nr_throttled: 297,
        throttled_usec: 14_500_000,
    };

    // (1) The witness is derived from the HOST's usage_usec.
    let host = HostFixture::new("witness-host-derived");
    let mut of = Host::new(cadence_cell, hostfacts::RUNC, "50000 100000", witness);
    of.pod_uid = POD_UID;
    host.write(&of);
    let (_published, printed) = verify(&cell, "spin", "0.5", &host, &of, &["--label-expect-throttle", "yes"]);
    assert!(
        printed.contains("359"),
        "the second witness must be derived from the HOST's usage_usec: 19 800 000 µs over 55 091 200 \
         iterations is 359 ns/iteration. Nothing but that arithmetic produces 359 — it cannot be \
         defaulted or pattern-matched into existence; printed: {printed}"
    );
    assert!(
        !printed.contains("179") && !printed.contains("180"),
        "and it must NEVER fall back to the IN-POD usage_usec (9 900 000 µs ⇒ 179 ns). That figure was \
         read from INSIDE the sandbox — for a gVisor cell it is the alibi again, and as evidence it \
         cancels. The in-pod witness is a DISCLOSED CROSS-CHECK and can never be substituted for the \
         host's; printed: {printed}"
    );

    // (2) "The kernel said ZERO" and "the kernel said NOTHING" must not be the same thing.
    let zero = HostFixture::new("witness-zero");
    let mut of_zero = Host::new(
        cadence_cell,
        hostfacts::RUNC,
        "50000 100000",
        conclave_bench::hostfacts::CgroupCounters {
            usage_usec: 0,
            ..witness
        },
    );
    of_zero.pod_uid = POD_UID;
    zero.write(&of_zero);
    let (_p, zero_said) = verify(
        &cell,
        "spin",
        "0.5",
        &zero,
        &of_zero,
        &["--label-expect-throttle", "yes"],
    );

    // The SAME document with `usage_usec` REMOVED — a real mutation of the producer's own bytes, not a
    // hand-written mirror of what we imagine the producer emits.
    let absent = HostFixture::new("witness-absent");
    let mut of_absent = Host::new(cadence_cell, hostfacts::RUNC, "50000 100000", witness);
    of_absent.pod_uid = POD_UID;
    absent.write_mutated(&of_absent, |value| {
        remove_key(value, "usage_usec");
    });
    let (_p, nothing_said) = verify(
        &cell,
        "spin",
        "0.5",
        &absent,
        &of_absent,
        &["--label-expect-throttle", "yes"],
    );

    assert_ne!(
        zero_said, nothing_said,
        "ABSENT is not ZERO. `usage_usec: 0` says the kernel accounted NO CPU across the window — for a \
         SPIN cell that is a screaming anomaly (the loop ran; where did the CPU go?). A MISSING \
         `usage_usec` says the kernel was never asked, or never answered. Collapsing them (`unwrap_or(0)`) \
         turns `we have no evidence` into `we have evidence of nothing`, and the anomaly disappears into a \
         plausible zero. The gate's output for these two host documents is IDENTICAL, so it cannot tell \
         them apart.\n\nZERO said:\n{zero_said}\nNOTHING said:\n{nothing_said}"
    );
    assert!(
        !nothing_said.contains("179") && !nothing_said.contains("180"),
        "and when the host says NOTHING, the gate must not quietly substitute the pod's number; \
         printed: {nothing_said}"
    );
}

/// Recursively REMOVE `key` wherever it appears in the producer's document.
fn remove_key(value: &mut Value, key: &str) {
    match value {
        Value::Object(map) => {
            map.remove(key);
            for (_, child) in map.iter_mut() {
                remove_key(child, key);
            }
        }
        Value::Array(items) => items.iter_mut().for_each(|item| remove_key(item, key)),
        _ => {}
    }
}
