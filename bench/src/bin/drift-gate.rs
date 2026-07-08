//! `drift-gate` — the F7 drift-gate binary `just ci` delegates to.
//!
//! Usage: `drift-gate [--baseline <path>] --candidate <path>`.
//!
//! It loads the candidate (and the baseline, if given), runs
//! [`conclave_bench::drift::diff`], prints the machine-readable
//! [`report`](conclave_bench::drift::DriftVerdict::report) line to stdout, and
//! exits `0` iff the verdict is a pass. A load error prints to stderr and exits
//! non-zero. Pre-S0, `just ci` runs it with no `--baseline`, taking the
//! `NoBaseline` pass — a legitimate pass, not a skipped check.

use std::path::PathBuf;
use std::process::ExitCode;

use conclave_bench::drift;

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();

    let (baseline_path, candidate_path) = match parse_args(&args) {
        Ok(paths) => paths,
        Err(message) => {
            eprintln!("drift-gate: {message}");
            eprintln!("usage: drift-gate [--baseline <path>] --candidate <path>");
            return ExitCode::FAILURE;
        }
    };

    let candidate = match drift::load(&candidate_path) {
        Ok(artifact) => artifact,
        Err(error) => {
            eprintln!("drift-gate: {error}");
            return ExitCode::FAILURE;
        }
    };

    let baseline = match baseline_path {
        Some(path) => match drift::load(&path) {
            Ok(artifact) => Some(artifact),
            Err(error) => {
                eprintln!("drift-gate: {error}");
                return ExitCode::FAILURE;
            }
        },
        None => None,
    };

    let verdict = drift::diff(baseline.as_ref(), &candidate);
    println!("{}", verdict.report());

    if verdict.is_pass() {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}

/// Parse `[--baseline <path>] --candidate <path>`. `--candidate` is required.
fn parse_args(args: &[String]) -> Result<(Option<PathBuf>, PathBuf), String> {
    let mut baseline = None;
    let mut candidate = None;

    let mut index = 0;
    while index < args.len() {
        match args[index].as_str() {
            "--baseline" => {
                index += 1;
                let value = args.get(index).ok_or("--baseline requires a path argument")?;
                baseline = Some(PathBuf::from(value));
            }
            "--candidate" => {
                index += 1;
                let value = args.get(index).ok_or("--candidate requires a path argument")?;
                candidate = Some(PathBuf::from(value));
            }
            other => return Err(format!("unexpected argument: {other}")),
        }
        index += 1;
    }

    let candidate = candidate.ok_or("--candidate <path> is required")?;
    Ok((baseline, candidate))
}
