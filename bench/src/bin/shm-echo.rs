//! `shm-echo` — the echo peer process of the S0.4 shared-memory IPC floor (SPEC §10 AC5).
//!
//! Usage:
//!
//! ```text
//! shm-echo --region <path> [--corrupt]
//! ```
//!
//! It maps the driver's `MAP_SHARED` region (created and sized by the [`ShmProbe`] driver),
//! stamps the `ready` handshake cell, and reflects each new request token from `ping` into
//! `pong` until the driver stamps `stop` on teardown. This is a SEPARATE OS process from the
//! driver — the whole point of AC5 (IPC / cross-process) versus AC2 (the in-process,
//! cross-thread ring): the only shared state is the mapped page.
//!
//! `--corrupt` echoes `token + 1` instead of `token` — the anti-phantom test seam
//! ([`ShmProbe::with_corrupt_echo`] spawns it); absent the flag the echo is the IDENTITY that
//! production (`floor --probe shm`) spawns. The driver identity-verifies the reply and is
//! transform-UNAWARE, so a corrupting echo surfaces as a token mismatch (a lost sample),
//! proving the round-trip genuinely crosses the region.
//!
//! # Measurement-only — never across a trust boundary (SPEC §7)
//!
//! This binary maps and WRITES whatever `--region` path it is handed, with no validation of
//! the path or its contents: it is a private measurement peer, spawned ONLY by the local
//! [`ShmProbe`] with a process-unique, owner-only (`O_EXCL`/`0o600`) region the driver just
//! created, on the same host and same user. It MUST NEVER be reachable across a trust
//! boundary or accept a peer/attacker-supplied region path — a caller who could choose the
//! path could make the echo map and stamp an arbitrary owner-writable file. If a future
//! transport slice ever reuses this shared-memory-round-trip SHAPE across SPEC §7's trust
//! boundary (e.g. an untrusted client sharing a region), that is a NEW design point requiring
//! explicit region-path validation plus an authentication/authorization §8 decision — it is
//! out of scope for this same-host, same-user measurement floor and is not implied by it.
//!
//! [`ShmProbe`]: conclave_bench::probes::shm::ShmProbe
//! [`ShmProbe::with_corrupt_echo`]: conclave_bench::probes::shm::ShmProbe::with_corrupt_echo

use std::path::PathBuf;
use std::process::ExitCode;

use conclave_bench::probes::shm::{Region, echo_serve};

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();

    let cli = match Cli::parse(&args) {
        Ok(cli) => cli,
        Err(message) => {
            eprintln!("shm-echo: {message}");
            eprintln!("usage: shm-echo --region <path> [--corrupt]");
            return ExitCode::FAILURE;
        }
    };

    // Map the region the driver created and sized. A failure here (the driver removed it, a
    // bad path) exits nonzero WITHOUT stamping `ready`, so the driver's ready handshake fails
    // closed rather than hanging.
    let region = match Region::open(&cli.region) {
        Ok(region) => region,
        Err(error) => {
            eprintln!("shm-echo: failed to map region {}: {error}", cli.region.display());
            return ExitCode::FAILURE;
        }
    };

    // Identity is production; `--corrupt` is the anti-phantom seam (echoes token + 1). The
    // corruption transform lives ONLY here, in the child — the driver never applies it.
    let transform: fn(u64) -> u64 = if cli.corrupt {
        |token| token.wrapping_add(1)
    } else {
        |token| token
    };

    // Stamps `ready`, then reflects each new `ping` into `pong` until the driver sets `stop`.
    echo_serve(&region, transform);
    ExitCode::SUCCESS
}

/// Parsed `shm-echo` command line.
struct Cli {
    /// Path to the region file the driver created (required).
    region: PathBuf,
    /// Echo `token + 1` instead of `token` (the anti-phantom test seam).
    corrupt: bool,
}

impl Cli {
    /// Parse `--region <path> [--corrupt]`. `--region` is required; a missing flag or value
    /// is a hard error (no defaults, no stubs).
    fn parse(args: &[String]) -> Result<Cli, String> {
        let mut region = None;
        let mut corrupt = false;

        let mut index = 0;
        while index < args.len() {
            match args[index].as_str() {
                "--region" => {
                    let value = args.get(index + 1).cloned().ok_or("--region requires a value")?;
                    region = Some(PathBuf::from(value));
                    index += 2;
                }
                "--corrupt" => {
                    corrupt = true;
                    index += 1;
                }
                other => return Err(format!("unexpected argument: {other}")),
            }
        }

        Ok(Cli {
            region: region.ok_or("--region <path> is required")?,
            corrupt,
        })
    }
}
