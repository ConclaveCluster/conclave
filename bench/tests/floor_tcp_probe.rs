//! L3.0-AC1 + AC3 + AC4 — the TCP-loopback transport floor proven END-TO-END through the
//! production entry point, the `floor` binary, plus the peer-floor drift oracle and the
//! committed-baseline structural + D10-authenticity test.
//!
//! These are the deliverable tests: they invoke `floor --probe tcp` exactly the way a real
//! caller (and the D10 baseline-recording step) does, and assert ONLY on outside-observable
//! effects — the process exit code, the JSON artifact `floor` writes, and the `RUN VALID` /
//! `RUN INVALID` machine lines it prints. No harness internal is inspected; the artifact is
//! read back through the SAME public `drift::load` the drift gate uses, so a divergence
//! between what `floor` writes and what the gate reads is caught here.
//!
//! Data source proven wired (design "production data SOURCE"): the production `TcpProbe` (a
//! real cross-PROCESS TCP-loopback round-trip — an 8-byte `u64` token written over a connected
//! `127.0.0.1` stream by the driver, echoed back by a separate `tcp-echo` child process, and
//! identity-verified by the driver — generating monotonic tokens) → `harness::run_probe`
//! (open-loop, CO-corrected sweep) → `RunArtifact` JSON on disk + `RUN VALID/INVALID` stdout +
//! exit code. If any link in that pipeline is a stub, or `--probe tcp` is wired to the wrong
//! probe, the assertions below fail (the metric would not be `tcp-loopback-rt`). The
//! cross-PROCESS nature (a distinct child pid; killing the child surfaces as a lost sample) and
//! the anti-Nagle `TCP_NODELAY` guard are proven at the probe level in `tcp_crossing.rs`; here
//! the pipeline is proven end-to-end and its AC7 validity gate is exercised.
//!
//! The e2e tests drive a REAL LOCAL run and pass on the dev box (loopback TCP + process spawn
//! work there). The COMMITTED-baseline test additionally enforces D10 authenticity IN-BAND — it
//! keys on the `linux`+`aarch64` markers `floor` stamps on the authoritative Graviton and
//! rejects the dev scaffold — so it is INTENDED-RED on the dev box and goes green only once the
//! operator records the real baseline on the D10 environment (a dev-box tail is not
//! D10-authoritative). This committed-baseline test is DATA-DEPENDENT: it cannot be satisfied by
//! the implementer's code alone; it passes only after `just record-baseline tcp
//! bench/baselines/tcp-loopback-rt.json` runs on the D10 box (the S0.2/S0.4 precedent). Note:
//! unlike the fdatasync (durability) floor, the TCP floor does NOT assert `!tmpfs` — TCP has no
//! backing file and no durability semantics, so this test mirrors the RING/UDP/SHM ones, not the
//! fdatasync one.
//!
//! The binary paths are resolved at compile time by `CARGO_BIN_EXE_floor` /
//! `CARGO_BIN_EXE_drift-gate`; the committed baseline is resolved from `CARGO_MANIFEST_DIR`.
//! This file depends only on `drift` + the two binaries (NOT the `probes::tcp` module and NOT
//! `CARGO_BIN_EXE_tcp-echo`), so it COMPILES today; it is behaviorally INTENDED-RED until Step 3
//! lands the `--probe tcp` arm (and, for the committed-baseline test, until the operator records
//! the real D10 baseline).

use std::path::{Path, PathBuf};
use std::process::Command;

use conclave_bench::drift::{self, CurvePoint, RunArtifact};

// Shared cross-binary floor-spawn serializer (DEBT-3, Prong 2). The `#[path]` form is the
// standard Rust idiom for a module SHARED across integration-test files: it avoids `common`
// being compiled as its own test binary while every floor-spawning helper holds the lock.
// This file is a NEW `CARGO_BIN_EXE_floor` spawn site, so it MUST take the lock (DEBT-3: every
// floor spawner is serialized, or the "at most one floor at a time" invariant is falsified).
#[path = "common/mod.rs"]
mod common;

/// The metric id the TCP-loopback floor records under (design `TCP_METRIC`). Hard-coded as a
/// literal here so the test does not depend on the const's visibility and CATCHES a `--probe
/// tcp` arm wired to the wrong probe (it would emit `inproc-ring-rt`, `udp-loopback-rt`,
/// `shm-ipc-rt`, `framed-ring-rt`, or `log-apply-rt`).
const TCP_METRIC: &str = "tcp-loopback-rt";

/// Samples per rate. Small enough to keep the sweep fast on a shared dev box (each sample is a
/// real syscall round-trip crossing a process boundary), large enough that the tail percentiles
/// are well defined. Percentile ORDERING holds for any n, and because `2000 <= SAMPLE_FLOOR`
/// the per-rate budget collapses to exactly this ceiling (`samples_for_rate` is byte-identical
/// to flat-n here), so `point.n == N` holds for every admitted point.
const N: u64 = 2000;

/// A unique temp path for a `floor --out` artifact, keyed by test name + pid so parallel test
/// binaries never collide. Dependency-free (no `tempfile`).
fn out_path(tag: &str) -> PathBuf {
    std::env::temp_dir().join(format!("conclave-floor-tcp-{}-{}-{tag}.json", std::process::id(), N))
}

/// Invokes `floor --probe tcp` and returns `(success, stdout, stderr)`.
fn run_floor(out: &Path, env_note: &str, run_id: &str) -> (bool, String, String) {
    // Serialize this floor spawn across the whole test suite (DEBT-3): the NAMED guard lives
    // until the helper returns, holding the cross-binary lock across `.output()` so no other
    // `floor` process (each tcp floor spawns a tcp-echo child) runs concurrently and
    // oversubscribes the box.
    let _serial = common::floor_serial();
    let output = Command::new(env!("CARGO_BIN_EXE_floor"))
        .args([
            "--probe",
            "tcp",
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

/// Asserts a single curve point's percentiles are monotonically non-decreasing — the
/// definitional property of a correct tail summary.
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

/// PROVES (L3.0-AC1, the deliverable): a real TCP-loopback run driven through `floor --probe
/// tcp` writes a `valid:true` artifact whose curve is non-empty, ascending by offered rate,
/// tail-ordered per point, carries exactly `n` samples per admitted point, ties
/// `max_throughput_ops_per_sec` to the top sustained rate, is tagged with the `tcp-loopback-rt`
/// metric in `ns`, and names its provenance (harness + environment + run); AND that the grid's
/// UNSUSTAINABLE high band exercises the AC7 validity gate — `floor` prints at least one `RUN
/// INVALID … reason=Unsustainable` line for this metric.
///
/// ANTI-FAKE: every asserted value is produced by the real pipeline, not by the test. An
/// empty-stub `floor` cannot write a non-empty ascending curve; a phantom that emits canned
/// numbers cannot make `n == 2000` per point AND tie `max_throughput_ops_per_sec` to
/// `curve.last().offered_ops_per_sec` AND pass tail ordering AND echo back the
/// `--env-note`/`--run` I passed in `provenance`. The `metric == "tcp-loopback-rt"` assertion
/// catches a `--probe tcp` arm copy-pasted to run a different probe. The AC7 assertion is the
/// validity-gate teeth: the design mandates the high band bracket the sustained ceiling (a
/// two-syscall TCP round-trip cannot hold the sub-microsecond-period top rates), so a real run
/// MUST emit a `RUN INVALID` — a `floor` that marked every rate valid (a broken/absent sustain
/// gate) fails here. Reusing the SAME `drift::load` the gate uses means a schema the gate could
/// not parse fails here too.
///
/// The `success` assertion requires the grid's lowest offered rate to be SUSTAINABLE on the dev
/// box (the design commits that the local TCP-loopback run is valid). A failure here means
/// either the pipeline is incomplete/stubbed OR the committed grid's lowest rate has no dev-box
/// headroom — its diagnostic names both so a red is self-explaining. (The design anticipates
/// tuning the grid's lowest rate DOWN for headroom, as the UDP floor did 500k→10k; the fix for
/// a loaded-box red is a lower grid entry, NOT weakening this assertion.)
#[test]
fn floor_tcp_run_writes_a_valid_tail_ordered_ascending_curve() {
    let out = out_path("deliverable");
    let env_note = "l3.0-behavioral-test dev-box";
    let run_id = "l3.0-floor-tcp-e2e-deliverable";

    let (success, stdout, stderr) = run_floor(&out, env_note, run_id);
    assert!(
        success,
        "floor --probe tcp must exit zero on a real TCP-loopback run (the grid's lowest offered \
         rate must sustain on the dev box); a non-zero exit means the pipeline is stubbed/incomplete \
         OR the committed grid's lowest rate has no dev-box headroom. stdout: {stdout}\nstderr: {stderr}"
    );

    let artifact: RunArtifact = drift::load(&out).unwrap_or_else(|e| {
        panic!("floor's --out artifact must load through the same drift::load the gate uses: {e:?}")
    });
    let _ = std::fs::remove_file(&out);

    assert_eq!(
        artifact.metric, TCP_METRIC,
        "AC1 metric id (tcp-loopback-rt, not the ring/udp/shm/framed/log floor)"
    );
    assert_eq!(artifact.unit, "ns", "TCP round-trip latency is in ns");
    assert!(
        artifact.valid,
        "a run that sustained at least its lowest rate must be valid:true"
    );
    assert!(
        !artifact.curve.is_empty(),
        "a valid TCP run must have a non-empty curve"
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

    // Provenance (D3): harness + environment + run all present, and the run/env-note I supplied
    // round-tripped into the artifact.
    assert!(
        !artifact.provenance.harness.is_empty(),
        "provenance.harness must name the harness"
    );
    assert!(
        artifact.provenance.environment.contains("l3.0-behavioral-test"),
        "provenance.environment must carry the --env-note: {}",
        artifact.provenance.environment
    );
    assert!(
        artifact.provenance.run.contains("l3.0-floor-tcp-e2e-deliverable"),
        "provenance.run must carry the --run id: {}",
        artifact.provenance.run
    );

    // AC7 validity-gate teeth: the grid's high band is UNSUSTAINABLE for a two-syscall TCP
    // round-trip (the design mandates it bracket the ceiling), so a real run must print at least
    // one `RUN INVALID … reason=Unsustainable` line for this metric. A `floor`/engine that never
    // fails a rate (a broken or absent sustain gate) would print none and fail here.
    let invalid_lines: Vec<&str> = stdout.lines().filter(|l| l.contains("RUN INVALID")).collect();
    assert!(
        !invalid_lines.is_empty(),
        "the tcp grid's unsustainable high band must exercise the AC7 gate — floor must print at \
         least one `RUN INVALID` line; stdout:\n{stdout}"
    );
    assert!(
        invalid_lines
            .iter()
            .any(|l| kv(l, "metric") == Some(TCP_METRIC) && l.contains("reason=Unsustainable")),
        "at least one RUN INVALID line for the tcp-loopback-rt metric must name reason=Unsustainable \
         (the high band cannot hold its offered rate); invalid lines: {invalid_lines:?}"
    );
}

/// PROVES (L3.0-AC1, the machine line): every `RUN VALID` line `floor --probe tcp` prints agrees
/// with the artifact it writes — same metric, and the same `p99_9` at the same
/// `offered_ops_per_sec`.
///
/// ANTI-FAKE: the stdout line and the JSON artifact are two independently emitted views of one
/// run; an implementation that hard-codes a passing `RUN VALID` line (or that computes the
/// printed tail differently from the recorded one) diverges and fails the cross-check. There
/// must be at least one `RUN VALID` line, so a `floor` that never prints the validity-gate
/// output fails too. The metric on each line must be `tcp-loopback-rt`, catching a mis-wired
/// probe.
#[test]
fn floor_tcp_stdout_run_valid_lines_match_the_written_artifact() {
    let out = out_path("machineline");
    let (success, stdout, stderr) = run_floor(&out, "l3.0-machine-line", "l3.0-floor-tcp-e2e-line");
    assert!(
        success,
        "floor --probe tcp must succeed; stdout: {stdout}\nstderr: {stderr}"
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
            Some(TCP_METRIC),
            "each RUN VALID line must name the tcp-loopback-rt metric: {line}"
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

/// PROVES (L3.0-AC4, the co-equal drift oracle for this peer floor): the artifact `floor --probe
/// tcp` writes is a USABLE baseline — it round-trips through the real `drift-gate` binary, which
/// accepts it (exit zero via `NoBaseline`) precisely because it is `valid:true` and well-formed.
/// TCP is a PEER floor (a distinct metric with no drift relationship to ring/udp/shm/fdatasync/
/// framed/log), so there is no prior baseline to diff against; the NoBaseline pass IS this
/// slice's drift oracle. The REAL D4/D12 verdict belongs to the L3.1 LAYER (diffed against the
/// recomposed prior `log-apply-rt` ⊕ `tcp-loopback-rt`), not L3.0; the D4 regression teeth are
/// proven metric-agnostically in F7's `drift_diff.rs`, not re-derived per floor.
///
/// ANTI-FAKE: `drift::diff(None, candidate)` returns `InvalidCandidate` (exit non-zero) for a
/// `valid:false` candidate and errors on malformed JSON. So a `floor` that writes a `valid:false`,
/// truncated, or schema-divergent artifact makes `drift-gate` exit non-zero and fails this test.
/// This closes the emitter↔consumer contract behaviorally, through both real binaries — the exact
/// `--candidate` invocation `just ci` will add for the tcp baseline. Deleting that `just ci` line
/// leaves this drift assertion (and the committed-baseline one below) as the standing proof the
/// peer floor is gate-wired.
#[test]
fn floor_tcp_output_is_a_valid_baseline_the_drift_gate_accepts() {
    let out = out_path("diffable");
    let (success, stdout, stderr) = run_floor(&out, "l3.0-diffable", "l3.0-floor-tcp-e2e-diffable");
    assert!(
        success,
        "floor --probe tcp must succeed; stdout: {stdout}\nstderr: {stderr}"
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
        "the artifact floor --probe tcp writes must be accepted by drift-gate as a valid, \
         well-formed candidate (NoBaseline pass); a valid:false or malformed artifact would be \
         rejected. printed: {printed}"
    );
}

/// PROVES (L3.0-AC3 + D10 authenticity): the COMMITTED tcp baseline exists on the non-test path
/// `bench/baselines/tcp-loopback-rt.json`, is STRUCTURALLY a valid, diffable baseline — right
/// metric/unit, valid:true, a non-empty ascending tail-ordered curve, throughput tied to the top
/// rate, and non-empty provenance (harness + environment + run) — is accepted by `drift-gate`
/// (the file `just ci` diffs must be a valid candidate), AND was recorded on the D10-authoritative
/// Graviton (linux/aarch64), not a dev box.
///
/// DATA-DEPENDENT / INTENDED-RED (flagged for the orchestrator): this test cannot be satisfied by
/// the implementer's code alone. It goes green only after `just record-baseline tcp
/// bench/baselines/tcp-loopback-rt.json` runs the two-stage N=7×M=3 median-of-medians recording on
/// the D10 box and commits the result (the S0.2/S0.4 precedent). On the dev scaffold the
/// environment is `macos …` carrying the loud `DEV-SCAFFOLD` / `NOT-D10-AUTHORITATIVE` markers, so
/// the D10-authenticity assertions fail BY DESIGN until then. This is the ONLY intended-red-until-
/// recording item in the L3.0 suite — every other test goes green once Step 3 lands the `--probe
/// tcp` arm.
///
/// SCOPE + TEETH: the structural assertions enforce validity + the PRESENCE of provenance.
/// Authenticity is enforced IN-BAND (not the out-of-band honor system, symmetric with the
/// ring/udp/shm committed-baseline tests): the environment must carry the POSITIVE `linux` AND
/// `aarch64` markers that `floor` stamps from `std::env::consts::{OS,ARCH}` on the Graviton. The
/// CONJUNCTION names the ARM-Linux Graviton class — `linux` alone would also match a linux dev box,
/// and `aarch64` alone an Apple-Silicon dev box (the macos dev box stamps `macos aarch64`, never
/// `linux`) — without brittly pinning the `c7g` instance type (D10: frozen but revisable). The
/// environment must ALSO NOT carry the loud dev-scaffold markers. This puts the "no fabricated
/// numbers" spine (SPEC §8 D3/D10) on the gate ladder: an accidental scaffold-overwrite of the
/// committed baseline fails `just test`/`just ci`, not merely review. (A deliberately hand-forged
/// linux/aarch64-labeled JSON could still pass — the teeth defend against the ACCIDENTAL dev-box
/// overwrite, the real risk, not a malicious forge.)
///
/// NO `!tmpfs` ASSERTION (unlike the fdatasync committed-baseline test): TCP has no backing file
/// and measures no durability, so the storage-medium gate does not apply. This test mirrors the
/// RING/UDP/SHM committed-baseline tests, not the fdatasync one.
#[test]
fn committed_tcp_baseline_is_a_real_valid_usable_artifact() {
    let baseline_path = Path::new(env!("CARGO_MANIFEST_DIR")).join("baselines/tcp-loopback-rt.json");

    let artifact: RunArtifact = drift::load(&baseline_path).unwrap_or_else(|e| {
        panic!(
            "the committed AC3 baseline {} must exist and load (produce it with \
             `just record-baseline tcp bench/baselines/tcp-loopback-rt.json`, the two-stage \
             median-of-medians cloud recording): {e:?}",
            baseline_path.display()
        )
    });

    assert_eq!(
        artifact.metric, TCP_METRIC,
        "committed baseline metric id (tcp-loopback-rt)"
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

    // D10 authenticity (in-band teeth): the committed baseline must be the real recording on the
    // authoritative ARM-Linux Graviton (linux AND aarch64 — the conjunction names the Graviton
    // class; aarch64 alone would also match an Apple-Silicon dev box, linux alone a linux dev box),
    // NOT a dev-box scaffold. `floor` stamps std::env::consts::{OS,ARCH} into the environment. This
    // puts the "no fabricated numbers" spine (SPEC §8 D3/D10) on the gate ladder: an accidental
    // scaffold-overwrite fails `just test`/`just ci`, not merely review.
    assert!(
        artifact.provenance.environment.contains("linux") && artifact.provenance.environment.contains("aarch64"),
        "the committed AC3 baseline must be recorded on the D10 authoritative ARM-Linux Graviton \
         (linux/aarch64), not a dev box; got environment: {}",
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

    // The file `just ci` diffs against must be an accepted candidate (NoBaseline pass) — the exact
    // `drift-gate --candidate bench/baselines/tcp-loopback-rt.json` line L3.0-AC4 adds to `just ci`.
    let gate = Command::new(env!("CARGO_BIN_EXE_drift-gate"))
        .args(["--candidate", baseline_path.to_str().unwrap()])
        .output()
        .expect("drift-gate binary must be invocable");
    assert!(
        gate.status.success(),
        "the committed baseline must be a valid, diffable artifact (drift-gate NoBaseline pass); \
         printed: {}{}",
        String::from_utf8_lossy(&gate.stdout),
        String::from_utf8_lossy(&gate.stderr)
    );
}
