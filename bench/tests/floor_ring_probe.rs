//! S0.1 AC1 + AC2 + AC6 — the ruler proven END-TO-END through the production entry
//! point, the `floor` binary.
//!
//! These are the deliverable tests: they invoke `floor` exactly the way a real
//! caller (and the S0.1 baseline-recording step) does, and assert ONLY on
//! outside-observable effects — the process exit code, the JSON artifact `floor`
//! writes, and the `RUN VALID` machine lines it prints. No harness internal is
//! inspected; the artifact is read back through the SAME public `drift::load` the
//! drift gate uses, so a divergence between what `floor` writes and what the gate
//! reads is caught here.
//!
//! Data source proven wired (design "Data-flow"): `RingProbe` (a real cross-thread
//! rtrb SPSC round-trip) → `harness::run_probe` (open-loop, CO-corrected sweep) →
//! `RunArtifact` JSON on disk + `RUN VALID/INVALID` stdout + exit code. If any link
//! in that pipeline is a stub, the assertions below fail.
//!
//! The binary path is resolved at compile time by `CARGO_BIN_EXE_floor`; the file
//! does not compile until Step 3 adds the `src/bin/floor.rs` target — the intended
//! RED.

use std::path::{Path, PathBuf};
use std::process::Command;

use conclave_bench::drift::{self, CurvePoint, RunArtifact};

// Shared cross-binary floor-spawn serializer (DEBT-3, Prong 2). The `#[path]` form is the
// standard Rust idiom for a module SHARED across integration-test files: it avoids `common`
// being compiled as its own test binary while every floor-spawning helper holds the lock.
#[path = "common/mod.rs"]
mod common;

/// Samples per rate — deliberately SMALL. Every assertion in this file is an ORDERING or IDENTITY
/// property (`point.n == N`, strictly-ascending offered rates, `min <= p99 <= … <= max` per point,
/// `max_throughput == curve.last()`, provenance round-trip, the AC7 `RUN INVALID` tooth), and all of these
/// hold for ANY `n >= 1` — hdrhistogram is tail-ordered by construction on any sample count. So a small `n`
/// does not weaken a single assertion here; it is NOT "large enough that the percentiles are statistically
/// well defined" (they are not, at `n = 5` they collapse to the max), and it does not need to be — the
/// authoritative percentiles are the D10 cloud recording's, never this dev-box pipeline test's.
///
/// WHY SMALL AND NOT 2000: the pinned sweep's window is `n/R`, and that window is the floor's RUNTIME. A
/// short window is what keeps this test fast AND keeps its runtime from bleeding into a neighbouring cell's
/// bracket where a gate authenticates one (the L3.C fixtures). The sustain slack is `(0.0204*n + 1)/R`,
/// whose ratio to the window `n/R` is `0.0204 + 1/n` — MAXIMISED at small `n`. So small `n` buys a given
/// absolute slack in the SHORTEST possible window. See [`PIPELINE_RATES`].
const N: u64 = 5;

/// The offered-rate grid the E2E PIPELINE tests sweep (`--rates`), and why it is NOT the committed grid.
///
/// These tests exist to prove *the pipeline produces a valid artifact* — not to prove anything about the
/// dev box's throughput. Sweeping the COMMITTED grid made them do both by accident, and the second job was
/// a coin flip. This is the same fix `floor_framed_probe.rs` landed at L1, applied to the probe that needed
/// it just as badly; the dev laptop is explicitly NOT the authoritative venue (D10).
///
/// ★ THE DERIVATION FOR EVERY PINNED `--rates` IN THE SUITE LIVES HERE. ★ The sibling pins
/// (`floor_log_probe`, `sample_budget_e2e`, `l3c_floor_flags`, and the L3.C scaffolding files) carry a
/// summary and point back at this block. It is NOT the 10k "loaded-box low anchor" the udp/tcp/session
/// committed grids use, and the reason is measured, not aesthetic.
///
/// **WRITE THE RATIO.** A rate is SUSTAINED iff `achieved >= 0.98 * offered`, i.e. iff the sweep's last
/// completion overran the nominal window `n/R` by at most 2.04%. Against the last INTENDED send at
/// `(n-1)/R`, the absorbable overrun — the SLACK — is therefore `(0.0204*n + 1)/R`. Two things follow, and
/// the second is the lever:
///  * the slack's ratio to the window `n/R` is `(0.0204*n + 1)/n = 0.0204 + 1/n`, which is MAXIMISED at
///    small `n` — the `1/n` term is ONE WHOLE INTER-SAMPLE GAP. So the CHEAPEST way to buy a target absolute
///    slack is small `n` + low `R`: `--n 5 --rates 25` buys **44 ms** of slack in a **200 ms** window, the
///    SAME slack that `--n 2000 --rates 1000` buys in a **2 s** window — 10x the wall time for nothing.
///  * `samples_for_rate(R, 5) = min(5, max(50_000, 30R)) = 5` for every `R >= 1` (the ceiling 5 is below the
///    50_000 sample floor), so the window here is exactly `5/R` — `n` is a free parameter of this test.
///
/// **TWO QUANTITIES MOVE WITH `R`, AND THEY MOVE IN OPPOSITE DIRECTIONS.** The naive "lower R is safer" model
/// is wrong:
///  * the SLACK grows as R falls;
///  * the RESPONSE TAIL also grows as R falls — a probe's echo peer (and, under `--idle backoff`, the whole
///    node) goes COLD between widely-spaced requests, so on a contended box it must be RESCHEDULED before it
///    can answer. The pacer never sleeps (it busy-spins to each intended send time — `harness::measure_rate`),
///    so after a late response it fires the backlogged samples back-to-back and the schedule RECOVERS; only
///    what it cannot recover has to fit inside the slack.
///
/// So there is a DANGER ZONE where the tail has outgrown the slack but the slack has not yet outgrown the
/// tail. MEASURED at `--n 2000`, 12 runs per cell under 12 CPU spinners on 10 cores (runs in which `floor`
/// exited non-zero) — this is what rules out the 10k "loaded-box low anchor" the udp/tcp/session grids use:
///
/// | `--rates` (at `--n 2000`) | window | slack   | ring  | log spin | log `--idle backoff` |
/// |---------------------------|--------|---------|-------|----------|----------------------|
/// | 100_000                   | 0.02 s |  0.4 ms |  0/12 |  0/12    | **12/12 FAILED**     |
/// |  10_000                   | 0.20 s |  4.2 ms |  3/12 |  4/12    | **8/12 FAILED** ← danger zone |
/// |   1_000                   | 2.00 s | 41.8 ms |  0/12 |  0/12    | **0/12** ✓           |
///
/// The cheap HIGH anchor is a trap: it survives on 0.4 ms of slack only while the peer stays hot (a property
/// of the box's spare cores, not a margin), and is fatal to a PARKED node (backoff achieved 35_612 of
/// 100_000). The 10k anchor sits in the danger zone. Only a slack of **~40 ms+** held for all three probes.
///
/// **THE CHOSEN ANCHOR: `--n 5 --rates 10,25`.** Both points carry a robust slack (110 ms at 10, 44 ms at
/// 25) and MEASURED 0 failures in 12 runs each under 12 spinners (ring and log, spin and backoff — the
/// hardest cell). Two ascending points keep the strictly-ascending and `max_throughput == curve.last()`
/// assertions from going vacuous on a one-point curve; if `25` ever flaps INVALID the curve carries one
/// point and every assertion still holds (a lost tooth, never a red). Total sweep = `5/10 + 5/25` =
/// **0.7 s**, versus 2.4 s for the `--n 2000` grid it replaced — the small-`n` claw-back. It stays an order
/// of magnitude below the **30 s** at which `common::floor_serial()` reclaims its lock as STALE. **Do not
/// move these without re-deriving BOTH the slack AND the window.**
const PIPELINE_RATES: &str = "10,25";

/// A unique temp path for a `floor --out` artifact, keyed by test name + pid so
/// parallel test binaries never collide. Dependency-free (no `tempfile`).
fn out_path(tag: &str) -> PathBuf {
    std::env::temp_dir().join(format!("conclave-floor-{}-{}-{tag}.json", std::process::id(), N))
}

/// Invokes `floor --probe ring` over the E2E [`PIPELINE_RATES`] and returns `(success, stdout, stderr)`.
///
/// ★ THIS PIN RESTS ON A LOCK THAT LIVES IN ANOTHER FILE. NAMED HERE, BECAUSE THE DEPENDENCY IS OTHERWISE
/// INVISIBLE FROM BOTH ENDS. ★
///
/// Once these tests pass `--rates`, NOTHING in this file sweeps the committed ring grid any more — so the
/// contract *"absent `--rates`, `floor --probe ring` sweeps EXACTLY the committed five rates"* (the contract
/// the D10 `inproc-ring-rt` baseline and every `just ci` diff against it depend on: `--rates` is ABSENT from
/// both) is held ELSEWHERE:
///
/// > **`l3c_floor_flags.rs::floor_sweeps_the_committed_grid_unchanged_when_rates_is_absent`**
///
/// **WHY THAT MAKES THIS PIN SAFE:** that test asserts on the RATE LIST `floor` printed — `run_probe` emits
/// one machine line per grid rate whether or not it sustained — and never on timing or the exit code, so no
/// load can flip it; and its expectation is a LITERAL `[500_000, 1_000_000, 2_000_000, 4_000_000, 8_000_000]`,
/// so a "helpfully" retuned default cannot satisfy it. That literal was CHECKED against
/// `probes::ring::RING_OFFERED_RATES_OPS_PER_SEC` before this pin landed — it really is the RING grid, not a
/// sibling's. (The lesson behind that check: a previous flake fix *claimed* a sibling lock covered the framed
/// grid; the lock it named pinned the RING grid, and a reviewer caught it.)
///
/// **IF YOU DELETE OR REWRITE THAT TEST, THIS FILE'S COVERAGE HOLE OPENS SILENTLY** — the committed ring grid
/// would be guarded by nothing while everything still looked green. It is registered as a must-survive guard
/// in `deploy/l3c/guard-registry.json` (enforced by `guard_registry.rs`), so removing it now requires deleting
/// a row that states this hazard in words. No duplicate assertion is kept here: a second copy would be noise,
/// and the registry is the mechanism that keeps the single copy from vanishing.
///
/// (`floor_framed_probe.rs` carries its own equivalent lock for the framed grid; `floor_log_probe.rs` gains
/// one for the log grid in the same change, because that grid had none at all.)
fn run_floor(out: &Path, env_note: &str, run_id: &str) -> (bool, String, String) {
    // Serialize this floor spawn across the whole test suite (DEBT-3): the NAMED guard lives
    // until the helper returns, holding the cross-binary lock across `.output()` so no other
    // `floor` process runs concurrently and oversubscribes the box.
    let _serial = common::floor_serial();
    let output = Command::new(env!("CARGO_BIN_EXE_floor"))
        .args([
            "--probe",
            "ring",
            "--out",
            out.to_str().unwrap(),
            "--n",
            &N.to_string(),
            "--rates",
            PIPELINE_RATES,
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

/// PROVES (AC1 + AC2, the deliverable): a real ring-probe run driven through `floor`
/// writes a `valid:true` artifact whose curve is non-empty, ascending by offered
/// rate, tail-ordered per point, carries exactly `n` samples per point, ties
/// `max_throughput_ops_per_sec` to the top sustained rate, is tagged with the right metric /
/// unit, and names its provenance (harness + environment + run).
///
/// ANTI-FAKE: every asserted value is produced by the real pipeline, not by the
/// test. An empty-stub `floor` cannot write a non-empty ascending curve; a phantom
/// that emits canned numbers cannot make `n == 5` per point AND tie
/// `max_throughput_ops_per_sec` to `curve.last().offered_ops_per_sec` AND pass tail ordering AND
/// echo back the `--env-note`/`--run` I passed in `provenance`. The provenance
/// checks enforce D3 (no anonymous numbers). Reusing the SAME `drift::load` the gate
/// uses means a schema the gate could not parse fails here too.
#[test]
fn floor_ring_run_writes_a_valid_tail_ordered_ascending_curve() {
    let out = out_path("deliverable");
    let env_note = "s0.1-behavioral-test darwin-dev-box";
    let run_id = "s0.1-floor-e2e-deliverable";

    let (success, stdout, stderr) = run_floor(&out, env_note, run_id);
    assert!(
        success,
        "floor must exit zero on a real ring run. The sweep is anchored at rates carrying 44-110 ms of \
         sustain slack in a 0.7 s window (see PIPELINE_RATES), measured 0 failures in 12 runs under 12 CPU \
         spinners, so this can no longer fail merely because the box was busy; a non-zero exit now means the \
         pipeline is genuinely stubbed or incomplete. stdout: {stdout}\nstderr: {stderr}"
    );

    let artifact: RunArtifact = drift::load(&out).unwrap_or_else(|e| {
        panic!("floor's --out artifact must load through the same drift::load the gate uses: {e:?}")
    });
    let _ = std::fs::remove_file(&out);

    assert_eq!(artifact.metric, "inproc-ring-rt", "AC2 metric id");
    assert_eq!(artifact.unit, "ns", "ring round-trip latency is in ns");
    assert!(
        artifact.valid,
        "a run that sustained at least its lowest rate must be valid:true"
    );
    assert!(
        !artifact.curve.is_empty(),
        "a valid ring run must have a non-empty curve"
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
        artifact.provenance.environment.contains("s0.1-behavioral-test"),
        "provenance.environment must carry the --env-note: {}",
        artifact.provenance.environment
    );
    assert!(
        artifact.provenance.run.contains("s0.1-floor-e2e-deliverable"),
        "provenance.run must carry the --run id: {}",
        artifact.provenance.run
    );
}

/// PROVES (AC1, the machine line): every `RUN VALID` line `floor` prints agrees with
/// the artifact it writes — same metric, and the same `p99_9` at the same
/// `offered_ops_per_sec`.
///
/// ANTI-FAKE: the stdout line and the JSON artifact are two independently emitted
/// views of one run; an implementation that hard-codes a passing `RUN VALID` line
/// (or that computes the printed tail differently from the recorded one) diverges
/// and fails the cross-check. There must be at least one `RUN VALID` line, so a
/// `floor` that never prints the validity gate output fails too.
#[test]
fn floor_ring_stdout_run_valid_lines_match_the_written_artifact() {
    let out = out_path("machineline");
    let (success, stdout, stderr) = run_floor(&out, "s0.1-machine-line", "s0.1-floor-e2e-line");
    assert!(success, "floor must succeed; stdout: {stdout}\nstderr: {stderr}");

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
            Some("inproc-ring-rt"),
            "each RUN VALID line must name the metric: {line}"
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

/// PROVES (pipeline, floor → gate): the artifact `floor` writes is a USABLE baseline
/// — it round-trips through the real `drift-gate` binary, which accepts it (exit
/// zero via `NoBaseline`) precisely because it is `valid:true` and well-formed.
///
/// ANTI-FAKE: `drift::diff(None, candidate)` returns `InvalidCandidate` (exit
/// non-zero) for a `valid:false` candidate and errors on malformed JSON. So a
/// `floor` that writes a `valid:false`, truncated, or schema-divergent artifact
/// makes `drift-gate` exit non-zero and fails this test. This closes the emitter↔
/// consumer contract behaviorally, through both real binaries.
#[test]
fn floor_output_is_a_valid_baseline_the_drift_gate_accepts() {
    let out = out_path("diffable");
    let (success, stdout, stderr) = run_floor(&out, "s0.1-diffable", "s0.1-floor-e2e-diffable");
    assert!(success, "floor must succeed; stdout: {stdout}\nstderr: {stderr}");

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
        "the artifact floor writes must be accepted by drift-gate as a valid, \
         well-formed candidate (NoBaseline pass); a valid:false or malformed \
         artifact would be rejected. printed: {printed}"
    );
}

/// PROVES (AC6 + carried item (a) + D10 authenticity): the COMMITTED ring baseline
/// exists on the non-test path `bench/baselines/inproc-ring-rt.json`, is STRUCTURALLY
/// a valid, diffable baseline — right metric/unit, valid:true, a non-empty ascending
/// tail-ordered curve, throughput tied to the top rate, and non-empty provenance
/// (harness + environment + run) — is accepted by `drift-gate` (item (a): the file
/// `just ci` diffs must be a valid candidate), AND was recorded on the D10-authoritative
/// ARM-Linux Graviton (linux/aarch64), not a dev box.
///
/// SCOPE + TEETH: the structural assertions enforce validity + the PRESENCE of
/// provenance. Authenticity is now enforced IN-BAND (no longer left to the out-of-band
/// honor system, and symmetric with the UDP committed-baseline test): the environment
/// must carry the POSITIVE `linux` AND `aarch64` markers that `floor` stamps from
/// `std::env::consts::{OS,ARCH}` on the Graviton, and must NOT carry the loud
/// dev-scaffold markers. This moves the "no fabricated numbers" spine (SPEC §8 D3/D10)
/// onto the gate ladder: an accidental scaffold-overwrite of the committed ring baseline
/// (the same accident the UDP test already catches) fails `just test`/`just ci`, not
/// merely review. (A deliberately hand-forged linux/aarch64-labeled JSON could still
/// pass — the teeth defend against the ACCIDENTAL dev-box overwrite, the real risk.)
///
/// STAYS GREEN: unlike the UDP committed-baseline test (intended-RED on the darwin
/// scaffold), the committed ring baseline IS a genuine D10 linux/aarch64 recording, so
/// these teeth PASS. What this test DOES guarantee: a missing file, a `valid:false`
/// file, a wrong-metric file, an empty/un-ordered curve, anonymous provenance, or a
/// dev-box/scaffold environment all fail — and it enforces item (a), that the file
/// `just ci` diffs against parses and is an accepted, valid baseline.
#[test]
fn committed_ring_baseline_is_a_real_valid_usable_artifact() {
    let baseline_path = Path::new(env!("CARGO_MANIFEST_DIR")).join("baselines/inproc-ring-rt.json");

    let artifact: RunArtifact = drift::load(&baseline_path).unwrap_or_else(|e| {
        panic!(
            "the committed AC6 baseline {} must exist and load (produce it with \
             `just record-baseline`, the two-stage median-of-medians cloud recording): {e:?}",
            baseline_path.display()
        )
    });

    assert_eq!(artifact.metric, "inproc-ring-rt", "committed baseline metric id");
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

    // Item (a): the file `just ci` diffs against must be an accepted candidate.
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
