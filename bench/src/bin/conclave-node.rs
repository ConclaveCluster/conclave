//! `conclave-node` — the node peer PROCESS of the L3.1a session probe (SPEC §12 rung L3.1a, §8 D5).
//!
//! Usage:
//!
//! ```text
//! conclave-node --connect <addr> [--connect-timeout <secs>] [--corrupt] [--follower-peer <ip:port>]
//!               [--log-capacity <bytes>] [--idle <spin|backoff>] [--timeout <secs>]
//!               [--env-out <path>] [--env-root <dir>]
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
use conclave_bench::probes::repl::{
    FOLLOWER_JOIN_TIMEOUT, dial_follower_peer, join_follower_link, render_peer_identity_line,
};
use conclave_bench::probes::session_tcp::SESSION_TOKEN;
use conclave_core::clock::SystemClock;
use conclave_core::command::{Command, State};
use conclave_core::frame::FRAME_HEADER_LEN;
use conclave_core::idle::IdleStrategy;
use conclave_core::log::Log;
use conclave_core::repl_node::LeaderNode;
use conclave_core::replication::FollowerLink;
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
                 [--follower-peer <ip:port>] [--log-capacity <bytes>] [--idle <spin|backoff>] \
                 [--timeout <secs>] [--env-out <path>] [--env-root <dir>]"
            );
            return ExitCode::FAILURE;
        }
    };

    // The PRE reading of THIS container's cgroup — the SUBJECT's, and in a two-container cell the only
    // capture of it that exists (the driver sits in a different, generous cgroup and can only see its own).
    // Taken before the connect so it spans everything the node did.
    let env_pre = env::capture(&cli.env_root);

    // ── L4.1b CELL 2 (design §4): the FOLLOWER LINK COMES FIRST, and that ORDERING is the whole point.
    //
    // "I passed `--follower-peer`" is a fact about the INVOCATION, not about whether replication
    // streamed. The failure is directional in RC8's signature: the link dies at t=0, D17 CORRECTLY keeps
    // the client CONNECTION alive, and the cell publishes a plausible `session-tcp-repl-rt` curve that
    // measured something other than the hypothesis — a null shaped exactly like it. So this child dials
    // box B, consumes its authenticated preamble, and pumps ONLY the follower link (never client ingress)
    // until the `REPL_JOIN` handshake is in — BEFORE it connects back to its driver.
    //
    // It is a BENCH-CHILD MEASUREMENT SEAM, and it constrains the INSTRUMENT, not the product: the
    // `LeaderNode` PRODUCT never CLOSES its client for a follower's death (D17 — it bends, it does not
    // break; asserted by the behavioural suite). What L5.0 changed is the COMMIT rule — a 2-member
    // cluster whose follower is gone has no majority, so it keeps ACCEPTING and APPENDING its client's
    // commands, bounded at the in-flight ceiling, and stops ANSWERING them until a majority returns.
    // Commit is no longer leader-local, so a dead link at t=0 would now measure a STALLED leader rather
    // than an unreplicated one: a different wrong curve, refused here for the same reason.
    let leader = match cli.follower_peer {
        Some(peer) => match dial_and_join(peer, &cli) {
            Ok(leader) => Some(leader),
            Err(message) => {
                eprintln!("conclave-node: {message}");
                return ExitCode::FAILURE;
            }
        },
        None => None,
    };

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

    if let Some(leader) = leader {
        // CELL 2: the composed L4 `LeaderNode` — the SAME client path, plus the two replication duties.
        return serve_leader(stream, leader, cli);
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

/// How long the cell-2 child pumps the replication duties AT EXIT, after its client has gone, to collect
/// the acks still in flight for the frames it streamed last.
///
/// Without it the exit report would print `follower_durable` as it happened to stand the instant the
/// client hung up — a number that says more about the follower's idle strategy (a Backoff peer can be
/// parked up to a millisecond) than about whether replication worked. Bounded, and it exits IMMEDIATELY
/// once the follower has acked everything appended or the link is closed, so a healthy run pays
/// microseconds and a dead-link run pays nothing.
const FOLLOWER_DRAIN_TIMEOUT: Duration = Duration::from_secs(5);

/// The connected, JOINED follower link a cell-2 child holds before it connects back to its driver, plus
/// the log it validated the JOIN against and the venue metric it derived.
struct JoinedFollower {
    /// The leader-side replication duty, already past its `REPL_JOIN` handshake.
    link: FollowerLink,
    /// The leader's log — the JOIN was validated against it, so the `LeaderNode` must be built with it.
    log: Log,
    /// The cell-2 metric DERIVED from both ends' authenticated identity (design §F4), never a flag.
    metric: &'static str,
    /// The log region box B ANNOUNCED — published in the exit report so the cross-process capacity
    /// oracle's peer-side number is OBSERVABLE to the launcher rather than implied by the child's silence.
    announced_capacity: usize,
}

/// Dial the `--follower-peer`, consume its bench-layer preamble, and pump ONLY the follower link until
/// its `REPL_JOIN` handshake has been received and validated — all BEFORE this child connects back to
/// its driver (design §4, the cell-2 measurement rendezvous).
fn dial_and_join(peer: SocketAddr, cli: &Cli) -> Result<JoinedFollower, String> {
    let dialled = dial_follower_peer(peer, cli.log_capacity, cli.connect_timeout)
        .map_err(|error| format!("failed to dial the follower peer {peer}: {error}"))?;
    let mut link = dialled.link;
    let log = Log::with_capacity(cli.log_capacity);
    join_follower_link(&mut link, &log, FOLLOWER_JOIN_TIMEOUT)
        .map_err(|error| format!("the follower peer {peer} never joined: {error}"))?;
    // Announce box B's AUTHENTICATED identity to the driver NOW — before the connect-back, so the driver
    // holds the fact before it opens the measured window and can DERIVE the artifact's metric itself
    // (see `render_peer_identity_line`). Only the child ever talks to box B, and the artifact's label
    // must follow the physical path.
    println!("{}", render_peer_identity_line(&dialled.identity));
    Ok(JoinedFollower {
        link,
        log,
        metric: dialled.metric,
        announced_capacity: dialled.announced_capacity,
    })
}

/// Serve the CELL-2 leader: compose the real [`LeaderNode`] over the client `stream` and the already
/// JOINED follower link, run its duty cycle until the client goes away, collect the in-flight acks, and
/// print the exit report.
///
/// The report is the ONLY thing standing between a paid cell and a plausible curve that measured a plain
/// `SessionNode`, so it is ENTANGLED with the run rather than printed: `append` is the leader's real
/// append cursor (the client's own command stream), `follower_durable` is unreachable without a real
/// JOIN, real streamed log bytes, a real follower apply and a real decoded `REPL_ACK`, and `link_closed`
/// distinguishes a replicated cell from one whose link vanished. The child EXITS NON-ZERO if the link
/// closed mid-sweep or the durable frontier never advanced — so the launcher refuses the cell rather
/// than archiving an unreplicated run under the replication label.
fn serve_leader(stream: TcpStream, leader: JoinedFollower, cli: Cli) -> ExitCode {
    let JoinedFollower {
        link,
        log,
        metric,
        announced_capacity,
    } = leader;
    let mut node = LeaderNode::with_link(
        stream,
        link,
        log,
        ConstantToken::new(SESSION_TOKEN.to_vec()),
        SystemClock::new(),
    )
    .with_idle(cli.idle)
    .with_timeout(cli.timeout);
    let stop = AtomicBool::new(false);
    node.run(&stop);

    // Collect the acks still in flight for the last streamed frames (see FOLLOWER_DRAIN_TIMEOUT). The
    // client is gone, so this touches only the replication duties.
    let drain_deadline = Instant::now() + FOLLOWER_DRAIN_TIMEOUT;
    while node.follower_durable() < node.append_position() && !node.follower_link_closed() {
        if Instant::now() >= drain_deadline {
            break;
        }
        node.follower_cycle();
    }

    let durable = node.follower_durable();
    let append = node.append_position();
    let link_closed = node.follower_link_closed();
    // ★ `drained` is the STRONG predicate, and it is DISCLOSED — this child does NOT gate on it. ★
    // `durable > 0`, which it DOES gate on, would pass a run that acked ONE frame of two hundred
    // thousand; `durable == append` is what "the follower kept up" actually means. But gating on
    // equality here would DELETE A REFUTATION (rule 6): a legitimate beyond-ceiling D17 bend cell may
    // still be draining when the deadline fires, and that residual is exactly the result the campaign
    // exists to observe.
    //
    // An earlier draft carried a third check — refuse a shortfall the deadline does NOT explain — and it
    // was STRUCTURALLY UNREACHABLE: the loop above has exactly three exits (durable >= append ⇒ drained;
    // link closed ⇒ refused two branches below; the deadline ⇒ explained), and nothing mutates state
    // between the last condition evaluation and these re-reads. A branch that cannot fire while carrying
    // a rationale is worse than no branch (rule 1: a false rationale means the team then trusts a number
    // nothing is guarding), so it is DELETED rather than left as reassurance.
    //
    // So the honest statement of cell 2's gate is: **`link_closed == false && durable > 0`, plus a
    // DISCLOSED `drained=`.** The compensating control for a `drained=false` run lives where it can
    // actually act — the LAUNCHER refuses to archive one silently (`measure-cloud-pair.sh`), which keeps
    // rule 6 intact (nothing is gated on the hypothesis) while making the shortfall impossible to miss.
    let drained = durable >= append;
    println!(
        "REPL follower_durable={durable} append={append} drained={drained} link_closed={link_closed} \
         follower_capacity={announced_capacity} venue={metric}"
    );

    if link_closed {
        eprintln!(
            "conclave-node: the follower link CLOSED mid-run — the leader kept ACCEPTING its client's \
             commands (D17: it bends, it does not break) but stopped ANSWERING them, because a 2-member \
             cluster that lost its follower has no majority (L5). Either way the `{metric}` label would be \
             false, so this cell is REFUSED"
        );
        return ExitCode::FAILURE;
    }
    if durable == 0 {
        eprintln!(
            "conclave-node: the follower NEVER acked a byte — this run measured a client edge with no \
             replication behind it, which is exactly the null shaped like the `{metric}` hypothesis"
        );
        return ExitCode::FAILURE;
    }
    if !drained {
        // DISCLOSED, never gated (rule 6): this is the shape a beyond-ceiling D17 bend takes.
        eprintln!(
            "conclave-node: the follower was still {} bytes behind when the {FOLLOWER_DRAIN_TIMEOUT:?} \
             drain deadline expired — DISCLOSED (`drained=false`), not refused: a lagging follower that \
             is still making progress is the D17 BEND this campaign exists to characterize",
            append - durable
        );
    }
    ExitCode::SUCCESS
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
    /// The L4.1b CELL-2 follower peer to replicate TO. `None` ⇒ this child is byte-for-byte today's
    /// `SessionNode` path — which is what keeps the committed `session-tcp-rt` baseline meaning what it
    /// meant. With it, the child composes the L4 `LeaderNode` instead (design §F2: a separate leader
    /// binary is rejected — it would duplicate the whole fail-closed CLI and the `resolve_node_binary`
    /// seam for zero gain; Aeron likewise ships ONE node binary whose role is configuration).
    follower_peer: Option<SocketAddr>,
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
    /// Parse `--connect <addr> [--connect-timeout <secs>] [--corrupt] [--follower-peer <ip:port>]
    /// [--log-capacity <bytes>] [--idle <spin|backoff>] [--timeout <secs>] [--env-out <path>]
    /// [--env-root <dir>]` — the same set `main`'s usage string prints. `--connect` is required; a missing
    /// flag, a missing value, or a malformed socket address / capacity / idle strategy / timeout is a hard
    /// error (no defaults on the required flag, no stubs). Two pairs are mutually exclusive and refused
    /// here: `--corrupt` with `--follower-peer`, and `--env-out` with `--follower-peer`.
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
        let mut follower_peer = None;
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
                "--follower-peer" => {
                    let value = args.get(index + 1).ok_or("--follower-peer requires a value")?;
                    let addr = value
                        .parse::<SocketAddr>()
                        .map_err(|e| format!("--follower-peer must be a socket address (host:port): {e}"))?;
                    follower_peer = Some(addr);
                    index += 2;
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

        // `--corrupt` runs a BENCH-LOCAL serve loop, not the production node, so it can compose no
        // follower link at all. Refused rather than last-one-wins: a caller that rendered both believed
        // something false, and silently picking one would measure a geometry nobody asked for (the
        // `tcp-echo --connect`/`--listen` precedent).
        if corrupt && follower_peer.is_some() {
            return Err(
                "--corrupt and --follower-peer are mutually exclusive: --corrupt runs a bench-local \
                 corrupting serve loop (the anti-phantom seam), which composes no LeaderNode and can \
                 replicate nothing"
                    .to_string(),
            );
        }

        // Same rule, same reason (W-3): the LEADER path returns from `serve_leader` BEFORE the env-facts
        // block, so `--env-out` would be accepted and then silently produce no file. No committed
        // invocation pairs them today (`--env-out` appears only in `deploy/l3c/run-matrix.sh`, which
        // never passes `--follower-peer`), so this is a consistency gap rather than a live defect — but a
        // flag that is accepted and ignored is the exact silent-drop class this binary refuses everywhere
        // else, and the caller who wrote both believed something false. REFUSED rather than made to work:
        // the env-facts capture belongs to the L3.C cadence geometry, and wiring it into the replication
        // leader would be building a path no campaign asks for (forbidden-pattern 11).
        if env_out.is_some() && follower_peer.is_some() {
            return Err(
                "--env-out and --follower-peer are mutually exclusive: the composed LeaderNode path \
                 serves its client and exits without writing env-facts, so the file would silently never \
                 appear. Drop --env-out, or run the cell without a follower peer"
                    .to_string(),
            );
        }

        Ok(Cli {
            connect: connect.ok_or("--connect <addr> is required")?,
            connect_timeout,
            corrupt,
            follower_peer,
            log_capacity,
            idle,
            timeout,
            env_out,
            env_root,
        })
    }
}
