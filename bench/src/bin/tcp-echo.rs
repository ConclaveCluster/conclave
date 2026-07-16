//! `tcp-echo` — the echo peer process of the L3.0 TCP-loopback transport floor (SPEC §12 L3.0), and of
//! the L3.C two-pod `tcp-pod2pod-rt` floor (design D7/D8).
//!
//! Usage:
//!
//! ```text
//! tcp-echo --connect <addr> [--corrupt]          # loopback: the driver spawned us; connect back
//! tcp-echo --listen  <addr> [--corrupt] [--accept-timeout <secs>]   # two-pod: bind, and await a driver
//! ```
//!
//! In `--connect` mode it connects back to the driver's listener at `<addr>` (which the [`TcpProbe`]
//! driver bound and passed on the command line), sets `TCP_NODELAY`, and reflects each 8-byte request
//! token back over the connection until the driver closes it (EOF) or the connection breaks. This is a
//! SEPARATE OS process from the driver — the whole point of L3.0's cross-PROCESS anti-phantom (the S0.4
//! lineage): the only shared state is the TCP connection.
//!
//! `--listen` INVERTS the rendezvous for the two-pod geometry: this peer binds its OWN POD IP, announces
//! `LISTEN addr=…` on stdout, and awaits the driver (`floor --probe tcp --peer <addr>`). A driver in pod A
//! cannot spawn a process in pod B, so somebody has to bind — and it must be THIS side, because
//! `--connect` **refuses a non-loopback target** and that refusal is a live behavioural guard we are not
//! weakening (SPEC §7). The measured path is identical either way; only the direction of the initial SYN
//! moves, and that is not on the measured hot path.
//!
//! For the L4.0 cross-node floor (design D18/D19) `--listen` ALSO reads its own EC2 venue identity
//! (instance-id + AZ) from IMDS, announces it on a `LISTEN identity …` stdout line, and sends it to the
//! driver over the connection as a one-line preamble BEFORE the token loop — the RC8 seam by which the driver
//! authenticates the venue physically (`venue_metric`) instead of trusting an operator-set label. All off the
//! measured path (once, at setup), so the round-trip the floor times is byte-identical to `tcp-loopback-rt`.
//!
//! `--corrupt` echoes `token + 1` instead of `token` — the anti-phantom test seam
//! ([`TcpProbe::with_corrupt_echo`] spawns it); absent the flag the echo is the IDENTITY that
//! production (`floor --probe tcp`) spawns. The driver identity-verifies the reply and is
//! transform-UNAWARE, so a corrupting echo surfaces as a token mismatch (a lost sample),
//! proving the round-trip genuinely crosses the connection.
//!
//! # Fail-closed CLI (no stub, no silent no-op)
//!
//! EXACTLY ONE of `--connect` / `--listen` is required: neither, both, a valueless flag, or a malformed
//! socket address is a hard error that exits non-zero WITHOUT touching a socket (design §7 axis 3). So a
//! driver whose listener never receives a connection fails its bounded accept handshake rather than
//! hanging, and a mis-rendered pod manifest fails LOUDLY instead of measuring nothing.
//!
//! # Measurement-only — never across a trust boundary (SPEC §7)
//!
//! This binary echoes 8-byte tokens with no authentication: it is a private measurement peer, on the same
//! host and (in `--connect` mode) spawned by the local [`TcpProbe`] with the loopback address the driver
//! just bound. It MUST NEVER be reachable across a trust boundary, and it still **connects nowhere but
//! loopback** — `--listen` only lets it be *reached*, from the one pod the scheduler co-located with it,
//! inside a single-tenant cluster destroyed after the run. Session/auth/credentials are the L3.1 layer's
//! concern (SPEC §8 D15) — out of scope for this transport floor and not implied by it.
//!
//! [`TcpProbe`]: conclave_bench::probes::tcp::TcpProbe
//! [`TcpProbe::with_corrupt_echo`]: conclave_bench::probes::tcp::TcpProbe::with_corrupt_echo

use std::net::SocketAddr;
use std::process::ExitCode;
use std::time::Duration;

use conclave_bench::probes::tcp::{echo_listen, echo_serve};

/// DEFAULT time `--listen` waits for the driver to connect before failing CLOSED. Generous enough for the
/// other pod's image pull, short enough that a stuck pod fails visibly (mirrors `floor --listen-timeout`).
const ACCEPT_TIMEOUT: Duration = Duration::from_secs(30);

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();

    let cli = match Cli::parse(&args) {
        Ok(cli) => cli,
        Err(message) => {
            eprintln!("tcp-echo: {message}");
            eprintln!("usage: tcp-echo (--connect <addr> | --listen <addr>) [--corrupt] [--accept-timeout <secs>]");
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

    // Rendezvous, set TCP_NODELAY, then reflect each token until the driver goes away. Either direction
    // fails CLOSED (non-zero exit) so the driver's bounded wait fails closed rather than hanging.
    let served = match cli.rendezvous {
        Rendezvous::Connect(addr) => echo_serve(addr, transform),
        Rendezvous::Listen(addr) => echo_listen(addr, transform, cli.accept_timeout),
    };
    match served {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("tcp-echo: {} failed: {error}", cli.rendezvous.describe());
            ExitCode::FAILURE
        }
    }
}

/// How this echo meets its driver — EXACTLY ONE of the two, chosen at the CLI.
enum Rendezvous {
    /// Connect back to the driver's listener (the loopback floor; the driver spawned us).
    Connect(SocketAddr),
    /// Bind and await the driver (the two-pod floor; nobody can spawn across a pod boundary).
    Listen(SocketAddr),
}

impl Rendezvous {
    /// The failing operation, named for the error message.
    fn describe(&self) -> String {
        match self {
            Rendezvous::Connect(addr) => format!("connecting to {addr}"),
            Rendezvous::Listen(addr) => format!("listening on {addr}"),
        }
    }
}

/// Parsed `tcp-echo` command line.
struct Cli {
    /// How to meet the driver (required, and exactly one way).
    rendezvous: Rendezvous,
    /// Echo `token + 1` instead of `token` (the anti-phantom test seam).
    corrupt: bool,
    /// How long `--listen` awaits the driver before failing closed.
    accept_timeout: Duration,
}

impl Cli {
    /// Parse `(--connect <addr> | --listen <addr>) [--corrupt] [--accept-timeout <secs>]`.
    ///
    /// EXACTLY ONE rendezvous is required: a missing flag, BOTH flags, a missing value, or a malformed
    /// socket address is a hard error (no defaults, no stubs). "Both" is refused rather than
    /// last-one-wins, because a manifest that renders both is a manifest whose author believed something
    /// false, and silently picking one would measure the geometry they did not ask for.
    fn parse(args: &[String]) -> Result<Cli, String> {
        let mut connect = None;
        let mut listen = None;
        let mut corrupt = false;
        let mut accept_timeout = ACCEPT_TIMEOUT;

        let mut index = 0;
        while index < args.len() {
            match args[index].as_str() {
                "--connect" => {
                    let value = args.get(index + 1).ok_or("--connect requires a value")?;
                    connect = Some(
                        value
                            .parse::<SocketAddr>()
                            .map_err(|e| format!("--connect must be a socket address (host:port): {e}"))?,
                    );
                    index += 2;
                }
                "--listen" => {
                    let value = args.get(index + 1).ok_or("--listen requires a value")?;
                    listen = Some(
                        value
                            .parse::<SocketAddr>()
                            .map_err(|e| format!("--listen must be a socket address (host:port): {e}"))?,
                    );
                    index += 2;
                }
                "--accept-timeout" => {
                    let value = args.get(index + 1).ok_or("--accept-timeout requires a value")?;
                    let seconds = value
                        .parse::<u64>()
                        .map_err(|e| format!("--accept-timeout must be an integer number of SECONDS: {e}"))?;
                    if seconds == 0 {
                        return Err("--accept-timeout must be at least 1 second (0 never waits)".to_string());
                    }
                    accept_timeout = Duration::from_secs(seconds);
                    index += 2;
                }
                "--corrupt" => {
                    corrupt = true;
                    index += 1;
                }
                other => return Err(format!("unexpected argument: {other}")),
            }
        }

        let rendezvous = match (connect, listen) {
            (Some(addr), None) => Rendezvous::Connect(addr),
            (None, Some(addr)) => Rendezvous::Listen(addr),
            (Some(_), Some(_)) => {
                return Err(
                    "--connect and --listen are mutually exclusive: an echo either connects back to the \
                     driver it was spawned by (the loopback floor) or binds and awaits a driver in another \
                     pod (the two-pod floor). It cannot do both, and choosing one for you would measure a \
                     geometry nobody asked for"
                        .to_string(),
                );
            }
            (None, None) => return Err("one of --connect <addr> / --listen <addr> is required".to_string()),
        };
        Ok(Cli {
            rendezvous,
            corrupt,
            accept_timeout,
        })
    }
}
