//! `floor` — the S0.1 production entry point: record a hardware-floor curve.
//!
//! Usage:
//!
//! ```text
//! floor --probe ring --out <path> --n <N> [--warmup <N>] [--scratch-dir <path>] --env-note <s> --run <id>
//! ```
//!
//! It instantiates the requested floor probe, sweeps it over the probe's fixed
//! offered-rate grid through the open-loop CO-corrected [`run_probe`] engine, prints
//! every `RUN VALID` / `RUN INVALID` machine line verbatim plus a one-line summary,
//! writes the [`RunArtifact`] JSON to `--out`, and exits `0` iff the recorded run is
//! valid (derived from `artifact.valid`, never hard-coded).
//!
//! Four peer floors are wired: the in-process SPSC ring (`--probe ring`, SPEC §10 AC2),
//! the UDP-loopback round-trip (`--probe udp`, SPEC §10 AC3), the durable page-cache write
//! (`--probe fdatasync`, SPEC §10 AC4), and the same-host shared-memory IPC round-trip
//! (`--probe shm`, SPEC §10 AC5). L1 adds the first PRODUCT-code probe: the framed round-trip
//! through the commit-latch ring (`--probe framed`, SPEC §12 L1), diffed cross-layer against the
//! ring floor. L2 adds the log/apply/respond round-trip through the node composition root
//! (`--probe log [--idle spin|backoff]`, SPEC §12 L2), diffed cross-layer against the framed prior
//! layer AND (D12 GATING) the composed ring floor. L3.0 adds the client↔node TCP-loopback transport
//! floor (`--probe tcp`, SPEC §12 L3.0, §8 D5 = TCP) — a cross-PROCESS peer floor diffed on the
//! honest `NoBaseline` path (the real drift verdict belongs to the L3.1 layer above it). L3.1a adds the
//! thin-client command layer (`--probe session`, SPEC §12 L3.1a) — a cross-PROCESS framed-session
//! round-trip through the real `SessionNode`, diffed against the recomposed prior. Each dispatches to
//! its concrete probe type and grid — the generic [`run_probe`] is monomorphized per probe, no trait object.

use std::fs::File;
use std::io::{BufWriter, Write};
use std::path::PathBuf;
use std::process::ExitCode;

use conclave_bench::drift::{Provenance, RunArtifact};
use conclave_bench::fmt::render_curve_table;
use conclave_bench::harness::run_probe;
use conclave_bench::probes::fdatasync::{FDATASYNC_OFFERED_RATES_OPS_PER_SEC, FdatasyncProbe};
use conclave_bench::probes::framed::{FRAMED_OFFERED_RATES_OPS_PER_SEC, FramedRingProbe};
use conclave_bench::probes::log_apply::{LOG_OFFERED_RATES_OPS_PER_SEC, LogApplyProbe, log_capacity_for_sweep};
use conclave_bench::probes::ring::{RING_OFFERED_RATES_OPS_PER_SEC, RingProbe};
use conclave_bench::probes::session_tcp::{
    SESSION_TCP_OFFERED_RATES_OPS_PER_SEC, SessionTcpProbe, session_log_capacity_for_sweep,
};
use conclave_bench::probes::shm::{SHM_OFFERED_RATES_OPS_PER_SEC, ShmProbe};
use conclave_bench::probes::tcp::{TCP_OFFERED_RATES_OPS_PER_SEC, TcpProbe};
use conclave_bench::probes::udp::{UDP_OFFERED_RATES_OPS_PER_SEC, UdpProbe};
use conclave_core::idle::IdleStrategy;

/// DEFAULT unrecorded round-trips fired before each rate is measured — warms caches and
/// the echo peer so the recorded curve reflects steady state, not thread-startup cost.
/// Overridable via the optional `--warmup <N>` flag; absent it, this default holds, so
/// ring/udp and the D10 baseline recording (which never pass `--warmup`) are byte-identical
/// to before the flag existed. The flag exists for a MEASURED need (D9/measure-first, not
/// speculative): on the dev box each fdatasync op is a ~5 ms `F_FULLFSYNC`, so an un-tuned
/// 512-warmup × 4-rate sweep costs ≈10 s — the fdatasync e2e tests pass a small `--warmup`
/// to keep their 4-way-parallel sweep to a few seconds.
const WARMUP: u64 = 512;

/// The harness identity stamped into every artifact's provenance (D3: no anonymous
/// numbers).
const HARNESS_NAME: &str = "conclave-bench floor open-loop CO-corrected probe";

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();

    let cli = match Cli::parse(&args) {
        Ok(cli) => cli,
        Err(message) => {
            eprintln!("floor: {message}");
            eprintln!(
                "usage: floor --probe <ring|framed|log|tcp|session|udp|fdatasync|shm> --out <path> --n <N> [--warmup <N>] \
                 [--idle <spin|backoff>] [--scratch-dir <path>] --env-note <s> --run <id>"
            );
            return ExitCode::FAILURE;
        }
    };

    let provenance = Provenance {
        harness: HARNESS_NAME.to_string(),
        environment: format!("{} / {} {}", cli.env_note, std::env::consts::OS, std::env::consts::ARCH),
        run: cli.run,
    };

    // Dispatch to the requested floor probe with its concrete type and fixed grid.
    // Each arm monomorphizes the generic `run_probe` for its probe — no trait object.
    // An unknown probe is a hard error, not a silent no-op.
    let (artifact, lines) = match cli.probe.as_str() {
        "ring" => {
            let mut probe = RingProbe::new();
            run_probe(
                &mut probe,
                RING_OFFERED_RATES_OPS_PER_SEC,
                cli.n,
                cli.warmup,
                provenance,
            )
        }
        "framed" => {
            // The L1 product-code probe: a framed round-trip through the commit-latch ring
            // (SPEC §12 L1). Thread-based like `ring` (no separate binary, no scratch dir);
            // construction is infallible.
            let mut probe = FramedRingProbe::new();
            run_probe(
                &mut probe,
                FRAMED_OFFERED_RATES_OPS_PER_SEC,
                cli.n,
                cli.warmup,
                provenance,
            )
        }
        "log" => {
            // The L2 product-code probe: a log/apply/respond round-trip through the node composition
            // root (SPEC §12 L2). The `--idle` flag injects the node's idle strategy — `spin`
            // (BusySpin) records the committed gated baseline (regime-matched to framed's spinning
            // echo), `backoff` records the disclosed non-gating Backoff sweep for ENVELOPE.md.
            let idle = match cli.idle.as_str() {
                "spin" => IdleStrategy::BusySpin,
                "backoff" => IdleStrategy::backoff(),
                other => {
                    eprintln!("floor: unknown --idle {other:?} (log accepts `spin` or `backoff`)");
                    return ExitCode::FAILURE;
                }
            };
            // Size the retained (never-wrapping) log to the WHOLE workload (Step-1.5): the sweep
            // fires millions of round-trips, each a 24-byte append, so the log must hold every one.
            let log_capacity = log_capacity_for_sweep(LOG_OFFERED_RATES_OPS_PER_SEC, cli.n, cli.warmup);
            let mut probe = LogApplyProbe::with_log_capacity_and_idle(log_capacity, idle);
            run_probe(&mut probe, LOG_OFFERED_RATES_OPS_PER_SEC, cli.n, cli.warmup, provenance)
        }
        "udp" => {
            let mut probe = match UdpProbe::new() {
                Ok(probe) => probe,
                Err(error) => {
                    eprintln!("floor: failed to create the udp-loopback probe: {error}");
                    return ExitCode::FAILURE;
                }
            };
            run_probe(&mut probe, UDP_OFFERED_RATES_OPS_PER_SEC, cli.n, cli.warmup, provenance)
        }
        "fdatasync" => {
            // `--scratch-dir` overrides the probe's durable default (`/var/tmp`); absent it,
            // `new()` uses that default (single source of truth in the probe, not duplicated
            // here). The dir MUST be block-backed storage — a tmpfs makes fdatasync a no-op.
            let created = match &cli.scratch_dir {
                Some(dir) => FdatasyncProbe::new_in(dir),
                None => FdatasyncProbe::new(),
            };
            let mut probe = match created {
                Ok(probe) => probe,
                Err(error) => {
                    eprintln!("floor: failed to create the fdatasync durable-write probe: {error}");
                    return ExitCode::FAILURE;
                }
            };
            run_probe(
                &mut probe,
                FDATASYNC_OFFERED_RATES_OPS_PER_SEC,
                cli.n,
                cli.warmup,
                provenance,
            )
        }
        "shm" => {
            // The shm arm does NOT read `--scratch-dir` (the region lives in the system temp
            // dir; tmpfs backing is correct for a shared-memory floor — no durability is
            // measured). Constructing it spawns the real `shm-echo` child and completes the
            // ready handshake; a missing binary or a failed map is a hard error (no stub).
            let mut probe = match ShmProbe::new() {
                Ok(probe) => probe,
                Err(error) => {
                    eprintln!("floor: failed to create the shm-ipc probe: {error}");
                    return ExitCode::FAILURE;
                }
            };
            run_probe(&mut probe, SHM_OFFERED_RATES_OPS_PER_SEC, cli.n, cli.warmup, provenance)
        }
        "tcp" => {
            // The L3.0 client↔node transport floor (SPEC §12 L3.0, §8 D5 = TCP). Constructing it
            // resolves and spawns the real `tcp-echo` child PROCESS, binds the driver's loopback
            // listener, and completes the bounded accept handshake; a missing binary or a child
            // that never connects is a hard error (no stub). It reads no `--scratch-dir`/`--idle`
            // (TCP has no backing file and no injected idle strategy).
            let mut probe = match TcpProbe::new() {
                Ok(probe) => probe,
                Err(error) => {
                    eprintln!("floor: failed to create the tcp-loopback probe: {error}");
                    return ExitCode::FAILURE;
                }
            };
            run_probe(&mut probe, TCP_OFFERED_RATES_OPS_PER_SEC, cli.n, cli.warmup, provenance)
        }
        "session" => {
            // The L3.1a thin-client command layer (SPEC §12 L3.1a). Constructing it spawns the real
            // `conclave-node` child PROCESS running the real `SessionNode`, binds the driver's loopback
            // listener, and completes the accept + SESSION_CONNECT handshake; a missing binary, a child
            // that never connects, or a rejected handshake is a hard error (no stub). The child's
            // non-wrapping log is sized to the WHOLE sweep workload (L2 lineage) so it never wedges.
            let log_capacity = session_log_capacity_for_sweep(SESSION_TCP_OFFERED_RATES_OPS_PER_SEC, cli.n, cli.warmup);
            let mut probe = match SessionTcpProbe::with_log_capacity(log_capacity) {
                Ok(probe) => probe,
                Err(error) => {
                    eprintln!("floor: failed to create the session-tcp probe: {error}");
                    return ExitCode::FAILURE;
                }
            };
            run_probe(
                &mut probe,
                SESSION_TCP_OFFERED_RATES_OPS_PER_SEC,
                cli.n,
                cli.warmup,
                provenance,
            )
        }
        other => {
            eprintln!(
                "floor: unknown probe {other:?} (floor provides `ring`, `framed`, `log`, `tcp`, `session`, `udp`, `fdatasync`, and `shm`)"
            );
            return ExitCode::FAILURE;
        }
    };

    for line in &lines {
        println!("{line}");
    }
    println!(
        "SUMMARY metric={} valid={} points={} max_throughput_ops_per_sec={}",
        artifact.metric,
        artifact.valid,
        artifact.curve.len(),
        artifact.max_throughput_ops_per_sec
    );

    // Additive operator display: the same recorded curve, auto-scaled through the tested
    // `fmt_ns`. Strictly after the machine lines above — which stay the parsed contract.
    for line in render_curve_table(&artifact.curve) {
        println!("{line}");
    }

    if let Err(message) = write_artifact(&cli.out, &artifact) {
        eprintln!("floor: failed to write artifact to {}: {message}", cli.out.display());
        return ExitCode::FAILURE;
    }

    // Exit code is DERIVED from whether the run recorded a usable floor.
    if artifact.valid {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}

/// Serialize the artifact as pretty JSON (readable git diffs for the committed
/// baseline) with a trailing newline.
fn write_artifact(path: &PathBuf, artifact: &RunArtifact) -> Result<(), std::io::Error> {
    let file = File::create(path)?;
    let mut writer = BufWriter::new(file);
    serde_json::to_writer_pretty(&mut writer, artifact)?;
    writer.write_all(b"\n")?;
    writer.flush()
}

/// Parsed `floor` command line.
struct Cli {
    probe: String,
    out: PathBuf,
    n: u64,
    /// Unrecorded warmup round-trips per rate. OPTIONAL on the command line; defaults to
    /// [`WARMUP`] when `--warmup` is absent.
    warmup: u64,
    /// Scratch directory for the `fdatasync` probe. OPTIONAL; `None` ⇒ the probe's durable
    /// default (`/var/tmp`). Read only by the fdatasync arm; ring/udp ignore it.
    scratch_dir: Option<PathBuf>,
    /// Node idle strategy for the `log` probe (`spin` | `backoff`). OPTIONAL; defaults to `spin`
    /// (the committed baseline regime). Read only by the log arm; the other probes ignore it.
    idle: String,
    env_note: String,
    run: String,
}

impl Cli {
    /// Parse `--probe <s> --out <path> --n <N> [--warmup <N>] [--idle <spin|backoff>]
    /// [--scratch-dir <path>] --env-note <s> --run <id>`. Every flag except
    /// `--warmup`/`--idle`/`--scratch-dir` is required; a missing required flag or any missing
    /// value is a hard error (no defaults, no stubs). `--warmup` is OPTIONAL and defaults to
    /// [`WARMUP`] when absent, so callers that never pass it (ring/udp, the D10 recording) are
    /// byte-identical to before the flag existed. `--idle` is OPTIONAL, defaults to `spin`, and is
    /// only meaningful for the `log` probe (the committed baseline regime). `--scratch-dir` is
    /// OPTIONAL and only meaningful for the fdatasync probe (absent ⇒ its durable `/var/tmp` default).
    fn parse(args: &[String]) -> Result<Cli, String> {
        let mut probe = None;
        let mut out = None;
        let mut n = None;
        let mut warmup = None;
        let mut scratch_dir = None;
        let mut idle = None;
        let mut env_note = None;
        let mut run = None;

        let mut index = 0;
        while index < args.len() {
            let flag = args[index].as_str();
            match flag {
                "--probe" => probe = Some(take_value(args, index, flag)?),
                "--out" => out = Some(PathBuf::from(take_value(args, index, flag)?)),
                "--n" => {
                    n = Some(
                        take_value(args, index, flag)?
                            .parse::<u64>()
                            .map_err(|e| format!("--n must be a non-negative integer: {e}"))?,
                    )
                }
                "--warmup" => {
                    warmup = Some(
                        take_value(args, index, flag)?
                            .parse::<u64>()
                            .map_err(|e| format!("--warmup must be a non-negative integer: {e}"))?,
                    )
                }
                "--scratch-dir" => scratch_dir = Some(PathBuf::from(take_value(args, index, flag)?)),
                "--idle" => idle = Some(take_value(args, index, flag)?),
                "--env-note" => env_note = Some(take_value(args, index, flag)?),
                "--run" => run = Some(take_value(args, index, flag)?),
                other => return Err(format!("unexpected argument: {other}")),
            }
            index += 2;
        }

        Ok(Cli {
            probe: probe.ok_or("--probe <name> is required")?,
            out: out.ok_or("--out <path> is required")?,
            n: n.ok_or("--n <N> is required")?,
            warmup: warmup.unwrap_or(WARMUP),
            scratch_dir,
            idle: idle.unwrap_or_else(|| "spin".to_string()),
            env_note: env_note.ok_or("--env-note <s> is required")?,
            run: run.ok_or("--run <id> is required")?,
        })
    }
}

/// The value following `flag` at `args[index]`, or a "requires a value" error.
fn take_value(args: &[String], index: usize, flag: &str) -> Result<String, String> {
    args.get(index + 1)
        .cloned()
        .ok_or_else(|| format!("{flag} requires a value"))
}
