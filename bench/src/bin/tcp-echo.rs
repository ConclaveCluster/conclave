//! `tcp-echo` — the echo peer process of the L3.0 TCP-loopback transport floor (SPEC §12 L3.0).
//!
//! Usage:
//!
//! ```text
//! tcp-echo --connect <addr> [--corrupt]
//! ```
//!
//! It `connect`s back to the driver's listener at `<addr>` (which the [`TcpProbe`] driver bound
//! and passed on the command line), sets `TCP_NODELAY`, and reflects each 8-byte request token
//! back over the connection until the driver closes it (EOF) or the connection breaks. This is
//! a SEPARATE OS process from the driver — the whole point of L3.0's cross-PROCESS anti-phantom
//! (the S0.4 lineage): the only shared state is the TCP connection.
//!
//! `--corrupt` echoes `token + 1` instead of `token` — the anti-phantom test seam
//! ([`TcpProbe::with_corrupt_echo`] spawns it); absent the flag the echo is the IDENTITY that
//! production (`floor --probe tcp`) spawns. The driver identity-verifies the reply and is
//! transform-UNAWARE, so a corrupting echo surfaces as a token mismatch (a lost sample),
//! proving the round-trip genuinely crosses the connection.
//!
//! # Fail-closed CLI (no stub, no silent no-op)
//!
//! `--connect` is REQUIRED: a missing flag, or a valueless `--connect`, is a hard error that
//! exits non-zero WITHOUT connecting (design §7 axis 3). A malformed connect address likewise
//! fails closed. So a driver whose listener never receives a connection fails its bounded
//! accept handshake rather than hanging.
//!
//! # Measurement-only — never across a trust boundary (SPEC §7)
//!
//! This binary connects to whatever `--connect` target it is handed and echoes 8-byte tokens,
//! with no authentication: it is a private measurement peer, spawned ONLY by the local
//! [`TcpProbe`] with the loopback address the driver just bound, on the same host and same
//! user. It MUST NEVER be reachable across a trust boundary or accept a peer/attacker-supplied
//! target. Session/auth/credentials are the L3.1 layer's concern (SPEC §8 D15) — out of scope
//! for this same-host, same-user transport floor and not implied by it.
//!
//! [`TcpProbe`]: conclave_bench::probes::tcp::TcpProbe
//! [`TcpProbe::with_corrupt_echo`]: conclave_bench::probes::tcp::TcpProbe::with_corrupt_echo

use std::net::SocketAddr;
use std::process::ExitCode;

use conclave_bench::probes::tcp::echo_serve;

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();

    let cli = match Cli::parse(&args) {
        Ok(cli) => cli,
        Err(message) => {
            eprintln!("tcp-echo: {message}");
            eprintln!("usage: tcp-echo --connect <addr> [--corrupt]");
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

    // Connect back, set TCP_NODELAY, then reflect each token until the driver closes the
    // connection. A failed connect exits nonzero, so the driver's bounded accept handshake
    // fails closed rather than hanging.
    match echo_serve(cli.connect, transform) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("tcp-echo: failed to connect to {}: {error}", cli.connect);
            ExitCode::FAILURE
        }
    }
}

/// Parsed `tcp-echo` command line.
struct Cli {
    /// The driver's listener address to connect back to (required).
    connect: SocketAddr,
    /// Echo `token + 1` instead of `token` (the anti-phantom test seam).
    corrupt: bool,
}

impl Cli {
    /// Parse `--connect <addr> [--corrupt]`. `--connect` is required; a missing flag, a missing
    /// value, or a malformed socket address is a hard error (no defaults, no stubs).
    fn parse(args: &[String]) -> Result<Cli, String> {
        let mut connect = None;
        let mut corrupt = false;

        let mut index = 0;
        while index < args.len() {
            match args[index].as_str() {
                "--connect" => {
                    let value = args.get(index + 1).ok_or("--connect requires a value")?;
                    let addr = value
                        .parse::<SocketAddr>()
                        .map_err(|e| format!("--connect must be a socket address (host:port): {e}"))?;
                    connect = Some(addr);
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
            connect: connect.ok_or("--connect <addr> is required")?,
            corrupt,
        })
    }
}
