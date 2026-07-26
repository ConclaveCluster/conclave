//! `conclave-follower` — the STATEFUL box-B peer of the L4.1 replication campaign (SPEC §12 rung L4,
//! §8 D18/D19/D20/D21; `deploy/l4/L4.1b-RIG-DESIGN.md` §4).
//!
//! Usage:
//!
//! ```text
//! conclave-follower --listen <ip:port> [--count <N>] [--log-capacity <bytes>]
//!                   [--accept-timeout <secs>] [--idle <spin|backoff>]
//! ```
//!
//! `--idle` selects the WAIT REGIME of the per-connection duty loop (D13), and it is a MEASUREMENT
//! variable rather than a tuning knob: it DEFAULTS to `spin`, because the D4 basis
//! `tcp-crossnode-rt`'s peer blocks in `read_exact` and is kernel-woken, so a peer parking on the
//! arrival-blind backoff ladder would add up to 1 ms to a p99.9 of 68–86 µs — invisibly to both D4 axes,
//! since at saturation the ladder never escalates. `backoff` is selectable because whether the follower
//! duty should spin or park under a CFS quota is D13's open question (DEBT-17).
//!
//! `tcp-echo` is stateless and cannot serve the replication leg: box B needs a real
//! [`conclave_core::replication::FollowerNode`] — it must JOIN, splice the leader's log bytes into its
//! own region, apply them to byte-identical state, and ACK a durable frame-boundary position. So this
//! binary binds `--listen`, announces `LISTEN addr=…` + `LISTEN identity …` on stdout BEFORE it blocks,
//! and runs a re-accept loop of EXACTLY `--count` iterations with a **FRESH `FollowerNode` per accepted
//! connection** (see [`follower_listen`] for why both properties are load-bearing).
//!
//! # Fail-closed CLI (no stub, no silent no-op)
//!
//! `--listen` is REQUIRED and the WILDCARD is refused; a missing flag, a missing value, a malformed
//! address, a zero `--count`/`--accept-timeout`, or an out-of-range `--log-capacity` is a hard error
//! that exits non-zero WITHOUT touching a socket. A mis-rendered launcher line must fail LOUDLY here,
//! not after a paid pair has been provisioned.
//!
//! # Measurement-only — never across a trust boundary (SPEC §7)
//!
//! This peer speaks the D20 replication wire with no authentication (inter-node auth is D18's OPEN
//! question, deferred to L9). It is a private measurement peer, reached only from the one box the
//! launcher co-located with it, inside a single-tenant pair destroyed after the run, on a security group
//! scoped to the pair's private IPs. It MUST NEVER be reachable across a trust boundary.
//!
//! [`follower_listen`]: conclave_bench::probes::repl::follower_listen

use std::net::SocketAddr;
use std::process::ExitCode;
use std::time::Duration;

use conclave_bench::probes::repl::{FollowerIdle, follower_listen};
use conclave_core::frame::FRAME_HEADER_LEN;

/// DEFAULT re-accept iterations: ONE connection, then exit. The launcher passes `1 warmup + M measured`.
const DEFAULT_COUNT: u64 = 1;

/// DEFAULT follower region size when `--log-capacity` is absent (a bare invocation / a crossing test).
/// 8 MiB ≈ 349k replicated command frames — the `conclave-node` default, for the same reason: the
/// launcher passes the sweep-sized value from `repl_log_capacity_for_sweep` instead.
const DEFAULT_LOG_CAPACITY_BYTES: usize = 8 * 1024 * 1024;

/// DEFAULT time each accept waits for the next driver before failing CLOSED. Generous enough for the
/// other box's boot + cloud-init before the FIRST connection, short enough that a stuck pair fails
/// visibly (mirrors `tcp-echo --accept-timeout` / `floor --listen-timeout`).
const DEFAULT_ACCEPT_TIMEOUT: Duration = Duration::from_secs(30);

/// How long a CONNECTED leader may send nothing before this peer fails the connection CLOSED.
///
/// A wedged box A, or a half-open connection a middlebox dropped, would otherwise hold the re-accept
/// loop until TCP keepalive noticed — ~2 hours by default, long past the launcher's `wait` and past the
/// cloud-init self-destruct backstop. Generous against any real gap in a sweep — the replication cells
/// have NO committed grid by design (Commit B measures it), so the reference point is the CAMPAIGN's
/// lowest offered rate, ~1000/s ⇒ ~1 ms between samples, against this 120 s bound. It therefore never
/// fires on a slow sweep, only on a genuinely dead peer.
const CONNECTION_IDLE_TIMEOUT: Duration = Duration::from_secs(120);

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();

    let cli = match Cli::parse(&args) {
        Ok(cli) => cli,
        Err(message) => {
            eprintln!("conclave-follower: {message}");
            eprintln!(
                "usage: conclave-follower --listen <ip:port> [--count <N>] [--log-capacity <bytes>] \
                 [--accept-timeout <secs>] [--idle <spin|backoff>]"
            );
            return ExitCode::FAILURE;
        }
    };

    match follower_listen(
        cli.listen,
        cli.count,
        cli.log_capacity,
        cli.accept_timeout,
        CONNECTION_IDLE_TIMEOUT,
        cli.idle,
    ) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("conclave-follower: serving {} failed: {error}", cli.listen);
            ExitCode::FAILURE
        }
    }
}

/// Parsed `conclave-follower` command line.
struct Cli {
    /// The address to bind and announce (required; the WILDCARD is refused by [`follower_listen`]).
    listen: SocketAddr,
    /// How many SEQUENTIAL connections the re-accept loop serves before exiting zero.
    count: u64,
    /// The follower region size, in bytes — the number announced in the capacity preamble and the one
    /// the rig's cross-process oracle compares its sweep requirement against.
    log_capacity: usize,
    /// How long EACH accept waits for its driver before failing closed.
    accept_timeout: Duration,
    /// How the peer's duty loop waits when it has no work (D13) — a MEASUREMENT variable, not a
    /// constant. Defaults to BusySpin: the D4 basis `tcp-crossnode-rt`'s peer blocks in `read_exact` and
    /// is kernel-woken, so a peer parking on the arrival-blind backoff ladder (up to 1 ms) would add that
    /// park to the very percentiles the diff gates. `backoff` is selectable because whether the follower
    /// duty should spin or park under a quota is D13's open question (DEBT-17), and a peer that could not
    /// vary it would leave that hypothesis untestable while appearing covered.
    idle: FollowerIdle,
}

impl Cli {
    /// Parse `--listen <ip:port> [--count <N>] [--log-capacity <bytes>] [--accept-timeout <secs>]
    /// [--idle <spin|backoff>]`.
    ///
    /// FAIL-CLOSED on every value: `--count 0` would serve nothing while exiting zero (a launcher would
    /// publish a pair whose runs were never served), `--accept-timeout 0` never waits, an unknown
    /// `--idle` would otherwise measure the regime nobody asked for (a result manufactured by the
    /// instrument — the `conclave-node --idle` precedent), and a `--log-capacity` outside
    /// `Log::with_capacity`'s documented preconditions would PANIC after the bind rather than refusing
    /// here. Durations are INTEGER SECONDS (the repo's idiom); a
    /// humantime-style `30s` is REFUSED rather than parsed, because D9 does not license a new dependency
    /// for CLI sugar.
    fn parse(args: &[String]) -> Result<Cli, String> {
        let mut listen = None;
        let mut idle = FollowerIdle::Spin;
        let mut count = DEFAULT_COUNT;
        let mut log_capacity = DEFAULT_LOG_CAPACITY_BYTES;
        let mut accept_timeout = DEFAULT_ACCEPT_TIMEOUT;

        let mut index = 0;
        while index < args.len() {
            match args[index].as_str() {
                "--listen" => {
                    let value = args.get(index + 1).ok_or("--listen requires a value")?;
                    listen = Some(
                        value
                            .parse::<SocketAddr>()
                            .map_err(|e| format!("--listen must be a socket address (host:port): {e}"))?,
                    );
                    index += 2;
                }
                "--count" => {
                    let value = args.get(index + 1).ok_or("--count requires a value")?;
                    let parsed = value
                        .parse::<u64>()
                        .map_err(|e| format!("--count must be a positive integer: {e}"))?;
                    if parsed == 0 {
                        return Err(
                            "--count must be at least 1 (a peer that serves zero connections and exits zero \
                             lets a campaign publish runs nobody served)"
                                .to_string(),
                        );
                    }
                    count = parsed;
                    index += 2;
                }
                "--log-capacity" => {
                    let value = args.get(index + 1).ok_or("--log-capacity requires a value")?;
                    log_capacity = value
                        .parse::<usize>()
                        .map_err(|e| format!("--log-capacity must be a non-negative integer: {e}"))?;
                    // Mirror BOTH of `Log::with_capacity`'s documented preconditions here, at parse time,
                    // before any socket work: a value that violates either would otherwise bind, greet the
                    // driver, and PANIC mid-run — which costs a paid cell.
                    if log_capacity < FRAME_HEADER_LEN {
                        return Err(format!(
                            "--log-capacity must be at least {FRAME_HEADER_LEN} bytes (one frame header); got {log_capacity}"
                        ));
                    }
                    if log_capacity > i32::MAX as usize {
                        return Err(format!(
                            "--log-capacity must fit the i32 frame-length word (at most {}); got {log_capacity}",
                            i32::MAX
                        ));
                    }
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
                "--idle" => {
                    let value = args.get(index + 1).ok_or("--idle requires a value")?;
                    idle = match value.as_str() {
                        "spin" => FollowerIdle::Spin,
                        "backoff" => FollowerIdle::Backoff,
                        other => return Err(format!("--idle must be `spin` or `backoff`; got {other:?}")),
                    };
                    index += 2;
                }
                other => return Err(format!("unexpected argument: {other}")),
            }
        }

        Ok(Cli {
            listen: listen.ok_or("--listen <ip:port> is required")?,
            count,
            log_capacity,
            accept_timeout,
            idle,
        })
    }
}
