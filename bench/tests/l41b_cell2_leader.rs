#![cfg(unix)]
//! L4.1b **AC7** — cell 2's RC8 authentication: the leader child must not serve its client until the
//! follower link has JOINED, its exit report carries the REAL cursors, a run with no follower FAILS the
//! cell — and the PRODUCT's D17-L4 behaviour is untouched (`deploy/l4/L4.1b-RIG-DESIGN.md` §F2, §4
//! "Cell 2's RC8 authentication", §6 AC7).
//!
//! > *"I passed `--follower-peer`" is a fact about the INVOCATION, not about whether replication
//! > streamed.* The failure is directional in RC8's signature: the link dies at t=0, D17-L4 CORRECTLY
//! > keeps the client served, and the cell publishes a plausible `session-tcp-repl-rt` curve that measured
//! > a plain `SessionNode` — a null shaped exactly like the hypothesis (parent claim 6).
//!
//! The ratified fix is a MEASUREMENT SEAM ONLY: the bench child refuses to proceed, the `LeaderNode`
//! PRODUCT still serves a client with a dead follower. Both halves are asserted here, and the
//! mid-run-death test asserts them from ONE run — the client keeps getting responses while the cell
//! itself fails.
//!
//! # The contract these tests IMPOSE on the implementer
//!
//! `conclave-node` gains ONE flag (design §F2 — a separate leader binary is rejected; absent the flag the
//! child is byte-for-byte today's `SessionNode` path, which is what protects the committed
//! `session-tcp-rt` baseline):
//!
//! ```text
//! conclave-node --connect <addr> --follower-peer <ip:port> [--log-capacity …] [--idle …] [--timeout …]
//! ```
//!
//! With `--follower-peer` the child (1) dials box B and consumes its preamble, (2) pumps ONLY the
//! follower link until it has JOINED — it does NOT service client ingress — and only then connects back
//! to the driver and enters its run loop; (3) at exit prints ONE machine line on stdout
//!
//! ```text
//! REPL follower_durable=<d> append=<a> drained=<bool> link_closed=<bool> follower_capacity=<bytes> venue=<metric>
//! ```
//!
//! (The last two fields were ADDED by the fix round — `drained=` is W7's disclosure of the STRONG
//! predicate `follower_durable == append`, and `follower_capacity=` publishes the peer-side number of the
//! cross-process capacity oracle. This file's assertions read fields by NAME, so they are unaffected;
//! only this description had to catch up, and leaving it at four would be a docstring–code divergence on
//! the one artifact standing between a paid cell and a plausible curve.)
//!
//! from `LeaderNode`'s own cursors, and (4) exits NON-ZERO if the link closed mid-sweep or `d` never
//! advanced. The venue is derived INSIDE the child by `session_repl_metric` (AC5).
//!
//! # The anti-fake axes
//!
//!  1. **The ordering is proven by a NEGATIVE with a live-process precondition.** The window in which the
//!     driver's listener must NOT accept opens only AFTER the child has demonstrably dialled box B — so a
//!     slow process start cannot false-green it, and an unordered child (which connects back within
//!     microseconds of that dial) reds. The positive control follows in the same test.
//!  2. **The exit report is ENTANGLED with the run, not printed.** `append=` must equal the exact byte
//!     count of the client's OWN command stream, `follower_durable` must have advanced past zero on a
//!     frame boundary (impossible without a real JOIN, real streaming and a real decoded `REPL_ACK`), and
//!     `link_closed` must differ between the clean run and the killed-follower run. A constant printer
//!     cannot satisfy three different reports from three different physical situations.
//!  3. **THE DIFFERENTIAL CONTROL / MANDATORY NEGATIVE:** with box B absent the cell must FAIL and the
//!     client must never be served — the run that would otherwise publish a plain `SessionNode` curve
//!     under the replication label.
//!  4. **THE PRODUCT INVARIANT IS ASSERTED IN THE SAME RUN AS THE REFUSAL:** after the follower dies, the
//!     client's subsequent round-trips must ALL succeed (D17-L4, `repl_node.rs`), while the CELL exits
//!     non-zero. If the implementer "fixed" the measurement seam by making the product stall on a dead
//!     follower, this reds.
//!
//! This file was written INTENDED-RED, before `--follower-peer`, the exit report and
//! `conclave_bench::probes::repl` existed. All three SHIPPED with L4.1b Commit A; the note is past
//! tense, kept for the red-first provenance.

use std::io::{Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::process::{Child, Command, Stdio};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use conclave_bench::harness::Probe;
use conclave_bench::probes::repl::{SESSION_REPL_LOOPBACK_METRIC, render_capacity_preamble};
use conclave_bench::probes::session_tcp::{DEFAULT_LISTEN_ADDR, SessionTcpListener};
use conclave_bench::probes::tcp::{ImdsField, VenueIdentity, identity_preamble_line};
use conclave_core::replication::FollowerNode;

/// One client command appends one 24-byte DATA frame to the leader's log (8-byte header + 16-byte
/// command record) — the arithmetic the exit report's `append=` must reproduce exactly.
const COMMAND_FRAME_BYTES: u64 = 24;

/// The leader's and the follower's log region for these tests — generous for a few dozen frames.
const LOG_CAPACITY_BYTES: usize = 1 << 20;

/// Bound on every rendezvous wait. Generous: it only turns a broken rendezvous into a loud failure.
const RENDEZVOUS_TIMEOUT: Duration = Duration::from_secs(20);

/// Poll backoff between non-blocking `accept` attempts — a POLL interval, not a synchronization sleep
/// (the `tcp.rs` / `session_tcp.rs` `ACCEPT_POLL_INTERVAL` discipline).
const ACCEPT_POLL_INTERVAL: Duration = Duration::from_millis(1);

/// How long the driver's listener is watched for a connect-back that must NOT happen yet. It opens only
/// AFTER the child has demonstrably dialled box B, so a correct (ordered) child is blocked awaiting the
/// preamble/JOIN for the whole window while an unordered one connects back within microseconds.
const NO_CONNECT_BACK_WINDOW: Duration = Duration::from_secs(1);

/// How long a killed/failed child is waited on before the test calls it a hang.
const EXIT_TIMEOUT: Duration = Duration::from_secs(30);

/// Client round-trips in the FIRST batch (before any follower death).
const BATCH_A: u64 = 12;
/// Client round-trips in the SECOND batch — submitted AFTER the follower is killed, so a stall is a
/// clean assertion rather than a silent pass.
const BATCH_B: u64 = 8;

// ─── child + peer plumbing ───────────────────────────────────────────────────────────────────────────────

/// A spawned `conclave-node`, reaped on drop so no node process leaks out of a failing test.
struct NodeChild {
    child: Child,
}

impl NodeChild {
    /// Spawn `conclave-node --connect <driver> --follower-peer <peer>` with stdout piped (the exit report
    /// is stdout DATA, like `floor`'s machine lines).
    fn spawn(driver: SocketAddr, follower_peer: SocketAddr) -> NodeChild {
        let child = Command::new(env!("CARGO_BIN_EXE_conclave-node"))
            .args([
                "--connect",
                &driver.to_string(),
                "--follower-peer",
                &follower_peer.to_string(),
                "--log-capacity",
                &LOG_CAPACITY_BYTES.to_string(),
                "--connect-timeout",
                &RENDEZVOUS_TIMEOUT.as_secs().to_string(),
            ])
            .stdout(Stdio::piped())
            .spawn()
            .expect("the conclave-node binary must be spawnable");
        NodeChild { child }
    }

    /// Wait for the child to exit within [`EXIT_TIMEOUT`], returning `(success, stdout)`. A child that
    /// never exits is a HANG — a loud failure, never a silent pass.
    fn wait_for_exit(mut self) -> (bool, String) {
        let mut stdout = self.child.stdout.take().expect("piped stdout");
        let deadline = Instant::now() + EXIT_TIMEOUT;
        let status = loop {
            match self.child.try_wait().expect("try_wait") {
                Some(status) => break status,
                None => {
                    assert!(
                        Instant::now() < deadline,
                        "conclave-node did not exit within {EXIT_TIMEOUT:?} after its client closed — the \
                         child must terminate on client EOF, never hang"
                    );
                    std::thread::sleep(ACCEPT_POLL_INTERVAL);
                }
            }
        };
        let mut text = String::new();
        stdout.read_to_string(&mut text).expect("read the child's stdout");
        (status.success(), text)
    }
}

impl Drop for NodeChild {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

/// A loopback venue identity: NO cross-node identity BY CONSTRUCTION (a fact, never a failed read).
fn loopback_identity() -> VenueIdentity {
    VenueIdentity {
        instance_id: ImdsField::AbsentByConstruction,
        az: ImdsField::AbsentByConstruction,
    }
}

/// Write the two bench-layer preamble lines box B announces, with the REAL producers (rule 3), BEFORE any
/// D20 wire byte — exactly the order `conclave-follower` uses.
fn write_preamble(stream: &mut TcpStream) {
    stream
        .write_all(identity_preamble_line(&loopback_identity()).as_bytes())
        .expect("the identity preamble must be writable");
    stream
        .write_all(render_capacity_preamble(LOG_CAPACITY_BYTES).as_bytes())
        .expect("the capacity preamble must be writable");
}

/// Poll `listener` for a connection until `deadline` — a bounded condition wait, never a blocking accept
/// that could hang the suite. Returns `None` if nothing connected in time.
fn accept_within(listener: &TcpListener, deadline: Instant) -> Option<TcpStream> {
    listener.set_nonblocking(true).expect("non-blocking listener");
    loop {
        match listener.accept() {
            Ok((stream, _peer)) => {
                stream.set_nonblocking(false).expect("blocking accepted stream");
                return Some(stream);
            }
            Err(ref error) if error.kind() == std::io::ErrorKind::WouldBlock => {
                if Instant::now() >= deadline {
                    return None;
                }
                std::thread::sleep(ACCEPT_POLL_INTERVAL);
            }
            Err(error) => panic!("accept failed: {error}"),
        }
    }
}

/// The test's BOX B: a thread that accepts ONE connection on `listener`, announces the preamble, and runs
/// a REAL `FollowerNode` until `stop` is set. Joining the handle therefore CLOSES the follower socket at a
/// deterministic instant — which is how the mid-run death below is made race-free (no sleep, no timing).
fn spawn_follower_peer(listener: TcpListener, stop: Arc<AtomicBool>) -> JoinHandle<()> {
    std::thread::spawn(move || {
        let deadline = Instant::now() + RENDEZVOUS_TIMEOUT;
        let mut stream = accept_within(&listener, deadline).expect("the leader child must dial box B");
        write_preamble(&mut stream);
        let mut follower = FollowerNode::new(stream, LOG_CAPACITY_BYTES).expect("the follower must JOIN the leader");
        follower.run(&stop);
    })
}

// ─── AC7 (1) — the JOIN-before-serve ordering ────────────────────────────────────────────────────────────

/// PROVES (**AC7 ordering**): the leader child dials box B and completes the JOIN BEFORE it connects back
/// to the driver — so a cell can never measure a client path whose replication link never came up.
///
/// ANTI-FAKE: the negative window opens only AFTER the child has demonstrably dialled box B, so the child
/// is known to be alive and running; an UNORDERED child connects back within microseconds of that dial
/// and reds. The positive control is in the same test: once the preamble is announced and the real
/// `FollowerNode` JOINs, the connect-back must arrive — so a child that simply never connected back (the
/// trivial way to pass the negative) fails too. No fixed sleep is used as synchronization: both halves
/// are bounded condition waits.
#[test]
fn the_leader_child_joins_its_follower_before_it_connects_back_to_the_driver() {
    let driver = TcpListener::bind("127.0.0.1:0").expect("bind the driver listener");
    let driver_addr = driver.local_addr().expect("driver addr");
    let follower_listener = TcpListener::bind("127.0.0.1:0").expect("bind the follower listener");
    let follower_addr = follower_listener.local_addr().expect("follower addr");

    let node = NodeChild::spawn(driver_addr, follower_addr);

    // (1) The child must dial BOX B first. This also establishes that the process is up and running, so
    //     the negative window below cannot be false-greened by a slow process start.
    let mut follower_stream = accept_within(&follower_listener, Instant::now() + RENDEZVOUS_TIMEOUT)
        .expect("the leader child must dial its --follower-peer BEFORE anything else");

    // (2) THE NEGATIVE: with the preamble withheld, the child must NOT connect back to the driver. An
    //     unordered child connects back within microseconds of the dial above.
    let early = accept_within(&driver, Instant::now() + NO_CONNECT_BACK_WINDOW);
    assert!(
        early.is_none(),
        "the leader child connected back to the driver while its follower link had NOT joined. That is \
         the RC8 failure verbatim: the link dies at t=0, D17-L4 correctly keeps the client served, and \
         the cell publishes a plausible `session-tcp-repl-rt` curve that measured a plain SessionNode — a \
         null shaped exactly like the hypothesis"
    );

    // (3) THE POSITIVE CONTROL: announce the preamble and JOIN with a real FollowerNode; the connect-back
    //     must now arrive. Pump the follower while polling, since the JOIN is only consumed by the child
    //     when it reads the link.
    write_preamble(&mut follower_stream);
    let mut follower =
        FollowerNode::new(follower_stream, LOG_CAPACITY_BYTES).expect("the follower must JOIN the leader");
    driver.set_nonblocking(true).expect("non-blocking driver listener");
    let deadline = Instant::now() + RENDEZVOUS_TIMEOUT;
    let mut connected = false;
    while Instant::now() < deadline {
        follower.receive_poll();
        follower.ack_poll();
        match driver.accept() {
            Ok((_stream, _peer)) => {
                connected = true;
                break;
            }
            Err(ref error) if error.kind() == std::io::ErrorKind::WouldBlock => {}
            Err(error) => panic!("driver accept failed: {error}"),
        }
    }
    assert!(
        connected,
        "once the follower announced its preamble and JOINed, the child MUST connect back and serve its \
         client — a child that never connects back would pass the negative above vacuously"
    );
    drop(node);
}

// ─── AC7 (2)(3)(4) — the exit report, the differential control, and the untouched product invariant ──────

/// Extract the `REPL …` exit-report line from the child's stdout, or explain what was there instead.
fn repl_report(stdout: &str) -> String {
    stdout
        .lines()
        .find(|line| line.starts_with("REPL "))
        .unwrap_or_else(|| {
            panic!(
                "the leader child must print ONE machine line `REPL follower_durable=<d> append=<a> \
                 drained=<bool> link_closed=<bool> follower_capacity=<bytes> venue=<metric>` at exit — \
                 that report is the ONLY thing standing \
                 between a paid cell and a plausible curve that measured a plain SessionNode. stdout \
                 was:\n{stdout}"
            )
        })
        .to_string()
}

/// Read one `key=value` field out of a machine line, failing with the whole line named.
fn field<'a>(line: &'a str, key: &str) -> &'a str {
    let needle = format!("{key}=");
    line.split_whitespace()
        .find_map(|token| token.strip_prefix(&needle))
        .unwrap_or_else(|| panic!("the REPL exit report is missing the `{key}=` field: {line:?}"))
}

/// PROVES (**AC7 exit report + positive control**): a CLEAN cell-2 run prints an exit report whose
/// `append=` equals the exact byte count of the client's own command stream, whose `follower_durable`
/// advanced past zero on a frame boundary, whose `link_closed` is false, and whose `venue` is the DERIVED
/// loopback client-edge metric — and the child exits ZERO.
///
/// ANTI-FAKE: every field is entangled with something the test independently controls or the wire
/// independently produced. `append=` is the client's OWN round-trip count times the frame size, so a
/// constant fails. `follower_durable > 0` is unreachable without a real JOIN, real streamed log bytes,
/// a real follower apply and a real decoded `REPL_ACK` — it is the one number a phantom cannot forge.
/// (`d == append` is not asserted HERE, and the reason is scope rather than a race: `serve_leader` runs a
/// bounded post-run ack drain precisely so the last-ack-in-flight window is closed, and the cell-2 DRIVER
/// suite does assert `drained=true` and the equality on this same geometry. What THIS file pins is the
/// weaker, race-free property that survives any drain outcome — `d > 0` on a frame boundary — because it
/// is the RC8 positive control, the one number a phantom cannot forge, and it must hold even on a
/// beyond-ceiling run the drain legitimately did not finish.)
#[test]
fn a_clean_cell_two_run_reports_real_cursors_and_exits_zero() {
    let listener = SessionTcpListener::bind(DEFAULT_LISTEN_ADDR, 0).expect("bind the driver listener");
    let driver_addr = listener.local_addr();
    let follower_listener = TcpListener::bind("127.0.0.1:0").expect("bind the follower listener");
    let follower_addr = follower_listener.local_addr().expect("follower addr");

    let stop = Arc::new(AtomicBool::new(false));
    let peer = spawn_follower_peer(follower_listener, Arc::clone(&stop));
    let node = NodeChild::spawn(driver_addr, follower_addr);

    let mut probe = listener
        .await_external_node(RENDEZVOUS_TIMEOUT, RENDEZVOUS_TIMEOUT)
        .expect("the leader child must connect back and open a session");
    for i in 0..BATCH_A {
        probe
            .round_trip()
            .unwrap_or_else(|error| panic!("client round-trip {i} must succeed: {error}"));
    }

    // The CLIENT closes first, so the follower is still alive when the child prints its report.
    drop(probe);
    let (success, stdout) = node.wait_for_exit();
    stop.store(true, Ordering::Release);
    peer.join().expect("the follower peer thread must not panic");

    let line = repl_report(&stdout);
    assert_eq!(
        field(&line, "append"),
        (BATCH_A * COMMAND_FRAME_BYTES).to_string(),
        "`append=` must be the leader's REAL append cursor — the client submitted {BATCH_A} commands, so \
         it is exactly {} bytes. A constant or a fabricated value cannot track the client's own stream. \
         Report: {line:?}",
        BATCH_A * COMMAND_FRAME_BYTES
    );
    let durable: u64 = field(&line, "follower_durable")
        .parse()
        .unwrap_or_else(|error| panic!("`follower_durable=` must be a u64 position: {error}; {line:?}"));
    assert!(
        durable > 0,
        "POSITIVE CONTROL: `follower_durable` must have ADVANCED past zero — unreachable without a real \
         JOIN, real streamed log bytes, a real follower apply and a real decoded REPL_ACK. A zero here is \
         a cell that measured a plain SessionNode under the replication label. Report: {line:?}"
    );
    assert_eq!(
        durable % COMMAND_FRAME_BYTES,
        0,
        "an acked position is always a FRAME BOUNDARY (a mid-frame position is meaningless to L5 \
         quorum/truncation); got {durable}. Report: {line:?}"
    );
    assert!(
        durable <= BATCH_A * COMMAND_FRAME_BYTES,
        "`follower_durable` can never exceed what the leader appended; got {durable}. Report: {line:?}"
    );
    assert_eq!(
        field(&line, "link_closed"),
        "false",
        "the follower was alive for the whole run, so the link must NOT be reported closed: {line:?}"
    );
    assert_eq!(
        field(&line, "venue"),
        SESSION_REPL_LOOPBACK_METRIC,
        "the venue is DERIVED inside the child by the audited derivation — a loopback pair is the \
         loopback client-edge metric, never the cross-node name: {line:?}"
    );
    assert!(
        success,
        "a cell whose follower joined, received the whole stream and acked must exit ZERO. Report: \
         {line:?}\nstdout:\n{stdout}"
    );
}

/// PROVES (**AC7 (3) the differential control + (4) the untouched D17-L4 product invariant, FROM ONE
/// RUN**): when the follower dies mid-run the client KEEPS BEING SERVED (the product is unimpaired) while
/// the CELL fails — `link_closed=true` and a non-zero exit.
///
/// ANTI-FAKE: the two assertions pull in OPPOSITE directions from the same process, so neither can be
/// satisfied by weakening the other. If the implementer "authenticated" the cell by making the product
/// stall or close on a dead follower, `BATCH_B` reds (D17-L4: the retained log IS the retransmit buffer
/// and the client never waits for an ack). If the implementer left the measurement seam out, the exit
/// status and `link_closed` red. The death is race-free: joining the peer thread is what closes the
/// follower socket, so the post-death batch is submitted strictly AFTER the link is gone — a stall is a
/// clean assertion, never a timing guess.
#[test]
fn a_follower_that_dies_mid_run_fails_the_cell_while_the_client_keeps_being_served() {
    let listener = SessionTcpListener::bind(DEFAULT_LISTEN_ADDR, 0).expect("bind the driver listener");
    let driver_addr = listener.local_addr();
    let follower_listener = TcpListener::bind("127.0.0.1:0").expect("bind the follower listener");
    let follower_addr = follower_listener.local_addr().expect("follower addr");

    let stop = Arc::new(AtomicBool::new(false));
    let peer = spawn_follower_peer(follower_listener, Arc::clone(&stop));
    let node = NodeChild::spawn(driver_addr, follower_addr);

    let mut probe = listener
        .await_external_node(RENDEZVOUS_TIMEOUT, RENDEZVOUS_TIMEOUT)
        .expect("the leader child must connect back and open a session");
    for i in 0..BATCH_A {
        probe
            .round_trip()
            .unwrap_or_else(|error| panic!("pre-death round-trip {i} must succeed: {error}"));
    }

    // THE DEATH — deterministic: the peer thread returns from `FollowerNode::run`, drops the follower and
    // CLOSES the socket, and `join` returns only after that has happened.
    stop.store(true, Ordering::Release);
    peer.join().expect("the follower peer thread must not panic");

    // THE PRODUCT INVARIANT (D17-L4): every post-death round-trip must still be served.
    for i in 0..BATCH_B {
        probe.round_trip().unwrap_or_else(|error| {
            panic!(
                "post-death round-trip {i} FAILED: {error}. A dead follower must NOT stall or close the \
                 leader's client path — commit is leader-local and the retained log IS the retransmit \
                 buffer (D17-L4). The cell-2 authentication is a MEASUREMENT seam; it must never change \
                 product semantics"
            )
        });
    }

    drop(probe);
    let (success, stdout) = node.wait_for_exit();
    let line = repl_report(&stdout);

    assert_eq!(
        field(&line, "append"),
        ((BATCH_A + BATCH_B) * COMMAND_FRAME_BYTES).to_string(),
        "the leader appended and applied ALL {} client commands, including every one submitted after the \
         follower died — the report must show it: {line:?}",
        BATCH_A + BATCH_B
    );
    assert_eq!(
        field(&line, "link_closed"),
        "true",
        "the follower link died mid-run, so the report must SAY so — this is the field that distinguishes \
         a real replicated cell from one whose link vanished: {line:?}"
    );
    assert!(
        !success,
        "a cell whose follower link closed MID-SWEEP must FAIL: the product kept serving (correctly), but \
         the LABEL `session-tcp-repl-rt` would be false, so the cell is refused. Report: {line:?}\n\
         stdout:\n{stdout}"
    );
}

/// PROVES (**AC7 (3), THE MANDATORY NEGATIVE**): with box B ABSENT the cell FAILS — the child never
/// serves its client and exits non-zero, so no curve can be recorded at all.
///
/// ANTI-FAKE: this is the differential control the design demands ("a run with box B absent/killed must
/// FAIL the cell — one cheap negative in the local chain proof"). It removes the new component entirely:
/// if deleting the follower peer still left a green, served, publishable cell, the whole cell-2
/// authentication would be phantom. The driver's listener timing out is the observable — a child that
/// served the client anyway would be caught by the successful `await_external_node`.
#[test]
fn a_cell_two_run_with_no_follower_fails_and_never_serves_its_client() {
    let listener = SessionTcpListener::bind(DEFAULT_LISTEN_ADDR, 0).expect("bind the driver listener");
    let driver_addr = listener.local_addr();
    // Port 1 is privileged and unbound on every supported venue, so the dial is REFUSED, not hung.
    let absent_peer: SocketAddr = "127.0.0.1:1".parse().expect("a literal socket address");

    let node = NodeChild::spawn(driver_addr, absent_peer);

    let served = listener.await_external_node(Duration::from_secs(5), RENDEZVOUS_TIMEOUT);
    assert!(
        served.is_err(),
        "with box B ABSENT the child must NEVER connect back and open a session: a served client here is \
         exactly the RC8 null — a plausible `session-tcp-repl-rt` curve measured with no replication at \
         all"
    );

    let (success, stdout) = node.wait_for_exit();
    assert!(
        !success,
        "a cell whose follower peer is absent must exit NON-ZERO, so the launcher refuses the cell rather \
         than archiving an unreplicated run under the replication label. stdout:\n{stdout}"
    );
}

/// PROVES (**AC7**, the committed `session-tcp-rt` recording path is BYTE-FOR-BYTE untouched): ABSENT
/// `--follower-peer`, `conclave-node` is exactly today's `SessionNode` child — it dials no peer, prints
/// no `REPL` report, and serves its client normally.
///
/// ANTI-FAKE: this is what protects the committed `session-tcp-rt` baseline (design §F2 — "absent the
/// flag the child is byte-for-byte today's SessionNode path"). A child that always composed a
/// `LeaderNode` (with a dummy/absent follower) would either fail to start or print a `REPL` line; both
/// red here, and the successful round-trips prove the default path still serves. It also makes AC10's
/// byte-untouched baselines a claim about a path that is still exercised, not a frozen file nobody runs.
#[test]
fn conclave_node_without_the_follower_peer_flag_is_the_untouched_session_node_child() {
    let listener = SessionTcpListener::bind(DEFAULT_LISTEN_ADDR, 0).expect("bind the driver listener");
    let driver_addr = listener.local_addr();

    let mut child = Command::new(env!("CARGO_BIN_EXE_conclave-node"))
        .args([
            "--connect",
            &driver_addr.to_string(),
            "--log-capacity",
            &LOG_CAPACITY_BYTES.to_string(),
        ])
        .stdout(Stdio::piped())
        .spawn()
        .expect("the conclave-node binary must be spawnable");

    let mut probe = listener
        .await_external_node(RENDEZVOUS_TIMEOUT, RENDEZVOUS_TIMEOUT)
        .expect("without --follower-peer the child must connect back immediately, as it does today");
    for i in 0..BATCH_A {
        probe
            .round_trip()
            .unwrap_or_else(|error| panic!("round-trip {i} on the UNCHANGED session path must succeed: {error}"));
    }
    drop(probe);

    let status = child.wait().expect("the child must exit on client EOF");
    let mut stdout = String::new();
    child
        .stdout
        .take()
        .expect("piped stdout")
        .read_to_string(&mut stdout)
        .expect("read stdout");
    assert!(
        status.success(),
        "the unchanged session child must still exit zero on client EOF. stdout:\n{stdout}"
    );
    assert!(
        !stdout.contains("REPL "),
        "absent `--follower-peer` the child composes a plain SessionNode and must print NO replication \
         report — that byte-identity is what keeps the committed `session-tcp-rt` baseline meaning what \
         it meant. stdout:\n{stdout}"
    );
}
