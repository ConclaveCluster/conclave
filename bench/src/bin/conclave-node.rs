//! `conclave-node` — the node peer PROCESS of the L3.1a session probe (SPEC §12 rung L3.1a, §8 D5).
//!
//! Usage:
//!
//! ```text
//! conclave-node --connect <addr> [--corrupt] [--log-capacity <bytes>] [--idle <spin|backoff>] [--timeout <secs>]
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
//! `--idle` and `--timeout` OVERRIDE those two measurement defaults, and nothing else changes: absent
//! them the node is byte-for-byte the one the committed `session-tcp-rt` baseline was recorded against.
//! They exist because an L3.C cell must be able to vary them — under a CFS quota, whether the duty loop
//! SPINS or PARKS is the entire D13 question, and a node that hard-coded BusySpin would leave that
//! hypothesis untestable *while appearing covered*. Both fail CLOSED on a bad value (see [`Cli::parse`]).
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

use std::fs::File;
use std::io::{self, BufWriter, ErrorKind, Read, Write};
use std::net::{SocketAddr, TcpStream};
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::sync::atomic::AtomicBool;
use std::time::{Duration, Instant};

use conclave_bench::drift::EnvFacts;
use conclave_bench::env;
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
///
/// In the L3.C pod there is NO driver-side child to size (the node runs in its own container and
/// `floor --listen` never spawns it), so a real sweep would exceed this default and WEDGE the
/// non-wrapping log. The pod manifest passes `--log-capacity` explicitly.
const DEFAULT_LOG_CAPACITY_BYTES: usize = 8 * 1024 * 1024;

/// The DEFAULT L3.1b session idle-timeout the node injects for a MEASUREMENT run: 1 day — far longer
/// than any sweep, so the liveness duty never closes a session mid-recording (design §12). The committed
/// `session-tcp-rt` baseline was recorded under this value; `--timeout` overrides it (L3.C M4: a node
/// that cannot vary its timeout cannot observe one at all, so the liveness hypothesis would be silently
/// untestable while appearing covered).
const DEFAULT_SESSION_TIMEOUT: Duration = Duration::from_secs(86_400);

/// DEFAULT root the kernel's environment facts are read under: the real kernel.
const DEFAULT_ENV_ROOT: &str = "/";

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();

    let cli = match Cli::parse(&args) {
        Ok(cli) => cli,
        Err(message) => {
            eprintln!("conclave-node: {message}");
            eprintln!(
                "usage: conclave-node --connect <addr> [--connect-timeout <secs>] [--corrupt] \
                 [--log-capacity <bytes>] [--idle <spin|backoff>] [--timeout <secs>] \
                 [--env-out <path>] [--env-root <dir>]"
            );
            return ExitCode::FAILURE;
        }
    };

    // The PRE reading of THIS container's cgroup — the SUBJECT's, and in a two-container cell the only
    // capture of it that exists (the driver sits in a different, generous cgroup and can only see its own).
    // Taken before the connect so it spans everything the node did.
    let env_pre = env::capture(&cli.env_root);

    // Connect back to the driver's listener, RETRYING a refused connection until `--connect-timeout`.
    //
    // Why the retry exists: the kubelet starts a pod's containers IN SPEC ORDER, and the node container is
    // listed first — so it races the driver's `bind`. A single attempt gets ECONNREFUSED, the node exits 1,
    // `restartPolicy: Never` marks the pod Failed, and every session cell dies at startup. The asymmetry is
    // the tell: `floor --listen` waits 30 s for the node, and the node waited 0 s for the driver.
    //
    // The DEFAULT is a single attempt, so every existing invocation (the probe's spawn path, the crossing
    // tests) is byte-identical: a driver that already bound its listener before spawning us connects on the
    // first try, and a genuinely absent peer still fails closed immediately.
    let stream = match connect_with_retry(cli.connect, cli.connect_timeout) {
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
        // Production: the REAL SessionNode with the known token + identity apply, an injected monotonic
        // SystemClock, and the requested idle strategy + session timeout.
        //
        // The DEFAULTS reproduce the recording regime exactly — BusySpin (a parked node would inflate the
        // round-trip tail) and a 1-day timeout (so the L3.1b liveness duty NEVER fires mid-sweep, while
        // the measured path still EXERCISES the per-cycle liveness overhead). `--idle` / `--timeout`
        // override them for an L3.C cell: under a CFS quota, whether the duty loop SPINS or PARKS is the
        // whole D13 question, and a node that could not vary it would leave the hypothesis untestable
        // while appearing covered.
        //
        // Runs until the connection closes (the driver's shutdown ⇒ ingress EOF ⇒ the duty loop returns,
        // or the liveness duty closes a client that went silent past `--timeout`).
        let log = Log::with_capacity(cli.log_capacity);
        let mut node = SessionNode::new(
            stream,
            log,
            ConstantToken::new(SESSION_TOKEN.to_vec()),
            SystemClock::new(),
        )
        .with_idle(cli.idle)
        .with_timeout(cli.timeout);
        let stop = AtomicBool::new(false);
        node.run(&stop);

        // The SUBJECT's own environment facts (`--env-out`). In a two-container cell this is the ONLY
        // capture of the cgroup that carries the cell's quota: the driver runs in a different container and
        // can read nothing but its own. Without it the mandatory in-pod cross-check would be comparing the
        // INSTRUMENT's cgroup against the SUBJECT's host facts — reporting a divergence on every session
        // cell, which our own documentation would read as a finding about the sandbox. It is not a finding.
        // It is a different container.
        if let Some(path) = &cli.env_out {
            let facts = env::facts(&env_pre, &env::capture(&cli.env_root));
            if let Err(error) = write_env_facts(path, &facts) {
                eprintln!(
                    "conclave-node: failed to write the subject's env facts to {}: {error}",
                    path.display()
                );
                return ExitCode::FAILURE;
            }
        }
        ExitCode::SUCCESS
    }
}

/// Connect to `addr`, retrying a REFUSED connection until `timeout` elapses (`Duration::ZERO` ⇒ exactly
/// one attempt, the historical behaviour).
///
/// Only a REFUSED connection is retried — nobody is listening YET, which is precisely the pod's
/// container-start race. Any other error (a malformed route, a permission failure) is returned at once: a
/// retry loop that swallowed every error would turn a real fault into a slow timeout.
fn connect_with_retry(addr: SocketAddr, timeout: Duration) -> io::Result<TcpStream> {
    /// Backoff between attempts. Short: the driver binds within milliseconds of starting.
    const RETRY_INTERVAL: Duration = Duration::from_millis(100);

    let deadline = Instant::now() + timeout;
    loop {
        match TcpStream::connect(addr) {
            Ok(stream) => return Ok(stream),
            Err(error) if error.kind() == ErrorKind::ConnectionRefused && Instant::now() < deadline => {
                std::thread::sleep(RETRY_INTERVAL);
            }
            Err(error) => return Err(error),
        }
    }
}

/// Write the subject's captured [`EnvFacts`] as JSON — the file `l3c-verify --subject-facts` reads.
fn write_env_facts(path: &Path, facts: &EnvFacts) -> io::Result<()> {
    let file = File::create(path)?;
    let mut writer = BufWriter::new(file);
    serde_json::to_writer_pretty(&mut writer, facts)?;
    writer.write_all(b"\n")?;
    writer.flush()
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
    /// How long to keep retrying a REFUSED connection. Defaults to ZERO — exactly one attempt, so every
    /// existing invocation is byte-identical. The pod passes 30 s, because the kubelet starts containers in
    /// spec order and this container races the driver's `bind`.
    connect_timeout: Duration,
    /// Run the corrupting serve loop instead of the real node (the anti-phantom test seam).
    corrupt: bool,
    /// The child log's capacity in bytes (the driver passes the sweep-sized value; default otherwise).
    log_capacity: usize,
    /// How the duty loop waits when it has no work (D13). Defaults to BusySpin — the regime every
    /// committed `session-tcp-rt` number was recorded under.
    idle: IdleStrategy,
    /// The L3.1b session idle-timeout. Defaults to [`DEFAULT_SESSION_TIMEOUT`] (1 day), so a recording
    /// is never interrupted by an eviction.
    timeout: Duration,
    /// Where to write the SUBJECT's own environment facts. `None` ⇒ no capture is written (every existing
    /// invocation). The two-container cell passes a path on the shared volume: this process is the one in
    /// the cgroup that carries the cell's quota, so this is the only honest in-pod capture of it.
    env_out: Option<PathBuf>,
    /// The root the kernel facts are read under (default `/` — the real kernel). Injectable for the same
    /// reason `floor --env-root` is: so the capture is testable on a box with no cgroup at all.
    env_root: PathBuf,
}

impl Cli {
    /// Parse `--connect <addr> [--corrupt] [--log-capacity <bytes>] [--idle <spin|backoff>]
    /// [--timeout <secs>]`. `--connect` is required; a missing flag, a missing value, or a malformed
    /// socket address / capacity / idle strategy / timeout is a hard error (no defaults on the required
    /// flag, no stubs).
    ///
    /// FAIL-CLOSED on every optional flag's VALUE, and it matters: a cell that asked for `backoff`,
    /// silently got BusySpin, and published a perfectly plausible curve is the "false refutation of D13
    /// manufactured by the instrument" this whole slice exists to prevent. Rejection happens HERE,
    /// before any socket work, so the driver's bounded accept fails closed rather than measuring a node
    /// that is not the one the label claims.
    ///
    /// Durations are INTEGER SECONDS (the repo's `--n` / `--warmup` idiom); a humantime-style `30s` is
    /// REFUSED rather than parsed, because D9 does not license a new dependency for CLI sugar.
    fn parse(args: &[String]) -> Result<Cli, String> {
        let mut connect = None;
        let mut connect_timeout = Duration::ZERO;
        let mut corrupt = false;
        let mut log_capacity = DEFAULT_LOG_CAPACITY_BYTES;
        let mut idle = IdleStrategy::BusySpin;
        let mut timeout = DEFAULT_SESSION_TIMEOUT;
        let mut env_out = None;
        let mut env_root = PathBuf::from(DEFAULT_ENV_ROOT);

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
                "--connect-timeout" => {
                    let value = args.get(index + 1).ok_or("--connect-timeout requires a value")?;
                    let seconds = value.parse::<u64>().map_err(|e| {
                        format!("--connect-timeout must be an integer number of SECONDS (0 = one attempt): {e}")
                    })?;
                    connect_timeout = Duration::from_secs(seconds);
                    index += 2;
                }
                "--env-out" => {
                    let value = args.get(index + 1).ok_or("--env-out requires a value")?;
                    env_out = Some(PathBuf::from(value));
                    index += 2;
                }
                "--env-root" => {
                    let value = args.get(index + 1).ok_or("--env-root requires a value")?;
                    env_root = PathBuf::from(value);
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
                    // `Log::with_capacity` ASSERTS **two** preconditions, so the CLI mirrors BOTH: a log too
                    // small to hold one frame header, and one too large for the i32 frame-length word.
                    // Mirroring only the lower bound leaves the upper one live — and `LOG_CAPACITY` is an
                    // env var expressly meant to be tuned, so `--log-capacity 3000000000` would parse,
                    // CONNECT, and only then panic: verbatim the failure this check exists to prevent.
                    //
                    // Refused HERE, at parse time, before any socket work: in the pod the manifest COMPUTES
                    // this value, and a mis-rendered one must fail loudly rather than let the node greet the
                    // driver and die mid-run — which costs an EKS cell.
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
                "--idle" => {
                    let value = args.get(index + 1).ok_or("--idle requires a value")?;
                    idle = match value.as_str() {
                        "spin" => IdleStrategy::BusySpin,
                        "backoff" => IdleStrategy::backoff(),
                        other => {
                            return Err(format!("--idle must be `spin` or `backoff`; got {other:?}"));
                        }
                    };
                    index += 2;
                }
                "--timeout" => {
                    let value = args.get(index + 1).ok_or("--timeout requires a value")?;
                    let seconds = value
                        .parse::<u64>()
                        .map_err(|e| format!("--timeout must be an integer number of SECONDS: {e}"))?;
                    if seconds == 0 {
                        // A zero-second session timeout evicts every client instantly: the node would be
                        // unusable, and a cell run with it would measure eviction, not latency.
                        return Err("--timeout must be at least 1 second (0 evicts every client instantly)".to_string());
                    }
                    timeout = Duration::from_secs(seconds);
                    index += 2;
                }
                other => return Err(format!("unexpected argument: {other}")),
            }
        }

        Ok(Cli {
            connect: connect.ok_or("--connect <addr> is required")?,
            connect_timeout,
            corrupt,
            log_capacity,
            idle,
            timeout,
            env_out,
            env_root,
        })
    }
}
