//! `conclave-node` — the node peer PROCESS of the L3.1a session probe (SPEC §12 rung L3.1a, §8 D5).
//!
//! Usage:
//!
//! ```text
//! conclave-node --connect <addr> [--corrupt] [--log-capacity <bytes>]
//! ```
//!
//! It `connect`s back to the driver's listener at `<addr>` (which the [`SessionTcpProbe`] driver bound
//! and passed on the command line), sets `TCP_NODELAY`, and serves the L3.1a session protocol over the
//! connection until the driver closes it (EOF) or the connection breaks. This is a SEPARATE OS process
//! from the driver — the whole point of L3.1a's cross-PROCESS anti-phantom (the S0.4 / L3.0 lineage):
//! the only shared state is the TCP connection.
//!
//! # Identity (production) vs `--corrupt` (the anti-phantom test seam)
//!
//! Absent `--corrupt`, the child is the CURRENT L3.1a/L3.1b production entry point: it constructs the
//! REAL [`conclave_core::session_node::SessionNode`] over the stream (the known [`SESSION_TOKEN`] injected
//! as the D15 [`ConstantToken`], a monotonic [`SystemClock`] for the L3.1b liveness duty, BusySpin idle —
//! a parked node would inflate the round-trip tail — and a LARGE measurement timeout so liveness never
//! fires mid-sweep) and runs its duty loop until the connection closes. `--log-capacity` sizes the child's
//! non-wrapping log to the whole sweep workload (the driver passes it; default otherwise).
//!
//! `--corrupt` instead runs a SEPARATE, bench-local corrupting session-serve loop
//! ([`corrupting_session_serve`]) that authenticates + handshakes normally but responds with the
//! PERTURBED applied value — the mandatory-negative anti-phantom seam (echoing `log_apply`'s
//! `with_apply_transform`: the corruption lives in a bench loop, NOT as a field on the production
//! `SessionNode`). The driver verifies each response against a transform-UNAWARE running count, so a
//! corrupting node surfaces as a lost sample — proof the round-trip genuinely crosses append + apply.
//!
//! # Fail-closed CLI (no stub, no silent no-op)
//!
//! `--connect` is REQUIRED: a missing flag, a valueless `--connect`, or a malformed connect address is a
//! hard error that exits non-zero WITHOUT connecting. So a driver whose listener never receives a
//! connection fails its bounded accept handshake rather than hanging.
//!
//! # Measurement-only — never across a trust boundary (SPEC §7)
//!
//! This binary connects to whatever `--connect` target it is handed, spawned ONLY by the local
//! [`SessionTcpProbe`] with the loopback address the driver just bound, on the same host and same user.
//! It MUST NEVER be reachable across a trust boundary. The auth SEAM it exercises IS the product's D15
//! auth (a real closed token compare) — but the measurement VENUE is same-host loopback.
//!
//! [`SessionTcpProbe`]: conclave_bench::probes::session_tcp::SessionTcpProbe
//! [`SESSION_TOKEN`]: conclave_bench::probes::session_tcp::SESSION_TOKEN

use std::io::{self, ErrorKind, Read, Write};
use std::net::{SocketAddr, TcpStream};
use std::process::ExitCode;
use std::sync::atomic::AtomicBool;
use std::time::Duration;

use conclave_bench::probes::session_tcp::SESSION_TOKEN;
use conclave_core::clock::SystemClock;
use conclave_core::command::{Command, State};
use conclave_core::frame::FRAME_HEADER_LEN;
use conclave_core::idle::IdleStrategy;
use conclave_core::log::Log;
use conclave_core::session::{
    AuthOutcome, Authenticator, ConstantToken, MAX_WIRE_FRAME, REASON_OPEN, REASON_REJECTED,
    SESSION_COMMAND_PAYLOAD_LEN, TYP_SESSION_COMMAND, TYP_SESSION_CONNECT, encode_event, encode_response,
};
use conclave_core::session_node::SessionNode;

/// Default child-log capacity when `--log-capacity` is absent (the crossing tests / a bare invocation).
/// 8 MiB (≈ 349k round-trips) — the driver's `floor` path passes the workload-sized value instead.
const DEFAULT_LOG_CAPACITY_BYTES: usize = 8 * 1024 * 1024;

/// The L3.1b session idle-timeout the production node injects for a MEASUREMENT run: 1 day — far longer
/// than any sweep, so the liveness duty never closes a session mid-recording (design §12). The timeout is
/// a product feature exercised behaviorally in the `conclave-core` tests, not a measurement variable.
const MEASUREMENT_SESSION_TIMEOUT: Duration = Duration::from_secs(86_400);

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();

    let cli = match Cli::parse(&args) {
        Ok(cli) => cli,
        Err(message) => {
            eprintln!("conclave-node: {message}");
            eprintln!("usage: conclave-node --connect <addr> [--corrupt] [--log-capacity <bytes>]");
            return ExitCode::FAILURE;
        }
    };

    // Connect back to the driver's listener; a failed connect exits non-zero so the driver's bounded
    // accept handshake fails closed rather than hanging.
    let stream = match TcpStream::connect(cli.connect) {
        Ok(stream) => stream,
        Err(error) => {
            eprintln!("conclave-node: failed to connect to {}: {error}", cli.connect);
            return ExitCode::FAILURE;
        }
    };
    if let Err(error) = stream.set_nodelay(true) {
        eprintln!("conclave-node: set_nodelay failed: {error}");
        return ExitCode::FAILURE;
    }

    if cli.corrupt {
        // The anti-phantom test seam: a bench-local corrupting serve loop (NOT the production node).
        match corrupting_session_serve(stream) {
            Ok(()) => ExitCode::SUCCESS,
            Err(error) => {
                eprintln!("conclave-node --corrupt: serve loop error: {error}");
                ExitCode::FAILURE
            }
        }
    } else {
        // Production: the REAL SessionNode with the known token + identity apply, BusySpin idle, an
        // injected monotonic SystemClock, and a LARGE measurement timeout so the L3.1b liveness duty
        // NEVER fires during a recording (the measured path still EXERCISES the per-cycle liveness
        // overhead — proving it sub-noise vs the reused session-tcp-rt baseline — but never closes
        // mid-sweep; the timeout is a product feature tested behaviorally, not a measurement variable).
        // Runs until the connection closes (the driver's shutdown ⇒ ingress EOF ⇒ the duty loop returns).
        let log = Log::with_capacity(cli.log_capacity);
        let mut node = SessionNode::new(
            stream,
            log,
            ConstantToken::new(SESSION_TOKEN.to_vec()),
            SystemClock::new(),
        )
        .with_idle(IdleStrategy::BusySpin)
        .with_timeout(MEASUREMENT_SESSION_TIMEOUT);
        let stop = AtomicBool::new(false);
        node.run(&stop);
        ExitCode::SUCCESS
    }
}

/// The bench-local CORRUPTING session-serve loop (the anti-phantom mandatory negative, `--corrupt`): a
/// simple BLOCKING request-response server that authenticates the D15 token and handshakes normally,
/// but responds to each command with the PERTURBED applied value (`+1`) so the driver's transform-
/// UNAWARE verification detects a lost sample. Bench-local test infrastructure — the production path
/// runs the real [`SessionNode`] instead, so no corruption field pollutes the composition root.
///
/// Reuses the core's public codec/APIs ([`encode_event`]/[`encode_response`], [`ConstantToken`],
/// [`Command::decode`], [`State::apply`]) so the wire stays consistent with the production node. The
/// per-frame `Vec` allocation here is off the measured path (the corrupt node is never tail-measured).
fn corrupting_session_serve(mut stream: TcpStream) -> io::Result<()> {
    let authenticator = ConstantToken::new(SESSION_TOKEN.to_vec());

    // Handshake: the first frame MUST be SESSION_CONNECT with the correct token.
    let Some((typ, credentials)) = read_frame(&mut stream)? else {
        return Ok(()); // EOF before a handshake — the driver is gone
    };
    if typ != TYP_SESSION_CONNECT {
        return Ok(()); // non-CONNECT first frame ⇒ close, no reply (fail-closed)
    }
    match authenticator.authenticate(&credentials) {
        AuthOutcome::Authenticated => stream.write_all(&encode_event(1, REASON_OPEN))?,
        AuthOutcome::Rejected => {
            stream.write_all(&encode_event(0, REASON_REJECTED))?;
            return Ok(());
        }
    }

    let session_id = 1u64;
    let mut state = State::default();
    let mut last_seq = 0u64;
    loop {
        let Some((typ, payload)) = read_frame(&mut stream)? else {
            return Ok(()); // EOF ⇒ exit cleanly
        };
        if typ != TYP_SESSION_COMMAND || payload.len() != SESSION_COMMAND_PAYLOAD_LEN {
            return Ok(()); // fail-closed close on any non-command / mis-sized command
        }
        let sid = u64::from_le_bytes(payload[0..8].try_into().unwrap());
        let seq = u64::from_le_bytes(payload[8..16].try_into().unwrap());
        if sid != session_id || seq <= last_seq {
            return Ok(()); // fail-closed close on a wrong session id or a non-monotonic seq
        }
        last_seq = seq;
        let Ok(command) = Command::decode(&payload[16..32]) else {
            return Ok(()); // fail-closed close on an undecodable command
        };
        // Apply, then respond with the CORRUPTED post-apply value (the anti-phantom perturbation).
        let corrupted = state.apply(command).wrapping_add(1);
        stream.write_all(&encode_response(seq, corrupted))?;
    }
}

/// Blocking read of one wire frame from `stream`: the 8-byte header, then the declared payload. Returns
/// `Ok(None)` on EOF / a connection reset (the driver closed) or a fail-closed bad/oversized `len` (the
/// max-frame bound), else `Ok(Some((typ, payload)))`. Bench-local (the corrupt serve loop's reader).
fn read_frame(stream: &mut TcpStream) -> io::Result<Option<(u8, Vec<u8>)>> {
    let mut header = [0u8; FRAME_HEADER_LEN];
    if let Err(error) = stream.read_exact(&mut header) {
        return match error.kind() {
            ErrorKind::UnexpectedEof | ErrorKind::ConnectionReset | ErrorKind::ConnectionAborted => Ok(None),
            _ => Err(error),
        };
    }
    let len = i32::from_le_bytes([header[0], header[1], header[2], header[3]]);
    if len < FRAME_HEADER_LEN as i32 || len as usize > MAX_WIRE_FRAME {
        return Ok(None); // fail-closed on a below-header / oversized declared length (max-frame bound)
    }
    let payload_len = len as usize - FRAME_HEADER_LEN;
    let mut payload = vec![0u8; payload_len];
    stream.read_exact(&mut payload)?;
    Ok(Some((header[5], payload)))
}

/// Parsed `conclave-node` command line.
struct Cli {
    /// The driver's listener address to connect back to (required).
    connect: SocketAddr,
    /// Run the corrupting serve loop instead of the real node (the anti-phantom test seam).
    corrupt: bool,
    /// The child log's capacity in bytes (the driver passes the sweep-sized value; default otherwise).
    log_capacity: usize,
}

impl Cli {
    /// Parse `--connect <addr> [--corrupt] [--log-capacity <bytes>]`. `--connect` is required; a missing
    /// flag, a missing value, or a malformed socket address / capacity is a hard error (no defaults on
    /// the required flag, no stubs).
    fn parse(args: &[String]) -> Result<Cli, String> {
        let mut connect = None;
        let mut corrupt = false;
        let mut log_capacity = DEFAULT_LOG_CAPACITY_BYTES;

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
                "--log-capacity" => {
                    let value = args.get(index + 1).ok_or("--log-capacity requires a value")?;
                    log_capacity = value
                        .parse::<usize>()
                        .map_err(|e| format!("--log-capacity must be a non-negative integer: {e}"))?;
                    index += 2;
                }
                other => return Err(format!("unexpected argument: {other}")),
            }
        }

        Ok(Cli {
            connect: connect.ok_or("--connect <addr> is required")?,
            corrupt,
            log_capacity,
        })
    }
}
