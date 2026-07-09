//! `assemble-baseline` — reduce independent `floor` runs to one committed baseline
//! (SPEC §8 D10, the two-stage median-of-medians reducer). It loads every run
//! artifact, reduces with [`assemble_median`](conclave_bench::drift::assemble_median),
//! writes the assembled artifact as pretty JSON to `--out`, and prints the per-rate
//! p99.9 spread so the operator sees the box-to-box flake margin.
//!
//! Two grouping shapes, distinguished by the `--box` delimiter:
//!   * FLAT   `assemble-baseline --out <path> <run1.json> <run2.json> …`
//!     One SINGLE-stage `assemble_median` over all runs (the ad-hoc / one-box use).
//!   * GROUPED `assemble-baseline --out <path> --box <run>… --box <run>… …`
//!     TWO-stage (D10, spec v1.3): STAGE 1 reduces each `--box` group's M runs to a
//!     per-box median, then STAGE 2 reduces the N per-box medians to the committed
//!     median-of-medians — the SAME `assemble_median` reducer applied twice, so the
//!     final artifact's provenance nests "median-of-N / median-of-M / …".
//!
//! Fail-closed parse: a run path BEFORE the first `--box`, or a `--box` with zero
//! runs following it (a bare or trailing `--box`), is a HARD error — the binary never
//! silently mis-groups a malformed invocation.
//!
//! Exit code is derived: `0` iff the assembled baseline is valid (at least one rate
//! sustained by EVERY input at each stage); non-zero on a load/write error, an empty
//! result, or a malformed `--box` grouping.

use std::fs::File;
use std::io::{BufWriter, Write};
use std::path::PathBuf;
use std::process::ExitCode;

use conclave_bench::drift::{self, RunArtifact};
use conclave_bench::fmt::render_curve_table;

/// The parsed input runs: either a FLAT list (single-stage median) or `--box` GROUPS
/// (two-stage median-of-medians). The mode is fixed at parse time by the presence of
/// `--box`, so the reducer never has to re-derive it.
enum Inputs {
    /// FLAT: every run positional, no `--box` — one single-stage `assemble_median`.
    Flat(Vec<PathBuf>),
    /// GROUPED: one non-empty path group per `--box` — a per-box median (stage 1),
    /// then the median across the per-box medians (stage 2).
    Grouped(Vec<Vec<PathBuf>>),
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();

    let (out, inputs) = match parse_args(&args) {
        Ok(parsed) => parsed,
        Err(message) => {
            eprintln!("assemble-baseline: {message}");
            eprintln!("usage: assemble-baseline --out <path> <run1.json> <run2.json> …");
            eprintln!(
                "   or: assemble-baseline --out <path> --box <run>… --box <run>… …  \
                 (two-stage median-of-medians)"
            );
            return ExitCode::FAILURE;
        }
    };

    let reduced = match reduce(&inputs) {
        Ok(reduced) => reduced,
        Err(message) => {
            eprintln!("assemble-baseline: {message}");
            return ExitCode::FAILURE;
        }
    };
    let baseline = &reduced.baseline;

    match &inputs {
        Inputs::Flat(runs) => println!(
            "ASSEMBLED metric={} valid={} points={} max_throughput_ops_per_sec={} from_runs={}",
            baseline.metric,
            baseline.valid,
            baseline.curve.len(),
            baseline.max_throughput_ops_per_sec,
            runs.len()
        ),
        Inputs::Grouped(groups) => {
            let total_runs: usize = groups.iter().map(Vec::len).sum();
            println!(
                "ASSEMBLED metric={} valid={} points={} max_throughput_ops_per_sec={} from_boxes={} from_runs={}",
                baseline.metric,
                baseline.valid,
                baseline.curve.len(),
                baseline.max_throughput_ops_per_sec,
                groups.len(),
                total_runs
            );
        }
    }
    // GROUPED (two-stage) mode: surface EACH box's within-box (stage-1) p99.9 spread so the
    // operator can measure the variance decomposition (σ_within vs σ_between) and re-tune
    // N/M from data — the amended D10 v1.3 method wants both spreads visible, not just the
    // one box-0's spread the final SPREAD line nests. Flat mode has no per-box artifacts, so
    // this loop is a no-op there (flat output unchanged). box=0 is the same box whose
    // within-box spread the final SPREAD line carries.
    for (box_index, box_median) in reduced.per_box.iter().enumerate() {
        println!("BOX-SPREAD box={box_index} {}", box_median.provenance.environment);
    }
    // The per-rate p99.9 spread the reducer recorded (the box-to-box flake margin); for a
    // two-stage reduction this final line nests box-0's within-box spread then the
    // across-box spread.
    println!("SPREAD {}", baseline.provenance.environment);

    // Additive operator display: the committed baseline's curve, auto-scaled through the same
    // tested `fmt_ns` as `floor`, so both binaries render consistently. Printed STRICTLY AFTER
    // the whole machine block (ASSEMBLED / BOX-SPREAD / SPREAD) above — mirroring floor's
    // after-SUMMARY placement — so the parsed machine contract stays byte-identical and never
    // interleaves with human output.
    for line in render_curve_table(&baseline.curve) {
        println!("{line}");
    }

    if let Err(message) = write_artifact(&out, baseline) {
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

/// The reduction result: the committed baseline plus, in GROUPED (two-stage) mode, the
/// STAGE-1 per-box medians. `main` surfaces each box's within-box p99.9 spread from
/// `per_box` so the operator can measure the variance decomposition (σ_within vs
/// σ_between) and re-tune N/M from data. Flat mode carries no per-box artifacts
/// (`per_box` is empty), so its output is unchanged.
struct Reduced {
    /// The committed baseline written to `--out`: the single-stage median (flat) or the
    /// stage-2 median-of-medians (grouped).
    baseline: RunArtifact,
    /// The stage-1 per-box medians, one per `--box` group in group order; empty in flat
    /// mode.
    per_box: Vec<RunArtifact>,
}

/// Load and reduce the parsed inputs to one committed baseline.
///
/// FLAT is one single-stage `assemble_median` over all runs. GROUPED is the D10
/// two-stage reduction: STAGE 1 reduces each `--box` group to a per-box median, then
/// STAGE 2 reduces the per-box medians to the committed median-of-medians — the SAME
/// [`assemble_median`](drift::assemble_median) applied twice. GROUPED additionally
/// returns the stage-1 per-box medians (`Reduced::per_box`) so the caller can surface
/// each box's within-box spread. A load error at either stage is surfaced (never
/// swallowed) so the caller exits non-zero without writing.
fn reduce(inputs: &Inputs) -> Result<Reduced, String> {
    match inputs {
        Inputs::Flat(run_paths) => {
            let runs = load_runs(run_paths)?;
            Ok(Reduced {
                baseline: drift::assemble_median(&runs),
                per_box: Vec::new(),
            })
        }
        Inputs::Grouped(groups) => {
            let mut per_box: Vec<RunArtifact> = Vec::with_capacity(groups.len());
            for group in groups {
                let runs = load_runs(group)?;
                per_box.push(drift::assemble_median(&runs));
            }
            let baseline = drift::assemble_median(&per_box);
            Ok(Reduced { baseline, per_box })
        }
    }
}

/// Load every run artifact at `paths`, surfacing the first IO/parse error as a message.
fn load_runs(paths: &[PathBuf]) -> Result<Vec<RunArtifact>, String> {
    let mut runs: Vec<RunArtifact> = Vec::with_capacity(paths.len());
    for path in paths {
        match drift::load(path) {
            Ok(artifact) => runs.push(artifact),
            Err(error) => return Err(error.to_string()),
        }
    }
    Ok(runs)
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

/// Parse `--out <path>` plus the input runs. The presence of a `--box` delimiter
/// selects GROUPED (two-stage) over FLAT (single-stage) mode.
///
/// Fail-closed grouping (never a silent mis-group): once any `--box` is present, a run
/// path positioned BEFORE the first `--box` is a hard error, and every `--box` group
/// must carry at least one run (so a bare or trailing `--box` is rejected).
fn parse_args(args: &[String]) -> Result<(PathBuf, Inputs), String> {
    let mut out: Option<PathBuf> = None;
    // Positionals seen before any `--box` (flat runs, or — if a `--box` later appears —
    // ungrouped runs in grouped mode, which is an error).
    let mut pre_box: Vec<PathBuf> = Vec::new();
    // One group per `--box` delimiter, in order. Non-empty ⇒ grouped mode.
    let mut groups: Vec<Vec<PathBuf>> = Vec::new();

    let mut index = 0;
    while index < args.len() {
        match args[index].as_str() {
            "--out" => {
                let value = args.get(index + 1).ok_or("--out requires a path argument")?;
                out = Some(PathBuf::from(value));
                index += 2;
            }
            "--box" => {
                groups.push(Vec::new());
                index += 1;
            }
            other => {
                // A positional after a `--box` joins that group; before any `--box` it is
                // a pre-box positional (flat run, or the grouped-mode error caught below).
                match groups.last_mut() {
                    Some(group) => group.push(PathBuf::from(other)),
                    None => pre_box.push(PathBuf::from(other)),
                }
                index += 1;
            }
        }
    }

    let out = out.ok_or("--out <path> is required")?;

    if groups.is_empty() {
        // FLAT mode: no `--box` at all.
        if pre_box.is_empty() {
            return Err("at least one run artifact path is required".to_string());
        }
        return Ok((out, Inputs::Flat(pre_box)));
    }

    // GROUPED mode: a `--box` was seen, so every run must belong to a group and every
    // group must be non-empty.
    if !pre_box.is_empty() {
        return Err(format!(
            "{} run path(s) appear before the first --box; in grouped mode every run must \
             follow a --box delimiter",
            pre_box.len()
        ));
    }
    for (i, group) in groups.iter().enumerate() {
        if group.is_empty() {
            return Err(format!(
                "--box group #{} has zero run paths; every --box must be followed by at least \
                 one run artifact (a bare or trailing --box is a hard error)",
                i + 1
            ));
        }
    }
    Ok((out, Inputs::Grouped(groups)))
}
