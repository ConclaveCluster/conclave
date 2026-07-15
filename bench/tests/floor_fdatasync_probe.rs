//! S0.3 AC4 + AC6 + AC7 — the durable page-cache write floor proven END-TO-END through
//! the production entry point, the `floor` binary, plus the committed-baseline
//! structural + D10-authenticity test.
//!
//! These are the deliverable tests: they invoke `floor --probe fdatasync` exactly the
//! way a real caller (and the D10 baseline-recording step) does, and assert ONLY on
//! outside-observable effects — the process exit code, the JSON artifact `floor` writes,
//! and the `RUN VALID` machine lines it prints. No harness internal is inspected; the
//! artifact is read back through the SAME public `drift::load` the drift gate uses, so a
//! divergence between what `floor` writes and what the gate reads is caught here.
//!
//! Data source proven wired (design "production data SOURCE"): the production
//! `FdatasyncProbe` (a real 4096-byte `write()` + `File::sync_data()` / fdatasync of a
//! pre-allocated scratch file, generating monotonic tokens) → `harness::run_probe`
//! (open-loop, CO-corrected sweep) → `RunArtifact` JSON on disk + `RUN VALID/INVALID`
//! stdout + exit code. If any link in that pipeline is a stub, or `--probe fdatasync` is
//! wired to the wrong probe, the assertions below fail (the metric would not be
//! `fdatasync-page-write`).
//!
//! The e2e tests drive a REAL LOCAL run and pass on the dev box: the grid's lowest rate
//! (25/sec) is set to sustain on the dev box EVEN with the 4 `floor` processes these
//! tests run in parallel. On macOS `sync_data` maps to `fcntl(F_FULLFSYNC)` — a real
//! ~5ms drive-cache flush that SERIALIZES across processes (the dev box tops out at ~332
//! durable-writes/sec across 4 concurrent writers), so the lowest rate sits well below
//! that 4-way ceiling. The dev-box tail is never a committed number, D10.
//! The COMMITTED-baseline test additionally enforces D10 authenticity IN-BAND — it keys
//! on the `linux`+`aarch64` markers `floor` stamps on the authoritative Graviton and
//! rejects the dev scaffold — so it is INTENDED-RED on the darwin dev box and goes green
//! only once the operator records the real baseline on the D10 environment (a dev-box
//! tail is not D10-authoritative).
//!
//! The binary paths are resolved at compile time by `CARGO_BIN_EXE_floor` /
//! `CARGO_BIN_EXE_drift-gate`; the committed baseline is resolved from
//! `CARGO_MANIFEST_DIR`. This file compiles today (it depends only on `drift` +
//! the two binaries, not the probe module) but is behaviorally INTENDED-RED until Step 3
//! lands the `--probe fdatasync` arm and the operator records the real D10 baseline.

use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

use conclave_bench::drift::{self, CurvePoint, RunArtifact};

// Shared cross-binary floor-spawn serializer (DEBT-3, Prong 2). The `#[path]` form is the
// standard Rust idiom for a module SHARED across integration-test files: it avoids `common`
// being compiled as its own test binary while every floor-spawning helper holds the lock.
#[path = "common/mod.rs"]
mod common;
// The ONE sweep-pipeline contract (EXIT-IFF + stdout↔artifact bijection + curve invariants), shared across the
// whole floor-probe family so the contract cannot drift file-to-file. `#[path]`-included (not its own binary).
#[path = "common/floor_sweep.rs"]
mod floor_sweep;

/// The metric id the durable page-cache write floor records under (design
/// `FDATASYNC_METRIC`). Hard-coded as a literal here so the test does not depend on the
/// const's visibility and CATCHES a `--probe fdatasync` arm wired to the wrong probe (it
/// would emit `inproc-ring-rt` or `udp-loopback-rt`).
const FDATASYNC_METRIC: &str = "fdatasync-page-write";

/// Samples per rate. SMALL because on the dev box each op is a ~5ms `F_FULLFSYNC` (macOS
/// maps `sync_data` to it) and these tests run 4 `floor` processes in parallel, which
/// SERIALIZE on the drive-cache flush; N=64 keeps the 4-way sweep to a few seconds. Tail
/// ORDERING — the only tail property asserted — holds for any n, so N=64 does not weaken
/// the structural proof, and the `point.n == N` assertions still hold (they compare to the
/// same N).
const N: u64 = 64;

/// The COMMITTED fdatasync offered-rate grid (`probes::fdatasync::FDATASYNC_OFFERED_RATES_OPS_PER_SEC`), as
/// LITERALS — `floor --probe fdatasync` sweeps this grid directly (no `--rates` override, unlike the wire/ring
/// probes: its grid already starts at a robust 25 ops/s), so it is the `expected_rates` for
/// [`floor_sweep::assert_sweep_pipeline`]'s bijection. On the dev box the top rate (5000) clips INVALID (each
/// `F_FULLFSYNC` is ~5 ms, so 5000/s = 200 µs/op is unsustainable) — the contract is direction-agnostic and
/// passes either way.
const EXPECTED_GRID: &[u64] = &[25, 100, 5000];

/// The AC7 PHYSICS anchor for the durability floor: **5e7** durable page-writes/sec. Not the real-disk ceiling
/// (~100–500 barriers/s) — the S0.3 tmpfs trap: `cargo test`'s tempdir may be `tmpfs` (Linux CI), where
/// `fdatasync()` is a NO-OP and the ceiling jumps to the bare-syscall ~1M/s, so a 5000/50k anchor would SUSTAIN
/// and silently disarm the tooth. 5e7 clears the tmpfs worst case by ~50×, so the tooth is unsustainable by
/// PHYSICS on ANY filesystem, not just real disk.
const CEILING_ANCHOR: u64 = 50_000_000;

/// A unique temp path for a `floor --out` artifact, keyed by test name + pid so parallel
/// test binaries never collide. Dependency-free (no `tempfile`).
fn out_path(tag: &str) -> PathBuf {
    std::env::temp_dir().join(format!(
        "conclave-floor-fdatasync-{}-{}-{tag}.json",
        std::process::id(),
        N
    ))
}

/// Invokes `floor --probe fdatasync` over the committed grid and returns the process [`Output`] (for
/// [`floor_sweep::assert_sweep_pipeline`], which needs the exit status alongside stdout).
fn run_floor(out: &Path, env_note: &str, run_id: &str) -> Output {
    run_floor_rates(out, env_note, run_id, None)
}

/// Invokes `floor --probe fdatasync`, optionally overriding the offered-rate grid (`rates: Some(...)` for the
/// AC7 physics anchor; `None` sweeps the committed grid). Returns the process [`Output`].
fn run_floor_rates(out: &Path, env_note: &str, run_id: &str, rates: Option<&str>) -> Output {
    // Serialize this floor spawn across the whole test suite (DEBT-3): the NAMED guard lives
    // until the helper returns, holding the cross-binary lock across `.output()` so no other
    // `floor` process runs concurrently and oversubscribes the box.
    let _serial = common::floor_serial();
    let mut args: Vec<String> = vec![
        "--probe".into(),
        "fdatasync".into(),
        "--out".into(),
        out.to_str().unwrap().into(),
        "--n".into(),
        N.to_string(),
        "--env-note".into(),
        env_note.into(),
        "--run".into(),
        run_id.into(),
        // --warmup 16 (not floor's default 512): keeps the 4-process F_FULLFSYNC sweep to a few
        // seconds — each warmup op is a ~5ms media flush on the dev box. The D10 recording uses
        // floor's default 512 warmup (unchanged).
        "--warmup".into(),
        "16".into(),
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

/// Invokes `floor --probe fdatasync --scratch-dir <dir>` (the OPTIONAL storage-root
/// override) and returns the process [`Output`]. Mirrors [`run_floor`] but exercises
/// the fdatasync arm's `Some(dir) => FdatasyncProbe::new_in(dir)` routing branch, which no
/// other `just test` invocation reaches (the default-path e2e tests take the `None` branch;
/// the D10 `measure-cloud` recording takes THIS SAME `Some(dir) => new_in` branch with
/// `dir=/var/tmp`, but is invoked by `just record-baseline`, never by `just test` — so this
/// test is the only `just test` coverage of the exact routing the authoritative recording uses).
fn run_floor_with_scratch_dir(out: &Path, scratch_dir: &Path, env_note: &str, run_id: &str) -> Output {
    // Serialize this floor spawn across the whole test suite (DEBT-3): the NAMED guard lives
    // until the helper returns, holding the cross-binary lock across `.output()`. Both this
    // scratch-dir helper and `run_floor` above hold the SAME lock, so a scratch-dir spawn
    // never runs concurrently with a default-path spawn from another test or binary.
    let _serial = common::floor_serial();
    Command::new(env!("CARGO_BIN_EXE_floor"))
        .args([
            "--probe",
            "fdatasync",
            "--scratch-dir",
            scratch_dir.to_str().unwrap(),
            "--out",
            out.to_str().unwrap(),
            "--n",
            &N.to_string(),
            "--warmup",
            "16",
            "--env-note",
            env_note,
            "--run",
            run_id,
        ])
        .output()
        .expect("floor binary must be invocable")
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

/// PROVES (AC4, the deliverable): a real durable-write run driven through `floor --probe
/// fdatasync` writes a `valid:true` artifact whose curve is non-empty, ascending by
/// offered rate, tail-ordered per point, carries exactly `n` samples per admitted point,
/// ties `max_throughput_ops_per_sec` to the top sustained rate, is tagged with the
/// `fdatasync-page-write` metric in `ns`, and names its provenance (harness + environment
/// + run).
///
/// ANTI-FAKE: every asserted value is produced by the real pipeline, not by the test. An
/// empty-stub `floor` cannot write a non-empty ascending curve; a phantom that emits
/// canned numbers cannot make `n == 64` per point AND tie `max_throughput_ops_per_sec`
/// to `curve.last().offered_ops_per_sec` AND pass tail ordering AND echo back the
/// `--env-note`/`--run` I passed in `provenance`. The `metric == "fdatasync-page-write"`
/// assertion catches a `--probe fdatasync` arm that was copy-pasted to run the ring or
/// UDP probe. Reusing the SAME `drift::load` the gate uses means a schema the gate could
/// not parse fails here too.
///
/// DECOUPLED from dev-box throughput (the shared contract): the pipeline holds whether or not the committed
/// grid's rates sustained — on the dev box the 5000 top rate clips INVALID and the contract passes with a
/// two-point curve. The AC7 physics tooth is a SEPARATE test
/// ([`floor_fdatasync_prints_an_unsustainable_tooth_above_the_tmpfs_ceiling`]).
#[test]
fn floor_fdatasync_run_writes_a_valid_tail_ordered_ascending_curve() {
    let out = out_path("deliverable");
    let env_note = "s0.3-behavioral-test darwin-dev-box";
    let run_id = "s0.3-floor-fdatasync-e2e-deliverable";

    let output = run_floor(&out, env_note, run_id);
    // ★ THE SHARED SWEEP-PIPELINE CONTRACT ★ — EXIT-IFF / bijection / curve invariants over the committed grid,
    // decoupled from whether each rate sustained. Returns the artifact for the probe-specific checks below.
    let artifact = floor_sweep::assert_sweep_pipeline(&output, &out, EXPECTED_GRID, N);
    let _ = std::fs::remove_file(&out);

    // Probe-specific: the metric/unit identity and the D3 provenance round-trip (present even when invalid).
    assert_eq!(
        artifact.metric, FDATASYNC_METRIC,
        "AC4 metric id (fdatasync-page-write, not the ring or udp floor)"
    );
    assert_eq!(artifact.unit, "ns", "durable page-write latency is in ns");
    assert!(
        !artifact.provenance.harness.is_empty(),
        "provenance.harness must name the harness"
    );
    assert!(
        artifact.provenance.environment.contains("s0.3-behavioral-test"),
        "provenance.environment must carry the --env-note: {}",
        artifact.provenance.environment
    );
    assert!(
        artifact.provenance.run.contains("s0.3-floor-fdatasync-e2e-deliverable"),
        "provenance.run must carry the --run id: {}",
        artifact.provenance.run
    );
}

/// PROVES (AC7 physics tooth, tmpfs-hardened): a rate ABOVE the durability floor's physical ceiling — even the
/// tmpfs-noop ceiling — is reported `RUN INVALID … reason=Unsustainable`, and the whole run stays EXIT-IFF /
/// bijection consistent with the (empty) curve it writes.
///
/// ANTI-FAKE: [`CEILING_ANCHOR`] (5e7 durable page-writes/sec) is unsustainable by PHYSICS on ANY filesystem.
/// The anchor is NOT derived from the real-disk ceiling (~500 barriers/s) but from the S0.3 TMPFS WORST CASE:
/// `cargo test`'s tempdir may be tmpfs (Linux CI) where `fdatasync()` is a NO-OP and the ceiling jumps to the
/// bare-syscall ~1M/s — a 5000/50k anchor would SUSTAIN there and silently disarm the tooth. 5e7 clears ~1M by
/// ~50×. A `floor` with a broken/absent sustain gate marks the anchor VALID; being the only rate it would then
/// write a NON-empty curve and exit zero, failing both [`floor_sweep::assert_ac7_unsustainable`] and the
/// helper's EXIT-IFF (clause 1).
///
/// (This slot previously carried a hand-written `RUN VALID`↔artifact cross-check; that is now clause 2
/// (bijection) of [`floor_sweep::assert_sweep_pipeline`], exercised by the deliverable test above. The tooth is
/// NEW coverage: the committed grid's 5000 top rate is unsustainable on real disk but NOT on tmpfs, so it was
/// never a filesystem-independent tooth — this anchor is.)
#[test]
fn floor_fdatasync_prints_an_unsustainable_tooth_above_the_tmpfs_ceiling() {
    let out = out_path("ac7tooth");
    let output = run_floor_rates(
        &out,
        "s0.3-ac7-tooth darwin-dev-box",
        "s0.3-floor-fdatasync-ac7-tooth",
        Some("50000000"),
    );

    // The shared pipeline contract still binds an above-ceiling sweep: EXIT-IFF, the bijection (the anchor
    // appears exactly once, as RUN INVALID), and clause 4 (valid == !empty). It returns the artifact.
    let artifact = floor_sweep::assert_sweep_pipeline(&output, &out, &[CEILING_ANCHOR], N);
    let stdout = String::from_utf8_lossy(&output.stdout).into_owned();
    let _ = std::fs::remove_file(&out);

    // The DIRECTIONAL physics claim, layered on the direction-agnostic pipeline: THIS anchor is Unsustainable.
    floor_sweep::assert_ac7_unsustainable(
        &stdout,
        FDATASYNC_METRIC,
        CEILING_ANCHOR,
        "5e7 durable page-writes/sec — above even the TMPFS noop ceiling (~1M/s bare syscall), so unsustainable \
         on ANY filesystem, not just real disk (the S0.3 tmpfs trap: a 5000/50k anchor sustains on tmpfs)",
    );
    // The above-ceiling anchor is the ONLY rate, so the curve is empty and (by the helper's EXIT-IFF, already
    // asserted) the artifact is invalid and floor exited non-zero.
    assert!(
        artifact.curve.is_empty(),
        "an above-ceiling-only sweep must write an empty curve; got {} points",
        artifact.curve.len()
    );
}

/// PROVES (the co-equal drift oracle for this peer floor): the artifact `floor --probe fdatasync` writes
/// round-trips through the real `drift-gate` under BOTH invocations `just ci` uses, run floor ONCE / gate TWICE
/// — the NoBaseline IFF (`--candidate X` alone) and the C′ SELF-DIFF seam (`--baseline X --candidate X`). Both
/// assert `gate.success() == artifact.valid` DETERMINISTICALLY: NoBaseline ⇒ a `valid:true` artifact passes and
/// a `valid:false` one is `InvalidCandidate`; self-diff ⇒ identical curves make every shared-rate ratio exactly
/// 1× ⇒ `WithinBudget` for valid / `InvalidBaseline` for invalid. fdatasync is a PEER floor to the ring and UDP
/// (a distinct metric), so there is no prior baseline; these two passes ARE this slice's drift oracle (the D4
/// regression teeth are proven metric-agnostically in F7's `drift_diff.rs`, not re-derived per floor).
///
/// ANTI-FAKE: the self-diff is the ONLY place floor's REAL local bytes reach the intersection/ratio arithmetic
/// (`just ci` diffs committed-vs-committed; the fixtures use fixture bytes), so a floor serialization
/// field/unit/ordering change that still PARSES but breaks the compare is caught here, offline. A truncated/
/// schema-divergent artifact fails to load in BOTH invocations and breaks the biconditional.
#[test]
fn floor_fdatasync_output_is_a_valid_baseline_the_drift_gate_accepts() {
    let out = out_path("diffable");
    let output = run_floor(&out, "s0.3-diffable", "s0.3-floor-fdatasync-e2e-diffable");

    // Sweep-half through the shared contract; then the drift-gate BICONDITIONAL (accept ⇔ valid) — DECOUPLED
    // from sweep-sustain, proving the emitter↔consumer wiring in whichever direction the loaded box produced.
    // (The "valid→accept" direction is also proven non-flakily by `committed_fdatasync_baseline_...`.)
    let artifact = floor_sweep::assert_sweep_pipeline(&output, &out, EXPECTED_GRID, N);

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

/// PROVES (AC6 + D10 authenticity): the COMMITTED fdatasync baseline exists on the
/// non-test path `bench/baselines/fdatasync-page-write.json`, is STRUCTURALLY a valid,
/// diffable baseline — right metric/unit, valid:true, a non-empty ascending tail-ordered
/// curve, throughput tied to the top rate, and non-empty provenance (harness +
/// environment + run) — is accepted by `drift-gate` (the file `just ci` diffs must be a
/// valid candidate), AND was recorded on the D10-authoritative Graviton (linux/aarch64),
/// not a dev box.
///
/// SCOPE + TEETH: the structural assertions enforce validity + the PRESENCE of
/// provenance. Authenticity is enforced IN-BAND (not the out-of-band honor system, and
/// symmetric with the ring/UDP committed-baseline tests): the environment must carry the
/// POSITIVE `linux` AND `aarch64` markers that `floor` stamps from
/// `std::env::consts::{OS,ARCH}` on the Graviton. The CONJUNCTION names the ARM-Linux
/// Graviton class — `linux` alone would also match a linux dev box, and `aarch64` alone
/// an Apple-Silicon dev box (the macos dev box stamps `macos aarch64`, never `linux`) —
/// without brittly pinning the `c7g` instance type (D10: frozen but revisable). The
/// environment must ALSO NOT carry the loud dev-scaffold markers. This is the "no
/// fabricated numbers" spine (SPEC §8 D3/D10) on the gate ladder: an accidental
/// scaffold-overwrite of the committed baseline fails `just test`/`just ci`, not merely
/// review. (A deliberately hand-forged linux/aarch64-labeled JSON could still pass — the
/// teeth defend against the ACCIDENTAL dev-box overwrite, the real risk, not a malicious
/// forge.)
///
/// TWO authenticity axes (this test is the in-band back-stop for BOTH): PLATFORM
/// (linux+aarch64, not a dev scaffold — above) AND STORAGE MEDIUM (not `tmpfs`). On the
/// D10 AL2023 AMI `/tmp` is a RAM-backed tmpfs where `fdatasync()` is a NO-OP, so a probe
/// mistakenly recording there would fabricate a RAM number carrying `linux`+`aarch64`, no
/// `DEV-SCAFFOLD`, and sustaining every rate (AC7 never fires) — passing every OTHER gate.
/// `measure-cloud.sh` stamps the scratch dir's `findmnt` FSTYPE into
/// `provenance.environment`, so a tmpfs recording carries the `tmpfs` marker and is
/// rejected here; the probe records on durable `/var/tmp`.
///
/// INTENDED RED on the darwin dev scaffold: its environment is `macos` and carries the
/// loud `DEV-SCAFFOLD` / `NOT-D10-AUTHORITATIVE` markers, so the D10-authenticity
/// assertions fail BY DESIGN until the operator records the real baseline on the D10 box
/// via `just record-baseline fdatasync bench/baselines/fdatasync-page-write.json`
/// (mirrors the S0.1/S0.2 committed-baseline tests' intended RED). The new `tmpfs`
/// assertion passes VACUOUSLY on the scaffold (its env carries no `tmpfs` marker), so the
/// intended-RED status is unchanged — it still hinges on the linux/aarch64 teeth.
#[test]
fn committed_fdatasync_baseline_is_a_real_valid_usable_artifact() {
    let baseline_path = Path::new(env!("CARGO_MANIFEST_DIR")).join("baselines/fdatasync-page-write.json");

    let artifact: RunArtifact = drift::load(&baseline_path).unwrap_or_else(|e| {
        panic!(
            "the committed AC6 baseline {} must exist and load (produce it with \
             `just record-baseline fdatasync bench/baselines/fdatasync-page-write.json`, the \
             two-stage median-of-medians cloud recording): {e:?}",
            baseline_path.display()
        )
    });

    assert_eq!(
        artifact.metric, FDATASYNC_METRIC,
        "committed baseline metric id (fdatasync-page-write)"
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

    // D10 authenticity axis 2 — STORAGE MEDIUM (the in-band back-stop whose absence let the
    // R1 blocker slip): the durable-write floor must be recorded on DURABLE storage, never a
    // RAM-backed tmpfs. On the AL2023 AMI `/tmp` is tmpfs, where `fdatasync()` is a NO-OP, so
    // a probe recording there fabricates a RAM number that — carrying linux+aarch64, no
    // DEV-SCAFFOLD, and sustaining every rate so AC7 never fires — would pass every OTHER
    // gate. `measure-cloud.sh` stamps the scratch dir's `findmnt` FSTYPE into the environment
    // (and refuses tmpfs at record time), so a tmpfs recording carries the `tmpfs` marker and
    // is rejected here too — the in-band storage-medium gate on the "no fabricated numbers"
    // spine (SPEC §8 D3/D10). The scaffold's `macos … / DEV-SCAFFOLD` env has no `tmpfs`
    // marker, so this passes vacuously there — the intended RED stays on the linux/aarch64 teeth.
    assert!(
        !artifact.provenance.environment.contains("tmpfs"),
        "the committed AC6 baseline must be recorded on DURABLE storage (e.g. /var/tmp on \
         EBS), not a RAM-backed tmpfs where fdatasync() is a no-op that fabricates a RAM \
         number labeled EBS; measure-cloud.sh stamps the scratch dir's findmnt FSTYPE into \
         the environment, so a tmpfs recording is rejected here (the in-band storage-medium \
         gate on the no-fabricated-numbers spine, D3/D10); got environment: {}",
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

/// PROVES (FIND-2-2, the `--scratch-dir` override is HONORED, not ignored): `floor --probe
/// fdatasync --scratch-dir <dir>` routes through the fdatasync arm's `Some(dir) =>
/// FdatasyncProbe::new_in(dir)` branch — otherwise UNEXERCISED anywhere in `just test` — and
/// (a) with a valid durable dir records a working `valid:true` durable-write floor tagged
/// `fdatasync-page-write` with a non-empty curve, and (b) with an UNUSABLE dir the run
/// FAILS.
///
/// ANTI-FAKE: part (a) ALONE is fakeable — a `floor` that silently IGNORED `--scratch-dir`
/// and always used the default `/var/tmp` would also produce a valid run, so valid:true
/// cannot by itself tell "honored" from "silently defaulted". Part (b) is the distinguisher:
/// the bad dir is a path UNDER an existing regular FILE, so any attempt to open/create the
/// scratch file there hits `ENOTDIR` regardless of whether `new_in` pre-creates the dir;
/// `new_in` returns `Err`, which the fdatasync arm maps to a non-zero exit (verified in
/// `floor.rs`). A `floor` that ignored the flag and fell back to the writable default would
/// exit ZERO here. So (a)+(b) together prove the supplied dir actually FLOWS to the probe
/// root — a stub/panic/erroring `new_in`, a parser that rejects `--scratch-dir`, or a
/// silently-ignored override all fail. The good dir is a durable APFS temp dir on the dev
/// box, so fdatasync works and the 25/sec grid lowest sustains this 4th concurrent floor
/// (25×4 ≪ the ~332/sec 4-way F_FULLFSYNC ceiling); a red on (a) means the `Some(dir)` branch
/// is stubbed/erroring OR the 4-way load has no dev-box headroom (the diagnostic names both).
#[test]
fn floor_fdatasync_honors_the_scratch_dir_override() {
    // (a) A valid, UNIQUE, durable scratch dir the override must route to.
    let scratch_dir =
        std::env::temp_dir().join(format!("conclave-fdatasync-scratchdir-{}-override", std::process::id()));
    std::fs::create_dir_all(&scratch_dir).expect("must be able to create a durable scratch dir on the dev box");
    let out = out_path("scratchdir");

    let output = run_floor_with_scratch_dir(
        &out,
        &scratch_dir,
        "s0.3-scratch-dir",
        "s0.3-floor-fdatasync-e2e-scratchdir",
    );
    // The --scratch-dir run must satisfy the shared sweep-pipeline contract (EXIT-IFF / bijection / curve) and
    // record the `fdatasync-page-write` metric: the override routes through `Some(dir) => new_in(dir)` (FIND-2-2),
    // so a `floor` that CONSTRUCTED the probe on the supplied durable dir wrote a well-formed fdatasync artifact
    // — whether or not the F_FULLFSYNC sweep SUSTAINED. DECOUPLED from sweep-sustain (the fix for a 16-spinner
    // flake here: even the committed low rate 25 clips under load — `achieved=24` — so `valid:true` is a dev-box
    // throughput fact, not the routing proof). The routing DISTINGUISHER — that the flag is READ, not silently
    // defaulted — is part (b) below, which is load-robust by construction (a bad dir fails BEFORE the sweep).
    let artifact = floor_sweep::assert_sweep_pipeline(&output, &out, EXPECTED_GRID, N);
    let _ = std::fs::remove_file(&out);
    assert_eq!(
        artifact.metric, FDATASYNC_METRIC,
        "the --scratch-dir run must still record the fdatasync-page-write metric, not a mis-wired probe"
    );

    // (b) The distinguisher: an UNUSABLE scratch dir must FAIL the run. The path is UNDER an
    // existing regular file, so opening/creating the scratch file there is ENOTDIR whether or
    // not new_in pre-creates the dir → new_in Err → ExitCode::FAILURE (verified in floor.rs's
    // fdatasync arm). A floor that silently ignored the flag would fall back to the writable
    // default and exit ZERO. This branch fails at probe construction, before any sweep, so it
    // adds no F_FULLFSYNC load.
    let blocker_file = std::env::temp_dir().join(format!("conclave-fdatasync-blocker-{}", std::process::id()));
    // Mirror the production `create_new(true)` (O_EXCL) idiom (FIND-1-2): fail closed on a
    // planted symlink at this predictable pid-keyed temp path, never follow it — so the unsafe
    // `fs::write`-at-a-predictable-temp-path pattern is not sitting in the tree to be copied
    // into a product path later. The ENOTDIR distinguisher semantics are unchanged (a regular
    // file at a path prefix → new_in errors → floor exits non-zero).
    std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&blocker_file)
        .expect("must be able to create the blocker file (O_EXCL, fails closed on a planted symlink)")
        .write_all(b"not a directory")
        .expect("must be able to write the blocker file");
    let bad_dir = blocker_file.join("scratch-under-a-file");
    let out_bad = out_path("scratchdir-bad");

    // The ENOTDIR branch fails at PROBE CONSTRUCTION, before any sweep, so NO artifact is written — this is
    // NOT a sweep-pipeline case (there is nothing to load); the observable is the raw exit status.
    let bad_output = run_floor_with_scratch_dir(
        &out_bad,
        &bad_dir,
        "s0.3-scratch-dir-bad",
        "s0.3-floor-fdatasync-e2e-scratchdir-bad",
    );

    // Best-effort cleanup (the good dir's scratch file is already removed on the probe's Drop).
    let _ = std::fs::remove_file(&out_bad);
    let _ = std::fs::remove_dir_all(&scratch_dir);
    let _ = std::fs::remove_file(&blocker_file);

    let bad_stdout = String::from_utf8_lossy(&bad_output.stdout);
    assert!(
        !bad_output.status.success(),
        "floor --probe fdatasync --scratch-dir <unusable dir> must exit NON-zero — proving the \
         override is READ and routed to new_in(dir) (which errors on a dir that cannot hold the \
         scratch file), not silently ignored in favour of the default /var/tmp (which would exit \
         zero here). stdout:\n{bad_stdout}"
    );
    // LOAD-ROBUST DISTINGUISHER: the ENOTDIR failure happens at PROBE CONSTRUCTION, before any sweep, so the
    // bad-dir run prints NO `RUN` machine lines. A `floor` that IGNORED the flag would fall back to the default
    // dir and SWEEP — printing `RUN VALID`/`RUN INVALID` lines — and under load that default sweep can itself
    // clip and exit non-zero, which the exit-status check alone would not distinguish from the honored-flag
    // ENOTDIR failure. Asserting NO RUN lines makes the distinguisher independent of whether any sweep
    // sustained: only a construction failure (the flag being honored on the bad dir) prints none.
    assert!(
        !bad_stdout.contains("RUN VALID") && !bad_stdout.contains("RUN INVALID"),
        "the bad-dir run must fail at probe CONSTRUCTION (new_in ENOTDIR) — before any sweep — so it prints no \
         RUN lines; a `floor` that ignored --scratch-dir would fall back to the default dir and sweep (printing \
         RUN lines) even under load. stdout:\n{bad_stdout}"
    );
}
