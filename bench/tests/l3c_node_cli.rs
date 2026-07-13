//! L3.C-1 — `conclave-node --idle <spin|backoff> --timeout <secs>` (M4), proven by what the node
//! process actually DOES, with the hard-coded defaults preserved exactly.
//!
//! # Why M4 matters
//!
//! `conclave-node` hard-codes BusySpin and an 86 400 s session timeout, so **no L3.C cell can vary the
//! idle strategy or observe a timeout at all** — D13's hypothesis (c) would be silently untestable
//! *while appearing covered*. The fix is two additive flags whose ABSENCE reproduces today's node
//! byte-for-byte (the committed `session-tcp-rt` baseline was recorded under BusySpin + the 1-day
//! timeout; if either default moved, that committed number would mean something else).
//!
//! # How each half is made observable (never a config echo, never an internal field)
//!
//!  * **`--idle`** — the ONLY honest observable of an idle strategy is the CPU it burns. A BusySpin
//!    duty loop with no client traffic pegs a core; the Backoff ladder (10 spins → 20 yields → park,
//!    1 µs doubling to 1 ms) parks and burns essentially nothing. So the test opens a session, goes
//!    silent, and reads the node process's accumulated CPU TIME from the OS (`ps -o time=`). An
//!    implementer who parses `--idle` and always constructs `BusySpin` — the phantom wiring that
//!    passes every functional test, since a parked node answers identically — is caught here, because
//!    a parked node cannot burn a core and a spinning one cannot avoid it. Both arms run in the SAME
//!    window under the SAME box load, so the comparison is a differential, not an absolute.
//!  * **`--timeout`** — the L3.1b liveness duty closes a session whose client has gone silent past the
//!    timeout, and the client sees that at the wire as EOF. So a `--timeout 1` node must CLOSE a silent
//!    client's connection, and a DEFAULT node (86 400 s) must NOT — observed over one shared window.
//!
//! COMPILES TODAY (`CARGO_BIN_EXE_conclave-node`, the `conclave-core` wire codec, the probe's public
//! `SESSION_TOKEN`). Behaviourally INTENDED-RED until Step 3: today `--idle` / `--timeout` are
//! "unexpected argument" errors, so the node exits non-zero and never connects. Both tests hold the
//! DEBT-3 `floor_serial()` lock: they deliberately peg a core, and an overlapping `floor` sweep would
//! be starved into a spurious `RUN INVALID` (the DEBT-3 flake, from the other side).

use std::io::{ErrorKind, Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::process::{Child, Command};
use std::time::{Duration, Instant};

use conclave_bench::probes::session_tcp::SESSION_TOKEN;
use conclave_core::command::ADD_OPCODE;
use conclave_core::frame::{FRAME_HEADER_LEN, FRAME_VERSION};
use conclave_core::session::{
    REASON_OPEN, SESSION_COMMAND_PAYLOAD_LEN, SESSION_EVENT_FRAME_LEN, SESSION_RESPONSE_FRAME_LEN, TYP_SESSION_COMMAND,
    TYP_SESSION_CONNECT, TYP_SESSION_EVENT,
};

#[path = "common/mod.rs"]
mod common;

/// How long a node is left with an open-but-silent session while its CPU consumption is observed.
/// Long enough that `ps`'s coarsest resolution (whole seconds, on Linux) still separates the arms:
/// a spinning node accrues ~3 s of CPU here, a parked one ~0.
const IDLE_WINDOW: Duration = Duration::from_secs(3);

/// CPU seconds a SPINNING node must have burned over [`IDLE_WINDOW`]. Deliberately far below the ~3 s
/// a spinner really accrues (27% of one core), so even a heavily oversubscribed box cannot push a
/// genuinely spinning node under it.
const SPIN_MIN_CPU_SECONDS: f64 = 0.8;

/// CPU seconds a PARKED (Backoff) node must stay under across the same window. Its real figure is a
/// few milliseconds (it wakes at most once per 1 ms park); 0.4 s is two orders of magnitude of slack,
/// and still 2× below the spin bound, so the two arms cannot be confused.
const BACKOFF_MAX_CPU_SECONDS: f64 = 0.4;

/// How long the timeout test watches for the node to evict a silent client. Generous: eviction fires
/// on the liveness duty's cadence sample that closes the window past the deadline.
const EVICTION_DEADLINE: Duration = Duration::from_secs(20);

/// How long the DEFAULT-timeout node must be observed NOT closing a silent session. It cannot pin the
/// exact 86 400 s (that would take a day), but it refutes every plausible way to break the default:
/// a node that ignores the flag and evicts on a short built-in timeout, or one whose default was
/// quietly lowered.
const NO_EVICTION_WINDOW: Duration = Duration::from_secs(4);

/// Poll interval for the bounded condition waits (the loops exit on a CONDITION — a `read` result or a
/// deadline — never on the sleep itself).
const POLL: Duration = Duration::from_millis(50);

/// A `conclave-node` started by this test, plus the driver-side session stream to it.
struct NodePeer {
    child: Child,
    stream: TcpStream,
    /// The session id the node assigned in the handshake (echoed into every command).
    session_id: u64,
}

impl NodePeer {
    fn pid(&self) -> u32 {
        self.child.id()
    }

    /// Whether the node process is still running (a wedged log must BEND — the session stops being
    /// served — never BREAK the node, D17).
    fn is_alive(&mut self) -> bool {
        matches!(self.child.try_wait(), Ok(None))
    }

    /// Send `SESSION_COMMAND{session_id, seq, ADD key=0 operand=1}` and wait (bounded) for its
    /// `SESSION_RESPONSE`. Returns `false` if no response arrives within `within` — which is what a node
    /// whose non-wrapping log has FILLED does: the append fails, the frame is ABORTED and redelivered
    /// forever, so the command is never answered (`connection.rs`: `LogFull ⇒ ABORT/redeliver`).
    fn command_answered(&mut self, seq: u64, within: Duration) -> bool {
        let mut frame = [0u8; FRAME_HEADER_LEN + SESSION_COMMAND_PAYLOAD_LEN];
        let len = frame.len();
        frame[0..4].copy_from_slice(&(len as i32).to_le_bytes());
        frame[4] = FRAME_VERSION;
        frame[5] = TYP_SESSION_COMMAND;
        frame[8..16].copy_from_slice(&self.session_id.to_le_bytes());
        frame[16..24].copy_from_slice(&seq.to_le_bytes());
        frame[24] = ADD_OPCODE;
        frame[25] = 0; // key 0
        frame[32..40].copy_from_slice(&1u64.to_le_bytes()); // operand 1
        if self.stream.write_all(&frame).is_err() {
            return false;
        }
        let mut response = [0u8; SESSION_RESPONSE_FRAME_LEN];
        read_exact_within(&mut self.stream, &mut response, within).is_ok()
    }
}

impl Drop for NodePeer {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

/// How long [`start_node`] waits for the node to connect back before failing the test. A BOUNDED
/// condition wait (poll `accept` + `try_wait` the child), never a blocking `accept`: at HEAD the node
/// REJECTS `--idle`/`--timeout` and exits without connecting, and a blocking accept would hang the
/// suite forever instead of reporting a clean red.
const CONNECT_TIMEOUT: Duration = Duration::from_secs(15);

/// Start a `conclave-node` with `extra` flags, let it connect back, and complete the D15
/// `SESSION_CONNECT` handshake as the CLIENT — leaving an OPEN session the caller can then leave
/// silent. Binds `127.0.0.1:0` (never a fixed port: parallel test binaries must not collide).
fn start_node(extra: &[&str]) -> NodePeer {
    let listener = TcpListener::bind("127.0.0.1:0").expect("driver listener must bind");
    let addr: SocketAddr = listener.local_addr().unwrap();

    let mut child = Command::new(env!("CARGO_BIN_EXE_conclave-node"))
        .arg("--connect")
        .arg(addr.to_string())
        .args(extra)
        .spawn()
        .expect("conclave-node binary must be invocable");

    // Bounded accept: a node that exits before connecting (an argument it refuses) must FAIL the test,
    // not hang it.
    listener.set_nonblocking(true).unwrap();
    let deadline = Instant::now() + CONNECT_TIMEOUT;
    let mut stream = loop {
        match listener.accept() {
            Ok((stream, _peer)) => break stream,
            Err(e) if e.kind() == ErrorKind::WouldBlock => {
                if let Ok(Some(status)) = child.try_wait() {
                    panic!(
                        "conclave-node {extra:?} exited ({status}) WITHOUT connecting back — it refused an \
                         argument it must accept"
                    );
                }
                assert!(
                    Instant::now() < deadline,
                    "conclave-node {extra:?} did not connect back within {CONNECT_TIMEOUT:?}"
                );
                std::thread::sleep(POLL);
            }
            Err(e) => panic!("accept failed: {e}"),
        }
    };
    stream.set_nonblocking(false).unwrap();
    stream.set_nodelay(true).unwrap();
    stream.set_read_timeout(Some(POLL)).unwrap();

    // SESSION_CONNECT{token} — the node answers SESSION_EVENT{session_id, OPEN} (D15 fail-closed auth).
    let frame_len = FRAME_HEADER_LEN + SESSION_TOKEN.len();
    let mut connect = vec![0u8; frame_len];
    connect[0..4].copy_from_slice(&(frame_len as i32).to_le_bytes());
    connect[4] = FRAME_VERSION;
    connect[5] = TYP_SESSION_CONNECT;
    connect[FRAME_HEADER_LEN..].copy_from_slice(SESSION_TOKEN);
    stream.write_all(&connect).expect("SESSION_CONNECT must be writable");

    let mut event = [0u8; SESSION_EVENT_FRAME_LEN];
    read_exact_within(&mut stream, &mut event, Duration::from_secs(10))
        .expect("the node must answer the handshake with a SESSION_EVENT frame");
    assert_eq!(
        event[5], TYP_SESSION_EVENT,
        "the handshake reply must be a SESSION_EVENT"
    );
    assert_eq!(
        event[FRAME_HEADER_LEN + 8],
        REASON_OPEN,
        "the node must OPEN the session for the known D15 token"
    );
    let session_id = u64::from_le_bytes(event[FRAME_HEADER_LEN..FRAME_HEADER_LEN + 8].try_into().unwrap());

    NodePeer {
        child,
        stream,
        session_id,
    }
}

/// `read_exact` against a deadline over a socket carrying a short poll timeout (a bounded condition
/// wait, so a node that never answers fails the test instead of hanging it).
fn read_exact_within(stream: &mut TcpStream, buf: &mut [u8], within: Duration) -> Result<(), String> {
    let deadline = Instant::now() + within;
    let mut filled = 0usize;
    while filled < buf.len() {
        match stream.read(&mut buf[filled..]) {
            Ok(0) => return Err("connection closed mid-frame".to_string()),
            Ok(n) => filled += n,
            Err(e) if e.kind() == ErrorKind::WouldBlock || e.kind() == ErrorKind::TimedOut => {
                if Instant::now() >= deadline {
                    return Err(format!("timed out after {within:?} with {filled}/{} bytes", buf.len()));
                }
            }
            Err(e) => return Err(format!("read failed: {e}")),
        }
    }
    Ok(())
}

/// Whether `stream` reaches EOF (the node closed the session) before `deadline`. Returns `false` if the
/// connection is still open when the deadline passes. Reads and discards any bytes the node sends first
/// (e.g. a session-closed event) — the OBSERVABLE is the close, not its payload.
fn closed_within(stream: &mut TcpStream, within: Duration) -> bool {
    let deadline = Instant::now() + within;
    let mut scratch = [0u8; 64];
    loop {
        match stream.read(&mut scratch) {
            Ok(0) => return true,
            Ok(_) => continue,
            Err(e) if e.kind() == ErrorKind::WouldBlock || e.kind() == ErrorKind::TimedOut => {
                if Instant::now() >= deadline {
                    return false;
                }
            }
            // A reset is a close by any other name (the node is gone).
            Err(_) => return true,
        }
    }
}

/// The CPU seconds the OS has charged to `pid`, read out of `ps` (`[[DD-]HH:]MM:SS[.ff]`). This is
/// kernel-accounted time about a process this test did not write — nothing in the node can fake it.
fn cpu_seconds(pid: u32) -> f64 {
    let out = Command::new("ps")
        .args(["-o", "time=", "-p", &pid.to_string()])
        .output()
        .expect("ps must be invocable");
    let text = String::from_utf8_lossy(&out.stdout);
    let field = text.trim();
    assert!(
        !field.is_empty(),
        "ps reported no CPU time for pid {pid} — the node process died during the observation window \
         (it must stay up for the whole window with an open session)"
    );
    // Days are separated by '-' on Linux (`DD-HH:MM:SS`); a few-second observation never reaches them,
    // but parse defensively rather than silently mis-reading a value.
    let colon_part = field.rsplit('-').next().unwrap_or(field);
    colon_part.split(':').fold(0.0f64, |acc, part| {
        acc * 60.0 + part.trim().parse::<f64>().unwrap_or(0.0)
    })
}

/// PROVES (M4, the idle half — AND the default): `--idle backoff` really PARKS the node's duty loop,
/// `--idle spin` really SPINS it, and the DEFAULT (no flag) is still BusySpin — the regime every
/// committed `session-tcp-rt` number was recorded under.
///
/// The three nodes are observed in ONE shared window under identical box load, so the verdict is a
/// differential and cannot be flipped by a busy machine: a parked node burns ~0 CPU whatever the load,
/// and a spinning node is always runnable.
///
/// ANTI-FAKE — this is the ONLY test that can catch `--idle` being parsed and dropped. A backoff node
/// answers commands exactly like a spinning one, so every functional/wire test in the suite passes
/// against a node that ignored the flag; kernel-accounted CPU time is the one observable that cannot.
/// The default arm is the additivity half: an implementer who makes Backoff the default (the
/// product-wide default in `Node::new`, so a tempting "consistency" fix) makes the committed BusySpin
/// baseline unreproducible, and fails here.
#[test]
fn conclave_node_idle_flag_parks_or_spins_the_duty_loop_and_the_default_still_spins() {
    let _serial = common::floor_serial();

    let default_node = start_node(&[]);
    let spin_node = start_node(&["--idle", "spin"]);
    let backoff_node = start_node(&["--idle", "backoff"]);

    // All three sessions are OPEN and SILENT: the duty loop has nothing to do but idle.
    let observation_start = Instant::now();
    while observation_start.elapsed() < IDLE_WINDOW {
        std::thread::sleep(POLL);
    }

    let default_cpu = cpu_seconds(default_node.pid());
    let spin_cpu = cpu_seconds(spin_node.pid());
    let backoff_cpu = cpu_seconds(backoff_node.pid());

    assert!(
        backoff_cpu <= BACKOFF_MAX_CPU_SECONDS,
        "--idle backoff must PARK the duty loop: over a {IDLE_WINDOW:?} idle window the node burned \
         {backoff_cpu:.2} CPU-seconds (bound {BACKOFF_MAX_CPU_SECONDS}). A node that burns a core here \
         is still BusySpin — the flag was parsed and dropped, and every D13 cell would be a false \
         refutation (spin=backoff by construction). \
         (spin arm: {spin_cpu:.2}s, default arm: {default_cpu:.2}s)"
    );
    assert!(
        spin_cpu >= SPIN_MIN_CPU_SECONDS,
        "--idle spin must BUSY-SPIN the duty loop: it burned only {spin_cpu:.2} CPU-seconds over \
         {IDLE_WINDOW:?} (bound {SPIN_MIN_CPU_SECONDS}); a parked node here means `spin` selected the \
         wrong strategy. (backoff arm: {backoff_cpu:.2}s)"
    );
    assert!(
        default_cpu >= SPIN_MIN_CPU_SECONDS,
        "the DEFAULT node (no --idle) must still be BusySpin — the regime the committed session-tcp-rt \
         baseline was recorded under. It burned {default_cpu:.2} CPU-seconds over {IDLE_WINDOW:?} \
         (bound {SPIN_MIN_CPU_SECONDS}), i.e. the default silently became a parking strategy and every \
         committed session number now means something else. (spin arm: {spin_cpu:.2}s)"
    );
    assert!(
        default_cpu > backoff_cpu,
        "the default and backoff arms must be distinguishable in the same window: default \
         {default_cpu:.2}s vs backoff {backoff_cpu:.2}s"
    );
}

/// PROVES (M4, the timeout half — AND the default): `--timeout <secs>` really drives the L3.1b liveness
/// duty (a silent client's session is CLOSED past the deadline, observed as EOF at the wire), while the
/// DEFAULT node leaves the same silent session OPEN — the 1-day measurement timeout that keeps liveness
/// from firing mid-sweep.
///
/// ANTI-FAKE: both nodes are silent-client sessions observed over the SAME window, so this is a
/// differential — a node that ignores `--timeout` never closes and fails the eviction arm; a node whose
/// default timeout was lowered (or which evicts on any silence) closes the default arm's session and
/// fails the no-eviction arm. The observable is the connection state the kernel reports to a peer this
/// test owns, not a counter or a log line.
///
/// It cannot pin 86 400 s exactly without waiting a day; it pins that the default does not fire in a
/// window 4× longer than the one that DOES evict the 1 s node, which is what "the liveness duty must
/// never fire mid-sweep" requires operationally.
#[test]
fn conclave_node_timeout_flag_evicts_a_silent_client_and_the_default_does_not() {
    let _serial = common::floor_serial();

    let mut timed_out_node = start_node(&["--timeout", "1"]);
    let mut default_node = start_node(&[]);

    // Neither client says anything from here on.
    let started = Instant::now();
    let evicted = closed_within(&mut timed_out_node.stream, EVICTION_DEADLINE);
    let eviction_took = started.elapsed();

    assert!(
        evicted,
        "--timeout 1 must make the L3.1b liveness duty CLOSE a session whose client has been silent for \
         longer than the timeout (observed as EOF at the client). Nothing closed within \
         {EVICTION_DEADLINE:?} — the flag was parsed and dropped, so no L3.C cell can observe a timeout \
         at all (M4 unfixed)"
    );
    assert!(
        eviction_took >= Duration::from_millis(700),
        "the eviction must WAIT for the timeout, not fire on any silence: it closed after \
         {eviction_took:?}, which is faster than the 1 s deadline it was given"
    );

    // The default node has now been silent for at least as long as the evicted one — and must still be
    // open, because its timeout is a day (the measurement default).
    assert!(
        !closed_within(&mut default_node.stream, NO_EVICTION_WINDOW),
        "the DEFAULT node (no --timeout) must leave a silent session OPEN — its measurement timeout is \
         86 400 s, so the liveness duty never fires mid-sweep. It closed the session within \
         {NO_EVICTION_WINDOW:?} of silence (plus the {eviction_took:?} already elapsed), i.e. the \
         default was lowered and every committed session-tcp-rt recording is now at risk of a \
         mid-sweep eviction"
    );
}

/// PROVES (fail-closed CLI): an unknown idle strategy or an unusable timeout is REFUSED with a non-zero
/// exit — never a silent fallback to the default. A cell that asked for `backoff`, silently got
/// BusySpin, and published a plausible curve is precisely the "false refutation of D13 manufactured by
/// the instrument" this slice exists to prevent.
///
/// `--timeout 0` is refused because a zero-second session timeout evicts every client instantly (the
/// node would be unusable, and a cell run with it would measure eviction, not latency). `30s` is
/// refused because the flag is an integer number of SECONDS (the repo's `--n`/`--warmup` idiom; a
/// humantime parser would be a new dependency D9 does not license for a CLI convenience).
///
/// ANTI-FAKE — the trap this test is built to avoid: pointing `--connect` at a DEAD address would make
/// a LENIENT node exit non-zero too (connection refused), so the test would pass for the wrong reason
/// and bless the very fallback it is meant to forbid. So `--connect` names a REAL, live listener that
/// this test never accepts from: a fail-closed node rejects the argument and exits within milliseconds,
/// BEFORE any socket work; a lenient node connects successfully and blocks awaiting the handshake — and
/// is caught by the deadline, not mistaken for a refusal.
#[test]
fn conclave_node_fails_closed_on_an_unknown_idle_or_an_unusable_timeout() {
    /// How long a fail-closed CLI rejection may take. It happens before any socket work, so a correct
    /// node exits in milliseconds; only a LENIENT node (which connects and serves) reaches this.
    const REJECT_DEADLINE: Duration = Duration::from_secs(3);

    let _serial = common::floor_serial();

    // POSITIVE CONTROL, and it is load-bearing: without it this test would pass at HEAD for the WRONG
    // reason (today EVERY `--idle`/`--timeout` invocation is refused, because the flags do not exist).
    // Pinning that a WELL-FORMED pair is ACCEPTED — the node connects back and opens a session — means
    // the refusals below can only be about the VALUE.
    drop(start_node(&["--idle", "backoff", "--timeout", "60"]));

    for (tag, extra) in [
        ("unknown-idle", vec!["--idle", "yield"]),
        ("empty-idle", vec!["--idle", ""]),
        ("valueless-idle", vec!["--idle"]),
        ("zero-timeout", vec!["--timeout", "0"]),
        ("non-numeric-timeout", vec!["--timeout", "abc"]),
        ("humantime-timeout", vec!["--timeout", "30s"]),
    ] {
        // A live listener the test never accepts from: `connect` SUCCEEDS into the kernel backlog, so a
        // lenient node proceeds to block on the handshake instead of dying of ECONNREFUSED.
        let listener = TcpListener::bind("127.0.0.1:0").expect("driver listener must bind");
        let addr = listener.local_addr().unwrap();

        let mut child = Command::new(env!("CARGO_BIN_EXE_conclave-node"))
            .arg("--connect")
            .arg(addr.to_string())
            .args(&extra)
            .spawn()
            .expect("conclave-node binary must be invocable");

        let deadline = Instant::now() + REJECT_DEADLINE;
        let status = loop {
            match child.try_wait().expect("try_wait must not fail") {
                Some(status) => break Some(status),
                None if Instant::now() >= deadline => break None,
                None => std::thread::sleep(POLL),
            }
        };

        match status {
            Some(status) => assert!(
                !status.success(),
                "conclave-node must exit NON-ZERO on {tag} ({extra:?}) — a silent fallback to the \
                 default idle/timeout publishes a cell whose label contradicts what it measured"
            ),
            None => {
                let _ = child.kill();
                let _ = child.wait();
                panic!(
                    "conclave-node ACCEPTED the invalid argument {tag} ({extra:?}): it connected and \
                     started serving instead of refusing. A lenient parser here means an L3.C cell can \
                     ask for `backoff`, silently get BusySpin, and publish a perfectly plausible curve."
                );
            }
        }
    }
}

/// The per-command log footprint: an 8-byte frame header + a 16-byte command record (`session_tcp.rs`'s
/// `COMMAND_FRAME_BYTES`). The log is APPEND-ONLY and NEVER WRAPS, so a capacity of `C` bytes admits
/// exactly `C / 24` commands and the next one cannot be appended at all.
const COMMAND_FRAME_BYTES: u64 = 24;

/// A deliberately tiny child log: 1 KiB ⇒ exactly 42 commands fit. Small enough to fill in well under a
/// second, large enough that the session demonstrably WORKS first (so a wedge is the log filling, not the
/// node being broken outright).
const TINY_LOG_CAPACITY_BYTES: u64 = 1024;

/// Commands sent per arm: comfortably more than the tiny log admits (42), and far fewer than the 8 MiB
/// default admits (~349 000), so the two arms MUST diverge.
const COMMANDS: u64 = 150;

/// How long one command waits for its response. A same-host round-trip lands in microseconds, so this is
/// only ever reached when the node has stopped answering — i.e. the log wedged.
const COMMAND_DEADLINE: Duration = Duration::from_secs(1);

/// PROVES (GAP 3 — and NOTE, this is a REGRESSION LOCK, not a red-until-built test): `--log-capacity`
/// really sizes the child's log, and ABSENT the flag the default still holds a whole sweep.
///
/// `conclave-node --log-capacity` ALREADY EXISTS at HEAD (`conclave-node.rs`), so no code is owed here —
/// GAP 3 was a MANIFEST gap, not a code gap. But the L3.C pod now DEPENDS on this flag: in listen mode
/// `floor` has no child to size, so the node container must pass `--log-capacity` itself or the sweep
/// wedges. This test is what makes that dependency safe — it pins that the flag actually takes effect and
/// that the default is unchanged, so neither can be broken while the rest of the slice is built.
///
/// The observable is the WIRE. The log never wraps: `Log::append` returns `LogFull` (TERMINAL), and
/// `ClientConnection` treats it as an ABORT/redeliver — the frame is never consumed and never answered.
/// So a node whose log has filled simply STOPS RESPONDING, which is exactly the "WEDGES" the design warns
/// about, seen from the client.
///
/// ANTI-FAKE, and it is a real differential:
///  * the TINY-log node must answer a FEW commands and then stop (≥ 1 answered proves the session was
///    genuinely working, so the wedge is the log filling and not a broken node; < COMMANDS answered proves
///    the flag REACHED the log);
///  * the DEFAULT node must answer ALL of them (a default silently lowered to something small would fail
///    here — and every `just ci` session sweep, which appends millions of frames, depends on it);
///  * D17 (bend, don't break): the wedged node must still be ALIVE. A full log costs the session, never
///    the process — no panic, no crash, no cascade.
#[test]
fn conclave_node_log_capacity_flag_sizes_the_child_log_and_the_default_holds_a_sweep() {
    let _serial = common::floor_serial();

    let tiny_capacity = TINY_LOG_CAPACITY_BYTES.to_string();
    let mut tiny = start_node(&["--log-capacity", &tiny_capacity]);
    let mut default = start_node(&[]);

    let admitted = TINY_LOG_CAPACITY_BYTES / COMMAND_FRAME_BYTES; // 42

    let mut tiny_answered = 0u64;
    for seq in 1..=COMMANDS {
        if !tiny.command_answered(seq, COMMAND_DEADLINE) {
            break;
        }
        tiny_answered += 1;
    }

    let mut default_answered = 0u64;
    for seq in 1..=COMMANDS {
        if !default.command_answered(seq, COMMAND_DEADLINE) {
            break;
        }
        default_answered += 1;
    }

    assert!(
        tiny_answered >= 1,
        "the --log-capacity {TINY_LOG_CAPACITY_BYTES} node must answer at least one command before its log \
         fills — otherwise the session never worked and this test proves nothing about the flag"
    );
    assert!(
        tiny_answered < COMMANDS,
        "--log-capacity must REACH the child's log: a {TINY_LOG_CAPACITY_BYTES}-byte non-wrapping log \
         admits only {admitted} 24-byte command frames, so the node must stop answering well before \
         {COMMANDS} commands. It answered ALL {tiny_answered} — the flag was parsed and DROPPED, and the \
         pod's node container (which must size its own log in listen mode) would silently run with the \
         8 MiB default and WEDGE mid-sweep"
    );
    assert_eq!(
        default_answered, COMMANDS,
        "the DEFAULT node (no --log-capacity) must answer all {COMMANDS} commands — its 8 MiB log holds \
         ~349 000. It answered only {default_answered}, so the default was lowered and every committed \
         session-tcp-rt recording (millions of appends) is at risk"
    );
    assert!(
        tiny.is_alive(),
        "D17 (bend, never break): a node whose log has FILLED must still be ALIVE. The full log costs the \
         SESSION (the command is aborted and redelivered, never answered), never the process — no panic, \
         no crash, no cascade"
    );
}

/// PROVES (fail-closed): a `--log-capacity` too small to hold even one frame header is REFUSED by the CLI,
/// before the node connects — it does not PANIC deep inside `Log::with_capacity` after the driver has
/// already accepted it.
///
/// `Log::with_capacity` asserts `capacity >= FRAME_HEADER_LEN` and panics otherwise. Today the CLI accepts
/// `0` and lets that panic fire — AFTER the connect, so the driver sees a peer that greeted it and then
/// died. In the pod the manifest computes `__LOG_CAPACITY__`; a bad value must fail LOUDLY at argument
/// parse time, not burn an EKS cell on a mid-run crash.
///
/// BOTH ENDS. `Log::with_capacity` asserts `capacity >= FRAME_HEADER_LEN` **AND** `capacity <= i32::MAX`
/// (the frame-length word is an `i32`), but the CLI mirrors only the LOWER bound. So
/// `--log-capacity 3000000000` parses fine, CONNECTS, and then panics — the identical fail-open, at the
/// other end of the range, and exactly the kind a bounds check gets "half added". The pod's manifest
/// COMPUTES `__LOG_CAPACITY__` from the sweep size, so an over-large value is not hypothetical: it is one
/// arithmetic slip away, and it costs an EKS cell.
#[test]
fn conclave_node_fails_closed_on_a_log_capacity_outside_the_logs_bounds() {
    /// A fail-closed CLI rejection happens before any socket work, so a correct node exits in milliseconds.
    const REJECT_DEADLINE: Duration = Duration::from_secs(3);

    for (tag, capacity) in [
        ("zero", "0"),
        ("below-a-header", "4"),
        ("above-i32-max", "3000000000"),
        ("far-above-i32-max", "18446744073709551615"),
    ] {
        // A live listener. The node's `connect` completes into the kernel backlog whether or not this test
        // ever calls `accept`, so a successful `accept` PROVES the node got as far as opening a socket —
        // i.e. it did NOT refuse the argument up front. That is the distinction this test exists to make:
        // exiting non-zero is not enough, because a PANIC inside `Log::with_capacity` also exits non-zero.
        let listener = TcpListener::bind("127.0.0.1:0").expect("driver listener must bind");
        listener.set_nonblocking(true).unwrap();
        let addr = listener.local_addr().unwrap();

        let mut child = Command::new(env!("CARGO_BIN_EXE_conclave-node"))
            .arg("--connect")
            .arg(addr.to_string())
            .args(["--log-capacity", capacity])
            .spawn()
            .expect("conclave-node binary must be invocable");

        let deadline = Instant::now() + REJECT_DEADLINE;
        let mut connected = false;
        let status = loop {
            if listener.accept().is_ok() {
                connected = true;
            }
            match child.try_wait().expect("try_wait must not fail") {
                Some(status) => break Some(status),
                None if Instant::now() >= deadline => break None,
                None => std::thread::sleep(POLL),
            }
        };
        // One last look: the connect may have landed in the same instant the child died.
        if listener.accept().is_ok() {
            connected = true;
        }

        let Some(status) = status else {
            let _ = child.kill();
            let _ = child.wait();
            panic!(
                "conclave-node ACCEPTED --log-capacity {capacity} ({tag}) and kept running — a log too \
                 small for a single frame header is unusable and must be refused"
            );
        };
        assert!(
            !status.success(),
            "conclave-node must exit NON-ZERO on --log-capacity {capacity} ({tag}) — a log that cannot hold \
             even a frame header is unusable"
        );
        assert!(
            !connected,
            "conclave-node must REFUSE --log-capacity {capacity} ({tag}) at PARSE time, BEFORE any socket \
             work — but it connected first. Today it accepts the value and then PANICS inside \
             Log::with_capacity (which asserts capacity >= FRAME_HEADER_LEN), so the driver sees a peer that \
             greeted it and died. Exiting non-zero is NOT enough: in the pod the manifest computes \
             __LOG_CAPACITY__, and a mis-rendered value must fail loudly at argument parse, not burn an EKS \
             cell on a mid-run crash"
        );
    }
}
