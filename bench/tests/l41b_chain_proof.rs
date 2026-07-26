#![cfg(unix)]
//! L4.1b **AC9** — ★ THE FREE REPRODUCTION COMES FIRST (CLAUDE.md rule 3b). ★ The ENTIRE chain — the
//! DEBT-16 rig → a real artifact → the REAL `assemble-baseline` → the REAL `drift-gate` — runs on
//! loopback for **$0**, before one paid resource is spun (`deploy/l4/L4.1b-RIG-DESIGN.md` §0, §6 AC9).
//!
//! > *"A 54-cell EKS campaign was designed, built, reviewed, and nearly paid for before anyone checked
//! > whether it could run on the laptop it was written on."* — rule 3b. This file is that check, for the
//! > replication campaign.
//!
//! The curve it produces is the WRONG MAGNITUDE by construction (a loopback replication leg is nowhere
//! near a cross-node one) and it is **not** a committed baseline. It is a CHAIN PROOF: every seam between
//! the rig and the gate is exercised with REAL bytes from the REAL producers, so a serialization,
//! metric-keying, reducer or gate-arithmetic defect surfaces here, offline, instead of on a paid pair.
//! That is the same thing the L3.C-4 smoke bought for the price of a laptop run.
//!
//! # What is asserted, and why none of it depends on the dev box's throughput
//!
//!  1. The sweep pipeline contract (`assert_sweep_pipeline`): EXIT-IFF, the stdout↔artifact bijection,
//!     the curve invariants — all direction-agnostic, so a clipped rate cannot flake them.
//!  2. The artifact wears the LOOPBACK metric (never the cross-node floor's name).
//!  3. `assemble-baseline` reduces two REAL rig runs and PRESERVES the metric.
//!  4. The REAL `drift-gate` renders a verdict on those real bytes, asserted as a BICONDITIONAL against
//!     the artifact's own `valid` field (the ratified `NoBaseline` + C' SELF-DIFF pair), so the assertion
//!     is deterministic whatever the box did.
//!  5. The gate DEMONSTRABLY HAS TEETH on this metric: a doctored candidate must FAIL — proven both on
//!     the real assembled bytes (unconditionally) and, so the tooth can never be disarmed by a clipped
//!     sweep, on a deterministic synthetic pair.
//!  6. The CROSS-LAYER invocation the PAID campaign will use (`--prior-layer tcp-crossnode-rt --candidate
//!     repl-ack-rt`) renders a real D4 verdict, and fails when the layer breaches the budget — the gate
//!     shape for Commit B, proven for $0 now.
//!
//! This file was written INTENDED-RED, before `floor --probe repl` and the `conclave-follower` binary
//! existed. Both SHIPPED with L4.1b Commit A; the note is past tense, kept for the red-first provenance.

use std::io::{BufRead, BufReader};
use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Output, Stdio};
use std::time::Duration;

use conclave_bench::drift::{self, CurvePoint, Provenance, RunArtifact};
use conclave_bench::probes::repl::{REPL_ACK_LOOPBACK_METRIC, REPL_ACK_METRIC, repl_log_capacity_for_sweep};
use conclave_bench::probes::tcp::TCP_CROSSNODE_METRIC;

// The cross-binary `floor` spawn serializer (DEBT-3, prong 2) — this file spawns `floor`.
#[path = "common/mod.rs"]
mod common;
// The ONE sweep-pipeline contract shared across the floor-probe family.
#[path = "common/floor_sweep.rs"]
mod floor_sweep;

/// The E2E offered-rate anchor — the robust low pair the whole floor family uses. These tests prove the
/// CHAIN, never the dev box's throughput, so the grid is deliberately far below any ceiling.
const PIPELINE_RATES: &str = "10,25";
/// [`PIPELINE_RATES`] as a slice.
const PIPELINE_RATES_GRID: &[u64] = &[10, 25];
/// Per-rate sample ceiling — small; every assertion here holds for any `n >= 1`.
const N: u64 = 5;
/// The number of rig runs the chain reduces (the two-stage reducer needs at least two inputs to reduce).
const RUNS: u64 = 2;
/// Bound on the rendezvous between the rig and the follower peer.
const RENDEZVOUS_TIMEOUT: Duration = Duration::from_secs(20);

// ─── the loopback pair: the REAL follower binary + the REAL rig ──────────────────────────────────────────

/// The `conclave-follower` child plus its announced address; killed on drop so no peer leaks.
struct FollowerPeer {
    child: Child,
    addr: SocketAddr,
}

impl Drop for FollowerPeer {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

/// Spawn the REAL `conclave-follower` on an ephemeral loopback port with a re-accept loop of exactly
/// `count` iterations (the `tcp-echo` precedent), and read back its announced `LISTEN addr=` line.
fn spawn_follower_peer(log_capacity: usize, count: u64) -> FollowerPeer {
    let mut child = Command::new(env!("CARGO_BIN_EXE_conclave-follower"))
        .args([
            "--listen",
            "127.0.0.1:0",
            "--count",
            &count.to_string(),
            "--log-capacity",
            &log_capacity.to_string(),
            "--accept-timeout",
            &RENDEZVOUS_TIMEOUT.as_secs().to_string(),
        ])
        .stdout(Stdio::piped())
        .spawn()
        .expect("the conclave-follower binary must be spawnable");
    let stdout = child.stdout.take().expect("piped stdout");
    let mut line = String::new();
    BufReader::new(stdout)
        .read_line(&mut line)
        .expect("conclave-follower must announce its bound address before it blocks");
    let addr = line
        .trim()
        .strip_prefix("LISTEN addr=")
        .unwrap_or_else(|| panic!("conclave-follower's first stdout line must be `LISTEN addr=…`; got {line:?}"))
        .parse::<SocketAddr>()
        .expect("the announced address must parse");
    FollowerPeer { child, addr }
}

/// A unique temp path keyed by tag + pid.
fn temp_path(tag: &str) -> PathBuf {
    std::env::temp_dir().join(format!("conclave-l41b-chain-{}-{tag}.json", std::process::id()))
}

/// Run `floor --probe repl --peer <addr>` exactly as the launcher will.
fn run_floor_repl(peer: SocketAddr, out: &Path, run_id: &str) -> Output {
    Command::new(env!("CARGO_BIN_EXE_floor"))
        .args([
            "--probe",
            "repl",
            "--peer",
            &peer.to_string(),
            "--rates",
            PIPELINE_RATES,
            "--out",
            out.to_str().unwrap(),
            "--n",
            &N.to_string(),
            "--warmup",
            "0",
            "--listen-timeout",
            &RENDEZVOUS_TIMEOUT.as_secs().to_string(),
            "--env-note",
            "l41b-loopback-chain-proof",
            "--run",
            run_id,
        ])
        .output()
        .expect("floor must be invocable")
}

/// Invoke the REAL `drift-gate` binary with `args` and return `(exit-success, stdout+stderr)`.
fn drift_gate(args: &[&str]) -> (bool, String) {
    let output = Command::new(env!("CARGO_BIN_EXE_drift-gate"))
        .args(args)
        .output()
        .expect("drift-gate must be invocable");
    let text = format!(
        "{}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    (output.status.success(), text)
}

/// Write an artifact to `path`.
fn write_artifact(path: &Path, artifact: &RunArtifact) {
    std::fs::write(path, serde_json::to_string(artifact).expect("artifact must serialize"))
        .expect("artifact must write");
}

// ─── AC9 — the whole chain, on loopback, for $0 ──────────────────────────────────────────────────────────

/// PROVES (**AC9**, rule 3b): the rig → artifact → `assemble-baseline` → `drift-gate` chain runs end to
/// end on loopback, through the REAL binaries, and produces a real (wrong-magnitude) curve the REAL gate
/// renders a verdict on.
///
/// ANTI-FAKE: every seam carries REAL bytes from a REAL producer into a REAL consumer — the rig's socket
/// bytes come from the `conclave-follower` PROCESS, the artifact is read back through the same
/// `drift::load` the gate uses, the reducer consumes two real artifacts, and the gate consumes the
/// reducer's output. The gate verdicts are asserted as BICONDITIONALS against the artifact's own `valid`
/// field (the ratified NoBaseline + C' self-diff pair), so a clipped rate on a loaded dev box changes
/// which side of the biconditional is exercised, never whether the assertion holds. The doctored arm
/// then proves the gate is not simply passing everything: this is the ONLY place the rig's REAL local
/// bytes reach the gate's intersection/ratio arithmetic, so a serialization or field-ordering change that
/// still parses but breaks the compare is caught here rather than on the paid pair.
#[test]
fn the_whole_replication_chain_runs_on_loopback_through_the_real_assembler_and_gate() {
    let _serial = common::floor_serial();
    let capacity = repl_log_capacity_for_sweep(PIPELINE_RATES_GRID, N, 0);
    let peer = spawn_follower_peer(capacity, RUNS);

    // ── 1. The RIG: two real runs against the real follower peer.
    let mut run_paths: Vec<PathBuf> = Vec::new();
    for run in 1..=RUNS {
        let out = temp_path(&format!("run-{run}"));
        let _ = std::fs::remove_file(&out);
        let output = run_floor_repl(peer.addr, &out, &format!("l41b-chain-r{run}"));
        let artifact = floor_sweep::assert_sweep_pipeline(&output, &out, PIPELINE_RATES_GRID, N);
        assert_eq!(
            artifact.metric, REPL_ACK_LOOPBACK_METRIC,
            "the $0 chain proof's artifact must wear the LOOPBACK replication metric: a loopback curve \
             under the cross-node name would diff beautifully against the 48-86 us wire floor and PASS \
             (the perfect phantom, design §F4)"
        );
        assert_eq!(artifact.unit, "ns", "the artifact records nanoseconds");
        assert!(
            !artifact.provenance.harness.is_empty()
                && !artifact.provenance.environment.is_empty()
                && !artifact.provenance.run.is_empty(),
            "D3: every recorded number names its harness, environment and run artifact — no anonymous \
             numbers, even in a chain proof"
        );
        run_paths.push(out);
    }
    drop(peer);

    // ── 2. The REAL reducer.
    let assembled_path = temp_path("assembled");
    let _ = std::fs::remove_file(&assembled_path);
    let mut assemble = Command::new(env!("CARGO_BIN_EXE_assemble-baseline"));
    assemble.args(["--out", assembled_path.to_str().unwrap()]);
    for path in &run_paths {
        assemble.arg(path.to_str().unwrap());
    }
    let assembled_output = assemble.output().expect("assemble-baseline must be invocable");
    let assembled_text = format!(
        "{}{}",
        String::from_utf8_lossy(&assembled_output.stdout),
        String::from_utf8_lossy(&assembled_output.stderr)
    );
    assert!(
        assembled_path.exists(),
        "assemble-baseline must WRITE the reduced artifact from two real rig runs. Output:\n{assembled_text}"
    );
    let assembled = drift::load(&assembled_path).expect("the reduced baseline must load through drift::load");
    assert_eq!(
        assembled.metric, REPL_ACK_LOOPBACK_METRIC,
        "the reducer must PRESERVE the metric id — a reduction that dropped or rewrote it would let a \
         loopback reduction be filed under another layer's name"
    );

    // ── 3. The REAL gate, NoBaseline: the honest "nothing to diff yet" verdict, asserted as a
    //       biconditional so a clipped sweep changes which arm runs, never whether it holds.
    let (nobaseline_ok, nobaseline_text) = drift_gate(&["--candidate", assembled_path.to_str().unwrap()]);
    assert_eq!(
        nobaseline_ok, assembled.valid,
        "the gate's exit code must EQUAL the candidate's own validity: a valid curve is the honest \
         NoBaseline pass, an empty one is InvalidCandidate. Output:\n{nobaseline_text}"
    );
    let expected = if assembled.valid {
        "NoBaseline"
    } else {
        "InvalidCandidate"
    };
    assert!(
        nobaseline_text.contains(expected),
        "the gate must render the {expected} verdict for this candidate. Output:\n{nobaseline_text}"
    );

    // ── 4. The REAL gate, C' SELF-DIFF: identical curves ⇒ every ratio is exactly 1x, so this is the one
    //       place the rig's REAL bytes reach the gate's intersection/ratio arithmetic.
    let (self_ok, self_text) = drift_gate(&[
        "--baseline",
        assembled_path.to_str().unwrap(),
        "--candidate",
        assembled_path.to_str().unwrap(),
    ]);
    assert_eq!(
        self_ok, assembled.valid,
        "SELF-DIFF: a valid artifact diffed against ITSELF is WithinBudget (every ratio 1x); an invalid \
         one is InvalidBaseline. Either way the gate's exit must equal the artifact's validity. \
         Output:\n{self_text}"
    );
    let expected = if assembled.valid {
        "WithinBudget"
    } else {
        "InvalidBaseline"
    };
    assert!(
        self_text.contains(expected),
        "the self-diff must render {expected}. Output:\n{self_text}"
    );

    // ── 5. TEETH ON THE REAL BYTES: a doctored candidate must FAIL, whatever the box did.
    let doctored_path = temp_path("doctored");
    let mut doctored = assembled.clone();
    for point in &mut doctored.curve {
        point.p99_9 = point.p99_9.saturating_mul(3).max(3);
    }
    doctored.max_throughput_ops_per_sec = assembled.max_throughput_ops_per_sec / 4;
    write_artifact(&doctored_path, &doctored);
    let (doctored_ok, doctored_text) = drift_gate(&[
        "--baseline",
        assembled_path.to_str().unwrap(),
        "--candidate",
        doctored_path.to_str().unwrap(),
    ]);
    assert!(
        !doctored_ok,
        "a candidate whose p99.9 is 3x the baseline's and whose throughput is a quarter of it must FAIL \
         the D4 budget — otherwise the chain proof shows a gate that passes anything. Output:\n{doctored_text}"
    );
    if assembled.valid {
        assert!(
            doctored_text.contains("Regressed"),
            "with a real non-empty curve the doctored diff must be a D4 REGRESSION (not merely an \
             invalid/disjoint refusal). Output:\n{doctored_text}"
        );
    }

    for path in run_paths.iter().chain([&assembled_path, &doctored_path]) {
        let _ = std::fs::remove_file(path);
    }
}

// ─── AC9 — the gate SHAPE the PAID campaign will use, proven deterministically for $0 ────────────────────

/// A schema-valid artifact with the given metric and per-point p99.9 values.
fn artifact_with(metric: &str, run: &str, p99_9: &[(u64, u64)], max_throughput: u64) -> RunArtifact {
    RunArtifact {
        schema_version: 1,
        metric: metric.to_string(),
        unit: "ns".to_string(),
        valid: true,
        provenance: Provenance {
            harness: "l41b chain-proof gate-shape fixture".to_string(),
            environment: "offline-synthetic".to_string(),
            run: run.to_string(),
            env_facts: None,
            instrument_env_facts: None,
        },
        max_throughput_ops_per_sec: max_throughput,
        curve: p99_9
            .iter()
            .map(|&(rate, tail)| CurvePoint {
                offered_ops_per_sec: rate,
                n: 50_000,
                min: tail / 4,
                p99: tail / 2,
                p99_9: tail,
                p99_99: tail * 2,
                p99_999: tail * 3,
                max: tail * 4,
            })
            .collect(),
    }
}

/// PROVES (**AC9**, the campaign's gate shape, deterministically): the CROSS-LAYER invocation Commit B
/// will run — the `repl-ack-rt` LAYER diffed `--prior-layer` against the committed `tcp-crossnode-rt`
/// FLOOR — renders a real D4 verdict, PASSES within budget and FAILS past it.
///
/// ANTI-FAKE: this is a biconditional over curated fixtures that straddle the D4 threshold on the SAME
/// shared offered rates, so it cannot be satisfied by a gate that always passes or always fails, and it
/// is fully deterministic (no measurement, no load sensitivity) — the tooth can never be disarmed by a
/// clipped dev-box sweep. It also proves the gate does NOT answer `MetricMismatch` for this pair: the
/// two artifacts describe DIFFERENT metrics BY DESIGN (a layer above a floor), which is exactly why the
/// campaign must use `--prior-layer` and not `--baseline`. Getting that wrong offline is free; getting
/// it wrong after the pair is paid for is not.
#[test]
fn the_cross_layer_gate_invocation_the_paid_campaign_will_use_renders_a_real_d4_verdict() {
    let floor_path = temp_path("crossnode-floor");
    let within_path = temp_path("repl-within");
    let breach_path = temp_path("repl-breach");

    // The committed cross-node floor's SHAPE (rates and tails in the recorded band, not the recorded
    // values — this fixture is a gate-shape probe, never a claim about the measured floor).
    let floor = artifact_with(
        TCP_CROSSNODE_METRIC,
        "synthetic-floor",
        &[(1_000, 70_000), (3_000, 72_000), (6_000, 68_000)],
        6_000,
    );
    // WITHIN budget: under 2x the floor's p99.9 at every shared rate, throughput held.
    let within = artifact_with(
        REPL_ACK_METRIC,
        "synthetic-layer-within",
        &[(1_000, 90_000), (3_000, 95_000), (6_000, 88_000)],
        6_000,
    );
    // BREACHING: p99.9 well past 2x at every shared rate.
    let breach = artifact_with(
        REPL_ACK_METRIC,
        "synthetic-layer-breach",
        &[(1_000, 300_000), (3_000, 320_000), (6_000, 290_000)],
        6_000,
    );
    write_artifact(&floor_path, &floor);
    write_artifact(&within_path, &within);
    write_artifact(&breach_path, &breach);

    let (within_ok, within_text) = drift_gate(&[
        "--prior-layer",
        floor_path.to_str().unwrap(),
        "--candidate",
        within_path.to_str().unwrap(),
    ]);
    assert!(
        within_ok,
        "the replication LAYER within the D4 budget of the cross-node FLOOR must PASS the cross-layer \
         gate — this is the exact invocation Commit B runs. Output:\n{within_text}"
    );
    assert!(
        !within_text.contains("MetricMismatch"),
        "the layer and the floor are DIFFERENT metrics by design, which is why the campaign diffs them \
         with `--prior-layer` and not `--baseline`. A MetricMismatch here means the campaign's gate \
         invocation is the wrong one. Output:\n{within_text}"
    );

    let (breach_ok, breach_text) = drift_gate(&[
        "--prior-layer",
        floor_path.to_str().unwrap(),
        "--candidate",
        breach_path.to_str().unwrap(),
    ]);
    assert!(
        !breach_ok,
        "a replication layer whose p99.9 is >2x the cross-node floor's at every shared rate must FAIL \
         D4 — without this the campaign's gate would be a rubber stamp. Output:\n{breach_text}"
    );

    for path in [&floor_path, &within_path, &breach_path] {
        let _ = std::fs::remove_file(path);
    }
}
