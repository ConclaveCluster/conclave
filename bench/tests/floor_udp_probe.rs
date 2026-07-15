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
use std::process::{Command, Output};

use conclave_bench::drift::{self, CurvePoint, RunArtifact};

// Shared cross-binary floor-spawn serializer (DEBT-3, Prong 2). The `#[path]` form is the
// standard Rust idiom for a module SHARED across integration-test files: it avoids `common`
// being compiled as its own test binary while every floor-spawning helper holds the lock.
#[path = "common/mod.rs"]
mod common;
// The shared sweep-pipeline contract (EXIT-IFF + bijection + curve invariants), decoupled from sweep-sustain,
// plus the directional AC7 physics tooth. UDP IS serial ping-pong (send + block-on-recv + verify), so it has
// an RTT-bound unsustainable band like tcp/session — see [`UDP_CEILING_ANCHOR`].
#[path = "common/floor_sweep.rs"]
mod floor_sweep;

/// The metric id the UDP-loopback floor records under (design `UDP_METRIC`). Hard-coded
/// as a literal here so the test does not depend on the const's visibility and CATCHES
/// a `--probe udp` arm wired to the wrong probe (it would emit `inproc-ring-rt`).
const UDP_METRIC: &str = "udp-loopback-rt";

/// Samples per rate — deliberately SMALL (mirrors `floor_ring_probe.rs::N`). Every assertion here is
/// an ORDERING or IDENTITY property (`point.n == N`, strict ascent, per-point tail ordering,
/// `max_throughput == curve.last()`, provenance round-trip) and all hold for ANY `n >= 1`, so a small
/// `n` weakens nothing; the authoritative percentiles are the D10 recording's, never this dev-box
/// pipeline test's. `n` is kept small so the pinned sweep's window `n/R` — which IS the floor's runtime
/// — stays short while carrying a robust sustain slack. See [`PIPELINE_RATES`].
const N: u64 = 5;

/// The offered-rate grid the E2E PIPELINE tests sweep (`--rates`), and why it is NOT the committed grid.
///
/// These tests exist to prove *the pipeline produces a valid artifact* — not to prove anything about the
/// dev box's throughput. Sweeping the COMMITTED grid (lowest rate 10k) made them do both by accident, and
/// the second job was a coin flip: MEASURED under 12 CPU spinners on 10 cores, `floor_udp_run_writes…`
/// failed **8 of 10** runs at the committed grid — the harness being HONEST (a loaded box genuinely does
/// not hold a 4.2 ms slack window), not a defect. The dev laptop is explicitly NOT the authoritative
/// venue (D10). This is the same fix `floor_ring_probe.rs` landed, applied to the peer floor that needed
/// it just as badly.
///
/// ★ THE FULL DERIVATION IS IN `floor_ring_probe.rs::PIPELINE_RATES` — read it before moving any rate. ★
/// The short form: a rate sustains iff its sweep overran the nominal window `n/R` by <= 2.04%, so the
/// absorbable overrun is `(0.0204*n + 1)/R`, whose ratio to the window is `0.0204 + 1/n` — MAXIMISED at
/// small `n` (the `1/n` term is one whole inter-sample gap). So a 5-sample sweep buys a robust slack in
/// the SHORTEST possible window: `--rates 10` is a 500 ms window carrying **110 ms** of slack, `--rates
/// 25` a 200 ms window carrying **44 ms** — MEASURED 0 failures in 12 runs each under 12 CPU spinners.
/// Two ascending points keep the strictly-ascending and `max_throughput == curve.last()` assertions from
/// going vacuous on a one-point curve; if `25` ever flaps INVALID the curve carries one point and every
/// assertion still holds (a lost tooth, never a red). Total sweep = `5/10 + 5/25` = **0.7 s**, an order of
/// magnitude below the **30 s** `common::floor_serial()` stale-reclaim window. **Do not move these without
/// re-deriving BOTH the slack AND the window.**
///
/// UDP DOES have an unsustainable high band — the AC7 tooth lives in its own test
/// ([`floor_udp_prints_an_unsustainable_tooth_above_the_wire_ceiling`]). `UdpProbe::round_trip`
/// (`probes/udp.rs:231-236`) SENDS + BLOCKS on recv + verifies the echo, so udp is serial RTT-bound
/// ping-pong like tcp/session, NOT fire-and-forget: the in-process echo thread removes only the COLD-PEER
/// reschedule mode, not the round-trip latency bound. See [`UDP_CEILING_ANCHOR`]. (The earlier claim here —
/// "no unsustainable high band to assert" — was FALSE and is corrected: a pinned anchor beside a false "no
/// band" rationale is itself a rule-1 defect.)
const PIPELINE_RATES: &str = "10,25";

/// [`PIPELINE_RATES`] as a slice, for `assert_sweep_pipeline`'s bijection (the offered grid the sweep ran).
const PIPELINE_RATES_GRID: &[u64] = &[10, 25];

/// The AC7 PHYSICS anchor for the UDP wire floor: **1e8** round-trips/sec = 10 ns per loopback UDP round-trip,
/// impossible on ANY box. UDP is serial ping-pong (send + block-on-recv + verify), so it is RTT-bound like
/// tcp — a loopback UDP RTT is ≥ ~2 µs (a syscall pair each side) ⇒ ceiling ≤ ~500k/s ⇒ 1e8 needs a 10 ns RTT.
/// The pacer never outruns `recv`, so the anchor produces a clean deterministic `Unsustainable`, not datagram
/// drops. Unsustainable by PHYSICS, not dev-box luck — cannot flake on a fast box.
const UDP_CEILING_ANCHOR: u64 = 100_000_000;

/// The COMMITTED udp offered-rate grid (`probes::udp::UDP_OFFERED_RATES_OPS_PER_SEC`), as LITERALS — the
/// lock must not read the constant it is pinning, or a moved default would move the expectation with it.
const COMMITTED_UDP_GRID: &[u64] = &[10_000, 50_000, 400_000, 800_000];

/// A unique temp path for a `floor --out` artifact, keyed by test name + pid so
/// parallel test binaries never collide. Dependency-free (no `tempfile`).
fn out_path(tag: &str) -> PathBuf {
    std::env::temp_dir().join(format!("conclave-floor-udp-{}-{}-{tag}.json", std::process::id(), N))
}

/// Invokes `floor --probe udp` over the E2E [`PIPELINE_RATES`] and returns the process [`Output`] (for
/// [`floor_sweep::assert_sweep_pipeline`], which needs the exit status alongside stdout).
///
/// ★ THIS PIN RESTS ON A LOCK IN THIS SAME FILE. ★ Once these tests pass `--rates`, nothing here sweeps
/// the committed udp grid any more — so the contract *"absent `--rates`, `floor --probe udp` sweeps
/// EXACTLY the committed four rates"* (the contract the D10 `udp-loopback-rt` baseline and every `just
/// ci` diff against it depend on) is held by
/// [`floor_udp_sweeps_the_committed_grid_unchanged_when_rates_is_absent`], registered as a must-survive
/// grid lock in `deploy/l3c/guard-registry.json`.
fn run_floor(out: &Path, env_note: &str, run_id: &str) -> Output {
    run_floor_over(out, env_note, run_id, Some(PIPELINE_RATES))
}

/// The same, sweeping an explicit `--rates` string (for the AC7 physics anchor).
fn run_floor_rates(out: &Path, env_note: &str, run_id: &str, rates: &str) -> Output {
    run_floor_over(out, env_note, run_id, Some(rates))
}

/// Invoke `floor --probe udp`, optionally overriding the offered-rate grid. `rates: None` sweeps the
/// probe's COMMITTED grid — what the load-independent additivity lock needs, and what the timing-
/// sensitive pipeline tests deliberately avoid. Holds the DEBT-3 cross-binary `floor_serial()` lock
/// across `.output()` so no other `floor` process runs concurrently and oversubscribes the box.
fn run_floor_over(out: &Path, env_note: &str, run_id: &str, rates: Option<&str>) -> Output {
    let _serial = common::floor_serial();
    let mut args: Vec<String> = vec![
        "--probe".into(),
        "udp".into(),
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
/// emits canned numbers cannot make `n == 5` per point AND tie
/// `max_throughput_ops_per_sec` to `curve.last().offered_ops_per_sec` AND pass tail
/// ordering AND echo back the `--env-note`/`--run` I passed in `provenance`. The
/// `metric == "udp-loopback-rt"` assertion catches a `--probe udp` arm that was
/// copy-pasted to run the ring probe. Reusing the SAME `drift::load` the gate uses
/// means a schema the gate could not parse fails here too.
///
/// The exit/curve/bijection are the shared helper's job (DECOUPLED from sweep-sustain — a fully-clipped run
/// still PASSES, EXIT-IFF holds); this test layers the probe-specific identity and provenance round-trip on
/// top. UDP pins NO AC7 tooth (its in-process echo peer never goes cold — see [`PIPELINE_RATES`]).
#[test]
fn floor_udp_run_writes_a_valid_tail_ordered_ascending_curve() {
    let out = out_path("deliverable");
    let env_note = "s0.2-behavioral-test darwin-dev-box";
    let run_id = "s0.2-floor-udp-e2e-deliverable";

    let output = run_floor(&out, env_note, run_id);
    // ★ THE SHARED SWEEP-PIPELINE CONTRACT ★ EXIT-IFF, stdout↔artifact bijection, and the curve invariants —
    // decoupled from whether the paced low anchors sustained. Returns the artifact for the checks below.
    let artifact = floor_sweep::assert_sweep_pipeline(&output, &out, PIPELINE_RATES_GRID, N);
    let _ = std::fs::remove_file(&out);

    assert_eq!(
        artifact.metric, UDP_METRIC,
        "AC3 metric id (udp-loopback-rt, not the ring)"
    );
    assert_eq!(artifact.unit, "ns", "UDP round-trip latency is in ns");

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

/// PROVES (AC7 physics tooth): a rate ABOVE the UDP wire floor's physical ceiling is reported `RUN INVALID …
/// reason=Unsustainable`, and the whole run stays EXIT-IFF / bijection consistent with the (empty) curve it
/// writes.
///
/// ANTI-FAKE: [`UDP_CEILING_ANCHOR`] (1e8 loopback UDP round-trips/sec = 10 ns/RT) is unsustainable by PHYSICS
/// — udp is serial ping-pong (`UdpProbe::round_trip` sends + BLOCKS on recv + verifies, `probes/udp.rs:231-236`),
/// so it is RTT-bound like tcp (loopback RTT ≥ ~2 µs) — so this cannot pass by dev-box luck and cannot flake on
/// a fast box. A `floor`/engine with a broken or absent sustain gate marks the anchor VALID; being the only
/// rate it would then write a NON-empty curve and exit zero, failing both [`floor_sweep::assert_ac7_unsustainable`]
/// and the helper's EXIT-IFF (clause 1) at once. The pacer never outruns `recv`, so the anchor yields a clean
/// `Unsustainable`, not datagram drops. The helper's bijection also rejects a run that prints the tooth for a
/// DIFFERENT rate than it swept.
#[test]
fn floor_udp_prints_an_unsustainable_tooth_above_the_wire_ceiling() {
    let out = out_path("ac7tooth");
    let output = run_floor_rates(
        &out,
        "s0.2-ac7-tooth darwin-dev-box",
        "s0.2-floor-udp-ac7-tooth",
        "100000000",
    );

    // The shared pipeline contract still binds an above-ceiling sweep: EXIT-IFF, the bijection (the anchor
    // appears exactly once, as RUN INVALID), and clause 4 (valid == !empty). It returns the artifact.
    let artifact = floor_sweep::assert_sweep_pipeline(&output, &out, &[UDP_CEILING_ANCHOR], N);
    let stdout = String::from_utf8_lossy(&output.stdout).into_owned();
    let _ = std::fs::remove_file(&out);

    // The DIRECTIONAL physics claim, layered on the direction-agnostic pipeline: THIS anchor is Unsustainable.
    floor_sweep::assert_ac7_unsustainable(
        &stdout,
        UDP_METRIC,
        UDP_CEILING_ANCHOR,
        "1e8 loopback UDP round-trips/sec = 10 ns/RT — udp is serial send+block-on-recv+verify (RTT ≥ ~2 µs), \
         so the rate is unsustainable on ANY box, independent of load",
    );
    // The above-ceiling anchor is the ONLY rate, so the curve is empty and (by the helper's EXIT-IFF, already
    // asserted) the artifact is invalid and floor exited non-zero.
    assert!(
        artifact.curve.is_empty(),
        "an above-ceiling-only sweep must write an empty curve; got {} points",
        artifact.curve.len()
    );
}

/// PROVES (the co-equal drift oracle for this peer floor): the artifact `floor --probe udp` writes round-trips
/// through the real `drift-gate` under BOTH invocations `just ci` uses, run floor ONCE / gate TWICE — the
/// NoBaseline IFF (`--candidate X` alone) and the C′ SELF-DIFF seam (`--baseline X --candidate X`). Both assert
/// `gate.success() == artifact.valid` DETERMINISTICALLY: NoBaseline ⇒ a `valid:true` artifact passes and a
/// `valid:false` one is `InvalidCandidate`; self-diff ⇒ identical curves make every shared-rate ratio exactly
/// 1× ⇒ `WithinBudget` for valid / `InvalidBaseline` for invalid. UDP is a PEER floor to the ring (a distinct
/// metric), so there is no prior baseline; these two passes ARE this slice's drift oracle (the D4 regression
/// teeth are proven metric-agnostically in F7's `drift_diff.rs`, not re-derived per floor).
///
/// ANTI-FAKE: the self-diff is the ONLY place floor's REAL local bytes reach the intersection/ratio arithmetic
/// (`just ci` diffs committed-vs-committed; the fixtures use fixture bytes), so a floor serialization
/// field/unit/ordering change that still PARSES but breaks the compare is caught here, offline. A truncated/
/// schema-divergent artifact fails to load in BOTH invocations and breaks the biconditional.
#[test]
fn floor_udp_output_is_a_valid_baseline_the_drift_gate_accepts() {
    let out = out_path("diffable");
    let output = run_floor(&out, "s0.2-diffable", "s0.2-floor-udp-e2e-diffable");

    // Sweep-half through the shared contract; then the drift-gate BICONDITIONAL (accept ⇔ valid) — DECOUPLED
    // from sweep-sustain, proving the emitter↔consumer wiring in whichever direction the loaded box produced.
    // (The "valid→accept" direction is also proven non-flakily by `committed_udp_baseline_...`.)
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

/// PROVES (THE ADDITIVITY ORACLE for the udp grid): absent `--rates`, `floor --probe udp` sweeps EXACTLY
/// the committed offered-rate grid — the same four rates, in the same order — so the committed
/// `udp-loopback-rt` D10 baseline, and every `just ci` diff against it, keeps meaning what it meant.
///
/// ★ THIS LOCK IS THE OTHER HALF OF THE PIN ABOVE, AND IT DID NOT EXIST BEFORE IT. ★ The three pipeline
/// tests no longer sweep the committed grid: they pass `--rates` (see [`PIPELINE_RATES`]) to get the load
/// headroom the dev box cannot otherwise give them. Until this change the udp grid was proven ONLY
/// incidentally, by those tests happening to sweep it — so re-pointing them would have made
/// `udp-loopback-rt` a committed grid nothing pins: a silent hole in the D10 ruler, opened by a flake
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
fn floor_udp_sweeps_the_committed_grid_unchanged_when_rates_is_absent() {
    let out = out_path("committed-grid");
    // The exit code is deliberately IGNORED: under load the committed grid's lowest rate (10k) may not
    // sustain, making the run non-zero — the harness being honest, not a defect, and precisely the timing
    // dependence this lock exists to avoid. The GRID is the observable.
    let output = run_floor_over(&out, "s0.2-committed-grid", "s0.2-udp-committed-grid", None);
    let _ = std::fs::remove_file(&out);
    let stdout = String::from_utf8_lossy(&output.stdout).into_owned();

    assert_eq!(
        swept_rates(&stdout),
        COMMITTED_UDP_GRID.to_vec(),
        "absent --rates, floor --probe udp MUST sweep the committed grid unchanged — a moved default \
         silently invalidates the committed udp-loopback-rt D10 baseline and every `just ci` diff against \
         it; stdout:\n{stdout}"
    );
}
