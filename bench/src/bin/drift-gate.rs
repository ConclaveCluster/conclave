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
//!  * RECOMPOSED-PRIOR (SPEC §12 L3.1a, §8 D5): `drift-gate --recomposed-transport <tcp>
//!    --recomposed-software <log> --recomposed-floor <ring> --candidate <session>` diffs a
//!    TCP-dominated LAYER against the RECOMPOSED PRIOR (a raw diff would gate on the socket's hardware
//!    floor, not the layer's overhead — D5). It composes the transport tail with the software floor
//!    ([`conclave_bench::drift::compose_prior`]) for D4 (`diff_cross_layer`) and with the ring floor
//!    for D12 (`diff_cumulative`), prints both verdicts + the D12 cumulative disclosure lines, and
//!    exits `0` iff the candidate is within BOTH. The transport is shared by the two compositions, so
//!    three single-value inputs plus the candidate.
//!
//! In every mode the machine-readable report line goes to stdout and a load error to stderr; a
//! non-zero exit is a fail. `--baseline`, `--prior-layer`, and `--recomposed-transport` are mutually
//! exclusive mode selectors.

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
                "usage: drift-gate [--baseline <path> | --prior-layer <path> [--composed-floor <path>] | \
                 --recomposed-transport <path> --recomposed-software <path> --recomposed-floor <path>] \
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

    // RECOMPOSED-PRIOR mode (SPEC §12 L3.1a, §8 D5): diff the candidate LAYER against the recomposed
    // prior — the transport tail composed with the software floor (D4) and with the ring floor (D12). A
    // raw diff of a ~14 µs TCP-dominated layer against the sub-µs software floor would gate on the
    // socket's HARDWARE floor, not the layer's overhead (D5), so both diffs run against a composition.
    if let Some(transport_path) = parsed.recomposed_transport {
        // parse_args guarantees software + floor are present when transport is (all three or none).
        let software_path = parsed
            .recomposed_software
            .expect("recomposed-software required with transport");
        let floor_path = parsed
            .recomposed_floor
            .expect("recomposed-floor required with transport");
        let transport = match drift::load(&transport_path) {
            Ok(artifact) => artifact,
            Err(error) => {
                eprintln!("drift-gate: {error}");
                return ExitCode::FAILURE;
            }
        };
        let software = match drift::load(&software_path) {
            Ok(artifact) => artifact,
            Err(error) => {
                eprintln!("drift-gate: {error}");
                return ExitCode::FAILURE;
            }
        };
        let floor = match drift::load(&floor_path) {
            Ok(artifact) => artifact,
            Err(error) => {
                eprintln!("drift-gate: {error}");
                return ExitCode::FAILURE;
            }
        };
        // D4 GATING: candidate vs (transport ⊕ software). D12 GATING: candidate vs (transport ⊕ ring).
        let cross = drift::diff_cross_layer(&drift::compose_prior(&transport, &software), &candidate);
        let cumulative = drift::diff_cumulative(&drift::compose_prior(&transport, &floor), &candidate);
        println!("{}", cross.report());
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
    /// Same-metric baseline (`--baseline`); mutually exclusive with `prior_layer` / `recomposed_*`.
    baseline: Option<PathBuf>,
    /// Cross-layer prior layer (`--prior-layer`); mutually exclusive with `baseline` / `recomposed_*`.
    prior_layer: Option<PathBuf>,
    /// Composed L0 floor for the D12 cumulative gate (`--composed-floor`); requires `prior_layer`.
    composed_floor: Option<PathBuf>,
    /// Recomposed-prior transport term (`--recomposed-transport`, SPEC §12 L3.1a); the mode selector,
    /// shared by the D4 (⊕ software) and D12 (⊕ floor) compositions; requires the other two recomposed
    /// flags and is mutually exclusive with `baseline` / `prior_layer`.
    recomposed_transport: Option<PathBuf>,
    /// Recomposed-prior software floor term (`--recomposed-software`); required with `recomposed_transport`.
    recomposed_software: Option<PathBuf>,
    /// Recomposed-prior ring floor term (`--recomposed-floor`); required with `recomposed_transport`.
    recomposed_floor: Option<PathBuf>,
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
    let mut recomposed_transport = None;
    let mut recomposed_software = None;
    let mut recomposed_floor = None;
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
            "--recomposed-transport" => {
                index += 1;
                let value = args
                    .get(index)
                    .ok_or("--recomposed-transport requires a path argument")?;
                recomposed_transport = Some(PathBuf::from(value));
            }
            "--recomposed-software" => {
                index += 1;
                let value = args
                    .get(index)
                    .ok_or("--recomposed-software requires a path argument")?;
                recomposed_software = Some(PathBuf::from(value));
            }
            "--recomposed-floor" => {
                index += 1;
                let value = args.get(index).ok_or("--recomposed-floor requires a path argument")?;
                recomposed_floor = Some(PathBuf::from(value));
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

    // Exactly one mode selector: same-metric (`--baseline`), cross-layer (`--prior-layer`), or
    // recomposed-prior (`--recomposed-transport`). Ambiguous combinations are a hard error, never a
    // silent precedence choice.
    let recomposed = recomposed_transport.is_some();
    if baseline.is_some() && prior_layer.is_some() {
        return Err("--baseline and --prior-layer are mutually exclusive (same-metric vs cross-layer)".to_string());
    }
    if recomposed && (baseline.is_some() || prior_layer.is_some()) {
        return Err(
            "--recomposed-transport is mutually exclusive with --baseline and --prior-layer (it selects the recomposed-prior mode)".to_string(),
        );
    }
    if composed_floor.is_some() && prior_layer.is_none() {
        return Err("--composed-floor requires --prior-layer (the D12 gate diffs a layer candidate)".to_string());
    }
    // The recomposed-prior mode needs all three terms (transport shared by the D4 ⊕ software and the
    // D12 ⊕ floor compositions); a partial set cannot compose either diff.
    if recomposed && (recomposed_software.is_none() || recomposed_floor.is_none()) {
        return Err(
            "the recomposed-prior mode requires --recomposed-transport, --recomposed-software, and --recomposed-floor together".to_string(),
        );
    }
    if !recomposed && (recomposed_software.is_some() || recomposed_floor.is_some()) {
        return Err("--recomposed-software / --recomposed-floor require --recomposed-transport".to_string());
    }

    let candidate = candidate.ok_or("--candidate <path> is required")?;
    Ok(ParsedArgs {
        baseline,
        prior_layer,
        composed_floor,
        recomposed_transport,
        recomposed_software,
        recomposed_floor,
        candidate,
    })
}
