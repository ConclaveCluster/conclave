//! `assemble-baseline` — reduce N independent `floor` runs to one committed baseline
//! (SPEC §8 D10, the median-of-N reducer). It loads every run artifact, calls
//! [`assemble_median`](conclave_bench::drift::assemble_median), writes the assembled
//! artifact as pretty JSON to `--out`, and prints the per-rate p99.9 spread so the
//! operator sees the box-to-box flake margin.
//!
//! Usage: `assemble-baseline --out <path> <run1.json> <run2.json> …`
//!
//! Exit code is derived: `0` iff the assembled baseline is valid (at least one rate
//! sustained by EVERY run); non-zero on a load/write error or an empty result.

use std::fs::File;
use std::io::{BufWriter, Write};
use std::path::PathBuf;
use std::process::ExitCode;

use conclave_bench::drift::{self, RunArtifact};

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();

    let (out, run_paths) = match parse_args(&args) {
        Ok(parsed) => parsed,
        Err(message) => {
            eprintln!("assemble-baseline: {message}");
            eprintln!("usage: assemble-baseline --out <path> <run1.json> <run2.json> …");
            return ExitCode::FAILURE;
        }
    };

    let mut runs: Vec<RunArtifact> = Vec::with_capacity(run_paths.len());
    for path in &run_paths {
        match drift::load(path) {
            Ok(artifact) => runs.push(artifact),
            Err(error) => {
                eprintln!("assemble-baseline: {error}");
                return ExitCode::FAILURE;
            }
        }
    }

    let baseline = drift::assemble_median(&runs);

    println!(
        "ASSEMBLED metric={} valid={} points={} max_throughput_ops_per_sec={} from_runs={}",
        baseline.metric,
        baseline.valid,
        baseline.curve.len(),
        baseline.max_throughput_ops_per_sec,
        runs.len()
    );
    // The per-rate p99.9 spread the reducer recorded (the box-to-box flake margin).
    println!("SPREAD {}", baseline.provenance.environment);

    if let Err(message) = write_artifact(&out, &baseline) {
        eprintln!("assemble-baseline: failed to write {}: {message}", out.display());
        return ExitCode::FAILURE;
    }

    if baseline.valid {
        ExitCode::SUCCESS
    } else {
        eprintln!("assemble-baseline: assembled baseline is invalid (no rate sustained by every run)");
        ExitCode::FAILURE
    }
}

/// Serialize the assembled baseline as pretty JSON (readable git diffs) plus a
/// trailing newline.
fn write_artifact(path: &PathBuf, artifact: &RunArtifact) -> Result<(), std::io::Error> {
    let file = File::create(path)?;
    let mut writer = BufWriter::new(file);
    serde_json::to_writer_pretty(&mut writer, artifact)?;
    writer.write_all(b"\n")?;
    writer.flush()
}

/// Parse `--out <path>` plus one or more run-artifact paths (any non-flag argument).
fn parse_args(args: &[String]) -> Result<(PathBuf, Vec<PathBuf>), String> {
    let mut out: Option<PathBuf> = None;
    let mut runs: Vec<PathBuf> = Vec::new();

    let mut index = 0;
    while index < args.len() {
        match args[index].as_str() {
            "--out" => {
                let value = args.get(index + 1).ok_or("--out requires a path argument")?;
                out = Some(PathBuf::from(value));
                index += 2;
            }
            other => {
                runs.push(PathBuf::from(other));
                index += 1;
            }
        }
    }

    let out = out.ok_or("--out <path> is required")?;
    if runs.is_empty() {
        return Err("at least one run artifact path is required".to_string());
    }
    Ok((out, runs))
}
