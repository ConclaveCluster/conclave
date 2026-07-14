//! `l3c-hostfacts` — the HOST-FACTS COLLECTOR (L3.C, SPEC §8 D16; design D1).
//!
//! Usage:
//!
//! ```text
//! l3c-hostfacts --host-root <dir> --facts-dir <dir> (--once | --interval-ms <ms>)
//! ```
//!
//! It enumerates every `l3c-*` pod from containerd's on-disk OCI spec, reads each pod's REAL cgroup and
//! the HOST kernel's `/proc/<pid>/exe` links, and **APPENDS** one timestamped
//! [`HostFacts`](conclave_bench::hostfacts::HostFacts) sample per pod per poll to
//! `<facts-dir>/<cell>.jsonl`. `l3c-verify` then brackets the measurement window with two of those
//! samples and differences them.
//!
//! # `--interval-ms` — the poll loop is IN-PROCESS, and that is a correctness requirement
//!
//! The DaemonSet must NOT drive this with `while true; do l3c-hostfacts --once; sleep 0.05; done`. That is
//! a process spawn plus a full re-parse of ~60 containerd OCI specs, 20 times a second, **inside the 100
//! milli-CPU limit we gave the collector to stop it from perturbing the very node whose p99.9 we measure.**
//! If the collector throttles it MISSES SAMPLES; a missed sample is a MISSING BRACKET; the gate then
//! (correctly) refuses the cell — and the cluster run authenticates nothing. *The instrument would have been
//! defeated by the budget we gave it to stop it defeating the subject.*
//!
//! In-process, the immutable work (the `runsc --version` exec, the OCI annotation parse, the cgroup-path
//! search, the identity latch) happens ONCE and the per-tick hot path is a handful of small reads.
//!
//! # Why this is a Rust binary and not a shell script (all four review seats, R2)
//!
//! The producer was bash+jq hand-assembling JSON into a Rust serde struct. **In bash, `absent`, `null`,
//! `""` and `0` are the same thing — the rule `absent ≠ null ≠ 0` is not expressible in the language the
//! producer was written in.** That seam produced a P0 in two consecutive rounds. Now both halves live in
//! one crate and share one type: **schema drift is a compile error**, and `--host-root` makes the producer
//! executable against a synthetic host tree in `just test` — the first time it has ever been testable at
//! all.
//!
//! # APPEND, never overwrite (design D3)
//!
//! The pod's counters accrue from POD CREATION — pause setup, image pull, dynamic linking, the log
//! allocation, and under gVisor the sentry+gofer boot, which exceeds 50 ms of CPU inside a 100 ms period.
//! **Pod creation is not measurement start.** So the collector emits a SERIES, the subject stamps its
//! window (`floor --mark-window`), and the gate differences the two samples that BRACKET it. An
//! overwriting collector destroys the series and every delta silently becomes a pod-LIFETIME absolute
//! again — which turns the naive-cell trap into a rubber stamp, refuses every unthrottled control, and
//! publishes "★ D13 REFUTATION CANDIDATE ★" out of container start-up CPU.
//!
//! # FAIL-CLOSED
//!
//! An unreadable containerd task tree is a HARD error (exit non-zero): the instrument cannot see the node
//! it is measuring, and *a null result from a probe that has never produced a positive is not a fact — it
//! is the probe's silence*, which fails DIRECTIONALLY toward "there are no cells". A per-POD read failure
//! is instead recorded IN that pod's sample as `LookupFailed`, which the gate refuses — one pod's
//! transient must not take the campaign's instrument down with it.

use std::fs::OpenOptions;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::thread;
use std::time::Duration;

use conclave_bench::hostfacts::{Collector, HostFacts};

/// The SLOWEST poll D3 permits: **≥10 Hz.** At 1 Hz the bracketing quantization is ±5 % of a 20 s window,
/// which is material for DEBT-7's coefficient — so an interval slower than this is REFUSED at the CLI
/// rather than silently degrading every bracket in the campaign. (A ratified design parameter that nothing
/// executable asserts is a parameter only one of `the plan says X` / `the code does X` is true of.)
const MAX_INTERVAL_MS: u64 = 100;

/// The default host root — the real host. The DaemonSet mounts the node's `/` at `/host` and passes it.
const DEFAULT_HOST_ROOT: &str = "/";

/// The usage banner, printed on `--help`/`-h` (stdout, exit 0) and beneath a parse error (stderr, exit 1).
const USAGE: &str = "usage: l3c-hostfacts --host-root <dir> --facts-dir <dir> (--once | --interval-ms <ms>)";

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();

    // ★ FIND-2-1 ★ `--help`/`-h` is a fast-path handled BEFORE the (flag, value) loop: the campaign's
    // pre-flight PROBES this binary's existence with `--help`, and a non-zero exit there kills the smoke
    // under `set -e` before any geometry runs — the whole campaign aborts on a healthy binary.
    if args.iter().any(|arg| arg == "--help" || arg == "-h") {
        println!("{USAGE}");
        return ExitCode::SUCCESS;
    }

    let cli = match Cli::parse(&args) {
        Ok(cli) => cli,
        Err(message) => {
            eprintln!("l3c-hostfacts: {message}");
            eprintln!("{USAGE}");
            return ExitCode::FAILURE;
        }
    };

    if let Err(error) = std::fs::create_dir_all(&cli.facts_dir) {
        eprintln!(
            "l3c-hostfacts: the facts directory {} could not be created: {error}",
            cli.facts_dir.display()
        );
        return ExitCode::FAILURE;
    }

    let mut collector = Collector::new(&cli.host_root);
    loop {
        let samples = match collector.poll() {
            Ok(samples) => samples,
            Err(message) => {
                eprintln!("l3c-hostfacts: REFUSE — {message}");
                return ExitCode::FAILURE;
            }
        };
        for sample in &samples {
            if let Err(message) = append_sample(&cli.facts_dir, sample) {
                eprintln!("l3c-hostfacts: REFUSE — {message}");
                return ExitCode::FAILURE;
            }
        }
        match cli.cadence {
            Cadence::Once => return ExitCode::SUCCESS,
            Cadence::Every(interval) => thread::sleep(interval),
        }
    }
}

/// APPEND one sample as a single JSON line to `<facts-dir>/<cell>.jsonl`.
///
/// One line per pod per poll, opened `append`: the series is the evidence, and a collector that
/// TRUNCATED would leave D3's bracketing with nothing to bracket. Each line is flushed as it is written —
/// the cell's pod is deleted moments after its sweep ends, and a buffered sample is a sample that was
/// never taken.
fn append_sample(facts_dir: &Path, sample: &HostFacts) -> Result<(), String> {
    let path = facts_dir.join(format!("{}.jsonl", sample.cell));
    let line = serde_json::to_string(sample).map_err(|e| format!("{}: {e}", path.display()))?;
    let mut file = OpenOptions::new()
        .create(true)
        .append(true)
        .open(&path)
        .map_err(|e| format!("{}: {e}", path.display()))?;
    writeln!(file, "{line}").map_err(|e| format!("{}: {e}", path.display()))?;
    file.flush().map_err(|e| format!("{}: {e}", path.display()))
}

/// How often the collector samples — EXACTLY ONE of the two, and neither is a default.
enum Cadence {
    /// One pass, then exit. What `just test` drives (and what makes the producer testable at all).
    Once,
    /// Poll forever, in-process, every N milliseconds. What the DaemonSet runs.
    Every(Duration),
}

/// Parsed `l3c-hostfacts` command line.
struct Cli {
    /// The root every host path is resolved under — INCLUDING the absolute targets of `/proc/<pid>/exe`
    /// symlinks (the `env::capture(root)` pattern). `/host` in the DaemonSet; a fixture tree in tests.
    host_root: PathBuf,
    /// Where the sample series are appended (`<facts-dir>/<cell>.jsonl`).
    facts_dir: PathBuf,
    /// One pass, or an in-process loop.
    cadence: Cadence,
}

impl Cli {
    /// Parse the command line. `--facts-dir` is REQUIRED (a collector with nowhere to write is a collector
    /// that measures nothing), and so is EXACTLY ONE of `--once` / `--interval-ms`.
    ///
    /// **There is no default cadence.** A defaulted poll rate is a ratified design parameter (D3's ≥10 Hz)
    /// that nothing executable asserts — and D3's bracketing is only as good as the sample series it draws
    /// from. The operator says how often, and an interval slower than 10 Hz is REFUSED here, before any work.
    fn parse(args: &[String]) -> Result<Cli, String> {
        let mut host_root = PathBuf::from(DEFAULT_HOST_ROOT);
        let mut facts_dir = None;
        let mut once = false;
        let mut interval_ms = None;

        let mut index = 0;
        while index < args.len() {
            match args[index].as_str() {
                "--host-root" => {
                    let value = args.get(index + 1).ok_or("--host-root requires a value")?;
                    host_root = PathBuf::from(value);
                    index += 2;
                }
                "--facts-dir" => {
                    let value = args.get(index + 1).ok_or("--facts-dir requires a value")?;
                    facts_dir = Some(PathBuf::from(value));
                    index += 2;
                }
                "--interval-ms" => {
                    let value = args.get(index + 1).ok_or("--interval-ms requires a value")?;
                    interval_ms = Some(
                        value
                            .parse::<u64>()
                            .map_err(|e| format!("--interval-ms must be an integer number of MILLISECONDS: {e}"))?,
                    );
                    index += 2;
                }
                "--once" => {
                    once = true;
                    index += 1;
                }
                other => return Err(format!("unexpected argument: {other}")),
            }
        }

        // FAIL-CLOSED, before any work: "both" is not "pick one for me". A manifest that renders both
        // believes something false about what this binary does, and silently honouring one of them would
        // sample the campaign at a cadence nobody asked for.
        let cadence = match (once, interval_ms) {
            (true, Some(_)) => {
                return Err(
                    "--once and --interval-ms are mutually exclusive: --once takes ONE sample of every pod \
                     and exits, --interval-ms polls forever IN-PROCESS. Passing both means one of them was \
                     not what you thought it was"
                        .to_string(),
                );
            }
            (true, None) => Cadence::Once,
            (false, Some(0)) => {
                return Err("--interval-ms must be at least 1 ms (0 is a busy-spin, not a poll)".to_string());
            }
            (false, Some(ms)) if ms > MAX_INTERVAL_MS => {
                return Err(format!(
                    "--interval-ms {ms} is slower than the {MAX_INTERVAL_MS} ms D3 requires (>=10 Hz). At 1 Hz \
                     the window bracket quantizes to +-5% of a 20 s cell, which is material for DEBT-7's \
                     coefficient — and a bracket drawn from a sample series that is too coarse is a delta \
                     nobody can attribute"
                ));
            }
            (false, Some(ms)) => Cadence::Every(Duration::from_millis(ms)),
            (false, None) => {
                return Err(
                    "one of --once / --interval-ms <ms> is required: the poll cadence is a RATIFIED design \
                     parameter (D3: >=10 Hz), and a defaulted one is a parameter nothing executable asserts"
                        .to_string(),
                );
            }
        };

        Ok(Cli {
            host_root,
            facts_dir: facts_dir.ok_or("--facts-dir <dir> is required")?,
            cadence,
        })
    }
}
