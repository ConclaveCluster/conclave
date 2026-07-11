//! S0.2 AC3 + AC6 + AC7 — the UDP-loopback floor proven END-TO-END through the
//! production entry point, the `floor` binary, plus the committed-baseline structural
//! test.
//!
//! These are the deliverable tests: they invoke `floor --probe udp` exactly the way a
//! real caller (and the D10 baseline-recording step) does, and assert ONLY on
//! outside-observable effects — the process exit code, the JSON artifact `floor`
//! writes, and the `RUN VALID` machine lines it prints. No harness internal is
//! inspected; the artifact is read back through the SAME public `drift::load` the
//! drift gate uses, so a divergence between what `floor` writes and what the gate
//! reads is caught here.
//!
//! Data source proven wired (design "production data SOURCE"): the production
//! `UdpProbe` (a real cross-thread UDP-loopback round-trip generating monotonic
//! tokens) → `harness::run_probe` (open-loop, CO-corrected sweep) → `RunArtifact` JSON
//! on disk + `RUN VALID/INVALID` stdout + exit code. If any link in that pipeline is a
//! stub, or `--probe udp` is wired to the wrong probe, the assertions below fail (the
//! metric would not be `udp-loopback-rt`).
//!
//! The e2e tests drive a REAL LOCAL run and pass on the dev box (loopback UDP works
//! everywhere). The COMMITTED-baseline test additionally enforces D10 authenticity
//! IN-BAND — it keys on the `linux` OS marker `floor` stamps on the authoritative
//! Graviton and rejects the dev scaffold — so it is INTENDED-RED on the darwin dev box
//! and goes green only once the operator records the real baseline on the D10
//! environment (a dev-box tail is not D10-authoritative).
//!
//! The binary paths are resolved at compile time by `CARGO_BIN_EXE_floor` /
//! `CARGO_BIN_EXE_drift-gate`; the committed baseline is resolved from
//! `CARGO_MANIFEST_DIR`. This file compiles once `conclave_bench::probes::udp` exists
//! and `floor` accepts `--probe udp` — the intended RED until Step 3 lands them.

use std::path::{Path, PathBuf};
use std::process::Command;

use conclave_bench::drift::{self, CurvePoint, RunArtifact};

// Shared cross-binary floor-spawn serializer (DEBT-3, Prong 2). The `#[path]` form is the
// standard Rust idiom for a module SHARED across integration-test files: it avoids `common`
// being compiled as its own test binary while every floor-spawning helper holds the lock.
#[path = "common/mod.rs"]
mod common;

/// The metric id the UDP-loopback floor records under (design `UDP_METRIC`). Hard-coded
/// as a literal here so the test does not depend on the const's visibility and CATCHES
/// a `--probe udp` arm wired to the wrong probe (it would emit `inproc-ring-rt`).
const UDP_METRIC: &str = "udp-loopback-rt";

/// Samples per rate. Small enough to keep the sweep fast on a shared dev box (each
/// sample is a real syscall round-trip), large enough that the tail percentiles are
/// well defined. Percentile ORDERING holds for any n, so a small n does not weaken the
/// structural assertions.
const N: u64 = 2000;

/// A unique temp path for a `floor --out` artifact, keyed by test name + pid so
/// parallel test binaries never collide. Dependency-free (no `tempfile`).
fn out_path(tag: &str) -> PathBuf {
    std::env::temp_dir().join(format!("conclave-floor-udp-{}-{}-{tag}.json", std::process::id(), N))
}

/// Invokes `floor --probe udp` and returns `(success, stdout, stderr)`.
fn run_floor(out: &Path, env_note: &str, run_id: &str) -> (bool, String, String) {
    // Serialize this floor spawn across the whole test suite (DEBT-3): the NAMED guard lives
    // until the helper returns, holding the cross-binary lock across `.output()` so no other
    // `floor` process runs concurrently and oversubscribes the box.
    let _serial = common::floor_serial();
    let output = Command::new(env!("CARGO_BIN_EXE_floor"))
        .args([
            "--probe",
            "udp",
            "--out",
            out.to_str().unwrap(),
            "--n",
            &N.to_string(),
            "--env-note",
            env_note,
            "--run",
            run_id,
        ])
        .output()
        .expect("floor binary must be invocable");
    (
        output.status.success(),
        String::from_utf8_lossy(&output.stdout).into_owned(),
        String::from_utf8_lossy(&output.stderr).into_owned(),
    )
}

/// Extracts the value of `key=` from a whitespace-delimited machine line.
fn kv<'a>(line: &'a str, key: &str) -> Option<&'a str> {
    let needle = format!("{key}=");
    line.split_whitespace().find_map(|tok| tok.strip_prefix(&needle))
}

/// Asserts a single curve point's percentiles are monotonically non-decreasing —
/// the definitional property of a correct tail summary.
fn assert_tail_ordered(p: &CurvePoint, ctx: &str) {
    assert!(
        p.min <= p.p99 && p.p99 <= p.p99_9 && p.p99_9 <= p.p99_99 && p.p99_99 <= p.p99_999 && p.p99_999 <= p.max,
        "{ctx}: percentiles must be ordered min<=p99<=p99.9<=p99.99<=p99.999<=max, got \
         min={} p99={} p99_9={} p99_99={} p99_999={} max={}",
        p.min,
        p.p99,
        p.p99_9,
        p.p99_99,
        p.p99_999,
        p.max
    );
}

/// PROVES (AC3, the deliverable): a real UDP-loopback run driven through `floor
/// --probe udp` writes a `valid:true` artifact whose curve is non-empty, ascending by
/// offered rate, tail-ordered per point, carries exactly `n` samples per admitted
/// point, ties `max_throughput_ops_per_sec` to the top sustained rate, is tagged with
/// the `udp-loopback-rt` metric in `ns`, and names its provenance (harness +
/// environment + run).
///
/// ANTI-FAKE: every asserted value is produced by the real pipeline, not by the test.
/// An empty-stub `floor` cannot write a non-empty ascending curve; a phantom that
/// emits canned numbers cannot make `n == 2000` per point AND tie
/// `max_throughput_ops_per_sec` to `curve.last().offered_ops_per_sec` AND pass tail
/// ordering AND echo back the `--env-note`/`--run` I passed in `provenance`. The
/// `metric == "udp-loopback-rt"` assertion catches a `--probe udp` arm that was
/// copy-pasted to run the ring probe. Reusing the SAME `drift::load` the gate uses
/// means a schema the gate could not parse fails here too.
///
/// The `success` assertion requires the grid's lowest offered rate to be SUSTAINABLE
/// on the dev box (the design commits that the local UDP-loopback run is valid); a
/// failure here means either the pipeline is incomplete/stubbed OR the committed grid's
/// lowest rate has no dev-box headroom — its diagnostic names both so a red is
/// self-explaining.
#[test]
fn floor_udp_run_writes_a_valid_tail_ordered_ascending_curve() {
    let out = out_path("deliverable");
    let env_note = "s0.2-behavioral-test darwin-dev-box";
    let run_id = "s0.2-floor-udp-e2e-deliverable";

    let (success, stdout, stderr) = run_floor(&out, env_note, run_id);
    assert!(
        success,
        "floor --probe udp must exit zero on a real UDP-loopback run (the grid's \
         lowest offered rate must sustain on the dev box); a non-zero exit means the \
         pipeline is stubbed/incomplete OR the committed grid's lowest rate has no \
         dev-box headroom. stdout: {stdout}\nstderr: {stderr}"
    );

    let artifact: RunArtifact = drift::load(&out).unwrap_or_else(|e| {
        panic!("floor's --out artifact must load through the same drift::load the gate uses: {e:?}")
    });
    let _ = std::fs::remove_file(&out);

    assert_eq!(
        artifact.metric, UDP_METRIC,
        "AC3 metric id (udp-loopback-rt, not the ring)"
    );
    assert_eq!(artifact.unit, "ns", "UDP round-trip latency is in ns");
    assert!(
        artifact.valid,
        "a run that sustained at least its lowest rate must be valid:true"
    );
    assert!(
        !artifact.curve.is_empty(),
        "a valid UDP run must have a non-empty curve"
    );

    // Ascending by offered rate, tail-ordered per point, exactly N samples per point.
    let mut prev_rate = 0u64;
    for point in &artifact.curve {
        assert!(
            point.offered_ops_per_sec > prev_rate,
            "curve must be strictly ascending by offered_ops_per_sec; saw {} after {}",
            point.offered_ops_per_sec,
            prev_rate
        );
        prev_rate = point.offered_ops_per_sec;
        assert_eq!(
            point.n, N,
            "each admitted point must carry exactly the requested {N} samples"
        );
        assert_tail_ordered(point, &format!("rate {}", point.offered_ops_per_sec));
    }

    // max_throughput_ops_per_sec is the top SUSTAINED offered rate == the last curve rate.
    let top_rate = artifact.curve.last().unwrap().offered_ops_per_sec;
    assert_eq!(
        artifact.max_throughput_ops_per_sec, top_rate,
        "max_throughput_ops_per_sec must equal the highest sustained offered rate in the curve"
    );

    // Provenance (D3): harness + environment + run all present, and the run/env-note
    // I supplied round-tripped into the artifact.
    assert!(
        !artifact.provenance.harness.is_empty(),
        "provenance.harness must name the harness"
    );
    assert!(
        artifact.provenance.environment.contains("s0.2-behavioral-test"),
        "provenance.environment must carry the --env-note: {}",
        artifact.provenance.environment
    );
    assert!(
        artifact.provenance.run.contains("s0.2-floor-udp-e2e-deliverable"),
        "provenance.run must carry the --run id: {}",
        artifact.provenance.run
    );
}

/// PROVES (AC3, the machine line): every `RUN VALID` line `floor --probe udp` prints
/// agrees with the artifact it writes — same metric, and the same `p99_9` at the same
/// `offered_ops_per_sec`.
///
/// ANTI-FAKE: the stdout line and the JSON artifact are two independently emitted
/// views of one run; an implementation that hard-codes a passing `RUN VALID` line (or
/// that computes the printed tail differently from the recorded one) diverges and
/// fails the cross-check. There must be at least one `RUN VALID` line, so a `floor`
/// that never prints the validity-gate output fails too. The metric on each line must
/// be `udp-loopback-rt`, catching a mis-wired probe.
#[test]
fn floor_udp_stdout_run_valid_lines_match_the_written_artifact() {
    let out = out_path("machineline");
    let (success, stdout, stderr) = run_floor(&out, "s0.2-machine-line", "s0.2-floor-udp-e2e-line");
    assert!(
        success,
        "floor --probe udp must succeed; stdout: {stdout}\nstderr: {stderr}"
    );

    let artifact: RunArtifact = drift::load(&out).unwrap_or_else(|e| panic!("floor --out must load: {e:?}"));
    let _ = std::fs::remove_file(&out);

    let valid_lines: Vec<&str> = stdout.lines().filter(|l| l.contains("RUN VALID")).collect();
    assert!(
        !valid_lines.is_empty(),
        "floor must print a `RUN VALID` line per sustained rate; stdout:\n{stdout}"
    );

    let mut cross_checked = 0usize;
    for line in valid_lines {
        assert_eq!(
            kv(line, "metric"),
            Some(UDP_METRIC),
            "each RUN VALID line must name the udp-loopback-rt metric: {line}"
        );
        let rate: u64 = kv(line, "offered_ops_per_sec")
            .unwrap_or_else(|| panic!("RUN VALID line missing offered_ops_per_sec: {line}"))
            .parse()
            .unwrap_or_else(|_| panic!("offered_ops_per_sec not an integer: {line}"));
        let p99_9: u64 = kv(line, "p99_9")
            .unwrap_or_else(|| panic!("RUN VALID line missing p99_9: {line}"))
            .parse()
            .unwrap_or_else(|_| panic!("p99_9 not an integer: {line}"));

        let point = artifact
            .curve
            .iter()
            .find(|p| p.offered_ops_per_sec == rate)
            .unwrap_or_else(|| panic!("RUN VALID rate {rate} has no matching curve point"));
        assert_eq!(
            point.p99_9, p99_9,
            "the printed p99_9 at rate {rate} must equal the artifact's recorded p99_9"
        );
        cross_checked += 1;
    }
    assert!(
        cross_checked > 0,
        "at least one RUN VALID line must cross-check against the artifact"
    );
}

/// PROVES (the co-equal drift oracle for this peer floor): the artifact `floor --probe
/// udp` writes is a USABLE baseline — it round-trips through the real `drift-gate`
/// binary, which accepts it (exit zero via `NoBaseline`) precisely because it is
/// `valid:true` and well-formed. This is a PEER floor to the ring (a distinct metric),
/// so there is no prior baseline to diff against; the NoBaseline pass IS this slice's
/// drift oracle (the D4 regression teeth are proven metric-agnostically in F7's
/// `drift_diff.rs`, not re-derived per floor).
///
/// ANTI-FAKE: `drift::diff(None, candidate)` returns `InvalidCandidate` (exit
/// non-zero) for a `valid:false` candidate and errors on malformed JSON. So a `floor`
/// that writes a `valid:false`, truncated, or schema-divergent artifact makes
/// `drift-gate` exit non-zero and fails this test. This closes the emitter↔consumer
/// contract behaviorally, through both real binaries — the exact `--candidate`
/// invocation `just ci` will add for the UDP baseline.
#[test]
fn floor_udp_output_is_a_valid_baseline_the_drift_gate_accepts() {
    let out = out_path("diffable");
    let (success, stdout, stderr) = run_floor(&out, "s0.2-diffable", "s0.2-floor-udp-e2e-diffable");
    assert!(
        success,
        "floor --probe udp must succeed; stdout: {stdout}\nstderr: {stderr}"
    );

    let gate = Command::new(env!("CARGO_BIN_EXE_drift-gate"))
        .args(["--candidate", out.to_str().unwrap()])
        .output()
        .expect("drift-gate binary must be invocable");
    let _ = std::fs::remove_file(&out);

    let printed = format!(
        "{}{}",
        String::from_utf8_lossy(&gate.stdout),
        String::from_utf8_lossy(&gate.stderr)
    );
    assert!(
        gate.status.success(),
        "the artifact floor --probe udp writes must be accepted by drift-gate as a \
         valid, well-formed candidate (NoBaseline pass); a valid:false or malformed \
         artifact would be rejected. printed: {printed}"
    );
}

/// PROVES (AC6 + D10 authenticity): the COMMITTED UDP baseline exists on the non-test
/// path `bench/baselines/udp-loopback-rt.json`, is STRUCTURALLY a valid, diffable
/// baseline — right metric/unit, valid:true, a non-empty ascending tail-ordered curve,
/// throughput tied to the top rate, and non-empty provenance (harness + environment +
/// run) — is accepted by `drift-gate` (the file `just ci` diffs must be a valid
/// candidate), AND was recorded on the D10-authoritative Graviton (linux/aarch64), not a
/// dev box.
///
/// SCOPE + TEETH: the structural assertions enforce validity + the PRESENCE of
/// provenance. Authenticity is now enforced IN-BAND (no longer left to the out-of-band
/// honor system, and symmetric with the ring committed-baseline test): the environment
/// must carry the POSITIVE `linux` AND `aarch64` markers that `floor` stamps from
/// `std::env::consts::{OS,ARCH}` on the Graviton. The CONJUNCTION names the ARM-Linux
/// Graviton class — `linux` alone would also match a linux dev box, and `aarch64` alone
/// an Apple-Silicon dev box (the macos dev box stamps `macos aarch64`, never `darwin` —
/// FIND-1-3) — without brittly pinning the `c7g` instance type (D10: the config is frozen
/// but revisable). The environment must ALSO NOT carry the loud dev-scaffold markers. This
/// is the "no fabricated numbers" spine (SPEC §8 D3/D10) on the gate ladder: an accidental
/// scaffold-overwrite of the committed baseline fails `just test`/`just ci`, not merely
/// review. (A deliberately hand-forged linux/aarch64-labeled JSON could still pass — the
/// teeth defend against the ACCIDENTAL dev-box overwrite, the real risk, not a malicious
/// forge.)
///
/// INTENDED RED on the darwin dev scaffold: its environment is `macos` and carries the
/// loud `DEV-SCAFFOLD` / `NOT-D10-AUTHORITATIVE` markers, so the D10-authenticity
/// assertions fail BY DESIGN until the operator records the real baseline on the D10 box
/// via `just record-baseline udp bench/baselines/udp-loopback-rt.json` (mirrors the S0.1
/// committed-ring-baseline test's intended RED).
#[test]
fn committed_udp_baseline_is_a_real_valid_usable_artifact() {
    let baseline_path = Path::new(env!("CARGO_MANIFEST_DIR")).join("baselines/udp-loopback-rt.json");

    let artifact: RunArtifact = drift::load(&baseline_path).unwrap_or_else(|e| {
        panic!(
            "the committed AC6 baseline {} must exist and load (produce it with \
             `just record-baseline udp bench/baselines/udp-loopback-rt.json`, the \
             two-stage median-of-medians cloud recording): {e:?}",
            baseline_path.display()
        )
    });

    assert_eq!(
        artifact.metric, UDP_METRIC,
        "committed baseline metric id (udp-loopback-rt)"
    );
    assert_eq!(artifact.unit, "ns", "committed baseline unit");
    assert!(artifact.valid, "the committed baseline must be valid:true");
    assert!(
        !artifact.curve.is_empty(),
        "the committed baseline must have a non-empty curve"
    );

    let mut prev_rate = 0u64;
    for point in &artifact.curve {
        assert!(
            point.offered_ops_per_sec > prev_rate,
            "committed baseline curve must be strictly ascending by offered_ops_per_sec"
        );
        prev_rate = point.offered_ops_per_sec;
        assert!(point.n > 0, "each committed point must carry samples");
        assert_tail_ordered(point, &format!("committed rate {}", point.offered_ops_per_sec));
    }
    assert_eq!(
        artifact.max_throughput_ops_per_sec,
        artifact.curve.last().unwrap().offered_ops_per_sec,
        "committed baseline max_throughput_ops_per_sec must equal its top sustained rate"
    );

    // D3: provenance names harness + environment + run — no anonymous numbers.
    assert!(
        !artifact.provenance.harness.is_empty(),
        "committed baseline must name its harness"
    );
    assert!(
        !artifact.provenance.environment.is_empty(),
        "committed baseline must name its environment (the D10 cloud baseline box)"
    );

    // D10 authenticity (in-band teeth): the committed baseline must be the real recording
    // on the authoritative ARM-Linux Graviton (linux AND aarch64 — the conjunction names
    // the Graviton class; aarch64 alone would also match an Apple-Silicon dev box, linux
    // alone a linux dev box), NOT a dev-box scaffold. `floor` stamps std::env::consts::{OS,
    // ARCH} into the environment. This puts the "no fabricated numbers" spine (SPEC §8
    // D3/D10) on the gate ladder: an accidental scaffold-overwrite fails `just test`/`just
    // ci`, not merely review. (A deliberately hand-forged linux/aarch64-labeled JSON could
    // still pass — the teeth defend against the ACCIDENTAL dev-box overwrite, the real risk.)
    assert!(
        artifact.provenance.environment.contains("linux") && artifact.provenance.environment.contains("aarch64"),
        "the committed AC6 baseline must be recorded on the D10 authoritative ARM-Linux \
         Graviton (linux/aarch64), not a dev box; got environment: {}",
        artifact.provenance.environment
    );
    assert!(
        !artifact.provenance.environment.contains("DEV-SCAFFOLD")
            && !artifact.provenance.environment.contains("NOT-D10-AUTHORITATIVE"),
        "the committed baseline must be the real D10 recording, not a dev scaffold; got: {}",
        artifact.provenance.environment
    );

    assert!(
        !artifact.provenance.run.is_empty(),
        "committed baseline must name its run id"
    );

    // The file `just ci` diffs against must be an accepted candidate (NoBaseline pass).
    let gate = Command::new(env!("CARGO_BIN_EXE_drift-gate"))
        .args(["--candidate", baseline_path.to_str().unwrap()])
        .output()
        .expect("drift-gate binary must be invocable");
    assert!(
        gate.status.success(),
        "the committed baseline must be a valid, diffable artifact (drift-gate \
         NoBaseline pass); printed: {}{}",
        String::from_utf8_lossy(&gate.stdout),
        String::from_utf8_lossy(&gate.stderr)
    );
}
