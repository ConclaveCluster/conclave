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

/// Samples per rate — deliberately SMALL (mirrors `floor_ring_probe.rs::N` / `floor_log_probe.rs::N`).
/// Every assertion here is an ORDERING or IDENTITY property (`point.n == N`, strict ascent, per-point
/// tail ordering, `max_throughput == curve.last()`, the AC7 `RUN INVALID` tooth) and all hold for ANY
/// `n >= 1`, so a small `n` weakens nothing; the authoritative percentiles are the D10 recording's.
/// `n` is kept small so the pinned sweep's window `n/R` — which IS the floor's runtime — stays short
/// while carrying a robust sustain slack. See [`PIPELINE_RATES`].
const N: u64 = 5;

/// The offered-rate grid the E2E PIPELINE tests sweep (`--rates`), and why it is NOT the committed grid.
///
/// These tests exist to prove *the pipeline produces a valid artifact* — not to prove anything about the
/// dev box's throughput. Sweeping the COMMITTED grid (lowest rate 10k) made them do both by accident, and
/// the second job was a coin flip: MEASURED under 12 CPU spinners on 10 cores, `floor_tcp_run_writes…`
/// failed **10 of 10** runs at the committed grid — the harness being HONEST (the 10k anchor's 4.2 ms
/// slack is squarely in the danger zone the ring derivation identifies), not a defect. The dev laptop is
/// explicitly NOT the authoritative venue (D10). This is the same fix `floor_ring_probe.rs`/
/// `floor_log_probe.rs` landed, applied to the peer floor that needed it just as badly.
///
/// ★ THE FULL DERIVATION IS IN `floor_ring_probe.rs::PIPELINE_RATES` — read it before moving any rate. ★
/// The short form: a rate sustains iff its sweep overran the nominal window `n/R` by <= 2.04%, so the
/// absorbable overrun is `(0.0204*n + 1)/R`, whose ratio to the window is `0.0204 + 1/n` — MAXIMISED at
/// small `n`. The three rates do three jobs, all needed:
///  * **10** — first anchor: at `--n 5` a 500 ms window carrying **110 ms** of slack. The `tcp-echo`
///    child BUSY-SPINS (always hot, no reschedule penalty), so a low rate is unambiguously safer here.
///  * **25** — rides beside it (200 ms window, **44 ms** slack) so the curve reliably carries TWO
///    ascending points, keeping the strictly-ascending and `max_throughput == curve.last()` assertions
///    from going vacuous on a one-point curve. If it flaps INVALID the curve carries one point and every
///    assertion still holds (a lost tooth, never a red).
///  * **800_000** — far above any two-syscall TCP round-trip's ceiling, so it can NEVER sustain, on any
///    box, under any load. It keeps the AC7 teeth: a real run must still print `RUN INVALID …
///    reason=Unsustainable`, and an engine with a broken/absent sustain gate still fails these tests.
///
/// MEASURED: `--rates 10,25,800000 --n 5` exited zero with the invalid band present in **12 of 12** runs
/// under 12 CPU spinners on 10 cores (load avg to 19). Total sweep = `5/10 + 5/25` = **0.7 s** (the 800k
/// point goes INVALID immediately), an order of magnitude below the **30 s** `common::floor_serial()`
/// stale-reclaim window. **Do not move these without re-deriving BOTH the slack AND the window.**
const PIPELINE_RATES: &str = "10,25,800000";

/// The COMMITTED tcp offered-rate grid (`probes::tcp::TCP_OFFERED_RATES_OPS_PER_SEC`), as LITERALS — the
/// lock must not read the constant it is pinning, or a moved default would move the expectation with it.
const COMMITTED_TCP_GRID: &[u64] = &[10_000, 50_000, 400_000, 800_000];

/// A unique temp path for a `floor --out` artifact, keyed by test name + pid so parallel test
/// binaries never collide. Dependency-free (no `tempfile`).
fn out_path(tag: &str) -> PathBuf {
    std::env::temp_dir().join(format!("conclave-floor-tcp-{}-{}-{tag}.json", std::process::id(), N))
}

/// Invokes `floor --probe tcp` over the E2E [`PIPELINE_RATES`] and returns `(success, stdout, stderr)`.
///
/// ★ THIS PIN RESTS ON A LOCK IN THIS SAME FILE. ★ Once these tests pass `--rates`, nothing here sweeps
/// the committed tcp grid any more — so the contract *"absent `--rates`, `floor --probe tcp` sweeps
/// EXACTLY the committed four rates"* (the contract the D10 `tcp-loopback-rt` baseline and every `just
/// ci` diff against it depend on) is held by
/// [`floor_tcp_sweeps_the_committed_grid_unchanged_when_rates_is_absent`], registered as a must-survive
/// grid lock in `deploy/l3c/guard-registry.json`.
fn run_floor(out: &Path, env_note: &str, run_id: &str) -> (bool, String, String) {
    run_floor_over(out, env_note, run_id, Some(PIPELINE_RATES))
}

/// Invoke `floor --probe tcp`, optionally overriding the offered-rate grid. `rates: None` sweeps the
/// probe's COMMITTED grid — what the load-independent additivity lock needs, and what the timing-
/// sensitive pipeline tests deliberately avoid. Holds the DEBT-3 cross-binary `floor_serial()` lock
/// across `.output()` so no other `floor` process (each tcp floor spawns a tcp-echo child) runs
/// concurrently and oversubscribes the box.
fn run_floor_over(out: &Path, env_note: &str, run_id: &str, rates: Option<&str>) -> (bool, String, String) {
    let _serial = common::floor_serial();
    let mut args: Vec<String> = vec![
        "--probe".into(),
        "tcp".into(),
        "--out".into(),
        out.to_str().unwrap().into(),
        "--n".into(),
        N.to_string(),
        "--env-note".into(),
        env_note.into(),
        "--run".into(),
        run_id.into(),
    ];
    if let Some(rates) = rates {
        args.push("--rates".into());
        args.push(rates.into());
    }
    let output = Command::new(env!("CARGO_BIN_EXE_floor"))
        .args(&args)
        .output()
        .expect("floor binary must be invocable");
    (
        output.status.success(),
        String::from_utf8_lossy(&output.stdout).into_owned(),
        String::from_utf8_lossy(&output.stderr).into_owned(),
    )
}

/// The offered rates named by the `RUN VALID` / `RUN INVALID` machine lines in `stdout`, in printed
/// order. `run_probe` emits exactly ONE line per swept rate whether or not it sustained, so this is the
/// rate GRID the binary actually swept — a deterministic observable that does NOT depend on how much
/// headroom the box happened to have. That is what makes the additivity lock immune to load.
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
/// numbers cannot make `n == 5` per point AND tie `max_throughput_ops_per_sec` to
/// `curve.last().offered_ops_per_sec` AND pass tail ordering AND echo back the
/// `--env-note`/`--run` I passed in `provenance`. The `metric == "tcp-loopback-rt"` assertion
/// catches a `--probe tcp` arm copy-pasted to run a different probe. The AC7 assertion is the
/// validity-gate teeth: the `800_000` rate in [`PIPELINE_RATES`] cannot be held by any
/// two-syscall TCP round-trip, so a real run MUST emit a `RUN INVALID … reason=Unsustainable` —
/// a `floor` that marked every rate valid (a broken/absent sustain gate) fails here. Reusing the
/// SAME `drift::load` the gate uses means a schema the gate could not parse fails here too.
///
/// The `success` assertion requires the pipeline to sustain the low anchors of [`PIPELINE_RATES`]
/// (10 and 25 ops/s, 44-110 ms of slack, measured 0 failures under 12 CPU spinners). A failure
/// here now means the pipeline is genuinely incomplete/stubbed, not that the box was busy — the
/// DEBT-13 pin is what removed the load coupling, and the fix for the historical loaded-box flake
/// was that pin, NOT weakening this assertion.
#[test]
fn floor_tcp_run_writes_a_valid_tail_ordered_ascending_curve() {
    let out = out_path("deliverable");
    let env_note = "l3.0-behavioral-test dev-box";
    let run_id = "l3.0-floor-tcp-e2e-deliverable";

    let (success, stdout, stderr) = run_floor(&out, env_note, run_id);
    assert!(
        success,
        "floor --probe tcp must exit zero on a real TCP-loopback run. The sweep is anchored at rates \
         carrying 44-110 ms of sustain slack in a 0.7 s window (see PIPELINE_RATES), measured 0 failures \
         in 12 runs under 12 CPU spinners, so this can no longer fail merely because the box was busy; a \
         non-zero exit now means the pipeline is genuinely stubbed or incomplete. stdout: {stdout}\nstderr: {stderr}"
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

/// PROVES (THE ADDITIVITY ORACLE for the tcp grid): absent `--rates`, `floor --probe tcp` sweeps EXACTLY
/// the committed offered-rate grid — the same four rates, in the same order — so the committed
/// `tcp-loopback-rt` D10 baseline, and every `just ci` diff against it, keeps meaning what it meant.
///
/// ★ THIS LOCK IS THE OTHER HALF OF THE PIN ABOVE, AND IT DID NOT EXIST BEFORE IT. ★ The three pipeline
/// tests no longer sweep the committed grid: they pass `--rates` (see [`PIPELINE_RATES`]) to get the load
/// headroom the dev box cannot otherwise give them. Until this change the tcp grid was proven ONLY
/// incidentally, by those tests happening to sweep it — so re-pointing them would have made
/// `tcp-loopback-rt` a committed grid nothing pins: a silent hole in the D10 ruler, opened by a flake
/// fix. So the coverage moves here, and it comes back STRONGER: the old version proved the grid only when
/// the box happened to sustain it.
///
/// LOAD-INDEPENDENT BY CONSTRUCTION, which is the whole point. It asserts on the RATE LIST the sweep
/// printed — `run_probe` emits one machine line per grid rate whether it sustained or not — and NEVER on
/// timing, sustainability, or the exit code. No background load can flip it.
///
/// ANTI-FAKE: the expected grid is a LITERAL, not a read of the constant being pinned, so an implementer
/// who "helpfully" retunes the default grid (the tempting shortcut for the very flake this change fixes)
/// fails here. The rates come from the machine lines the binary PRINTED, so a config echo cannot satisfy
/// it.
#[test]
fn floor_tcp_sweeps_the_committed_grid_unchanged_when_rates_is_absent() {
    let out = out_path("committed-grid");
    // The exit code is deliberately IGNORED: under load the committed grid's lowest rate (10k) may not
    // sustain, making the run non-zero — the harness being honest, not a defect, and precisely the timing
    // dependence this lock exists to avoid. The GRID is the observable.
    let (_success, stdout, _stderr) = run_floor_over(&out, "l3.0-committed-grid", "l3.0-tcp-committed-grid", None);
    let _ = std::fs::remove_file(&out);

    assert_eq!(
        swept_rates(&stdout),
        COMMITTED_TCP_GRID.to_vec(),
        "absent --rates, floor --probe tcp MUST sweep the committed grid unchanged — a moved default \
         silently invalidates the committed tcp-loopback-rt D10 baseline and every `just ci` diff against \
         it; stdout:\n{stdout}"
    );
}
