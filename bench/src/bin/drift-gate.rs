//! `drift-gate` — the F7 drift-gate binary `just ci` delegates to.
//!
//! Two modes:
//!  * SAME-METRIC (peer floor / same-layer): `drift-gate [--baseline <path>] --candidate <path>`
//!    loads the candidate (and the baseline, if given), runs [`conclave_bench::drift::diff`], and
//!    exits `0` iff the verdict is a pass. Pre-S0, `just ci` runs it with no `--baseline`, taking
//!    the `NoBaseline` pass — a legitimate pass, not a skipped check.
//!  * CROSS-LAYER (SPEC §12 L1, AC6): `drift-gate --prior-layer <path> --candidate <path>` diffs the
//!    candidate LAYER against its PRIOR LAYER via [`conclave_bench::drift::diff_cross_layer`],
//!    prints the D4 GATING verdict plus the D12 cumulative DISCLOSURE lines, and exits `0` iff the
//!    candidate is within the D4 budget of the prior layer (the first real cross-layer verdict).
//!    The two artifacts describe DIFFERENT metrics by design, so this is a SEPARATE path from the
//!    same-metric `diff` (which would answer `MetricMismatch`).
//!  * CROSS-LAYER + D12 GATING (SPEC §12 L2, AC8): adding `--composed-floor <path>` to the cross-layer
//!    invocation ALSO diffs the candidate against the composed L0 floor via
//!    [`conclave_bench::drift::diff_cumulative`] (the D12 cumulative envelope, GATING from L2). It
//!    runs BOTH diffs, prints the D4 verdict, the D12 verdict, and the D12 cumulative disclosure
//!    lines, and exits `0` iff the candidate is within BOTH the D4 budget of the prior layer AND the
//!    D12 envelope of the composed floor. `--composed-floor` requires `--prior-layer`.
//!
//! In every mode the machine-readable report line goes to stdout and a load error to stderr; a
//! non-zero exit is a fail. `--prior-layer` and `--baseline` are mutually exclusive.

use std::path::PathBuf;
use std::process::ExitCode;

use conclave_bench::drift;

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();

    let parsed = match parse_args(&args) {
        Ok(parsed) => parsed,
        Err(message) => {
            eprintln!("drift-gate: {message}");
            eprintln!(
                "usage: drift-gate [--baseline <path> | --prior-layer <path> [--composed-floor <path>]] \
                 --candidate <path>"
            );
            return ExitCode::FAILURE;
        }
    };

    let candidate = match drift::load(&parsed.candidate) {
        Ok(artifact) => artifact,
        Err(error) => {
            eprintln!("drift-gate: {error}");
            return ExitCode::FAILURE;
        }
    };

    // CROSS-LAYER mode (SPEC §12 L1/L2): diff the candidate layer against its prior layer (D4), and
    // — when `--composed-floor` is given (SPEC §12 L2) — ALSO against the composed L0 floor (D12
    // GATING). The exit code is 0 iff BOTH diffs pass.
    if let Some(prior_path) = parsed.prior_layer {
        let prior = match drift::load(&prior_path) {
            Ok(artifact) => artifact,
            Err(error) => {
                eprintln!("drift-gate: {error}");
                return ExitCode::FAILURE;
            }
        };
        let cross = drift::diff_cross_layer(&prior, &candidate);
        // D4 GATING verdict first.
        println!("{}", cross.report());

        if let Some(floor_path) = parsed.composed_floor {
            // D12 GATING (SPEC §12 L2): diff the candidate against the composed L0 floor. The D12
            // cumulative verdict + its DISCLOSE lines vs the composed floor are the true cumulative.
            let floor = match drift::load(&floor_path) {
                Ok(artifact) => artifact,
                Err(error) => {
                    eprintln!("drift-gate: {error}");
                    return ExitCode::FAILURE;
                }
            };
            let cumulative = drift::diff_cumulative(&floor, &candidate);
            println!("{}", cumulative.report());
            for line in cumulative.disclosure_lines() {
                println!("{line}");
            }
            return if cross.is_pass() && cumulative.is_pass() {
                ExitCode::SUCCESS
            } else {
                ExitCode::FAILURE
            };
        }

        // L1 form (no `--composed-floor`): the D12 cumulative factor vs the composed L0 floor (== the
        // prior layer at L1) is DISCLOSED, not gating — byte-identical to L1.
        for line in cross.disclosure_lines() {
            println!("{line}");
        }
        return if cross.is_pass() {
            ExitCode::SUCCESS
        } else {
            ExitCode::FAILURE
        };
    }

    // SAME-METRIC mode: diff the candidate against an optional peer/same-layer baseline.
    let baseline = match parsed.baseline {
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

/// The parsed `drift-gate` command line.
struct ParsedArgs {
    /// Same-metric baseline (`--baseline`); mutually exclusive with `prior_layer`.
    baseline: Option<PathBuf>,
    /// Cross-layer prior layer (`--prior-layer`); mutually exclusive with `baseline`.
    prior_layer: Option<PathBuf>,
    /// Composed L0 floor for the D12 cumulative gate (`--composed-floor`); requires `prior_layer`.
    composed_floor: Option<PathBuf>,
    /// The candidate artifact (`--candidate`, required).
    candidate: PathBuf,
}

/// Parse `[--baseline <path> | --prior-layer <path> [--composed-floor <path>]] --candidate <path>`.
/// `--candidate` is required; `--baseline` and `--prior-layer` are mutually exclusive (an ambiguous
/// request is a hard error, not a silent precedence choice); `--composed-floor` requires
/// `--prior-layer` (the D12 gate diffs a LAYER candidate against the composed floor).
fn parse_args(args: &[String]) -> Result<ParsedArgs, String> {
    let mut baseline = None;
    let mut prior_layer = None;
    let mut composed_floor = None;
    let mut candidate = None;

    let mut index = 0;
    while index < args.len() {
        match args[index].as_str() {
            "--baseline" => {
                index += 1;
                let value = args.get(index).ok_or("--baseline requires a path argument")?;
                baseline = Some(PathBuf::from(value));
            }
            "--prior-layer" => {
                index += 1;
                let value = args.get(index).ok_or("--prior-layer requires a path argument")?;
                prior_layer = Some(PathBuf::from(value));
            }
            "--composed-floor" => {
                index += 1;
                let value = args.get(index).ok_or("--composed-floor requires a path argument")?;
                composed_floor = Some(PathBuf::from(value));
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

    if baseline.is_some() && prior_layer.is_some() {
        return Err("--baseline and --prior-layer are mutually exclusive (same-metric vs cross-layer)".to_string());
    }
    if composed_floor.is_some() && prior_layer.is_none() {
        return Err("--composed-floor requires --prior-layer (the D12 gate diffs a layer candidate)".to_string());
    }

    let candidate = candidate.ok_or("--candidate <path> is required")?;
    Ok(ParsedArgs {
        baseline,
        prior_layer,
        composed_floor,
        candidate,
    })
}
