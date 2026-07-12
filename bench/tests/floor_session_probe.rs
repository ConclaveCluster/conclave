//! L3.1a-AC — the thin-client command layer proven END-TO-END through the production entry point
//! (`floor --probe session`), plus the committed-baseline structural + D10-authenticity test AND the
//! CO-EQUAL DRIFT ORACLE (the recomposed-prior gate vs the committed session baseline).
//!
//! These are the deliverable tests: they invoke `floor --probe session` exactly the way a real caller
//! (and the D10 baseline recording) does, and assert ONLY on outside-observable effects — the process
//! exit code, the JSON artifact `floor` writes (read back through the SAME public `drift::load` the
//! gate uses), and the `RUN VALID` / `RUN INVALID` machine lines it prints. No harness internal is
//! inspected.
//!
//! Data source proven wired (design §10 axis 7): the production `SessionTcpProbe` (a real cross-PROCESS
//! framed-session round-trip — SESSION_CONNECT handshake with the known token, then COMMAND → RESPONSE
//! over TCP to the real `conclave-node` child running the real `SessionNode`) → `harness::run_probe` →
//! `RunArtifact` JSON + `RUN VALID/INVALID` stdout + exit code. If any link is a stub, or `--probe
//! session` is wired to the wrong probe, the assertions fail (the metric would not be `session-tcp-rt`).
//! The cross-process anti-phantom (distinct child pid; SIGKILL ⇒ lost sample; a corrupt node ⇒ lost
//! sample) and the fail-closed handshake are proven at the probe/crate level (`session_tcp_crossing.rs`
//! and `conclave-core/tests/session_*`); here the PIPELINE is proven end-to-end and its AC7 validity
//! gate is exercised.
//!
//! THE CO-EQUAL DRIFT ORACLE (design §9): the committed `session-tcp-rt` baseline, diffed against the
//! recomposed prior `tcp-loopback-rt ⊕ log-apply-rt` (D4) AND the recomposed floor
//! `tcp-loopback-rt ⊕ inproc-ring-rt` (D12), via `drift-gate` (the recomposition flags), must exit ZERO
//! and surface the D12 disclosure line. That is exactly the invocation `just ci` gains at L3.1a.
//!
//! COMPILES TODAY (depends only on `drift` + the two binaries, not the probe module). Behaviorally
//! INTENDED-RED until Step 3 lands the `--probe session` arm + the recomposition flags, and the two
//! committed-baseline tests are additionally INTENDED-RED until the operator records the real D10
//! baseline (`bench/baselines/session-tcp-rt.json`). Every floor-spawning helper takes the DEBT-3
//! cross-binary `floor_serial()` lock (this is a NEW `CARGO_BIN_EXE_floor` spawn site).

use std::path::{Path, PathBuf};
use std::process::Command;

use conclave_bench::drift::{self, CurvePoint, RunArtifact};

#[path = "common/mod.rs"]
mod common;

/// The metric id the session layer records under (design §8). A literal so the test does not depend on
/// the const's visibility and CATCHES a `--probe session` arm wired to the wrong probe (it would emit
/// `tcp-loopback-rt`, `log-apply-rt`, etc.).
const SESSION_METRIC: &str = "session-tcp-rt";
/// The transport term of the recomposed prior/floor (the committed tcp floor baseline).
const TCP_METRIC: &str = "tcp-loopback-rt";
/// The software term of the recomposed D4 prior (the committed log-apply baseline).
const LOG_METRIC: &str = "log-apply-rt";
/// The floor term of the recomposed D12 floor (the committed ring baseline).
const RING_METRIC: &str = "inproc-ring-rt";

/// Samples per rate. Small enough to keep the sweep fast on a shared dev box (each sample crosses a
/// real TCP process boundary + append/apply); `2000 <= SAMPLE_FLOOR`, so `samples_for_rate` collapses
/// to exactly this ceiling and `point.n == N` holds for every admitted point.
const N: u64 = 2000;

/// A unique `--out` path keyed by test name + pid so parallel test binaries never collide.
fn out_path(tag: &str) -> PathBuf {
    std::env::temp_dir().join(format!(
        "conclave-floor-session-{}-{}-{tag}.json",
        std::process::id(),
        N
    ))
}

/// Invoke `floor --probe session` and return `(success, stdout, stderr)`. Holds the DEBT-3 cross-binary
/// `floor_serial()` lock across `.output()` so no other `floor` process (each session floor spawns a
/// `conclave-node` child) runs concurrently and oversubscribes the box.
fn run_floor(out: &Path, env_note: &str, run_id: &str) -> (bool, String, String) {
    let _serial = common::floor_serial();
    let output = Command::new(env!("CARGO_BIN_EXE_floor"))
        .args([
            "--probe",
            "session",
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

/// Extract the value of `key=` from a whitespace-delimited machine line.
fn kv<'a>(line: &'a str, key: &str) -> Option<&'a str> {
    let needle = format!("{key}=");
    line.split_whitespace().find_map(|tok| tok.strip_prefix(&needle))
}

/// Assert a curve point's percentiles are monotonically non-decreasing (a correct tail summary).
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

/// PROVES (design §8, the deliverable): a real session run driven through `floor --probe session`
/// writes a `valid:true` artifact whose curve is non-empty, ascending, tail-ordered per point, carries
/// exactly `n` samples per point, ties `max_throughput_ops_per_sec` to the top sustained rate, is
/// tagged with the `session-tcp-rt` metric in `ns`, names its provenance; AND the grid's UNSUSTAINABLE
/// high band exercises the AC7 validity gate (>= 1 `RUN INVALID … reason=Unsustainable`).
///
/// ANTI-FAKE: every asserted value is produced by the real pipeline, not the test. An empty-stub
/// `floor` cannot write a non-empty ascending curve; a phantom emitting canned numbers cannot make
/// `n == 2000` per point AND tie `max_throughput` to `curve.last().offered_ops_per_sec` AND pass tail
/// ordering AND echo the `--env-note`/`--run`. The `metric == "session-tcp-rt"` assertion catches a
/// `--probe session` arm copy-pasted from tcp/log. The AC7 assertion is the validity-gate teeth: a
/// framed-session TCP round-trip cannot hold the sub-microsecond-period top rates, so a real run MUST
/// emit a `RUN INVALID` — a `floor` that marked every rate valid fails here. Reusing the SAME
/// `drift::load` the gate uses means a schema the gate could not parse fails here too.
#[test]
fn floor_session_run_writes_a_valid_tail_ordered_ascending_curve() {
    let out = out_path("deliverable");
    let (success, stdout, stderr) = run_floor(&out, "l3.1a-behavioral-test dev-box", "l3.1a-floor-session-deliverable");
    assert!(
        success,
        "floor --probe session must exit zero on a real session run (the grid's lowest offered rate \
         must sustain on the dev box); a non-zero exit means the pipeline is stubbed/incomplete OR the \
         committed grid's lowest rate has no dev-box headroom. stdout: {stdout}\nstderr: {stderr}"
    );

    let artifact: RunArtifact = drift::load(&out).unwrap_or_else(|e| {
        panic!("floor's --out artifact must load through the same drift::load the gate uses: {e:?}")
    });
    let _ = std::fs::remove_file(&out);

    assert_eq!(
        artifact.metric, SESSION_METRIC,
        "AC metric id (session-tcp-rt, not the tcp/log/ring floors)"
    );
    assert_eq!(artifact.unit, "ns", "session round-trip latency is in ns");
    assert!(
        artifact.valid,
        "a run that sustained at least its lowest rate must be valid:true"
    );
    assert!(
        !artifact.curve.is_empty(),
        "a valid session run must have a non-empty curve"
    );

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

    let top_rate = artifact.curve.last().unwrap().offered_ops_per_sec;
    assert_eq!(
        artifact.max_throughput_ops_per_sec, top_rate,
        "max_throughput_ops_per_sec must equal the highest sustained offered rate in the curve"
    );

    assert!(
        !artifact.provenance.harness.is_empty(),
        "provenance.harness must name the harness"
    );
    assert!(
        artifact.provenance.environment.contains("l3.1a-behavioral-test"),
        "provenance.environment must carry the --env-note: {}",
        artifact.provenance.environment
    );
    assert!(
        artifact.provenance.run.contains("l3.1a-floor-session-deliverable"),
        "provenance.run must carry the --run id: {}",
        artifact.provenance.run
    );

    let invalid_lines: Vec<&str> = stdout.lines().filter(|l| l.contains("RUN INVALID")).collect();
    assert!(
        invalid_lines
            .iter()
            .any(|l| kv(l, "metric") == Some(SESSION_METRIC) && l.contains("reason=Unsustainable")),
        "the session grid's unsustainable high band must exercise the AC7 gate — floor must print at \
         least one `RUN INVALID … reason=Unsustainable` line for session-tcp-rt; stdout:\n{stdout}"
    );
}

/// PROVES (design §8, the machine line): every `RUN VALID` line `floor --probe session` prints agrees
/// with the artifact it writes — same metric, same `p99_9` at the same `offered_ops_per_sec`.
///
/// ANTI-FAKE: the stdout line and the JSON artifact are two independently emitted views of one run; a
/// `floor` that hard-codes a passing line (or computes the printed tail differently from the recorded
/// one) diverges and fails. There must be >= 1 `RUN VALID` line; each must carry the `session-tcp-rt`
/// metric, catching a mis-wired probe.
#[test]
fn floor_session_stdout_run_valid_lines_match_the_written_artifact() {
    let out = out_path("machineline");
    let (success, stdout, stderr) = run_floor(&out, "l3.1a-machine-line", "l3.1a-floor-session-line");
    assert!(
        success,
        "floor --probe session must succeed; stdout: {stdout}\nstderr: {stderr}"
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
            Some(SESSION_METRIC),
            "each RUN VALID line must name session-tcp-rt: {line}"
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

/// PROVES (emitter↔consumer contract): the artifact `floor --probe session` writes is a well-formed,
/// loadable candidate — invoked with no baseline it is accepted by the real `drift-gate` binary (exit
/// zero via `NoBaseline`) precisely because it is `valid:true` and schema-conformant.
///
/// ANTI-FAKE: `drift::diff(None, candidate)` returns `InvalidCandidate` (exit non-zero) for a
/// `valid:false` candidate and errors on malformed JSON, so a `floor` that writes a `valid:false`,
/// truncated, or schema-divergent artifact makes `drift-gate` exit non-zero and fails here.
#[test]
fn floor_session_output_is_a_loadable_candidate_the_drift_gate_accepts() {
    let out = out_path("diffable");
    let (success, stdout, stderr) = run_floor(&out, "l3.1a-diffable", "l3.1a-floor-session-diffable");
    assert!(
        success,
        "floor --probe session must succeed; stdout: {stdout}\nstderr: {stderr}"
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
        "the artifact floor --probe session writes must be accepted by drift-gate as a valid, \
         well-formed candidate; a valid:false or malformed artifact would be rejected. printed: {printed}"
    );
}

/// PROVES (design §8 + D10 authenticity): the COMMITTED session baseline exists on the non-test path
/// `bench/baselines/session-tcp-rt.json`, is STRUCTURALLY a valid, diffable baseline (right
/// metric/unit, valid:true, non-empty ascending tail-ordered curve, throughput tied to top rate,
/// non-empty provenance), and was recorded on the D10-authoritative ARM-Linux Graviton (linux/aarch64),
/// not a dev box.
///
/// SCOPE + TEETH: symmetric with the S0/L1/L2/L3.0 committed-baseline tests — validity + provenance
/// PRESENCE, and IN-BAND D10 authenticity (linux AND aarch64 markers, no dev-scaffold markers). This
/// puts the "no fabricated numbers" spine (D3/D10) on the gate ladder: an accidental scaffold-overwrite
/// fails `just test`/`just ci`.
///
/// INTENDED RED until the operator records the real baseline on the D10 box via
/// `just record-baseline session bench/baselines/session-tcp-rt.json` (BusySpin, two-stage
/// median-of-medians), mirroring the S0.1–S0.4 / L1 / L2 / L3.0 committed-baseline tests' intended RED.
#[test]
fn committed_session_baseline_is_a_real_valid_usable_artifact() {
    let baseline_path = Path::new(env!("CARGO_MANIFEST_DIR")).join("baselines/session-tcp-rt.json");
    let artifact: RunArtifact = drift::load(&baseline_path).unwrap_or_else(|e| {
        panic!(
            "the committed L3.1a baseline {} must exist and load (produce it with \
             `just record-baseline session bench/baselines/session-tcp-rt.json`, the BusySpin two-stage \
             cloud recording): {e:?}",
            baseline_path.display()
        )
    });

    assert_eq!(
        artifact.metric, SESSION_METRIC,
        "committed baseline metric id (session-tcp-rt)"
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

    assert!(
        !artifact.provenance.harness.is_empty(),
        "committed baseline must name its harness"
    );
    assert!(
        !artifact.provenance.environment.is_empty(),
        "committed baseline must name its environment"
    );
    assert!(
        artifact.provenance.environment.contains("linux") && artifact.provenance.environment.contains("aarch64"),
        "the committed L3.1a baseline must be recorded on the D10 authoritative ARM-Linux Graviton \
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
}

/// PROVES (design §9, THE CO-EQUAL DRIFT ORACLE): the committed `session-tcp-rt` baseline, diffed
/// against the recomposed prior `tcp-loopback-rt ⊕ log-apply-rt` (D4) AND the recomposed floor
/// `tcp-loopback-rt ⊕ inproc-ring-rt` (D12) via the real `drift-gate` binary, is WITHIN BOTH budgets —
/// exit ZERO — AND surfaces the D12 cumulative disclosure line. This is exactly the invocation `just
/// ci` gains at L3.1a.
///
/// ANTI-FAKE: the exit code is the contract `just ci` gates on, asserted at the process boundary (not a
/// library verdict variant — the design leaves the enum shape open). Un-fakeable teeth once the flags +
/// recording exist:
///  * The gate must COMPOSE (tcp ⊕ log-apply) and (tcp ⊕ ring) before diffing — three committed source
///    metrics; a mis-wired compose or a raw diff against the sub-µs software floor fails.
///  * BOTH diffs must pass — a session baseline that regressed EITHER the recomposed D4 prior OR the
///    D12 cumulative envelope exits non-zero and this goes red (fix at root cause, never weaken a budget).
///  * The `DISCLOSE D12` assertion proves the cumulative disclosure is emitted, not dropped.
///
/// INTENDED RED until the D10 recording lands: the oracle is a REAL asserted diff, never a
/// silently-skipped check, so a missing baseline fails loudly (naming the pending recording).
#[test]
fn committed_session_baseline_is_within_the_recomposed_d4_and_d12_budgets() {
    let baselines = Path::new(env!("CARGO_MANIFEST_DIR")).join("baselines");
    let tcp = baselines.join("tcp-loopback-rt.json");
    let log = baselines.join("log-apply-rt.json");
    let ring = baselines.join("inproc-ring-rt.json");
    let session = baselines.join("session-tcp-rt.json");

    // The recomposition source baselines must already exist (S0.1 / L2 / L3.0).
    let tcp_artifact =
        drift::load(&tcp).unwrap_or_else(|e| panic!("the tcp transport baseline {} must load: {e:?}", tcp.display()));
    assert_eq!(
        tcp_artifact.metric, TCP_METRIC,
        "the transport term must be tcp-loopback-rt"
    );
    let log_artifact = drift::load(&log)
        .unwrap_or_else(|e| panic!("the log-apply software baseline {} must load: {e:?}", log.display()));
    assert_eq!(
        log_artifact.metric, LOG_METRIC,
        "the software term must be log-apply-rt"
    );
    let ring_artifact =
        drift::load(&ring).unwrap_or_else(|e| panic!("the ring floor baseline {} must load: {e:?}", ring.display()));
    assert_eq!(
        ring_artifact.metric, RING_METRIC,
        "the floor term must be inproc-ring-rt"
    );

    // INTENDED RED until the D10 recording: the co-equal drift oracle is a real assertion, not skipped.
    assert!(
        session.exists(),
        "the committed L3.1a baseline {} does not exist yet — record it on the D10 box via \
         `just record-baseline session bench/baselines/session-tcp-rt.json` (BusySpin). The recomposed \
         cross-layer + cumulative drift oracle (session vs tcp ⊕ log-apply AND tcp ⊕ ring, D4 + D12) is \
         the co-equal deliverable of this slice and is asserted here, not deferred.",
        session.display()
    );

    let out = Command::new(env!("CARGO_BIN_EXE_drift-gate"))
        .args([
            "--recomposed-transport",
            tcp.to_str().unwrap(),
            "--recomposed-software",
            log.to_str().unwrap(),
            "--recomposed-floor",
            ring.to_str().unwrap(),
            "--candidate",
            session.to_str().unwrap(),
        ])
        .output()
        .expect("drift-gate binary must be invocable");
    let printed = format!(
        "{}{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );

    assert!(
        out.status.success(),
        "the L3.1a drift oracle: drift-gate --recomposed-transport <tcp> --recomposed-software <log> \
         --recomposed-floor <ring> --candidate <session> must exit ZERO — the session layer stays within \
         D4 of the recomposed prior (p99.9 <= 2x, throughput >= 80%) AND within the D12 cumulative \
         envelope of the recomposed floor (p99/p99.9 <= 3x, throughput >= 1/2). A non-zero exit means \
         the committed session baseline breached D4 OR the D12 envelope (fix at root cause, never weaken \
         a budget). printed: {printed}"
    );
    assert!(
        printed.contains("DISCLOSE D12"),
        "the verdict must surface the D12 cumulative disclosure line; printed: {printed}"
    );
}
