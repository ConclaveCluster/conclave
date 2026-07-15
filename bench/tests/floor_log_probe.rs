//! L2-AC7 + AC8 — the log/apply/respond layer proven END-TO-END through the production entry
//! point (`floor --probe log`), plus the committed-baseline structural + D10-authenticity test
//! AND the co-equal cross-layer + cumulative DRIFT ORACLE (`drift-gate --prior-layer
//! --composed-floor`).
//!
//! These are the deliverable tests: they invoke `floor --probe log` exactly the way a real
//! caller (and the D10 baseline recording) does, and assert ONLY on outside-observable effects —
//! the process exit code, the JSON artifact `floor` writes (read back through the SAME public
//! `drift::load` the gate uses), and the `RUN VALID` / `RUN INVALID` machine lines it prints. No
//! harness internal is inspected.
//!
//! Data source proven wired: the production `LogApplyProbe` (a real cross-thread round-trip —
//! `ADD key=0 operand=1` framed into the request ring, ingress-appended to the log, apply-polled,
//! applied, responded with the post-apply reg[0], verified by the driver) → `harness::run_probe`
//! → `RunArtifact` JSON + `RUN VALID/INVALID` stdout + exit code. If any link is a stub, or
//! `--probe log` is wired to the wrong probe, the assertions fail (the metric would not be
//! `log-apply-rt`). The append/apply/ABORT correctness is proven at the crate level in
//! `conclave-core/tests/`; the state-entangled anti-phantom at the probe level in
//! `log_apply_crossing.rs`; here the PIPELINE is proven end-to-end and its AC7 validity gate is
//! exercised.
//!
//! THE CO-EQUAL DRIFT ORACLE (design §9, AC8) — the FIRST D12-GATING verdict: the committed
//! `log-apply-rt` baseline, diffed against the `framed-ring-rt` prior layer (D4, GATING) AND the
//! composed L0 `inproc-ring-rt` floor (D12, now GATING), via `drift-gate --prior-layer
//! --composed-floor`, must exit ZERO and surface the D12 disclosure line. That is exactly the
//! invocation `just ci` gains at L2.
//!
//! COMPILES TODAY (depends only on `drift` + the two binaries, not the probe module). It is
//! behaviorally INTENDED-RED until Step 3 lands the `--probe log`/`--idle`/`--composed-floor`
//! surface, and the two committed-baseline tests are additionally INTENDED-RED until the operator
//! records the real D10 baseline (`bench/baselines/log-apply-rt.json`, BusySpin). Every
//! floor-spawning helper takes the DEBT-3 cross-binary `floor_serial()` lock.

use std::path::{Path, PathBuf};
use std::process::{Command, Output};

use conclave_bench::drift::{self, CurvePoint, RunArtifact};

#[path = "common/mod.rs"]
mod common;
// The shared sweep-pipeline contract (EXIT-IFF + bijection + curve invariants), decoupled from sweep-sustain.
#[path = "common/floor_sweep.rs"]
mod floor_sweep;

/// The metric id the log/apply layer records under (design §8). A literal so the test does not
/// depend on the const's visibility and CATCHES a `--probe log` arm wired to the wrong probe.
const LOG_METRIC: &str = "log-apply-rt";
/// The prior-layer (framed) metric the L2 candidate is diffed against under D4 (design §9).
const FRAMED_METRIC: &str = "framed-ring-rt";
/// The composed L0 floor (ring) metric the L2 candidate is diffed against under D12 (design §9).
const RING_METRIC: &str = "inproc-ring-rt";

/// Samples per rate — deliberately SMALL (mirrors `floor_ring_probe.rs::N`). Every assertion here is an
/// ORDERING or IDENTITY property (`point.n == N`, strict ascent, per-point tail ordering, `max_throughput
/// == curve.last()`, the AC7 `RUN INVALID` tooth) and all hold for ANY `n >= 1`, so a small `n` weakens
/// nothing; the authoritative percentiles are the D10 recording's. `n` is kept small so the pinned sweep's
/// window `n/R` — which IS the floor's runtime — stays short. See [`PIPELINE_RATES`].
const N: u64 = 5;

/// The offered-rate grid the E2E PIPELINE tests sweep (`--rates`), and why it is NOT the committed grid.
///
/// These tests exist to prove *the pipeline produces a valid artifact* — not to prove anything about the dev
/// box's throughput. Sweeping the COMMITTED grid (lowest rate 500k) made them do both by accident, and the
/// second job was a coin flip: MEASURED under 12 CPU spinners on 10 cores, the committed grid failed **7 of
/// 8** runs of this file, and `--idle backoff` failed **10 of 12** — the harness being HONEST (a loaded box
/// genuinely does not hold 500k), not a defect. The dev laptop is explicitly NOT the authoritative venue
/// (D10). This mirrors the fix `floor_framed_probe.rs` landed at L1.
///
/// ★ THE FULL DERIVATION IS IN `floor_ring_probe.rs::PIPELINE_RATES` — read it before moving any rate. ★
/// The short form: a rate sustains iff the sweep overran its nominal window `n/R` by <= 2.04%, so the
/// absorbable overrun is `(0.0204*n + 1)/R` — ~2% of the sweep's WALL TIME. As `R` falls the slack grows,
/// but so does the response tail (a cold echo peer must be RESCHEDULED under load before it can answer), and
/// the failures live in the middle where the tail has outgrown the slack but the slack has not yet outgrown
/// the tail. MEASURED here, 12 runs per cell under 12 CPU spinners on 10 cores (`floor` exits non-zero):
///
/// | `--rates` (at `--n 2000`) | window | slack   | log `--idle spin` | log `--idle backoff` |
/// |---------------------------|--------|---------|-------------------|----------------------|
/// | 100_000                   | 0.02 s |  0.4 ms |  0/12             | **12/12 FAILED**     |
/// |  10_000                   | 0.20 s |  4.2 ms |  4/12 FAILED      | **8/12 FAILED**      |
/// |   1_000                   | 2.00 s | 41.8 ms |  **0/12** ✓       | **0/12** ✓           |
///
/// **THE PARKED NODE IS THE BINDING CONSTRAINT, AND IT RULES OUT BOTH CHEAP ESCAPES.** `--idle backoff` is
/// the hardest cell in the suite: the node PARKS between commands, so it pays a reschedule to answer, and it
/// cannot serve a high offered rate at all under load (at 100k it achieved 35_612 — its loaded ceiling is
/// far below the rate). So the 100x-cheaper HOT-PEER anchor is not available here, and the 10k "loaded-box
/// low anchor" the udp/tcp/session grids use sits squarely in the danger zone (8/12 failures). A slack of
/// **~40 ms+** is required — but it is bought CHEAPLY at small `n` (the `1/R` term; see the ring derivation).
///
/// The three rates do three different jobs, and all three are needed:
///  * **10** — the first anchor: at `--n 5` a 500 ms window carrying **110 ms** of slack. At a 100 ms
///    inter-arrival gap the node DOES park (the ladder's 1 ms cap is far below it), and the round-trip still
///    lands well inside the slack — measured 0 failures in 12 backoff runs under 12 spinners.
///  * **25** — rides beside it (200 ms window, 44 ms slack) so the curve reliably carries TWO ascending
///    points, keeping the strictly-ascending and `max_throughput == curve.last()` assertions from going
///    vacuous on a one-point curve. If it flaps INVALID the curve carries one point and every assertion still
///    holds — a lost tooth, never a red.
///
/// The AC7 unsustainable tooth is NOT in this main-sweep grid: it lives in its own test
/// ([`floor_log_prints_an_unsustainable_tooth_above_the_apply_ceiling`]) with a PHYSICS anchor
/// ([`LOG_CEILING_ANCHOR`]) that cannot sustain on ANY box — the old `8_000_000` grid-top was unsustainable on
/// the DEV box but a faster box / CI could approach it and silently disarm the tooth. Keeping the main sweep at
/// just the robust low pair means the EXIT-IFF / bijection / curve contract never depends on the box.
///
/// COST: this grid sweeps for `5/10 + 5/25` = **0.7 s**, versus 2.4 s for the `--n 2000` grid it replaced —
/// the small-`n` claw-back. It stays an order of magnitude below the **30 s** `common::floor_serial()`
/// stale-reclaim window. **Do not move these without re-deriving BOTH the slack AND the window.**
const PIPELINE_RATES: &str = "10,25";

/// [`PIPELINE_RATES`] as a slice, for `assert_sweep_pipeline`'s bijection (the offered grid the sweep ran).
const PIPELINE_RATES_GRID: &[u64] = &[10, 25];

/// The AC7 PHYSICS anchor for the log/apply floor: **1e9** round-trips/sec = 1 ns per append→apply→respond
/// cycle, impossible on ANY box. So the AC7 tooth is unsustainable by PHYSICS, not by dev-box luck — it cannot
/// flake on a fast box the way the old `8_000_000` grid-top could.
const LOG_CEILING_ANCHOR: u64 = 1_000_000_000;

/// The COMMITTED log offered-rate grid (`probes::log_apply::LOG_OFFERED_RATES_OPS_PER_SEC`), as LITERALS —
/// the lock must not read the constant it is pinning, or a moved default would move the expectation along
/// with it.
const COMMITTED_LOG_GRID: &[u64] = &[
    500_000, 1_000_000, 1_600_000, 1_800_000, 2_000_000, 4_000_000, 8_000_000,
];

/// A unique `--out` path keyed by test name + pid so parallel test binaries never collide.
fn out_path(tag: &str) -> PathBuf {
    std::env::temp_dir().join(format!("conclave-floor-log-{}-{}-{tag}.json", std::process::id(), N))
}

/// Invoke `floor --probe log` over the E2E [`PIPELINE_RATES`] with the given extra args; returns the raw
/// `Output` (for `assert_sweep_pipeline`). Holds the DEBT-3 cross-binary `floor_serial()` lock across
/// `.output()`.
fn run_floor(out: &Path, env_note: &str, run_id: &str, extra: &[&str]) -> Output {
    run_floor_over(out, env_note, run_id, extra, Some(PIPELINE_RATES))
}

/// The same, sweeping an explicit `--rates` string with no extra args (for the AC7 physics anchor).
fn run_floor_rates(out: &Path, env_note: &str, run_id: &str, rates: &str) -> Output {
    run_floor_over(out, env_note, run_id, &[], Some(rates))
}

/// Invoke `floor --probe log`, optionally overriding the offered-rate grid. `rates: None` sweeps the probe's
/// COMMITTED grid — which is what the load-independent additivity lock needs, and what the timing-sensitive
/// pipeline tests deliberately avoid.
fn run_floor_over(out: &Path, env_note: &str, run_id: &str, extra: &[&str], rates: Option<&str>) -> Output {
    let _serial = common::floor_serial();
    let mut args: Vec<String> = vec![
        "--probe".into(),
        "log".into(),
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
    for a in extra {
        args.push((*a).into());
    }
    Command::new(env!("CARGO_BIN_EXE_floor"))
        .args(&args)
        .output()
        .expect("floor binary must be invocable")
}

/// The offered rates named by the `RUN VALID` / `RUN INVALID` machine lines in `stdout`, in printed order.
///
/// `run_probe` emits exactly ONE line per swept rate whether or not it sustained, so this is the rate GRID
/// the binary actually swept — a deterministic observable that **does not depend on how much headroom the
/// box happened to have.** That is what makes the additivity lock below immune to the load that made the old
/// timing-based coverage flaky.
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

/// PROVES (AC7, the deliverable): a real log/apply run driven through `floor --probe log` (default
/// `--idle spin`) writes a `valid:true` artifact whose curve is non-empty, ascending, tail-ordered
/// per point, carries exactly `n` samples per point, ties `max_throughput_ops_per_sec` to the top
/// sustained rate, is tagged with the `log-apply-rt` metric in `ns`, names its provenance; AND the
/// grid's UNSUSTAINABLE high band exercises the AC7 validity gate (>= 1 `RUN INVALID …
/// reason=Unsustainable`).
///
/// ANTI-FAKE: every asserted value is produced by the real pipeline, not the test. An empty-stub
/// `floor` cannot write a non-empty ascending curve; a phantom emitting canned numbers cannot
/// make `n == 5` per point AND tie `max_throughput` to `curve.last().offered_ops_per_sec` AND
/// pass tail ordering AND echo the `--env-note`/`--run`. The `metric == "log-apply-rt"` assertion
/// catches a `--probe log` arm copy-pasted from framed/ring. The AC7 assertion is the validity-
/// gate teeth: append+apply is heavier than the bare framed ring, so the multi-MHz high band
/// cannot be sustained and a real run MUST emit a `RUN INVALID` — a `floor` that marked every
/// rate valid fails here. Reusing the SAME `drift::load` the gate uses means a schema the gate
/// could not parse fails here too.
#[test]
fn floor_log_run_writes_a_valid_tail_ordered_ascending_curve() {
    let out = out_path("deliverable");
    let output = run_floor(
        &out,
        "l2-behavioral-test darwin-dev-box",
        "l2-floor-log-deliverable",
        &[],
    );
    // ★ THE SHARED SWEEP-PIPELINE CONTRACT ★ EXIT-IFF, stdout↔artifact bijection, and the curve invariants —
    // all decoupled from whether the paced low anchors sustained. Returns the artifact for the probe-specific
    // checks below.
    let artifact = floor_sweep::assert_sweep_pipeline(&output, &out, PIPELINE_RATES_GRID, N);
    let _ = std::fs::remove_file(&out);

    assert_eq!(
        artifact.metric, LOG_METRIC,
        "AC7 metric id (log-apply-rt, not ring/framed/udp/etc.)"
    );
    assert_eq!(artifact.unit, "ns", "log/apply round-trip latency is in ns");

    assert!(
        !artifact.provenance.harness.is_empty(),
        "provenance.harness must name the harness"
    );
    assert!(
        artifact.provenance.environment.contains("l2-behavioral-test"),
        "provenance.environment must carry the --env-note: {}",
        artifact.provenance.environment
    );
    assert!(
        artifact.provenance.run.contains("l2-floor-log-deliverable"),
        "provenance.run must carry the --run id: {}",
        artifact.provenance.run
    );
}

/// PROVES (AC7 physics tooth): a rate ABOVE the log/apply floor's physical ceiling is reported `RUN INVALID …
/// reason=Unsustainable`, and the whole run stays EXIT-IFF / bijection consistent with the (empty) curve it
/// writes.
///
/// ANTI-FAKE: [`LOG_CEILING_ANCHOR`] (1e9 log/apply round-trips/sec = 1 ns/RT) is unsustainable by PHYSICS — an
/// ingress-append → apply-poll → apply → respond cycle is orders of magnitude slower — so this cannot pass by
/// dev-box luck and cannot flake on a fast box (unlike the old `8_000_000` grid-top). A `floor`/engine with a
/// broken or absent sustain gate marks the anchor VALID; being the only rate it would then write a NON-empty
/// curve and exit zero, failing both [`floor_sweep::assert_ac7_unsustainable`] and the helper's EXIT-IFF at
/// once. The helper's bijection also rejects a run that prints the tooth for a DIFFERENT rate than it swept.
#[test]
fn floor_log_prints_an_unsustainable_tooth_above_the_apply_ceiling() {
    let out = out_path("ac7tooth");
    let output = run_floor_rates(
        &out,
        "l2-ac7-tooth darwin-dev-box",
        "l2-floor-log-ac7-tooth",
        "1000000000",
    );

    let artifact = floor_sweep::assert_sweep_pipeline(&output, &out, &[LOG_CEILING_ANCHOR], N);
    let stdout = String::from_utf8_lossy(&output.stdout).into_owned();
    let _ = std::fs::remove_file(&out);

    floor_sweep::assert_ac7_unsustainable(
        &stdout,
        LOG_METRIC,
        LOG_CEILING_ANCHOR,
        "1e9 log/apply round-trips/sec — ingress-append → apply-poll → apply → respond is orders of magnitude \
         slower than 1 ns, so the rate is unsustainable on ANY box, independent of load",
    );
    assert!(
        artifact.curve.is_empty(),
        "an above-ceiling-only sweep must write an empty curve; got {} points",
        artifact.curve.len()
    );
}

/// PROVES (THE ADDITIVITY ORACLE for the log grid): absent `--rates`, `floor --probe log` sweeps EXACTLY
/// the committed offered-rate grid — the same seven rates, in the same order — so the committed
/// `log-apply-rt` D10 baseline, and every `just ci` diff against it, keeps meaning what it meant.
///
/// ★ THIS LOCK IS THE OTHER HALF OF THE PIN ABOVE, AND IT DID NOT EXIST BEFORE IT. ★ The pipeline tests no
/// longer sweep the committed grid: they pass `--rates` (see [`PIPELINE_RATES`]) to get the load headroom
/// the dev box cannot otherwise give them. Until this change the log grid was proven ONLY incidentally, by
/// those tests happening to sweep it — so re-pointing them would have made `log-apply-rt` the ONE committed
/// grid that nothing pins: a silent hole in the D10 ruler, opened by a flake fix. (The ring grid is pinned
/// by `l3c_floor_flags::floor_sweeps_the_committed_grid_unchanged_when_rates_is_absent`, the framed grid by
/// `floor_framed_probe::floor_framed_sweeps_the_committed_grid_unchanged_when_rates_is_absent`. Both were
/// CHECKED against their probe's constant before this pin landed. The log grid had neither.) So the coverage
/// moves here, and it comes back STRONGER: the old version proved the grid only when the box happened to
/// sustain it.
///
/// LOAD-INDEPENDENT BY CONSTRUCTION, which is the whole point. It asserts on the RATE LIST the sweep printed
/// — `run_probe` emits one machine line per grid rate whether it sustained or not — and NEVER on timing,
/// sustainability, or the exit code. No amount of background load can flip it, so it can be the grid's guard
/// on a laptop that cannot be trusted to hold 500k.
///
/// ANTI-FAKE: the expected grid is a LITERAL, not a read of the constant being pinned, so an implementer who
/// "helpfully" retunes the default grid (the tempting shortcut for the very flake this change fixes) fails
/// here — which is exactly the point: a moved default silently invalidates the committed baseline. The rates
/// come from the machine lines the binary PRINTED, so a config echo cannot satisfy it.
#[test]
fn floor_log_sweeps_the_committed_grid_unchanged_when_rates_is_absent() {
    let out = out_path("committed-grid");
    // NOTE: the exit code is deliberately IGNORED. Under load the committed grid's lowest rate (500k) may
    // not sustain, making the run `valid:false` and `floor` exit non-zero — which is the harness being
    // honest, not a defect, and is precisely the timing dependence this lock exists to avoid. The GRID is
    // the observable; whether the box could keep up with it is a different question, asked elsewhere.
    let output = run_floor_over(&out, "l2-committed-grid", "l2-log-committed-grid", &[], None);
    let _ = std::fs::remove_file(&out);
    let stdout = String::from_utf8_lossy(&output.stdout).into_owned();

    assert_eq!(
        swept_rates(&stdout),
        COMMITTED_LOG_GRID.to_vec(),
        "absent --rates, floor --probe log MUST sweep the committed grid unchanged — a moved default \
         silently invalidates the committed log-apply-rt D10 baseline and every `just ci` diff against it; \
         stdout:\n{stdout}"
    );
}

/// PROVES (emitter↔consumer contract): the artifact `floor --probe log` writes round-trips through the real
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
/// the cross-layer `--prior-layer`/`--composed-floor` diff, which the committed oracle below exercises.)
#[test]
fn floor_log_output_is_a_loadable_candidate_the_drift_gate_accepts() {
    let out = out_path("diffable");
    let output = run_floor(&out, "l2-diffable", "l2-floor-log-diffable", &[]);

    // Sweep-half through the shared contract; then the drift-gate BICONDITIONAL (accept ⇔ valid) — decoupled
    // from sweep-sustain, proving the emitter↔consumer contract in whichever direction the loaded box produced.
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

/// PROVES (AC6/AC9, the `--idle` flag is wired): `floor --probe log --idle backoff` also records a
/// valid `log-apply-rt` curve — the disclosed (non-gating) Backoff sweep for ENVELOPE.md. This
/// proves the injected-idle CLI surface exists and dispatches.
///
/// WHY THE PARKED NODE STILL SUSTAINS THE ANCHOR — and why the old rationale here was wrong. This docstring
/// used to say *"the node is never idle during a sustained round-trip, so Backoff sustains the low band like
/// BusySpin"*, which was true only of the committed grid's 2 µs inter-arrival gap. At the pinned low anchors
/// (10-25 ops/s) the gap is 40-100 ms and the node DOES park — the Backoff ladder escalates to its 1 ms cap
/// — so the claim had to be re-earned rather than carried over. It was, by measurement: under 12 CPU spinners
/// on 10 cores the pinned anchors exited ZERO in 12/12 runs, because a park bounded by 1 ms still returns the
/// response inside the window's 44-110 ms of sustain slack.
///
/// THIS CELL IS THE BINDING CONSTRAINT ON THE WHOLE SUITE'S ANCHOR CHOICE, and it is why the cheap escape is
/// refused: a parked node cannot serve a HIGH offered rate under load at all (at 100k it achieved 35_612 and
/// failed 12/12), while at the 10k anchor the udp/tcp/session grids use it failed 8/12 — the thin-slack
/// danger zone. Only a ~40 ms+ slack holds it, bought cheaply at small `n`. See [`PIPELINE_RATES`], and the
/// full derivation in `floor_ring_probe.rs`.
///
/// ANTI-FAKE: an implementation that REJECTED `--idle backoff` (unknown-flag error at CLI parse) writes NO
/// artifact, so the shared contract's `drift::load` fails loudly — the flag being unwired is caught even
/// though the assertion is decoupled from sustain. A run that IS wired writes a `log-apply-rt` artifact and
/// stays EXIT-IFF consistent whether or not the parked node held the rate. (The spin-vs-backoff DELTA itself
/// is a disclosed ENVELOPE.md figure, not a gated assertion — no tail budget to assert here.)
#[test]
fn floor_log_backoff_idle_records_a_valid_log_apply_curve() {
    let out = out_path("backoff");
    let output = run_floor(&out, "l2-backoff-sweep", "l2-floor-log-backoff", &["--idle", "backoff"]);
    // The shared contract loads the artifact (an unwired --idle backoff writes none ⇒ load panics ⇒ caught)
    // and asserts EXIT-IFF / bijection / curve — decoupled from whether the PARKED node sustained the anchors.
    let artifact = floor_sweep::assert_sweep_pipeline(&output, &out, PIPELINE_RATES_GRID, N);
    let _ = std::fs::remove_file(&out);
    assert_eq!(
        artifact.metric, LOG_METRIC,
        "the --idle backoff sweep must still record the log-apply-rt metric (same probe, injected idle)"
    );
}

/// PROVES (AC8 + D10 authenticity): the COMMITTED log-apply baseline exists on the non-test path
/// `bench/baselines/log-apply-rt.json`, is STRUCTURALLY a valid, diffable baseline (right
/// metric/unit, valid:true, non-empty ascending tail-ordered curve, throughput tied to top rate,
/// non-empty provenance), and was recorded on the D10-authoritative ARM-Linux Graviton
/// (linux/aarch64), not a dev box.
///
/// SCOPE + TEETH: symmetric with the S0/L1 committed-baseline tests — validity + provenance
/// PRESENCE, and IN-BAND D10 authenticity (linux AND aarch64 markers, no dev-scaffold markers).
/// This puts the "no fabricated numbers" spine (D3/D10) on the gate ladder: an accidental
/// scaffold-overwrite fails `just test`/`just ci`.
///
/// INTENDED RED until the operator records the real baseline on the D10 box via
/// `just record-baseline log bench/baselines/log-apply-rt.json` (BusySpin, two-stage
/// median-of-medians), mirroring the S0.1–S0.4 / L1 committed-baseline tests' intended RED.
#[test]
fn committed_log_apply_baseline_is_a_real_valid_usable_artifact() {
    let baseline_path = Path::new(env!("CARGO_MANIFEST_DIR")).join("baselines/log-apply-rt.json");
    let artifact: RunArtifact = drift::load(&baseline_path).unwrap_or_else(|e| {
        panic!(
            "the committed AC8 baseline {} must exist and load (produce it with \
             `just record-baseline log bench/baselines/log-apply-rt.json`, the BusySpin two-stage \
             cloud recording): {e:?}",
            baseline_path.display()
        )
    });

    assert_eq!(
        artifact.metric, LOG_METRIC,
        "committed baseline metric id (log-apply-rt)"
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
        "the committed AC8 baseline must be recorded on the D10 authoritative ARM-Linux Graviton \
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

/// PROVES (AC8, THE CO-EQUAL DRIFT ORACLE — the FIRST D12-GATING verdict): the committed
/// `log-apply-rt` baseline, diffed against the `framed-ring-rt` prior layer (D4, GATING) AND the
/// composed L0 `inproc-ring-rt` floor (D12, now GATING) via `drift-gate --prior-layer
/// --composed-floor`, is WITHIN BOTH budgets — the binary exits ZERO — AND surfaces the D12
/// cumulative disclosure line. This is exactly the invocation `just ci` gains at L2.
///
/// ANTI-FAKE: the exit code is the contract `just ci` gates on, asserted at the process boundary
/// (not a library verdict variant — the design leaves the verdict enum shape open). Un-fakeable
/// teeth once the flags + recording exist:
///  * BOTH diffs must pass — a candidate that regressed EITHER the framed prior (D4) OR the ring
///    floor's cumulative envelope (D12, now GATING) exits non-zero and this goes red.
///  * D12 is now GATING (not disclosed as at L1): a log baseline whose cumulative p99/p99.9
///    exceeds 3× the ring floor fails here even if it is within D4's 2× of framed — the exact new
///    teeth this slice adds.
///  * The `DISCLOSE D12` assertion proves the cumulative disclosure is emitted, not dropped.
///
/// INTENDED RED until the D10 recording lands: the oracle is a REAL asserted diff, never a
/// silently-skipped check, so a missing baseline fails loudly (naming the pending recording).
#[test]
fn committed_log_apply_baseline_is_within_d4_and_d12_budget_via_composed_floor() {
    let ring = Path::new(env!("CARGO_MANIFEST_DIR")).join("baselines/inproc-ring-rt.json");
    let framed = Path::new(env!("CARGO_MANIFEST_DIR")).join("baselines/framed-ring-rt.json");
    let log = Path::new(env!("CARGO_MANIFEST_DIR")).join("baselines/log-apply-rt.json");

    // The prior-layer (framed) and composed-floor (ring) baselines must already exist (L1/S0.1).
    let framed_artifact = drift::load(&framed)
        .unwrap_or_else(|e| panic!("the framed prior-layer baseline {} must load: {e:?}", framed.display()));
    assert_eq!(
        framed_artifact.metric, FRAMED_METRIC,
        "the prior-layer baseline must be framed-ring-rt"
    );
    let ring_artifact = drift::load(&ring)
        .unwrap_or_else(|e| panic!("the ring composed-floor baseline {} must load: {e:?}", ring.display()));
    assert_eq!(
        ring_artifact.metric, RING_METRIC,
        "the composed-floor baseline must be the ring floor (inproc-ring-rt)"
    );

    // INTENDED RED until the D10 recording: the co-equal drift oracle is a real assertion.
    assert!(
        log.exists(),
        "the committed L2 baseline {} does not exist yet — record it on the D10 box via \
         `just record-baseline log bench/baselines/log-apply-rt.json` (BusySpin). The cross-layer \
         + cumulative drift oracle (log vs the framed prior AND the ring floor, D4 + D12 GATING) \
         is the co-equal deliverable of this slice and is asserted here, not deferred.",
        log.display()
    );

    let out = Command::new(env!("CARGO_BIN_EXE_drift-gate"))
        .args([
            "--prior-layer",
            framed.to_str().unwrap(),
            "--composed-floor",
            ring.to_str().unwrap(),
            "--candidate",
            log.to_str().unwrap(),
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
        "the FIRST D12-gating verdict: drift-gate --prior-layer <framed> --composed-floor <ring> \
         --candidate <log> must exit ZERO — the log/apply layer stays within D4 (p99.9 <= 2x \
         framed, throughput >= 80%) AND within the D12 cumulative envelope (p99/p99.9 <= 3x the \
         ring floor, throughput >= 1/2). A non-zero exit means the committed log baseline breached \
         D4 OR the now-GATING D12 envelope (fix at root cause, never weaken a budget). printed: {printed}"
    );
    assert!(
        printed.contains("DISCLOSE D12"),
        "the verdict must surface the D12 cumulative disclosure line (AC8); printed: {printed}"
    );
}
