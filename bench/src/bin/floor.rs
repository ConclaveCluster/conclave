//! `floor` — the S0.1 production entry point: record a hardware-floor curve.
//!
//! Usage:
//!
//! ```text
//! floor --probe ring --out <path> --n <N> --env-note <s> --run <id>
//! ```
//!
//! It instantiates the requested floor probe, sweeps it over the probe's fixed
//! offered-rate grid through the open-loop CO-corrected [`run_probe`] engine, prints
//! every `RUN VALID` / `RUN INVALID` machine line verbatim plus a one-line summary,
//! writes the [`RunArtifact`] JSON to `--out`, and exits `0` iff the recorded run is
//! valid (derived from `artifact.valid`, never hard-coded).
//!
//! Two peer floors are wired: the in-process SPSC ring (`--probe ring`, SPEC §10 AC2)
//! and the UDP-loopback round-trip (`--probe udp`, SPEC §10 AC3). Each dispatches to
//! its concrete probe type and grid — the generic [`run_probe`] is monomorphized per
//! probe, no trait object. The fsync / IPC floors are demand-gated to later slices
//! (YAGNI).

use std::fs::File;
use std::io::{BufWriter, Write};
use std::path::PathBuf;
use std::process::ExitCode;

use conclave_bench::drift::{Provenance, RunArtifact};
use conclave_bench::fmt::render_curve_table;
use conclave_bench::harness::run_probe;
use conclave_bench::probes::ring::{RING_OFFERED_RATES_OPS_PER_SEC, RingProbe};
use conclave_bench::probes::udp::{UDP_OFFERED_RATES_OPS_PER_SEC, UdpProbe};

/// Unrecorded round-trips fired before each rate is measured — warms caches and the
/// echo peer so the recorded curve reflects steady state, not thread-startup cost.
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
            eprintln!("usage: floor --probe <ring|udp> --out <path> --n <N> --env-note <s> --run <id>");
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
            run_probe(&mut probe, RING_OFFERED_RATES_OPS_PER_SEC, cli.n, WARMUP, provenance)
        }
        "udp" => {
            let mut probe = match UdpProbe::new() {
                Ok(probe) => probe,
                Err(error) => {
                    eprintln!("floor: failed to create the udp-loopback probe: {error}");
                    return ExitCode::FAILURE;
                }
            };
            run_probe(&mut probe, UDP_OFFERED_RATES_OPS_PER_SEC, cli.n, WARMUP, provenance)
        }
        other => {
            eprintln!("floor: unknown probe {other:?} (floor provides `ring` and `udp`)");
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
    env_note: String,
    run: String,
}

impl Cli {
    /// Parse `--probe <s> --out <path> --n <N> --env-note <s> --run <id>`. Every flag
    /// is required; a missing flag or value is a hard error (no defaults, no stubs).
    fn parse(args: &[String]) -> Result<Cli, String> {
        let mut probe = None;
        let mut out = None;
        let mut n = None;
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
