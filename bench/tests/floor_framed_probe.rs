//! L1-AC5 + AC6 + AC7 — the framing layer proven END-TO-END through the production entry
//! point (`floor --probe framed`), plus the committed-baseline structural + D10-authenticity
//! test AND the co-equal cross-layer DRIFT ORACLE (`drift-gate --prior-layer`).
//!
//! These are the deliverable tests: they invoke `floor --probe framed` exactly the way a
//! real caller (and the D10 baseline-recording step) does, and assert ONLY on
//! outside-observable effects — the process exit code, the JSON artifact `floor` writes,
//! and the `RUN VALID` / `RUN INVALID` machine lines it prints. No harness internal is
//! inspected; the artifact is read back through the SAME public `drift::load` the drift
//! gate uses, so a divergence between what `floor` writes and what the gate reads is caught
//! here.
//!
//! Data source proven wired (design "production data SOURCE"): the production
//! `FramedRingProbe` (a real cross-thread framed round-trip — an 8-byte token encoded into
//! a DATA frame, pushed through the request ring, decoded + re-framed by a real echo
//! thread, decoded + verified by the driver) → `harness::run_probe` (open-loop, CO-corrected
//! sweep) → `RunArtifact` JSON on disk + `RUN VALID/INVALID` stdout + exit code. If any link
//! is a stub, or `--probe framed` is wired to the wrong probe, the assertions below fail
//! (the metric would not be `framed-ring-rt`). The framing correctness (commit latch, wrap,
//! back-pressure, fail-closed decode) is proven at the primitive level in `framing_ring.rs`;
//! the anti-phantom (a corrupting echo ⇒ LostSample) at the probe level in
//! `framed_crossing.rs`; here the pipeline is proven end-to-end and its AC7 validity gate
//! is exercised.
//!
//! THE CO-EQUAL DRIFT ORACLE (design §4/§6, AC6): L1 is the FIRST real cross-layer verdict.
//! The committed `framed-ring-rt` baseline, diffed against the committed `inproc-ring-rt`
//! ring floor via `drift-gate --prior-layer`, must be WITHIN the D4 budget (p99.9 ≤ 2×,
//! throughput ≥ 80%) AND surface the D12 cumulative disclosure line. That is the assertion
//! `just ci` gains this rung — a real `WithinBudget`, not a `NoBaseline` pass.
//!
//! COMPILES TODAY (depends only on `drift` + the two binaries, not the probe module). It is
//! behaviorally INTENDED-RED until Step 3 lands the `--probe framed` arm and the
//! `--prior-layer` flag; the two committed-baseline tests are additionally INTENDED-RED
//! until the operator records the real D10 baseline (`bench/baselines/framed-ring-rt.json`),
//! exactly as the S0.1–S0.4 committed-baseline tests are. Every floor-spawning helper takes
//! the DEBT-3 cross-binary `floor_serial()` lock.

use std::path::{Path, PathBuf};
use std::process::Command;

use conclave_bench::drift::{self, CurvePoint, RunArtifact};

// Shared cross-binary floor-spawn serializer (DEBT-3, Prong 2). The `#[path]` form is the
// standard Rust idiom for a module SHARED across integration-test files: it avoids `common`
// being compiled as its own test binary while every floor-spawning helper holds the lock.
#[path = "common/mod.rs"]
mod common;

/// The metric id the framing layer records under (design `FRAMED_METRIC`). Hard-coded as a
/// literal here so the test does not depend on the const's visibility and CATCHES a `--probe
/// framed` arm wired to the wrong probe (it would emit `inproc-ring-rt`, `udp-loopback-rt`,
/// `fdatasync-page-write`, or `shm-ipc-rt`).
const FRAMED_METRIC: &str = "framed-ring-rt";

/// The prior-layer (ring floor) metric the L1 candidate is diffed against.
const RING_METRIC: &str = "inproc-ring-rt";

/// Samples per rate. Small enough to keep the sweep fast on a shared dev box, large enough
/// that the tail percentiles are well defined. Percentile ORDERING holds for any n, so a
/// small n does not weaken the structural assertions.
const N: u64 = 2000;

/// The offered-rate grid the E2E PIPELINE tests sweep (`--rates`), and why it is NOT the committed grid.
///
/// These tests exist to prove *the pipeline produces a valid artifact* — not to prove anything about the
/// dev box's throughput. Sweeping the COMMITTED grid made them do both by accident, and the second job was
/// a coin flip: the committed grid's lowest rate is 500k against a framed ceiling of ~1.5–2M on this
/// laptop, i.e. **~1.03× of headroom after the 2% sustain tolerance.** Any background load collapses it —
/// and on macOS the reliable culprit is `XprotectService`/`syspolicyd` malware-scanning the binaries
/// `cargo` has *just built*, which eats ~1.5 cores exactly when the tests start. The sweep then reports
/// `RUN INVALID … Unsustainable`, the run is `valid:false`, `floor` exits non-zero — and the harness is
/// RIGHT: the rate genuinely was not sustained. The test was asking the wrong box for a guarantee.
///
/// **This is not a weakening.** The dev laptop is explicitly NOT the authoritative venue (D10: baselines
/// and drift runs happen on a pinned Graviton, because the laptop's tail is not reproducible within D4's
/// 2×). And the committed grid is now pinned by its own LOAD-INDEPENDENT lock — see
/// [`floor_framed_sweeps_the_committed_grid_unchanged_when_rates_is_absent`], which reads the printed rate
/// list rather than any timing.
///
/// The two rates do two different jobs, and BOTH are needed:
///  * **10k** — the LOADED-BOX low anchor, the same value the `udp` / `tcp` / `session` committed grids
///    use for exactly this reason ("10k is the loaded-box low anchor: it sustains under a parallel
///    `just test`"). It gives each round-trip a **100 µs budget** against a framed round-trip of ~1–2 µs,
///    so it survives even a badly oversubscribed box. A 100k anchor is NOT enough: it budgets only 10 µs,
///    and the framed probe's SPIN-based echo thread can lose its core for longer than that when the box is
///    oversubscribed — measured, it still failed ~1 run in 6 under load. Headroom over the *loaded*
///    ceiling is the thing that matters, not headroom over the idle one.
///  * **8M** — 4× ABOVE the framed ceiling, so it can never sustain, on any box, under any load. It is
///    what keeps the AC7 teeth: a real run must still print `RUN INVALID … reason=Unsustainable`, and an
///    engine with a broken (or absent) sustain gate still fails these tests.
const PIPELINE_RATES: &str = "10000,8000000";

/// The COMMITTED framed offered-rate grid (`probes::framed::FRAMED_OFFERED_RATES_OPS_PER_SEC`), as
/// LITERALS — the lock must not read the constant it is pinning, or a moved default would move the
/// expectation along with it.
const COMMITTED_FRAMED_GRID: &[u64] = &[
    500_000, 1_000_000, 1_600_000, 1_800_000, 2_000_000, 4_000_000, 8_000_000,
];

/// A unique temp path for a `floor --out` artifact, keyed by test name + pid so parallel
/// test binaries never collide. Dependency-free (no `tempfile`).
fn out_path(tag: &str) -> PathBuf {
    std::env::temp_dir().join(format!("conclave-floor-framed-{}-{}-{tag}.json", std::process::id(), N))
}

/// Invokes `floor --probe framed` over the E2E [`PIPELINE_RATES`] and returns `(success, stdout, stderr)`.
fn run_floor(out: &Path, env_note: &str, run_id: &str) -> (bool, String, String) {
    run_floor_over(out, env_note, run_id, Some(PIPELINE_RATES))
}

/// Invokes `floor --probe framed`, optionally overriding the offered-rate grid. `rates: None` sweeps the
/// probe's COMMITTED grid — which is what the load-independent additivity lock needs, and what the
/// timing-sensitive pipeline tests deliberately avoid.
fn run_floor_over(out: &Path, env_note: &str, run_id: &str, rates: Option<&str>) -> (bool, String, String) {
    // Serialize this floor spawn across the whole test suite (DEBT-3): the NAMED guard lives
    // until the helper returns, holding the cross-binary lock across `.output()` so no other
    // `floor` process runs concurrently and oversubscribes the box.
    let _serial = common::floor_serial();
    let mut command = Command::new(env!("CARGO_BIN_EXE_floor"));
    command.args([
        "--probe",
        "framed",
        "--out",
        out.to_str().unwrap(),
        "--n",
        &N.to_string(),
        "--env-note",
        env_note,
        "--run",
        run_id,
    ]);
    if let Some(rates) = rates {
        command.args(["--rates", rates]);
    }
    let output = command.output().expect("floor binary must be invocable");
    (
        output.status.success(),
        String::from_utf8_lossy(&output.stdout).into_owned(),
        String::from_utf8_lossy(&output.stderr).into_owned(),
    )
}

/// The offered rates named by the `RUN VALID` / `RUN INVALID` machine lines in `stdout`, in printed order.
///
/// `run_probe` emits exactly ONE line per swept rate whether or not it sustained, so this is the rate GRID
/// the binary actually swept — a deterministic observable that **does not depend on how much headroom the
/// box happened to have.** That is what makes the additivity lock below immune to the load that made the
/// old timing-based version flaky.
fn swept_rates(stdout: &str) -> Vec<u64> {
    stdout
        .lines()
        .filter(|line| line.starts_with("RUN VALID ") || line.starts_with("RUN INVALID "))
        .filter_map(|line| {
            line.split_whitespace()
                .find_map(|token| token.strip_prefix("offered_ops_per_sec="))
                .and_then(|value| value.parse::<u64>().ok())
        })
        .collect()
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

/// PROVES (AC5 + AC7, the deliverable): a real framed run driven through `floor --probe
/// framed` writes a `valid:true` artifact whose curve is non-empty, ascending by offered
/// rate, tail-ordered per point, carries exactly `n` samples per admitted point, ties
/// `max_throughput_ops_per_sec` to the top sustained rate, is tagged with the `framed-ring-rt`
/// metric in `ns`, and names its provenance (harness + environment + run); AND that the
/// grid's UNSUSTAINABLE high band exercises the AC7 validity gate — `floor` prints at least
/// one `RUN INVALID … reason=Unsustainable` line for this metric.
///
/// ANTI-FAKE: every asserted value is produced by the real pipeline, not by the test. An
/// empty-stub `floor` cannot write a non-empty ascending curve; a phantom that emits canned
/// numbers cannot make `n == 2000` per point AND tie `max_throughput_ops_per_sec` to
/// `curve.last().offered_ops_per_sec` AND pass tail ordering AND echo back the
/// `--env-note`/`--run` I passed in `provenance`. The `metric == "framed-ring-rt"` assertion
/// catches a `--probe framed` arm copy-pasted to run a different probe (the whole point of L1
/// is a NEW metric, not a re-run of the ring floor). The AC7 assertion is the validity-gate
/// teeth: a framed round-trip is heavier than the bare ring, so the multi-MHz high band
/// cannot be sustained and a real run MUST emit a `RUN INVALID` — a `floor` that marked every
/// rate valid (a broken/absent sustain gate) fails here. Reusing the SAME `drift::load` the
/// gate uses means a schema the gate could not parse fails here too.
///
/// The `success` assertion requires the grid's lowest offered rate (500k) to be SUSTAINABLE
/// on the dev box. A failure here means either the pipeline is stubbed/incomplete OR the
/// committed grid's lowest rate has no dev-box headroom — its diagnostic names both so a red
/// is self-explaining. (`floor_serial()` already removes floor-vs-floor oversubscription; the
/// design's fix for a genuinely loaded-box red is a lower grid entry, NOT weakening this.)
#[test]
fn floor_framed_run_writes_a_valid_tail_ordered_ascending_curve() {
    let out = out_path("deliverable");
    let env_note = "l1-behavioral-test darwin-dev-box";
    let run_id = "l1-floor-framed-e2e-deliverable";

    let (success, stdout, stderr) = run_floor(&out, env_note, run_id);
    assert!(
        success,
        "floor --probe framed must exit zero on a real framed run. The sweep is deliberately anchored at \
         the 10k LOADED-BOX low anchor (a 100 us budget per round-trip against ~1-2 us of real work), so \
         this can no longer fail merely because the dev box was busy; a non-zero exit now means the \
         pipeline is genuinely stubbed or incomplete. stdout: {stdout}\nstderr: {stderr}"
    );

    let artifact: RunArtifact = drift::load(&out).unwrap_or_else(|e| {
        panic!("floor's --out artifact must load through the same drift::load the gate uses: {e:?}")
    });
    let _ = std::fs::remove_file(&out);

    assert_eq!(
        artifact.metric, FRAMED_METRIC,
        "AC5 metric id (framed-ring-rt, not the ring, udp, fdatasync, or shm floor)"
    );
    assert_eq!(artifact.unit, "ns", "framed round-trip latency is in ns");
    assert!(
        artifact.valid,
        "a run that sustained at least its lowest rate must be valid:true"
    );
    assert!(
        !artifact.curve.is_empty(),
        "a valid framed run must have a non-empty curve"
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

    // Provenance (D3): harness + environment + run all present, and the run/env-note I
    // supplied round-tripped into the artifact.
    assert!(
        !artifact.provenance.harness.is_empty(),
        "provenance.harness must name the harness"
    );
    assert!(
        artifact.provenance.environment.contains("l1-behavioral-test"),
        "provenance.environment must carry the --env-note: {}",
        artifact.provenance.environment
    );
    assert!(
        artifact.provenance.run.contains("l1-floor-framed-e2e-deliverable"),
        "provenance.run must carry the --run id: {}",
        artifact.provenance.run
    );

    // AC7 validity-gate teeth: the grid's high band is UNSUSTAINABLE for a framed round-trip
    // (heavier than the bare ring), so a real run must print at least one `RUN INVALID …
    // reason=Unsustainable` line for this metric. A `floor`/engine that never fails a rate
    // (a broken or absent sustain gate) would print none and fail here.
    let invalid_lines: Vec<&str> = stdout.lines().filter(|l| l.contains("RUN INVALID")).collect();
    assert!(
        !invalid_lines.is_empty(),
        "the framed grid's unsustainable high band must exercise the AC7 gate — floor must \
         print at least one `RUN INVALID` line; stdout:\n{stdout}"
    );
    assert!(
        invalid_lines
            .iter()
            .any(|l| kv(l, "metric") == Some(FRAMED_METRIC) && l.contains("reason=Unsustainable")),
        "at least one RUN INVALID line for the framed-ring-rt metric must name \
         reason=Unsustainable (the high band cannot hold its offered rate); invalid lines: \
         {invalid_lines:?}"
    );
}

/// PROVES (THE ADDITIVITY ORACLE for the framed grid): absent `--rates`, `floor --probe framed` sweeps
/// EXACTLY the committed offered-rate grid — the same seven rates, in the same order — so the committed
/// `framed-ring-rt` D10 baseline, and every `just ci` diff against it, keeps meaning what it meant.
///
/// This lock exists because the pipeline tests above no longer sweep the committed grid: they pass
/// `--rates` (see [`PIPELINE_RATES`]) to get the load headroom the dev box cannot otherwise give them. If
/// nothing replaced that coverage, the framed grid would have become the ONE committed grid that nothing
/// pins — a silent hole in the D10 ruler, opened by a flake fix. So the coverage moves here, and it comes
/// back STRONGER: the old version proved the grid only when the box happened to sustain it.
///
/// LOAD-INDEPENDENT BY CONSTRUCTION, which is the whole point. It asserts on the RATE LIST the sweep
/// printed — `run_probe` emits one machine line per grid rate whether it sustained or not — and NEVER on
/// timing, sustainability, or the exit code. No amount of background load can flip it, so it can be the
/// grid's guard on a laptop that cannot be trusted to hit 500k.
///
/// ANTI-FAKE: the expected grid is a LITERAL, not a read of the constant being pinned, so an implementer
/// who "helpfully" retunes the default grid (the tempting shortcut for the very flake this file just
/// fixed) fails here — which is exactly the point: a moved default silently invalidates the committed
/// baseline. The rates come from the machine lines the binary PRINTED, so a config echo cannot satisfy it.
#[test]
fn floor_framed_sweeps_the_committed_grid_unchanged_when_rates_is_absent() {
    let out = out_path("committed-grid");
    // NOTE: the exit code is deliberately IGNORED. Under load the committed grid's lowest rate may not
    // sustain, making the run `valid:false` and `floor` exit non-zero — which is the harness being honest,
    // not a defect, and is precisely the timing dependence this lock exists to avoid. The GRID is the
    // observable; whether the box could keep up with it is a different question, asked elsewhere.
    let (_success, stdout, _stderr) = run_floor_over(&out, "l1-committed-grid", "l1-framed-committed-grid", None);
    let _ = std::fs::remove_file(&out);

    assert_eq!(
        swept_rates(&stdout),
        COMMITTED_FRAMED_GRID.to_vec(),
        "absent --rates, floor --probe framed MUST sweep the committed grid unchanged — a moved default \
         silently invalidates the committed framed-ring-rt D10 baseline and every `just ci` diff against \
         it; stdout:\n{stdout}"
    );
}

/// PROVES (AC5, the machine line): every `RUN VALID` line `floor --probe framed` prints
/// agrees with the artifact it writes — same metric, and the same `p99_9` at the same
/// `offered_ops_per_sec`.
///
/// ANTI-FAKE: the stdout line and the JSON artifact are two independently emitted views of
/// one run; an implementation that hard-codes a passing `RUN VALID` line (or that computes
/// the printed tail differently from the recorded one) diverges and fails the cross-check.
/// There must be at least one `RUN VALID` line, so a `floor` that never prints the
/// validity-gate output fails too. The metric on each line must be `framed-ring-rt`,
/// catching a mis-wired probe.
#[test]
fn floor_framed_stdout_run_valid_lines_match_the_written_artifact() {
    let out = out_path("machineline");
    let (success, stdout, stderr) = run_floor(&out, "l1-machine-line", "l1-floor-framed-e2e-line");
    assert!(
        success,
        "floor --probe framed must succeed; stdout: {stdout}\nstderr: {stderr}"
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
            Some(FRAMED_METRIC),
            "each RUN VALID line must name the framed-ring-rt metric: {line}"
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

/// PROVES (emitter↔consumer contract): the artifact `floor --probe framed` writes is a
/// well-formed, loadable candidate — invoked with no `--baseline`/`--prior-layer` it is
/// accepted by the real `drift-gate` binary (exit zero via `NoBaseline`) precisely because
/// it is `valid:true` and schema-conformant.
///
/// ANTI-FAKE: `drift::diff(None, candidate)` returns `InvalidCandidate` (exit non-zero) for
/// a `valid:false` candidate and errors on malformed JSON. So a `floor` that writes a
/// `valid:false`, truncated, or schema-divergent artifact makes `drift-gate` exit non-zero
/// and fails this test. This closes the emitter↔consumer contract behaviorally, through both
/// real binaries — independent of the cross-layer `--prior-layer` diff (which the committed
/// oracle below exercises).
#[test]
fn floor_framed_output_is_a_loadable_candidate_the_drift_gate_accepts() {
    let out = out_path("diffable");
    let (success, stdout, stderr) = run_floor(&out, "l1-diffable", "l1-floor-framed-e2e-diffable");
    assert!(
        success,
        "floor --probe framed must succeed; stdout: {stdout}\nstderr: {stderr}"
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
        "the artifact floor --probe framed writes must be accepted by drift-gate as a valid, \
         well-formed candidate; a valid:false or malformed artifact would be rejected. \
         printed: {printed}"
    );
}

/// PROVES (AC6 + AC7 + D10 authenticity): the COMMITTED framed baseline exists on the
/// non-test path `bench/baselines/framed-ring-rt.json`, is STRUCTURALLY a valid, diffable
/// baseline — right metric/unit, valid:true, a non-empty ascending tail-ordered curve,
/// throughput tied to the top rate, non-empty provenance — and was recorded on the
/// D10-authoritative ARM-Linux Graviton (linux/aarch64), not a dev box.
///
/// SCOPE + TEETH: the structural assertions enforce validity + the PRESENCE of provenance.
/// Authenticity is enforced IN-BAND (symmetric with the ring/UDP/fdatasync/shm committed-
/// baseline tests): the environment must carry the POSITIVE `linux` AND `aarch64` markers
/// `floor` stamps from `std::env::consts::{OS,ARCH}` on the Graviton, and must NOT carry the
/// loud dev-scaffold markers. This puts the "no fabricated numbers" spine (SPEC §8 D3/D10) on
/// the gate ladder: an accidental scaffold-overwrite of the committed baseline fails `just
/// test`/`just ci`, not merely review. (A deliberately hand-forged linux/aarch64-labeled JSON
/// could still pass — the teeth defend against the ACCIDENTAL dev-box overwrite, the real risk.)
///
/// INTENDED RED until the operator records the real baseline on the D10 box via
/// `just record-baseline framed bench/baselines/framed-ring-rt.json` (mirrors the S0.1–S0.4
/// committed-baseline tests' intended RED — the D10 recording is a Step-6 precursor, after the
/// code reviews clean).
#[test]
fn committed_framed_baseline_is_a_real_valid_usable_artifact() {
    let baseline_path = Path::new(env!("CARGO_MANIFEST_DIR")).join("baselines/framed-ring-rt.json");

    let artifact: RunArtifact = drift::load(&baseline_path).unwrap_or_else(|e| {
        panic!(
            "the committed AC6 baseline {} must exist and load (produce it with \
             `just record-baseline framed bench/baselines/framed-ring-rt.json`, the two-stage \
             median-of-medians cloud recording): {e:?}",
            baseline_path.display()
        )
    });

    assert_eq!(
        artifact.metric, FRAMED_METRIC,
        "committed baseline metric id (framed-ring-rt)"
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

    // D10 authenticity (in-band teeth): linux AND aarch64 conjunction names the Graviton
    // class (linux alone matches a linux dev box, aarch64 alone an Apple-Silicon dev box),
    // and no dev-scaffold markers.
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
}

/// PROVES (AC6, THE CO-EQUAL DRIFT ORACLE — the first real cross-layer verdict): the
/// committed `framed-ring-rt` baseline, diffed against the committed `inproc-ring-rt` ring
/// floor via `drift-gate --prior-layer`, is WITHIN the D4 budget — the binary exits ZERO
/// (a real `WithinBudget`, NOT a `NoBaseline` pass) — AND surfaces the D12 cumulative
/// disclosure line. This is exactly the invocation `just ci` gains at L1.
///
/// ANTI-FAKE: the exit code is the contract `just ci` gates on. It is asserted at the
/// process boundary (not a library verdict variant — the design leaves the verdict enum
/// shape open, and the memory lesson "assert the invariant at the outermost observable
/// boundary" applies). Un-fakeable teeth, once the flag + recording exist:
///  * The two artifacts carry DIFFERENT metrics (`inproc-ring-rt` vs `framed-ring-rt`), so an
///    implementer who wired `--prior-layer` to the existing same-metric `diff` would get a
///    `MetricMismatch` FAIL (exit non-zero) and fail this exit-zero assertion — proving a
///    genuinely SEPARATE cross-layer path was built.
///  * If a REGRESSED framed baseline is ever committed (p99.9 > 2× the ring, or throughput <
///    80%), the binary exits non-zero and this test goes red — the drift gate has teeth on
///    the real committed pair, not just fixtures.
///  * The `DISCLOSE D12` assertion proves the D12 cumulative disclosure (AC7) is emitted, not
///    dropped.
///
/// INTENDED RED until the D10 recording lands (the framed baseline does not exist yet): the
/// oracle must be a REAL asserted diff, never a silently-skipped check, so it fails loudly
/// (naming the pending recording) rather than passing vacuously. It goes green the moment the
/// operator records `bench/baselines/framed-ring-rt.json` on the D10 box and it is within D4.
#[test]
fn committed_framed_baseline_is_within_d4_budget_of_the_ring_floor_via_prior_layer() {
    let ring = Path::new(env!("CARGO_MANIFEST_DIR")).join("baselines/inproc-ring-rt.json");
    let framed = Path::new(env!("CARGO_MANIFEST_DIR")).join("baselines/framed-ring-rt.json");

    // The prior-layer (ring) baseline must already exist (S0.1). Load it so a missing/broken
    // ring baseline is a clear, distinct failure from the pending framed recording.
    let ring_artifact = drift::load(&ring).unwrap_or_else(|e| {
        panic!(
            "the committed ring (prior-layer) baseline {} must load: {e:?}",
            ring.display()
        )
    });
    assert_eq!(
        ring_artifact.metric, RING_METRIC,
        "the prior-layer baseline must be the ring floor (inproc-ring-rt)"
    );

    // INTENDED RED until the D10 recording: the co-equal drift oracle is a real assertion, so
    // a missing framed baseline fails loudly (never a silent skip).
    assert!(
        framed.exists(),
        "the committed L1 baseline {} does not exist yet — record it on the D10 box via \
         `just record-baseline framed bench/baselines/framed-ring-rt.json`. The cross-layer \
         drift oracle (framed vs the ring floor, D4) is the co-equal deliverable of this slice \
         and is asserted here, not deferred.",
        framed.display()
    );

    let out = Command::new(env!("CARGO_BIN_EXE_drift-gate"))
        .args([
            "--prior-layer",
            ring.to_str().unwrap(),
            "--candidate",
            framed.to_str().unwrap(),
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
        "the FIRST real cross-layer verdict: drift-gate --prior-layer <ring> --candidate \
         <framed> must exit ZERO (WithinBudget) — the framing layer stays within D4 (p99.9 \
         <= 2x the ring, throughput >= 80%). A non-zero exit means the committed framed \
         baseline regressed the ring floor (fix at root cause, never weaken D4) OR \
         --prior-layer is wired to the same-metric `diff` (MetricMismatch). printed: {printed}"
    );
    assert!(
        printed.contains("DISCLOSE D12"),
        "the cross-layer verdict must surface the D12 cumulative disclosure line (AC7); \
         printed: {printed}"
    );
}
