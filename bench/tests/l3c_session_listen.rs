//! L3.C-1 — `floor --probe session --listen <port>`: the EXTERNAL-NODE mode (the M1 prerequisite), and
//! the `--read-timeout` client deadline (M3), both proven at the wire through the production entry point.
//!
//! # Why the external-node mode exists (design, "NEW: found this session")
//!
//! M1's remedy for the driver-burns-the-quota defect is a TWO-CONTAINER pod: the CFS quota is applied
//! to the `conclave-node` container ONLY, with the busy-spinning driver generous alongside it (same
//! pod ⇒ shared netns ⇒ they reach each other over localhost). But today's `SessionTcpProbe` SPAWNS
//! `conclave-node` as a CHILD PROCESS — and **a driver in container A cannot spawn a process in
//! container B**. So the driver needs a mode where it binds a KNOWN port and awaits a node that
//! somebody ELSE started. Without it, M1's quota isolation cannot be built and every D13 cell is the
//! false refutation M1 describes.
//!
//! # What is proven here (all at the process/wire boundary — no internal field is read)
//!
//!  1. **The default is byte-identical.** Absent `--listen`, `floor --probe session` spawns its own
//!     child exactly as today and prints NO `LISTEN` line. `just ci`'s `session-tcp-rt` diff depends
//!     on that topology being unchanged; a `--listen`-by-default regression would make the committed
//!     baseline unreproducible.
//!  2. **The external mode really works.** With `--listen`, a node this test starts SEPARATELY (the
//!     real `conclave-node` binary — the exact thing the second container runs) is awaited, and a real
//!     measured sweep completes: exit zero, a valid `session-tcp-rt` curve at the requested rate. The
//!     probe verifies every response's `seq` AND that its value equals a driver-local running count,
//!     so a node that did not genuinely append+apply cannot produce a valid curve.
//!  3. **The external mode FAILS CLOSED.** A node that connects and vanishes without handshaking, and
//!     a node that never connects at all, each make `floor` exit NON-ZERO within a bounded wall time —
//!     never a hang, never a fake success (an empty curve reported as a measurement).
//!  4. **The read deadline is real and movable.** Against a node that handshakes and then goes SILENT,
//!     the sweep dies of a lost sample after the client's read deadline — so the WALL TIME of the run
//!     is a direct, portable observation of that deadline. Absent `--read-timeout` it is ~1 s (today's
//!     `READ_TIMEOUT`); with `--read-timeout 8` it is ~8 s. That pair pins BOTH the default and the
//!     override at the process boundary, with no socket-option accessor to fake.
//!
//! # Race-free by construction (zero flaky tests)
//!
//! No fixed port anywhere: the tests pass `--listen 0`, and `floor` prints `LISTEN addr=<ip:port>` with
//! the address it actually bound; the test reads that line from the child's piped stdout (a condition
//! wait against an explicit deadline — never a sleep) and connects to it. Two parallel test binaries
//! therefore cannot collide, and the rendezvous is deterministic.
//!
//! COMPILES TODAY (`CARGO_BIN_EXE_floor`, `CARGO_BIN_EXE_conclave-node`, the `conclave-core` wire codec
//! and the probe's public `SESSION_TOKEN`). Behaviourally INTENDED-RED until Step 3: today
//! `--listen` / `--rates` / `--read-timeout` are "unexpected argument" errors. Test 1 (the default
//! topology) is GREEN at HEAD — it is the regression lock. Every `floor` spawn holds the DEBT-3
//! cross-binary `floor_serial()` lock for the life of the run.

use std::fs::File;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{SocketAddr, TcpStream};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError};
use std::time::{Duration, Instant};

use conclave_bench::drift::{self, RunArtifact};
use conclave_bench::probes::session_tcp::SESSION_TOKEN;
use conclave_core::frame::FRAME_HEADER_LEN;
use conclave_core::session::{REASON_OPEN, TYP_SESSION_CONNECT, encode_event};

#[path = "common/mod.rs"]
mod common;

/// The metric the session layer records under. A literal, so a `--listen` arm wired to the wrong probe
/// (it would emit `tcp-loopback-rt`) is caught.
const SESSION_METRIC: &str = "session-tcp-rt";

/// The single low-anchor rate the SWEEPING tests here pin (design §1). One rate keeps every run short and
/// makes the silent-node wall-clock observation exactly ONE read deadline, not a sum over the grid.
///
/// It is **25**, not the committed grid's 10k, for the DEBT-3 prong-3 (DEBT-13) reason the sibling floor
/// probes carry: at `--n 2000` the 10k anchor is a 0.2 s window with only 4.2 ms of sustain slack — the
/// DANGER ZONE — and MEASURED under 12 CPU spinners it failed **8 of 10** (`without_listen`) and **10 of
/// 10** (`listen_awaits`) runs. A rate sustains iff its sweep overran the window `n/R` by <= 2.04%, so the
/// absorbable slack `(0.0204*n + 1)/R` has ratio `0.0204 + 1/n` to the window — maximised at small `n`.
/// At `--n 5` a 25 ops/s sweep is a 200 ms window carrying **44 ms** of slack (the `conclave-node` peer
/// busy-spins, so it never goes cold), measured 0 failures under 12 spinners. The full derivation lives in
/// `floor_ring_probe.rs::PIPELINE_RATES`. The silent-node tests do not sustain at all (the node never
/// answers, so the first warmup round-trip blocks on the read deadline regardless of the rate), so this
/// value is neutral for them and load-bearing only for the two tests that measure a real round-trip.
const LOW_ANCHOR_RATE: u64 = 25;

/// Samples per rate — deliberately SMALL so the pinned sweep's window `n/R` stays short at the low anchor
/// (at `--n 5, --rates 25` it is 200 ms; at the old `--n 2000` it would be 80 s). `<= SAMPLE_FLOOR`, so
/// `samples_for_rate` collapses to exactly this. Every assertion here is validity/identity, holding for
/// any `n >= 1`; the authoritative percentiles are the D10 recording's. See [`LOW_ANCHOR_RATE`].
const N: u64 = 5;

/// Unrecorded warmup round-trips per rate. Small: the warmup crosses the same real TCP + append/apply
/// path, and against a SILENT node the very FIRST warmup round-trip is the one that hits the read
/// deadline (`measure_rate` returns `LostSample` on a warmup error), so the run's wall time is one
/// deadline regardless of this value.
const WARMUP: u64 = 8;

/// How long the tests wait for `floor` to print its `LISTEN addr=` line. Generous (a cold `floor`
/// process start under a parallel suite), and it is a CONDITION wait against a deadline, not a sleep.
const LISTEN_LINE_TIMEOUT: Duration = Duration::from_secs(30);

/// How long the tests wait for `floor` to exit. Any test that hits this has caught the exact defect it
/// is guarding: a `floor` that HANGS instead of failing closed.
const FLOOR_EXIT_TIMEOUT: Duration = Duration::from_secs(60);

/// Poll interval while waiting for a spawned process to exit (bounded condition wait, never a sleep as
/// synchronisation — the loop's exit condition is `try_wait`, the sleep only paces the polling).
const POLL: Duration = Duration::from_millis(20);

/// A `floor` child spawned with piped stdout, plus the machinery to observe it line-by-line.
struct FloorRun {
    child: Child,
    lines: Receiver<String>,
    stderr_path: PathBuf,
    started: Instant,
}

impl FloorRun {
    /// Wait (against an explicit deadline) for the `LISTEN addr=<ip:port>` line and return the address
    /// `floor` actually bound. Panics with the lines seen so far if it never arrives — a `--listen`
    /// implementation that binds silently gives the operator (and the node container) no way to find
    /// the port, so the line is part of the contract, not a nicety.
    fn listen_addr(&mut self) -> SocketAddr {
        let deadline = Instant::now() + LISTEN_LINE_TIMEOUT;
        let mut seen: Vec<String> = Vec::new();
        loop {
            let remaining = deadline.saturating_duration_since(Instant::now());
            match self.lines.recv_timeout(remaining) {
                Ok(line) => {
                    if let Some(addr) = line.strip_prefix("LISTEN addr=") {
                        return addr.trim().parse::<SocketAddr>().unwrap_or_else(|e| {
                            panic!("floor's LISTEN line must carry a parseable socket address: {line:?}: {e}")
                        });
                    }
                    seen.push(line);
                }
                Err(RecvTimeoutError::Timeout) => panic!(
                    "floor --listen must print `LISTEN addr=<ip:port>` with the address it bound, before \
                     awaiting the external node (the node container has no other way to find the port). \
                     Waited {LISTEN_LINE_TIMEOUT:?}; lines seen: {seen:#?}"
                ),
                Err(RecvTimeoutError::Disconnected) => panic!(
                    "floor exited before printing a `LISTEN addr=` line; lines seen: {seen:#?}\nstderr:\n{}",
                    self.stderr()
                ),
            }
        }
    }

    /// Block until the process exits (bounded); returns `(success, elapsed)`. A `floor` still running at
    /// [`FLOOR_EXIT_TIMEOUT`] is KILLED and the test fails — that is the "never hangs forever" tooth.
    fn wait(&mut self) -> (bool, Duration) {
        let deadline = Instant::now() + FLOOR_EXIT_TIMEOUT;
        loop {
            match self
                .child
                .try_wait()
                .expect("try_wait on the floor child must not fail")
            {
                Some(status) => return (status.success(), self.started.elapsed()),
                None if Instant::now() >= deadline => {
                    let _ = self.child.kill();
                    let _ = self.child.wait();
                    panic!(
                        "floor did not exit within {FLOOR_EXIT_TIMEOUT:?} — the external-node mode must \
                         FAIL CLOSED against a node that never arrives, never hang; stderr:\n{}",
                        self.stderr()
                    );
                }
                None => std::thread::sleep(POLL),
            }
        }
    }

    /// Every line `floor` printed (drained after exit).
    fn drained_lines(&self) -> Vec<String> {
        self.lines.try_iter().collect()
    }

    /// The child's stderr (redirected to a file so stdout can be streamed line-by-line).
    fn stderr(&self) -> String {
        std::fs::read_to_string(&self.stderr_path).unwrap_or_default()
    }
}

impl Drop for FloorRun {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
        let _ = std::fs::remove_file(&self.stderr_path);
    }
}

/// Spawn `floor` with `args`, streaming stdout through a channel (so the `LISTEN` line can be observed
/// while the process is still running) and stderr to a temp file.
fn spawn_floor(args: &[String], tag: &str) -> FloorRun {
    let stderr_path = std::env::temp_dir().join(format!("conclave-l3c-listen-{}-{tag}.err", std::process::id()));
    let stderr = File::create(&stderr_path).expect("stderr capture file must be creatable");
    let mut child = Command::new(env!("CARGO_BIN_EXE_floor"))
        .args(args)
        .stdout(Stdio::piped())
        .stderr(Stdio::from(stderr))
        .spawn()
        .expect("floor binary must be invocable");

    let stdout = child.stdout.take().expect("floor stdout was piped");
    let (tx, lines) = mpsc::channel();
    std::thread::spawn(move || {
        for line in BufReader::new(stdout).lines().map_while(Result::ok) {
            if tx.send(line).is_err() {
                return;
            }
        }
    });

    FloorRun {
        child,
        lines,
        stderr_path,
        started: Instant::now(),
    }
}

/// The `floor --probe session --listen 0 --rates <LOW_ANCHOR_RATE>` argument vector.
fn listen_args(out: &Path, tag: &str, extra: &[&str]) -> Vec<String> {
    let mut args = vec![
        "--probe".to_string(),
        "session".to_string(),
        "--listen".to_string(),
        "0".to_string(),
        "--rates".to_string(),
        LOW_ANCHOR_RATE.to_string(),
        "--out".to_string(),
        out.to_string_lossy().into_owned(),
        "--n".to_string(),
        N.to_string(),
        "--warmup".to_string(),
        WARMUP.to_string(),
        "--env-note".to_string(),
        format!("l3c-1-listen {tag}"),
        "--run".to_string(),
        format!("l3c-1-{tag}"),
    ];
    args.extend(extra.iter().map(|s| (*s).to_string()));
    args
}

fn out_path(tag: &str) -> PathBuf {
    std::env::temp_dir().join(format!("conclave-l3c-listen-{}-{tag}.json", std::process::id()))
}

/// Read one wire frame (`(typ, payload)`) from a stream; `None` on EOF.
fn read_frame(stream: &mut TcpStream) -> Option<(u8, Vec<u8>)> {
    let mut header = [0u8; FRAME_HEADER_LEN];
    stream.read_exact(&mut header).ok()?;
    let len = i32::from_le_bytes([header[0], header[1], header[2], header[3]]) as usize;
    assert!(
        len >= FRAME_HEADER_LEN,
        "a wire frame's declared length must include its header; got {len}"
    );
    let mut payload = vec![0u8; len - FRAME_HEADER_LEN];
    stream.read_exact(&mut payload).ok()?;
    Some((header[5], payload))
}

/// Act as the EXTERNAL NODE's session half: connect to the address `floor --listen` bound, accept the
/// driver's `SESSION_CONNECT` (asserting it presented the known D15 token — so this peer cannot be
/// satisfied by a driver that skipped the fail-closed handshake), and reply `SESSION_EVENT{OPEN}`.
///
/// The returned stream is then held SILENT: the peer never answers a `SESSION_COMMAND`, which is what
/// makes the client's read deadline observable as wall-clock time.
fn connect_as_silent_node(addr: SocketAddr) -> TcpStream {
    let mut stream = TcpStream::connect(addr).expect("the external node must be able to connect to floor's listener");
    stream.set_nodelay(true).unwrap();

    let (typ, credentials) = read_frame(&mut stream).expect("the driver must send a frame after accepting");
    assert_eq!(
        typ, TYP_SESSION_CONNECT,
        "the driver's first frame on a fresh connection must be SESSION_CONNECT (the D15 fail-closed handshake)"
    );
    assert_eq!(
        credentials, SESSION_TOKEN,
        "the driver must present the known D15 token in SESSION_CONNECT"
    );
    stream.write_all(&encode_event(1, REASON_OPEN)).unwrap();
    stream.flush().unwrap();
    stream
}

/// PROVES (THE ADDITIVITY ORACLE for the session TOPOLOGY): absent `--listen`, `floor --probe session`
/// behaves EXACTLY as it does today — it spawns its OWN `conclave-node` child on an ephemeral loopback
/// port, completes a real sweep, exits zero, and prints NO `LISTEN` line.
///
/// SUBJECT vs GRID: the subject is the spawn-a-child TOPOLOGY (own child, no `LISTEN` line, a valid
/// curve), so the sweep is pinned to the low anchor for load headroom (DEBT-13); the committed offered-
/// rate GRID that topology sweeps is locked, load-independently, by
/// `floor_session_probe::floor_session_sweeps_the_committed_grid_unchanged_when_rates_is_absent`.
///
/// ANTI-FAKE: `just ci`'s `session-tcp-rt` diff is recorded through the spawn-a-child topology. An
/// implementer who makes the external mode the default (or who always binds a listener and waits)
/// either hangs here or prints a `LISTEN` line, and this fails. The `metric` assertion catches a
/// `--probe session` arm re-wired while the flag was added. The regression lock the rest of the slice
/// must not break.
#[test]
fn floor_session_without_listen_still_spawns_its_own_node_and_prints_no_listen_line() {
    let _serial = common::floor_serial();
    let out = out_path("default-spawn");
    let mut run = spawn_floor(
        &[
            "--probe".to_string(),
            "session".to_string(),
            // Pin the low anchor (DEBT-13): the SUBJECT is the spawn-a-child TOPOLOGY (no --listen, no
            // LISTEN line, a valid curve), NOT the committed grid — which is locked load-independently by
            // `floor_session_probe::floor_session_sweeps_the_committed_grid_unchanged_when_rates_is_absent`.
            // Sweeping the committed grid here made this assert `success` on a rate the loaded box cannot
            // hold (measured 8/10 FAILED under 12 spinners); the anchor carries 44 ms of slack.
            "--rates".to_string(),
            LOW_ANCHOR_RATE.to_string(),
            "--out".to_string(),
            out.to_string_lossy().into_owned(),
            "--n".to_string(),
            N.to_string(),
            "--env-note".to_string(),
            "l3c-1-default-spawn".to_string(),
            "--run".to_string(),
            "l3c-1-default-spawn".to_string(),
        ],
        "default-spawn",
    );
    let (success, _elapsed) = run.wait();
    let printed = run.drained_lines();
    assert!(
        success,
        "floor --probe session (no --listen) must still spawn its own node and exit zero; stdout:\n{printed:#?}\nstderr:\n{}",
        run.stderr()
    );
    assert!(
        !printed.iter().any(|line| line.starts_with("LISTEN ")),
        "absent --listen, floor must NOT bind an external-node listener (the committed session-tcp-rt \
         baseline is recorded through the spawn-a-child topology); stdout:\n{printed:#?}"
    );

    let artifact: RunArtifact = drift::load(&out).expect("floor must write a loadable artifact");
    let _ = std::fs::remove_file(&out);
    assert_eq!(
        artifact.metric, SESSION_METRIC,
        "the session arm must record session-tcp-rt"
    );
    assert!(
        artifact.valid,
        "the default session sweep must still produce a valid curve"
    );
}

/// PROVES (M1's prerequisite, THE DELIVERABLE): `--listen <port>` binds a listener, announces the bound
/// address, awaits a node started by SOMEONE ELSE (here: the real `conclave-node` binary, exactly what
/// the second container runs), and then measures a REAL round-trip through it — exit zero, a valid
/// `session-tcp-rt` curve at the offered rate `--rates` asked for.
///
/// ANTI-FAKE, three ways a stub cannot pass:
///  * The node is a process THIS TEST started, with no parent/child relationship to `floor` — so a
///    `--listen` arm that quietly falls back to spawning its own child would leave OUR node hanging on
///    an unaccepted connection while `floor` measured its own, and the `LISTEN addr=` line it must
///    print first (which our node connects to) would have nothing behind it.
///  * `SessionTcpProbe::round_trip` verifies every response against a driver-local running count
///    (transform-UNAWARE), so a `valid:true` curve is only possible if each command genuinely crossed
///    the socket, was appended, applied, and answered with the post-apply value. An echo, a canned
///    response, or a node that skipped the apply produces a lost sample and an INVALID run.
///  * The curve's single offered rate must be the one `--rates` named — pinning the two new flags
///    together in the composition L3.C actually uses.
#[test]
fn floor_session_listen_awaits_an_externally_started_node_and_measures_a_real_round_trip() {
    let _serial = common::floor_serial();
    let out = out_path("external-node");
    let mut run = spawn_floor(&listen_args(&out, "external-node", &[]), "external-node");
    let addr = run.listen_addr();

    // The SECOND CONTAINER's node: a process floor did not spawn and cannot control.
    let mut node = Command::new(env!("CARGO_BIN_EXE_conclave-node"))
        .args(["--connect", &addr.to_string()])
        .spawn()
        .expect("conclave-node binary must be invocable");

    let (success, _elapsed) = run.wait();
    let printed = run.drained_lines();
    let _ = node.wait();

    assert!(
        success,
        "floor --probe session --listen must complete a real sweep against an EXTERNALLY started node \
         and exit zero; stdout:\n{printed:#?}\nstderr:\n{}",
        run.stderr()
    );

    let artifact: RunArtifact = drift::load(&out)
        .unwrap_or_else(|e| panic!("floor --listen must write the same loadable artifact the spawn path does: {e:?}"));
    let _ = std::fs::remove_file(&out);

    assert_eq!(
        artifact.metric, SESSION_METRIC,
        "the external-node sweep must record session-tcp-rt (not the tcp/log floors)"
    );
    assert!(
        artifact.valid,
        "the external-node sweep must produce a VALID curve — every response is checked against a \
         driver-local running count, so a valid curve proves the round-trips crossed the real node's \
         append+apply"
    );
    let rates: Vec<u64> = artifact.curve.iter().map(|p| p.offered_ops_per_sec).collect();
    assert_eq!(
        rates,
        vec![LOW_ANCHOR_RATE],
        "the external-node sweep must measure exactly the offered rate --rates named"
    );
}

/// PROVES (fail-closed, the pod's node-container-crashed case): with `--listen`, a `floor` whose node
/// NEVER arrives exits NON-ZERO within a bounded wall time — it neither hangs forever nor reports a
/// fake success.
///
/// `--listen-timeout <secs>` bounds the wait (default 30 s — generous enough for a second container's
/// image pull, short enough that a stuck pod fails visibly). The test passes 2 s so the suite is fast;
/// the bound itself is the property.
///
/// ANTI-FAKE: a `floor` that blocks in `accept()` forever is killed by [`FLOOR_EXIT_TIMEOUT`] and the
/// test panics naming exactly that. A `floor` that gives up but exits ZERO (writing an empty-curve
/// artifact and calling it a measurement — the "plausible number that means NOTHING" this whole slice
/// exists to prevent) fails the exit-code assertion AND the no-RUN-VALID assertion.
#[test]
fn floor_session_listen_fails_closed_when_no_external_node_ever_connects() {
    let _serial = common::floor_serial();
    let out = out_path("no-node");
    let _ = std::fs::remove_file(&out);
    let mut run = spawn_floor(&listen_args(&out, "no-node", &["--listen-timeout", "2"]), "no-node");
    let _addr = run.listen_addr();

    // Nobody ever connects.
    let (success, elapsed) = run.wait();
    let printed = run.drained_lines();

    assert!(
        !success,
        "floor --listen with no node must exit NON-ZERO — an unmeasured cell must never be reported as \
         a successful run; stdout:\n{printed:#?}\nstderr:\n{}",
        run.stderr()
    );
    assert!(
        !printed.iter().any(|line| line.starts_with("RUN VALID ")),
        "a floor that never got a node must not print a RUN VALID line; stdout:\n{printed:#?}"
    );
    assert!(
        elapsed < Duration::from_secs(20),
        "--listen-timeout 2 must bound the wait; the run took {elapsed:?}"
    );
    assert!(
        !out.exists(),
        "a floor that never measured anything must not leave an artifact behind for the differ to read"
    );
}

/// PROVES (fail-closed, the half-open case): a peer that CONNECTS to the listener and then vanishes
/// without completing the D15 `SESSION_CONNECT` handshake makes `floor` exit NON-ZERO — the accepted
/// connection is not mistaken for a working node.
///
/// ANTI-FAKE: this is the case a naive `--listen` implementation gets wrong (accept ⇒ assume ready).
/// It is also fully deterministic — no deadline is involved, the peer's close is an immediate EOF — so
/// it costs the suite nothing and cannot flake.
#[test]
fn floor_session_listen_fails_closed_when_the_external_node_never_completes_the_handshake() {
    let _serial = common::floor_serial();
    let out = out_path("half-open");
    let _ = std::fs::remove_file(&out);
    let mut run = spawn_floor(&listen_args(&out, "half-open", &[]), "half-open");
    let addr = run.listen_addr();

    // Connect and immediately drop — a node that died between `connect` and its first frame.
    drop(TcpStream::connect(addr).expect("connecting to floor's listener must succeed"));

    let (success, _elapsed) = run.wait();
    let printed = run.drained_lines();
    let _ = std::fs::remove_file(&out);

    assert!(
        !success,
        "a peer that connects and vanishes without the SESSION_CONNECT handshake must fail floor's \
         construction CLOSED; stdout:\n{printed:#?}\nstderr:\n{}",
        run.stderr()
    );
    assert!(
        !printed.iter().any(|line| line.starts_with("RUN VALID ")),
        "no RUN VALID line may be printed for a session that never opened; stdout:\n{printed:#?}"
    );
}

/// PROVES (M3, THE DEFAULT half): absent `--read-timeout`, the session client's read deadline is still
/// ~1 second — today's `READ_TIMEOUT`, the value every committed `session-tcp-rt` number was recorded
/// under.
///
/// The observation is the RUN'S WALL TIME against a node that handshakes and then goes SILENT: the
/// first warmup round-trip blocks in `read_exact` until the deadline fires, `measure_rate` records a
/// `LostSample`, the single rate is invalid, the curve is empty, and `floor` exits non-zero. So the
/// elapsed time IS the deadline — a portable observation with no socket-option accessor to fake (a
/// `fn read_timeout() -> Duration` getter would be trivially stubbed; kernel time is not).
///
/// ANTI-FAKE: the lower bound (≥ 0.5 s) catches an implementation that dropped the read deadline
/// altogether and errored instantly (or set a non-blocking socket); the upper bound (≤ 5 s) catches
/// one that quietly raised the default — which would change what every committed session number means.
/// Together with the override test below, the pair pins the default AND proves the flag moves it.
#[test]
fn floor_session_default_read_deadline_is_one_second_against_a_silent_node() {
    let _serial = common::floor_serial();
    let out = out_path("deadline-default");
    let _ = std::fs::remove_file(&out);
    let mut run = spawn_floor(&listen_args(&out, "deadline-default", &[]), "deadline-default");
    let addr = run.listen_addr();

    let _silent = connect_as_silent_node(addr);
    let (success, elapsed) = run.wait();
    let printed = run.drained_lines();
    let _ = std::fs::remove_file(&out);

    assert!(
        !success,
        "a silent node must make the sweep a LostSample run (empty curve ⇒ non-zero exit), never a \
         hang and never a pass; stdout:\n{printed:#?}\nstderr:\n{}",
        run.stderr()
    );
    assert!(
        elapsed >= Duration::from_millis(500),
        "the client must WAIT on its read deadline before declaring a lost sample; the run took \
         {elapsed:?}, which means no read deadline was applied at all (an instant error would delete \
         every throttle stall L3.C came to measure)"
    );
    assert!(
        elapsed <= Duration::from_secs(5),
        "absent --read-timeout the deadline must still be the committed 1 s (a silently raised default \
         changes what every recorded session-tcp-rt number means); the run took {elapsed:?}"
    );
}

/// PROVES (M3, THE OVERRIDE half): `--read-timeout <secs>` really moves the session client's read
/// deadline — the fix for "a >1 s throttle stall becomes a LostSample that VOIDS THE WHOLE RATE,
/// deleting the exact tail we came to measure".
///
/// Same silent-node instrument: with `--read-timeout 8` the run must take ~8 s instead of ~1 s.
///
/// ANTI-FAKE: a `floor` that parses `--read-timeout` and never passes it to the probe (the phantom
/// wiring an accessor-based test would happily bless) still dies at 1 s and fails the ≥ 6 s bound. The
/// margins are wide (6 s vs an expected 8 s; the default arm asserts ≤ 5 s), so a loaded box cannot
/// flip the verdict — the two arms are separated by 7 seconds of kernel-timed wall clock.
#[test]
fn floor_session_read_timeout_flag_moves_the_client_deadline() {
    let _serial = common::floor_serial();
    let out = out_path("deadline-override");
    let _ = std::fs::remove_file(&out);
    let mut run = spawn_floor(
        &listen_args(&out, "deadline-override", &["--read-timeout", "8"]),
        "deadline-override",
    );
    let addr = run.listen_addr();

    let _silent = connect_as_silent_node(addr);
    let (success, elapsed) = run.wait();
    let printed = run.drained_lines();
    let _ = std::fs::remove_file(&out);

    assert!(
        !success,
        "a silent node must still make the sweep fail closed; stdout:\n{printed:#?}\nstderr:\n{}",
        run.stderr()
    );
    assert!(
        elapsed >= Duration::from_secs(6),
        "--read-timeout 8 must reach the SOCKET, not just the argument parser: the client must wait ~8 s \
         for the missing reply. The run took {elapsed:?} — i.e. the flag was parsed and dropped, and \
         every >1 s throttle stall in a pod would still void its whole rate (M3 unfixed)"
    );
    assert!(
        elapsed <= Duration::from_secs(30),
        "the run must still be bounded by the requested deadline; it took {elapsed:?}"
    );
}
