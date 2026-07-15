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
use std::process::{Command, Output};

use conclave_bench::drift::{self, CurvePoint, RunArtifact};

#[path = "common/mod.rs"]
mod common;
// The ONE sweep-pipeline contract (EXIT-IFF + stdout↔artifact bijection + curve invariants), shared across the
// whole floor-probe family so the contract cannot drift file-to-file. `#[path]`-included (not its own binary).
#[path = "common/floor_sweep.rs"]
mod floor_sweep;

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
/// the second job was a coin flip: MEASURED under 12 CPU spinners on 10 cores,
/// `floor_session_output_is_a_loadable_candidate…` failed **9 of 10** runs at the committed grid — the
/// harness being HONEST (the session probe spawns a busy-spinning `conclave-node` child, so the box is
/// oversubscribed and the 10k anchor's 4.2 ms slack cannot absorb the last sample's descheduling), not a
/// defect. The dev laptop is explicitly NOT the authoritative venue (D10). This is the same fix
/// `floor_ring_probe.rs`/`floor_log_probe.rs` landed, applied to the heaviest peer floor.
///
/// ★ THE FULL DERIVATION IS IN `floor_ring_probe.rs::PIPELINE_RATES` — read it before moving any rate. ★
/// The short form: a rate sustains iff its sweep overran the nominal window `n/R` by <= 2.04%, so the
/// absorbable overrun is `(0.0204*n + 1)/R`, whose ratio to the window is `0.0204 + 1/n` — MAXIMISED at
/// small `n`. The three rates do three jobs, all needed:
///  * **10** — first anchor: at `--n 5` a 500 ms window carrying **110 ms** of slack. The `conclave-node`
///    child BUSY-SPINS (identity apply, BusySpin idle — the committed baseline regime; always hot, no
///    reschedule penalty), so a low rate is unambiguously safer here.
///  * **25** — rides beside it (200 ms window, **44 ms** slack) so the curve reliably carries TWO
///    ascending points, keeping the strictly-ascending and `max_throughput == curve.last()` assertions
///    from going vacuous on a one-point curve. If it flaps INVALID the curve carries one point and every
///    assertion still holds (a lost tooth, never a red).
///
/// The AC7 unsustainable tooth is NO LONGER in this main-sweep grid: it moved to its own test
/// ([`floor_session_prints_an_unsustainable_tooth_above_the_wire_ceiling`]) with a PHYSICS anchor
/// ([`CEILING_ANCHOR`]) that cannot sustain on ANY box — the old `800_000` grid-top was unsustainable on
/// Graviton but a fast dev box / CI could approach it and silently disarm the tooth. Keeping the main sweep at
/// just the robust low pair means the EXIT-IFF / bijection / curve contract never depends on the box.
///
/// MEASURED (pre-split): `--rates 10,25,800000 --n 5` exited zero with the invalid band present in **12 of
/// 12** runs under 12 CPU spinners on 10 cores (load avg to 19). Total sweep = `5/10 + 5/25` = **0.7 s**, an
/// order of magnitude below the **30 s** `common::floor_serial()` stale-reclaim window. **Do not move these
/// without re-deriving BOTH the slack AND the window.**
const PIPELINE_RATES: &str = "10,25";

/// The offered-rate grid [`PIPELINE_RATES`] as a slice, for `assert_sweep_pipeline`'s bijection.
const PIPELINE_RATES_GRID: &[u64] = &[10, 25];

/// The AC7 PHYSICS anchor for the session wire floor: **1e8** round-trips/sec = 10 ns per framed-session TCP
/// round-trip, impossible on ANY box (the measured Graviton ceiling is ~50k; the session probe drives a
/// busy-spinning `conclave-node` child over loopback TCP, nowhere near 1e8). Unsustainable by PHYSICS, not
/// dev-box luck — it cannot flake on a fast box the way the old `800_000` grid-top could.
const CEILING_ANCHOR: u64 = 100_000_000;

/// The COMMITTED session offered-rate grid (`probes::session_tcp::SESSION_TCP_OFFERED_RATES_OPS_PER_SEC`),
/// as LITERALS — the lock must not read the constant it is pinning, or a moved default would move the
/// expectation with it.
const COMMITTED_SESSION_GRID: &[u64] = &[10_000, 50_000, 400_000, 800_000];

/// A unique `--out` path keyed by test name + pid so parallel test binaries never collide.
fn out_path(tag: &str) -> PathBuf {
    std::env::temp_dir().join(format!(
        "conclave-floor-session-{}-{}-{tag}.json",
        std::process::id(),
        N
    ))
}

/// Invoke `floor --probe session` over the E2E [`PIPELINE_RATES`] and return the process [`Output`] (for
/// [`floor_sweep::assert_sweep_pipeline`], which needs the exit status alongside stdout).
///
/// ★ THIS PIN RESTS ON A LOCK IN THIS SAME FILE. ★ Once these tests pass `--rates`, nothing here sweeps
/// the committed session grid any more — so the contract *"absent `--rates`, `floor --probe session`
/// sweeps EXACTLY the committed four rates"* (the contract the D10 `session-tcp-rt` baseline and every
/// `just ci` diff against it depend on) is held by
/// [`floor_session_sweeps_the_committed_grid_unchanged_when_rates_is_absent`], registered as a
/// must-survive grid lock in `deploy/l3c/guard-registry.json`.
fn run_floor(out: &Path, env_note: &str, run_id: &str) -> Output {
    run_floor_over(out, env_note, run_id, Some(PIPELINE_RATES))
}

/// The same, sweeping an explicit `--rates` string (for the AC7 physics anchor).
fn run_floor_rates(out: &Path, env_note: &str, run_id: &str, rates: &str) -> Output {
    run_floor_over(out, env_note, run_id, Some(rates))
}

/// Invoke `floor --probe session`, optionally overriding the offered-rate grid. `rates: None` sweeps the
/// probe's COMMITTED grid — what the load-independent additivity lock needs, and what the timing-
/// sensitive pipeline tests deliberately avoid. Holds the DEBT-3 cross-binary `floor_serial()` lock
/// across `.output()` so no other `floor` process (each session floor spawns a `conclave-node` child)
/// runs concurrently and oversubscribes the box.
fn run_floor_over(out: &Path, env_note: &str, run_id: &str, rates: Option<&str>) -> Output {
    let _serial = common::floor_serial();
    let mut args: Vec<String> = vec![
        "--probe".into(),
        "session".into(),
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
    Command::new(env!("CARGO_BIN_EXE_floor"))
        .args(&args)
        .output()
        .expect("floor binary must be invocable")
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

/// PROVES (design §8, the deliverable): a real session run driven through `floor --probe session` satisfies
/// the shared SWEEP-PIPELINE CONTRACT — EXIT-IFF (exit non-zero ⇔ `valid:false`), stdout↔artifact bijection,
/// and the curve invariants (ascending / tail-ordered / `n == DEBT-4 budget` / `max_throughput == last valid`)
/// — AND is tagged with the `session-tcp-rt` metric in `ns` and names its provenance (harness + env + run).
///
/// ANTI-FAKE: every value is produced by the real pipeline, not the test. The shared
/// [`floor_sweep::assert_sweep_pipeline`] rejects an empty-stub `floor` (a phantom cannot make the stdout RUN
/// lines agree field-for-field with a curve it also writes, nor tie `max_throughput` to the last valid rate);
/// reusing the SAME `drift::load` the gate uses means a schema the gate could not parse fails here too. The
/// `metric == "session-tcp-rt"` check catches a `--probe session` arm copy-pasted from tcp/log.
///
/// DECOUPLED from dev-box throughput (the DEBT-13 fix): the contract holds whether or not the scaffolding
/// sweep sustained its offered rate. The AC7 physics tooth is a SEPARATE test
/// ([`floor_session_prints_an_unsustainable_tooth_above_the_wire_ceiling`]).
#[test]
fn floor_session_run_writes_a_valid_tail_ordered_ascending_curve() {
    let out = out_path("deliverable");
    let output = run_floor(&out, "l3.1a-behavioral-test dev-box", "l3.1a-floor-session-deliverable");
    // ★ THE SHARED SWEEP-PIPELINE CONTRACT ★ — EXIT-IFF / bijection / curve invariants, decoupled from whether
    // the scaffolding sweep sustained its rate. Returns the artifact for the probe-specific checks below.
    let artifact = floor_sweep::assert_sweep_pipeline(&output, &out, PIPELINE_RATES_GRID, N);
    let _ = std::fs::remove_file(&out);

    // Probe-specific: the metric/unit identity and the D3 provenance round-trip (present even when invalid).
    assert_eq!(
        artifact.metric, SESSION_METRIC,
        "AC metric id (session-tcp-rt, not the tcp/log/ring floors)"
    );
    assert_eq!(artifact.unit, "ns", "session round-trip latency is in ns");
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
}

/// PROVES (AC7 physics tooth): a rate ABOVE the session wire floor's physical ceiling is reported `RUN INVALID
/// … reason=Unsustainable`, and the whole run stays EXIT-IFF / bijection consistent with the (empty) curve it
/// writes.
///
/// ANTI-FAKE: [`CEILING_ANCHOR`] (1e8 framed-session round-trips/sec = 10 ns/RT) is unsustainable by PHYSICS —
/// a loopback TCP round-trip driving a busy-spin `conclave-node` child is orders of magnitude slower — so this
/// cannot pass by dev-box luck and cannot flake on a fast box (unlike the old `800_000` grid-top). A
/// `floor`/engine with a broken or absent sustain gate marks the anchor VALID; being the only rate it would
/// then write a NON-empty curve and exit zero, failing both [`floor_sweep::assert_ac7_unsustainable`] and the
/// helper's EXIT-IFF (clause 1). The helper's bijection also rejects a run that prints the tooth for a
/// DIFFERENT rate than it swept.
///
/// (This slot previously carried a hand-written `RUN VALID`↔artifact cross-check; that is now clause 2
/// (bijection) of [`floor_sweep::assert_sweep_pipeline`], exercised by the deliverable test above.)
#[test]
fn floor_session_prints_an_unsustainable_tooth_above_the_wire_ceiling() {
    let out = out_path("ac7tooth");
    let output = run_floor_rates(
        &out,
        "l3.1a-ac7-tooth dev-box",
        "l3.1a-floor-session-ac7-tooth",
        "100000000",
    );

    // The shared pipeline contract still binds an above-ceiling sweep: EXIT-IFF, the bijection (the anchor
    // appears exactly once, as RUN INVALID), and clause 4 (valid == !empty). It returns the artifact.
    let artifact = floor_sweep::assert_sweep_pipeline(&output, &out, &[CEILING_ANCHOR], N);
    let stdout = String::from_utf8_lossy(&output.stdout).into_owned();
    let _ = std::fs::remove_file(&out);

    // The DIRECTIONAL physics claim, layered on the direction-agnostic pipeline: THIS anchor is Unsustainable.
    floor_sweep::assert_ac7_unsustainable(
        &stdout,
        SESSION_METRIC,
        CEILING_ANCHOR,
        "1e8 framed-session TCP round-trips/sec = 10 ns/RT — impossible for a loopback round-trip driving a \
         busy-spin conclave-node child on ANY box (measured Graviton ceiling ~50k), unsustainable independent \
         of load",
    );
    // The above-ceiling anchor is the ONLY rate, so the curve is empty and (by the helper's EXIT-IFF, already
    // asserted) the artifact is invalid and floor exited non-zero.
    assert!(
        artifact.curve.is_empty(),
        "an above-ceiling-only sweep must write an empty curve; got {} points",
        artifact.curve.len()
    );
}

/// PROVES (emitter↔consumer contract): the artifact `floor --probe session` writes round-trips through the real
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
/// the recomposed-prior D4/D12 diff, which the committed oracle below exercises.)
#[test]
fn floor_session_output_is_a_loadable_candidate_the_drift_gate_accepts() {
    let out = out_path("diffable");
    let output = run_floor(&out, "l3.1a-diffable", "l3.1a-floor-session-diffable");

    // Sweep-half through the shared contract; then the drift-gate BICONDITIONAL (accept ⇔ valid) — DECOUPLED
    // from sweep-sustain, proving the emitter↔consumer wiring in whichever direction the loaded box produced.
    // (The "valid→accept" direction is also proven non-flakily by `committed_session_baseline_...` feeding a
    // known-valid committed artifact to drift-gate.)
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

/// PROVES (THE ADDITIVITY ORACLE for the session grid): absent `--rates`, `floor --probe session` sweeps
/// EXACTLY the committed offered-rate grid — the same four rates, in the same order — so the committed
/// `session-tcp-rt` D10 baseline, and every `just ci` diff against it, keeps meaning what it meant.
///
/// ★ THIS LOCK IS THE OTHER HALF OF THE PIN ABOVE, AND IT DID NOT EXIST BEFORE IT. ★ The three pipeline
/// tests no longer sweep the committed grid: they pass `--rates` (see [`PIPELINE_RATES`]) to get the load
/// headroom the dev box cannot otherwise give them. Until this change the session grid was proven ONLY
/// incidentally, by those tests happening to sweep it — so re-pointing them would have made
/// `session-tcp-rt` a committed grid nothing pins: a silent hole in the D10 ruler, opened by a flake fix.
/// So the coverage moves here, and it comes back STRONGER: the old version proved the grid only when the
/// box happened to sustain it. (The default spawn-a-child TOPOLOGY is separately locked by
/// `l3c_session_listen::floor_session_without_listen_still_spawns_its_own_node_and_prints_no_listen_line`;
/// this lock is about the offered-rate GRID that topology sweeps.)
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
fn floor_session_sweeps_the_committed_grid_unchanged_when_rates_is_absent() {
    let out = out_path("committed-grid");
    // The exit code is deliberately IGNORED: under load the committed grid's lowest rate (10k) may not
    // sustain, making the run non-zero — the harness being honest, not a defect, and precisely the timing
    // dependence this lock exists to avoid. The GRID is the observable.
    // The exit code is deliberately IGNORED (the GRID is the observable) — so we only read stdout off the Output.
    let output = run_floor_over(&out, "l3.1a-committed-grid", "l3.1a-session-committed-grid", None);
    let stdout = String::from_utf8_lossy(&output.stdout).into_owned();
    let _ = std::fs::remove_file(&out);

    assert_eq!(
        swept_rates(&stdout),
        COMMITTED_SESSION_GRID.to_vec(),
        "absent --rates, floor --probe session MUST sweep the committed grid unchanged — a moved default \
         silently invalidates the committed session-tcp-rt D10 baseline and every `just ci` diff against \
         it; stdout:\n{stdout}"
    );
}
