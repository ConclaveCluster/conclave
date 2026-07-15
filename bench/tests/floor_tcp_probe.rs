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
use std::process::{Command, Output};

use conclave_bench::drift::{self, CurvePoint, RunArtifact};

// Shared cross-binary floor-spawn serializer (DEBT-3, Prong 2). The `#[path]` form is the
// standard Rust idiom for a module SHARED across integration-test files: it avoids `common`
// being compiled as its own test binary while every floor-spawning helper holds the lock.
// This file is a NEW `CARGO_BIN_EXE_floor` spawn site, so it MUST take the lock (DEBT-3: every
// floor spawner is serialized, or the "at most one floor at a time" invariant is falsified).
#[path = "common/mod.rs"]
mod common;
// The ONE sweep-pipeline contract (EXIT-IFF + stdout↔artifact bijection + curve invariants), shared across the
// whole floor-probe family so the contract cannot drift file-to-file. `#[path]`-included (not its own binary).
#[path = "common/floor_sweep.rs"]
mod floor_sweep;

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
///
/// The AC7 unsustainable tooth is NO LONGER in this main-sweep grid: it moved to its own test
/// ([`floor_tcp_prints_an_unsustainable_tooth_above_the_wire_ceiling`]) with a PHYSICS anchor
/// ([`CEILING_ANCHOR`]) that cannot sustain on ANY box — the old `800_000` grid-top was unsustainable on
/// Graviton but a fast dev box / CI could approach it and silently disarm the tooth. Keeping the main sweep
/// at just the robust low pair means the EXIT-IFF / bijection / curve contract never depends on the box.
///
/// MEASURED (pre-split): `--rates 10,25,800000 --n 5` exited zero with the invalid band present in **12 of
/// 12** runs under 12 CPU spinners on 10 cores (load avg to 19). Total sweep = `5/10 + 5/25` = **0.7 s**, an
/// order of magnitude below the **30 s** `common::floor_serial()` stale-reclaim window. **Do not move these
/// without re-deriving BOTH the slack AND the window.**
const PIPELINE_RATES: &str = "10,25";

/// The offered-rate grid [`PIPELINE_RATES`] as a slice, for `assert_sweep_pipeline`'s bijection.
const PIPELINE_RATES_GRID: &[u64] = &[10, 25];

/// The AC7 PHYSICS anchor for the TCP wire floor: **1e8** round-trips/sec = 10 ns per TCP round-trip, which is
/// impossible for a two-syscall loopback echo on ANY box (the measured Graviton ceiling is ~50k; a fast dev
/// box is still nowhere near 1e8). So the AC7 tooth is unsustainable by PHYSICS, not by dev-box luck — it
/// cannot flake on a fast box the way the old `800_000` grid-top could.
const CEILING_ANCHOR: u64 = 100_000_000;

/// The COMMITTED tcp offered-rate grid (`probes::tcp::TCP_OFFERED_RATES_OPS_PER_SEC`), as LITERALS — the
/// lock must not read the constant it is pinning, or a moved default would move the expectation with it.
const COMMITTED_TCP_GRID: &[u64] = &[10_000, 50_000, 400_000, 800_000];

/// A unique temp path for a `floor --out` artifact, keyed by test name + pid so parallel test
/// binaries never collide. Dependency-free (no `tempfile`).
fn out_path(tag: &str) -> PathBuf {
    std::env::temp_dir().join(format!("conclave-floor-tcp-{}-{}-{tag}.json", std::process::id(), N))
}

/// Invokes `floor --probe tcp` over the E2E [`PIPELINE_RATES`] and returns the process [`Output`] (for
/// [`floor_sweep::assert_sweep_pipeline`], which needs the exit status alongside stdout).
///
/// ★ THIS PIN RESTS ON A LOCK IN THIS SAME FILE. ★ Once these tests pass `--rates`, nothing here sweeps
/// the committed tcp grid any more — so the contract *"absent `--rates`, `floor --probe tcp` sweeps
/// EXACTLY the committed four rates"* (the contract the D10 `tcp-loopback-rt` baseline and every `just
/// ci` diff against it depend on) is held by
/// [`floor_tcp_sweeps_the_committed_grid_unchanged_when_rates_is_absent`], registered as a must-survive
/// grid lock in `deploy/l3c/guard-registry.json`.
fn run_floor(out: &Path, env_note: &str, run_id: &str) -> Output {
    run_floor_over(out, env_note, run_id, Some(PIPELINE_RATES))
}

/// The same, sweeping an explicit `--rates` string (for the AC7 physics anchor).
fn run_floor_rates(out: &Path, env_note: &str, run_id: &str, rates: &str) -> Output {
    run_floor_over(out, env_note, run_id, Some(rates))
}

/// Invoke `floor --probe tcp`, optionally overriding the offered-rate grid. `rates: None` sweeps the
/// probe's COMMITTED grid — what the load-independent additivity lock needs, and what the timing-
/// sensitive pipeline tests deliberately avoid. Holds the DEBT-3 cross-binary `floor_serial()` lock
/// across `.output()` so no other `floor` process (each tcp floor spawns a tcp-echo child) runs
/// concurrently and oversubscribes the box.
fn run_floor_over(out: &Path, env_note: &str, run_id: &str, rates: Option<&str>) -> Output {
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

/// PROVES (L3.0-AC1, the deliverable): a real TCP-loopback run driven through `floor --probe tcp` satisfies
/// the shared SWEEP-PIPELINE CONTRACT — EXIT-IFF (exit non-zero ⇔ `valid:false`), stdout↔artifact bijection,
/// and the curve invariants (ascending / tail-ordered / `n == DEBT-4 budget` / `max_throughput == last valid`)
/// — AND is tagged with the `tcp-loopback-rt` metric in `ns` and names its provenance (harness + env + run).
///
/// ANTI-FAKE: every value is produced by the real pipeline, not the test. The shared
/// [`floor_sweep::assert_sweep_pipeline`] rejects an empty-stub `floor` (a phantom cannot make the stdout
/// RUN lines agree field-for-field with a curve it also writes, nor tie `max_throughput` to the last valid
/// rate); reusing the SAME `drift::load` the gate uses means a schema the gate could not parse fails here too.
/// The `metric == "tcp-loopback-rt"` check catches a `--probe tcp` arm copy-pasted to a different probe.
///
/// DECOUPLED from dev-box throughput (the DEBT-13 fix): the contract holds whether or not the scaffolding
/// sweep sustained its offered rate — a sweep where every paced rate clipped still PASSES (the pipeline
/// worked, the box was slow; D10). The AC7 physics tooth is a SEPARATE test
/// ([`floor_tcp_prints_an_unsustainable_tooth_above_the_wire_ceiling`]).
#[test]
fn floor_tcp_run_writes_a_valid_tail_ordered_ascending_curve() {
    let out = out_path("deliverable");
    let env_note = "l3.0-behavioral-test dev-box";
    let run_id = "l3.0-floor-tcp-e2e-deliverable";

    let output = run_floor(&out, env_note, run_id);
    // ★ THE SHARED SWEEP-PIPELINE CONTRACT ★ — EXIT-IFF / bijection / curve invariants, decoupled from whether
    // the scaffolding sweep sustained its rate. Returns the artifact for the probe-specific checks below.
    let artifact = floor_sweep::assert_sweep_pipeline(&output, &out, PIPELINE_RATES_GRID, N);
    let _ = std::fs::remove_file(&out);

    // Probe-specific: the metric/unit identity and the D3 provenance round-trip (present on the artifact even
    // when the run is invalid — floor writes it either way).
    assert_eq!(
        artifact.metric, TCP_METRIC,
        "AC1 metric id (tcp-loopback-rt, not the ring/udp/shm/framed/log floor)"
    );
    assert_eq!(artifact.unit, "ns", "TCP round-trip latency is in ns");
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
}

/// PROVES (AC7 physics tooth): a rate ABOVE the TCP wire floor's physical ceiling is reported `RUN INVALID …
/// reason=Unsustainable`, and the whole run stays EXIT-IFF / bijection consistent with the (empty) curve it
/// writes.
///
/// ANTI-FAKE: [`CEILING_ANCHOR`] (1e8 TCP round-trips/sec = 10 ns/RT) is unsustainable by PHYSICS — a
/// two-syscall loopback echo is orders of magnitude slower — so this cannot pass by dev-box luck and cannot
/// flake on a fast box (unlike the old `800_000` grid-top, which a fast box could approach). A `floor`/engine
/// with a broken or absent sustain gate marks the anchor VALID; being the only rate it would then write a
/// NON-empty curve and exit zero, failing both [`floor_sweep::assert_ac7_unsustainable`] and the helper's
/// EXIT-IFF (clause 1) at once. The helper's bijection also rejects a run that prints the tooth for a
/// DIFFERENT rate than it swept.
///
/// (This slot previously carried a hand-written `RUN VALID`↔artifact cross-check; that is now clause 2
/// (bijection) of [`floor_sweep::assert_sweep_pipeline`], exercised by the deliverable test above. Reusing the
/// slot for the AC7 tooth keeps tcp's coverage intact while making the tooth box-independent.)
#[test]
fn floor_tcp_prints_an_unsustainable_tooth_above_the_wire_ceiling() {
    let out = out_path("ac7tooth");
    let output = run_floor_rates(&out, "l3.0-ac7-tooth dev-box", "l3.0-floor-tcp-ac7-tooth", "100000000");

    // The shared pipeline contract still binds an above-ceiling sweep: EXIT-IFF, the bijection (the anchor
    // appears exactly once, as RUN INVALID), and clause 4 (valid == !empty). It returns the artifact.
    let artifact = floor_sweep::assert_sweep_pipeline(&output, &out, &[CEILING_ANCHOR], N);
    let stdout = String::from_utf8_lossy(&output.stdout).into_owned();
    let _ = std::fs::remove_file(&out);

    // The DIRECTIONAL physics claim, layered on the direction-agnostic pipeline: THIS anchor is Unsustainable.
    floor_sweep::assert_ac7_unsustainable(
        &stdout,
        TCP_METRIC,
        CEILING_ANCHOR,
        "1e8 TCP loopback round-trips/sec = 10 ns/RT — impossible for a two-syscall echo on ANY box \
         (measured Graviton ceiling ~50k), so unsustainable independent of load",
    );
    // The above-ceiling anchor is the ONLY rate, so the curve is empty and (by the helper's EXIT-IFF, already
    // asserted) the artifact is invalid and floor exited non-zero.
    assert!(
        artifact.curve.is_empty(),
        "an above-ceiling-only sweep must write an empty curve; got {} points",
        artifact.curve.len()
    );
}

/// PROVES (L3.0-AC4, the co-equal drift oracle for this peer floor): the artifact `floor --probe tcp` writes
/// round-trips through the real `drift-gate` under BOTH invocations `just ci` uses, run floor ONCE / gate TWICE
/// — the NoBaseline IFF (`--candidate X` alone) and the C′ SELF-DIFF seam (`--baseline X --candidate X`). Both
/// assert `gate.success() == artifact.valid` DETERMINISTICALLY: NoBaseline ⇒ a `valid:true` artifact passes and
/// a `valid:false` one is `InvalidCandidate`; self-diff ⇒ identical curves make every shared-rate ratio exactly
/// 1× ⇒ `WithinBudget` for valid / `InvalidBaseline` for invalid. TCP is a PEER floor (a distinct metric with
/// no drift relationship to ring/udp/shm/fdatasync/framed/log), so there is no prior baseline; these two passes
/// ARE this slice's drift oracle. The REAL D4/D12 verdict belongs to the L3.1 LAYER (diffed against the
/// recomposed prior `log-apply-rt` ⊕ `tcp-loopback-rt`), not L3.0; the D4 regression teeth are proven
/// metric-agnostically in F7's `drift_diff.rs`, not re-derived per floor.
///
/// ANTI-FAKE: the self-diff is the ONLY place floor's REAL local bytes reach the intersection/ratio arithmetic
/// (`just ci` diffs committed-vs-committed; the fixtures use fixture bytes), so a floor serialization
/// field/unit/ordering change that still PARSES but breaks the compare is caught here, offline. A truncated/
/// schema-divergent artifact fails to load in BOTH invocations and breaks the biconditional. Deleting the
/// `just ci` diff line leaves this test (and the committed-baseline one below) as the standing proof the peer
/// floor is gate-wired.
#[test]
fn floor_tcp_output_is_a_valid_baseline_the_drift_gate_accepts() {
    let out = out_path("diffable");
    let output = run_floor(&out, "l3.0-diffable", "l3.0-floor-tcp-e2e-diffable");

    // Sweep-half through the shared contract; then the drift-gate BICONDITIONAL (accept ⇔ valid) — DECOUPLED
    // from sweep-sustain, proving the emitter↔consumer wiring in whichever direction the loaded box produced.
    // (The "valid→accept" direction is also proven non-flakily by `committed_tcp_baseline_...` feeding a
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
    // The exit code is deliberately IGNORED (the GRID is the observable) — so we only read stdout off the Output.
    let output = run_floor_over(&out, "l3.0-committed-grid", "l3.0-tcp-committed-grid", None);
    let stdout = String::from_utf8_lossy(&output.stdout).into_owned();
    let _ = std::fs::remove_file(&out);

    assert_eq!(
        swept_rates(&stdout),
        COMMITTED_TCP_GRID.to_vec(),
        "absent --rates, floor --probe tcp MUST sweep the committed grid unchanged — a moved default \
         silently invalidates the committed tcp-loopback-rt D10 baseline and every `just ci` diff against \
         it; stdout:\n{stdout}"
    );
}
