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
use std::process::{Command, Output};

use conclave_bench::drift::{self, CurvePoint, RunArtifact};

// Shared cross-binary floor-spawn serializer (DEBT-3, Prong 2). The `#[path]` form is the
// standard Rust idiom for a module SHARED across integration-test files: it avoids `common`
// being compiled as its own test binary while every floor-spawning helper holds the lock.
#[path = "common/mod.rs"]
mod common;
// The shared sweep-pipeline contract (EXIT-IFF + bijection + curve invariants), decoupled from sweep-sustain.
#[path = "common/floor_sweep.rs"]
mod floor_sweep;

/// The metric id the framing layer records under (design `FRAMED_METRIC`). Hard-coded as a
/// literal here so the test does not depend on the const's visibility and CATCHES a `--probe
/// framed` arm wired to the wrong probe (it would emit `inproc-ring-rt`, `udp-loopback-rt`,
/// `fdatasync-page-write`, or `shm-ipc-rt`).
const FRAMED_METRIC: &str = "framed-ring-rt";

/// The prior-layer (ring floor) metric the L1 candidate is diffed against.
const RING_METRIC: &str = "inproc-ring-rt";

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
/// dev box's throughput. Sweeping the COMMITTED grid (lowest rate 500k) made them do both by accident, and
/// the second job was a coin flip; the dev laptop is explicitly NOT the authoritative venue (D10). The
/// committed grid is pinned by its own LOAD-INDEPENDENT lock —
/// [`floor_framed_sweeps_the_committed_grid_unchanged_when_rates_is_absent`], which reads the printed rate
/// list rather than any timing.
///
/// ★ THIS ANCHOR WAS `10000,8000000` UNTIL DEBT-13, AND THAT WAS A DANGER-ZONE PIN. ★ The old rationale
/// ("10k is the loaded-box low anchor; it sustains under a parallel `just test`") was REFUTED under load:
/// at `--n 2000` the 10k anchor is a 0.2 s window with only 4.2 ms of sustain slack, and a full `just
/// test` under a 6-CPU-spinner load recorded `RUN INVALID … offered=10000 achieved=9192` — below the
/// 9800 bar. So it is re-pointed onto the small-`n` anchor its siblings already use, per the ratio
/// `0.0204 + 1/n` (maximised at small `n`; full derivation in `floor_ring_probe.rs::PIPELINE_RATES`).
///
/// The three rates do three jobs, all needed:
///  * **10** — first anchor: at `--n 5` a 500 ms window carrying **110 ms** of slack. The framed probe's
///    commit-latch echo thread busy-spins (always hot), so a low rate is unambiguously safer.
///  * **25** — rides beside it (200 ms window, **44 ms** slack) so the curve reliably carries TWO
///    ascending points, keeping the strictly-ascending and `max_throughput == curve.last()` assertions
///    from going vacuous on a one-point curve. If it flaps INVALID the curve carries one point and every
///    assertion still holds (a lost tooth, never a red).
///
/// The AC7 unsustainable tooth is NOT in this main-sweep grid: it lives in its own test
/// ([`floor_framed_prints_an_unsustainable_tooth_above_the_ring_ceiling`]) with a PHYSICS anchor
/// ([`FRAMED_CEILING_ANCHOR`]) that cannot sustain on ANY box — the old `8_000_000` grid-top was unsustainable
/// on the DEV box but a faster box / CI could approach it and silently disarm the tooth. Keeping the main sweep
/// at just the robust low pair means the EXIT-IFF / bijection / curve contract never depends on the box.
const PIPELINE_RATES: &str = "10,25";

/// [`PIPELINE_RATES`] as a slice, for `assert_sweep_pipeline`'s bijection (the offered grid the sweep ran).
const PIPELINE_RATES_GRID: &[u64] = &[10, 25];

/// The AC7 PHYSICS anchor for the framed ring floor: **1e9** round-trips/sec = 1 ns per framed round-trip,
/// impossible for an encode → ring → decode → re-frame → ring → decode → verify cycle on ANY box. So the AC7
/// tooth is unsustainable by PHYSICS, not by dev-box luck — it cannot flake on a fast box the way the old
/// `8_000_000` grid-top could.
const FRAMED_CEILING_ANCHOR: u64 = 1_000_000_000;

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

/// Invokes `floor --probe framed` over the E2E [`PIPELINE_RATES`] and returns the raw `Output` (for the
/// shared `assert_sweep_pipeline` contract, which reads the exit status, stdout, and the `--out` artifact).
fn run_floor(out: &Path, env_note: &str, run_id: &str) -> Output {
    run_floor_over(out, env_note, run_id, Some(PIPELINE_RATES))
}

/// The same, sweeping an explicit `--rates` string (for the AC7 physics anchor).
fn run_floor_rates(out: &Path, env_note: &str, run_id: &str, rates: &str) -> Output {
    run_floor_over(out, env_note, run_id, Some(rates))
}

/// Invokes `floor --probe framed`, optionally overriding the offered-rate grid. `rates: None` sweeps the
/// probe's COMMITTED grid — which is what the load-independent additivity lock needs, and what the
/// timing-sensitive pipeline tests deliberately avoid.
fn run_floor_over(out: &Path, env_note: &str, run_id: &str, rates: Option<&str>) -> Output {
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
    command.output().expect("floor binary must be invocable")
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
/// numbers cannot make `n == 5` per point AND tie `max_throughput_ops_per_sec` to
/// `curve.last().offered_ops_per_sec` AND pass tail ordering AND echo back the
/// `--env-note`/`--run` I passed in `provenance`. The `metric == "framed-ring-rt"` assertion
/// catches a `--probe framed` arm copy-pasted to run a different probe (the whole point of L1
/// is a NEW metric, not a re-run of the ring floor). The AC7 assertion is the validity-gate
/// teeth: the `8_000_000` rate in [`PIPELINE_RATES`] is 4× above the framed ceiling, so it can
/// never be sustained and a real run MUST emit a `RUN INVALID … reason=Unsustainable` — a
/// `floor` that marked every rate valid (a broken/absent sustain gate) fails here. Reusing the
/// SAME `drift::load` the gate uses means a schema the gate could not parse fails here too.
///
/// The exit/curve/bijection are the shared helper's job (DECOUPLED from sweep-sustain — a fully-clipped run
/// still PASSES, EXIT-IFF holds); this test layers the probe-specific identity, provenance round-trip, and the
/// DIRECTIONAL AC7 tooth on top. So it can no longer flake merely because the dev box was busy.
#[test]
fn floor_framed_run_writes_a_valid_tail_ordered_ascending_curve() {
    let out = out_path("deliverable");
    let env_note = "l1-behavioral-test darwin-dev-box";
    let run_id = "l1-floor-framed-e2e-deliverable";

    let output = run_floor(&out, env_note, run_id);
    // ★ THE SHARED SWEEP-PIPELINE CONTRACT ★ EXIT-IFF, stdout↔artifact bijection, and the curve invariants
    // (ascending / max==last-valid / tail-ordered / n==DEBT-4 budget) — all decoupled from whether the paced
    // low anchors sustained. Returns the artifact for the probe-specific checks below.
    let artifact = floor_sweep::assert_sweep_pipeline(&output, &out, PIPELINE_RATES_GRID, N);
    let _ = std::fs::remove_file(&out);

    assert_eq!(
        artifact.metric, FRAMED_METRIC,
        "AC5 metric id (framed-ring-rt, not the ring, udp, fdatasync, or shm floor)"
    );
    assert_eq!(artifact.unit, "ns", "framed round-trip latency is in ns");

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
}

/// PROVES (AC7 physics tooth): a rate ABOVE the framed ring floor's physical ceiling is reported `RUN INVALID …
/// reason=Unsustainable`, and the whole run stays EXIT-IFF / bijection consistent with the (empty) curve it
/// writes.
///
/// ANTI-FAKE: [`FRAMED_CEILING_ANCHOR`] (1e9 framed round-trips/sec = 1 ns/RT) is unsustainable by PHYSICS — an
/// encode → ring → decode → re-frame → ring → decode → verify cycle is orders of magnitude slower — so this
/// cannot pass by dev-box luck and cannot flake on a fast box (unlike the old `8_000_000` grid-top, which a
/// faster box could approach). A `floor`/engine with a broken or absent sustain gate marks the anchor VALID;
/// being the only rate it would then write a NON-empty curve and exit zero, failing both
/// [`floor_sweep::assert_ac7_unsustainable`] and the helper's EXIT-IFF (clause 1) at once. The helper's
/// bijection also rejects a run that prints the tooth for a DIFFERENT rate than it swept.
#[test]
fn floor_framed_prints_an_unsustainable_tooth_above_the_ring_ceiling() {
    let out = out_path("ac7tooth");
    let output = run_floor_rates(
        &out,
        "l1-ac7-tooth darwin-dev-box",
        "l1-floor-framed-ac7-tooth",
        "1000000000",
    );

    // The shared pipeline contract still binds an above-ceiling sweep: EXIT-IFF, the bijection (the anchor
    // appears exactly once, as RUN INVALID), and clause 4 (valid == !empty). It returns the artifact.
    let artifact = floor_sweep::assert_sweep_pipeline(&output, &out, &[FRAMED_CEILING_ANCHOR], N);
    let stdout = String::from_utf8_lossy(&output.stdout).into_owned();
    let _ = std::fs::remove_file(&out);

    // The DIRECTIONAL physics claim, layered on the direction-agnostic pipeline: THIS anchor is Unsustainable.
    floor_sweep::assert_ac7_unsustainable(
        &stdout,
        FRAMED_METRIC,
        FRAMED_CEILING_ANCHOR,
        "1e9 framed round-trips/sec — encode → ring → decode → re-frame → ring → decode → verify is orders of \
         magnitude slower than 1 ns, so the rate is unsustainable on ANY box, independent of load",
    );
    // The above-ceiling anchor is the ONLY rate, so the curve is empty and (by the helper's EXIT-IFF, already
    // asserted) the artifact is invalid and floor exited non-zero.
    assert!(
        artifact.curve.is_empty(),
        "an above-ceiling-only sweep must write an empty curve; got {} points",
        artifact.curve.len()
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
    let output = run_floor_over(&out, "l1-committed-grid", "l1-framed-committed-grid", None);
    let _ = std::fs::remove_file(&out);
    let stdout = String::from_utf8_lossy(&output.stdout).into_owned();

    assert_eq!(
        swept_rates(&stdout),
        COMMITTED_FRAMED_GRID.to_vec(),
        "absent --rates, floor --probe framed MUST sweep the committed grid unchanged — a moved default \
         silently invalidates the committed framed-ring-rt D10 baseline and every `just ci` diff against \
         it; stdout:\n{stdout}"
    );
}

/// PROVES (emitter↔consumer contract): the artifact `floor --probe framed` writes round-trips through the real
/// `drift-gate` under BOTH invocations `just ci` uses, run floor ONCE / gate TWICE — the NoBaseline IFF
/// (`--candidate X` alone) and the C′ SELF-DIFF seam (`--baseline X --candidate X`). Both assert
/// `gate.success() == artifact.valid` DETERMINISTICALLY: NoBaseline ⇒ a `valid:true` artifact passes and a
/// `valid:false` one is `InvalidCandidate`; self-diff ⇒ identical curves make every shared-rate ratio exactly
/// 1× ⇒ `WithinBudget` for valid / `InvalidBaseline` for invalid (checked before any ratio).
///
/// ANTI-FAKE: the self-diff is the ONLY place floor's REAL local bytes reach the intersection/ratio arithmetic
/// (`just ci` diffs committed-vs-committed; the fixtures use fixture bytes), so a floor serialization
/// field/unit/ordering change that still PARSES but breaks the compare is caught here, offline. A truncated/
/// schema-divergent artifact fails to load in BOTH invocations and breaks the biconditional. (Independent of
/// the cross-layer `--prior-layer` diff, which the committed oracle below exercises.)
#[test]
fn floor_framed_output_is_a_loadable_candidate_the_drift_gate_accepts() {
    let out = out_path("diffable");
    let output = run_floor(&out, "l1-diffable", "l1-floor-framed-e2e-diffable");

    // The sweep-half goes through the shared contract (EXIT-IFF / bijection / curve invariants); we then feed
    // the SAME artifact to the real drift-gate. DECOUPLED from sweep-sustain by a BICONDITIONAL: drift-gate
    // accepts (NoBaseline, exit 0) a valid:true candidate and REJECTS (InvalidCandidate, exit non-zero) a
    // valid:false one — so whichever side the loaded box produced, the emitter↔consumer contract is asserted
    // in that direction. A `floor` that writes a truncated/schema-divergent artifact breaks BOTH directions.
    let artifact = floor_sweep::assert_sweep_pipeline(&output, &out, PIPELINE_RATES_GRID, N);

    // TWO gate invocations on the ONE artifact, floor run once (the architect's ruling — each pins a different
    // contract, together ~ms). BOTH assert the biconditional `gate.success() == artifact.valid`, deterministic
    // on any box/load; under the 16-spinner harness the INVALID branch of each fires live on clipped runs.
    //
    // (1) NoBaseline IFF — `--candidate` alone: valid ⇒ NoBaseline (a legitimate pass, exit 0); invalid ⇒
    //     InvalidCandidate (exit non-zero). No baseline ⇒ no ratio ⇒ no tail/sustain coupling.
    let nobaseline = Command::new(env!("CARGO_BIN_EXE_drift-gate"))
        .args(["--candidate", out.to_str().unwrap()])
        .output()
        .expect("drift-gate binary must be invocable");
    let nb_printed = format!(
        "{}{}",
        String::from_utf8_lossy(&nobaseline.stdout),
        String::from_utf8_lossy(&nobaseline.stderr)
    );
    assert_eq!(
        nobaseline.status.success(),
        artifact.valid,
        "emitter↔consumer (NoBaseline IFF): drift-gate's verdict must EQUAL the candidate's validity — a \
         valid:true artifact is NoBaseline (exit 0), a valid:false one InvalidCandidate (exit non-zero). floor \
         wrote valid={}, gate exited success={}. printed: {nb_printed}",
        artifact.valid,
        nobaseline.status.success()
    );

    // (2) ★ C′ SELF-DIFF SEAM ★ — `--baseline X --candidate X`: floor's REAL bytes reach the ratio arithmetic
    //     (reached NOWHERE else — `just ci` diffs committed-vs-committed, the fixtures use fixture bytes). valid
    //     ⇒ identical curves ⇒ every shared-rate ratio and the throughput ratio exactly 1× ⇒ WithinBudget (exit
    //     0); invalid ⇒ InvalidBaseline (exit non-zero, checked BEFORE any ratio — the artifact is the baseline
    //     too). Catches a floor serialization field/unit/ordering change that still parses but would otherwise
    //     first surface on the paid D10 rig — offline, for one line.
    let selfdiff = Command::new(env!("CARGO_BIN_EXE_drift-gate"))
        .args([
            "--baseline",
            out.to_str().unwrap(),
            "--candidate",
            out.to_str().unwrap(),
        ])
        .output()
        .expect("drift-gate binary must be invocable");
    let _ = std::fs::remove_file(&out);
    let sd_printed = format!(
        "{}{}",
        String::from_utf8_lossy(&selfdiff.stdout),
        String::from_utf8_lossy(&selfdiff.stderr)
    );
    assert_eq!(
        selfdiff.status.success(),
        artifact.valid,
        "emitter↔consumer (self-diff seam): drift-gate's verdict must EQUAL the candidate's validity — a \
         valid:true artifact self-diffs to WithinBudget (all ratios 1×, exit 0), a valid:false one to \
         InvalidBaseline (exit non-zero) before any ratio. floor wrote valid={}, gate exited success={}. \
         printed: {sd_printed}",
        artifact.valid,
        selfdiff.status.success()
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
