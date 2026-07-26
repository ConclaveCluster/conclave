#![cfg(unix)]
//! L4.1b **AC6** — the STATEFUL box-B follower peer and the CROSS-PROCESS CAPACITY ORACLE
//! (`deploy/l4/L4.1b-RIG-DESIGN.md` §3 "the cross-process capacity oracle", §4, §6 AC6).
//!
//! `tcp-echo` is stateless and cannot serve the replication leg: box B needs a real `FollowerNode`. And
//! the launcher passing `--log-capacity` to BOTH ends is a *shell* agreement, not an executable one —
//! CLAUDE.md rule 7's exact gap. If box B's region is smaller than the sweep needs, `ReplError::Overflow`
//! fails the follower closed MID-SWEEP and burns a paid cell. So the follower ANNOUNCES its region
//! capacity in its preamble and the rig REFUSES to start a sweep whose required bytes exceed it: two
//! processes, one arithmetic, checked by code BEFORE any measurement.
//!
//! # The contract these tests IMPOSE on the implementer
//!
//! A new binary `bench/src/bin/conclave-follower.rs` (box B — the stateful peer):
//!
//! ```text
//! conclave-follower --listen <ip:port> [--count <N>] [--log-capacity <bytes>] [--accept-timeout <secs>]
//!                    [--idle <spin|backoff>]
//! ```
//!
//! It binds `--listen` (the WILDCARD refused, like `tcp-echo --listen`), prints `LISTEN addr=<ip:port>`
//! and `LISTEN identity …` on stdout BEFORE it blocks, then runs a re-accept loop of EXACTLY `--count`
//! iterations (default 1). Per accepted connection it writes the two bench-layer preamble lines — the
//! identity line, then the CAPACITY line — **before** constructing a FRESH `FollowerNode` (whose
//! constructor sends `REPL_JOIN {0,0}`, design §C4's fresh-per-connection production shape), and serves
//! that follower until EOF. Zero bytes of D20 wire change: the preamble is bench-layer, ahead of the
//! `FollowerLink`.
//!
//! In `conclave_bench::probes::repl`:
//!
//! ```ignore
//! /// The follower's capacity announcement — a NEWLINE-TERMINATED second preamble line.
//! pub fn render_capacity_preamble(capacity_bytes: usize) -> String;
//! /// The rig's consumer of that line; FAIL-CLOSED on a missing/garbled field (never a default).
//! pub fn parse_capacity_preamble(line: &str) -> std::io::Result<usize>;
//! /// The bytes the WHOLE sweep appends: `sum_rates (warmup + samples_for_rate(rate, n)) * 24 + slack`
//! /// (the `session_log_capacity_for_sweep` discipline — the log never wraps and `LogFull` is terminal).
//! pub fn repl_log_capacity_for_sweep(rates: &[u64], n_ceiling: u64, warmup: u64) -> usize;
//!
//! impl ReplAckProbe {
//!     /// REFUSES (an `Err`, before any measurement) when the peer announces a capacity below
//!     /// `required_bytes`.
//!     pub fn connect_to_peer(peer: SocketAddr, required_bytes: usize, connect_timeout: Duration)
//!         -> std::io::Result<ReplAckProbe>;
//! }
//! ```
//!
//! # The anti-fake axes
//!
//!  1. **RULE 3 — the REAL producer feeds the REAL consumer.** The codec round-trip drives
//!     `render_capacity_preamble` into `parse_capacity_preamble`, never two hand-written fixtures; and
//!     the e2e arm drives the REAL `conclave-follower` BINARY's bytes into the REAL rig across a socket.
//!  2. **A DIFFERENTIAL, not a one-sided refusal.** The same invocation with a SUFFICIENT announcement
//!     measures; only the announced number differs. A rig that always refused would fail the control.
//!  3. **REFUSED *BEFORE* MEASURING** is asserted by the absence of any `RUN` line and of the artifact
//!     file — a fallback-to-default sweep would print `RUN` lines even when it clipped.
//!  4. **The announcement is entangled with the real region**, not a constant: the announced value tracks
//!     `--log-capacity` across two different values in the same test.
//!  5. **The RE-ACCEPT LOOP is driven with `--count > 1`**, because that is the shape the launcher uses
//!     (one box-B process across `1 warmup + M measured` connections) and the fresh-per-connection
//!     requirement is INVISIBLE at `--count 1`: a peer that builds ONE `Follower` outside the accept loop
//!     passes every single-connection test and then forks byte-identity — or overflows — on the SECOND
//!     run of a PAID pair. The two connections carry DIFFERENT sample counts so the reuse is observably
//!     WRONG, not merely larger.
//!
//! This file was written INTENDED-RED, before `conclave_bench::probes::repl` and the
//! `conclave-follower` binary existed. Both SHIPPED with L4.1b Commit A; the note is past tense, kept
//! for the red-first provenance.

use std::io::{BufRead, BufReader};
use std::net::{SocketAddr, TcpStream};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdout, Command, Stdio};
use std::time::{Duration, Instant};

use conclave_bench::drift;
use conclave_bench::harness::samples_for_rate;
use conclave_bench::pipelined::PipelinedProbe;
use conclave_bench::probes::repl::{
    REPL_ACK_LOOPBACK_METRIC, ReplAckProbe, check_log_capacity, parse_capacity_preamble, render_capacity_preamble,
    repl_log_capacity_for_sweep,
};

// The cross-binary `floor` spawn serializer (DEBT-3, prong 2): this file is a NEW `CARGO_BIN_EXE_floor`
// spawn site, so it MUST take the lock or the "at most one floor at a time" invariant is falsified.
#[path = "common/mod.rs"]
mod common;

/// One appended sample is a 24-byte DATA frame (8-byte header + 16-byte command record), already
/// 8-aligned — the per-sample append size the capacity arithmetic on BOTH ends must agree on. A literal,
/// so the sizing oracle below does not read back the constant it is pinning.
const COMMAND_FRAME_BYTES: usize = 24;

/// The E2E offered-rate anchor: the robust low pair the whole `floor_*_probe` family uses (a 400 ms /
/// 200 ms window carrying ~110 ms / ~44 ms of sustain slack), so these tests prove ROUTING and REFUSAL
/// rather than the dev box's throughput.
const PIPELINE_RATES: &str = "10,25";
/// [`PIPELINE_RATES`] as a slice, for the capacity arithmetic.
const PIPELINE_RATES_GRID: &[u64] = &[10, 25];
/// Per-rate sample ceiling for the E2E arms — small, since every assertion here is an identity or a
/// presence property that holds for any `n >= 1`.
const N: u64 = 5;

/// How long the follower waits for the rig, and the rig for the follower. Generous; only bounds a
/// genuinely broken rendezvous.
const RENDEZVOUS_TIMEOUT: Duration = Duration::from_secs(10);

/// How long a follower process is waited on before the test calls it a hang. Generous, and it is a
/// DEADLINE on a condition wait, never a sleep-and-hope.
const EXIT_TIMEOUT: Duration = Duration::from_secs(20);

/// The per-accept deadline used by the SHORT arm of the exact-`--count` contract, where the point is that
/// the follower is still waiting for a connection that never comes. Short so the test costs seconds.
const SHORT_ACCEPT_TIMEOUT: Duration = Duration::from_secs(3);

/// Poll backoff between `try_wait` checks — a POLL interval, not a synchronization sleep.
const EXIT_POLL_INTERVAL: Duration = Duration::from_millis(5);

// ─── AC6a — the preamble codec: REAL producer -> REAL consumer (rule 3) ──────────────────────────────────

/// PROVES (**AC6**, rule 3): the follower's capacity announcement round-trips through the REAL producer
/// and the REAL consumer for every capacity the campaign can ask for, and the consumer FAILS CLOSED on a
/// malformed line.
///
/// ANTI-FAKE: the input to `parse_capacity_preamble` is always `render_capacity_preamble`'s own output —
/// never a hand-written fixture on one side, which is the "both halves tested against each other's
/// mirror" pattern that validates nothing (rule 3). The fail-closed cases prove the parse refuses on
/// STRUCTURE rather than defaulting: a default here would be the whole oracle silently disabled, since a
/// zero/absent announcement would either refuse every sweep or admit every one.
#[test]
fn the_capacity_preamble_round_trips_through_the_real_producer_and_consumer() {
    for capacity in [8usize, 4096, 65_536, 3_000_000, 512 * 1024 * 1024] {
        let line = render_capacity_preamble(capacity);
        assert!(
            line.ends_with('\n'),
            "the capacity announcement must be a NEWLINE-TERMINATED line so the rig reads exactly one \
             bounded line and leaves the D20 wire stream untouched; got {line:?}"
        );
        let parsed = parse_capacity_preamble(&line).expect("the producer's own output must parse (rule 3)");
        assert_eq!(
            parsed, capacity,
            "render -> parse must return the SAME capacity; got {parsed} for {capacity} (line {line:?})"
        );
    }

    for malformed in [
        "",
        "\n",
        "capacity\n",
        "capacity=\n",
        "capacity=not-a-number\n",
        "identity instance=i-0abc az=use1\n",
        "capacity=-1\n",
    ] {
        assert!(
            parse_capacity_preamble(malformed).is_err(),
            "a malformed capacity preamble must FAIL CLOSED (a non-conforming peer is not a measurable \
             venue) — never default to a benign number, which would silently disable the whole \
             cross-process oracle; {malformed:?} was accepted"
        );
    }
}

/// PROVES (**AC6**, the sizing arithmetic both ends must agree on — rule 7): the sweep's required bytes
/// are at least the whole sweep's appends, computed from the SAME per-rate sample budget the engine uses.
///
/// ANTI-FAKE: the expectation is derived INDEPENDENTLY here, from the public `samples_for_rate` (DEBT-4)
/// and the 24-byte frame literal — not read back from the function under test. A sizing that forgot the
/// warmup, used a wrong frame size, or ignored the per-rate budget under-sizes BOTH the leader's
/// never-wrapping log (terminal `LogFull`) and box B's region (`ReplError::Overflow` mid-sweep), which is
/// exactly the paid-cell burn this oracle exists to prevent.
#[test]
fn the_sweep_capacity_requirement_covers_every_appended_frame_of_the_whole_sweep() {
    // A campaign-shaped grid beside the E2E anchor: the same band the committed cross-node floor was
    // recorded over, so the sizing is exercised at a realistic per-rate sample budget too.
    const CAMPAIGN_SHAPED_GRID: &[u64] = &[1_000, 3_000, 6_000, 10_000];
    for (rates, ceiling, warmup) in [
        (PIPELINE_RATES_GRID, N, 0u64),
        (PIPELINE_RATES_GRID, N, 512u64),
        (CAMPAIGN_SHAPED_GRID, 200_000u64, 512u64),
    ] {
        let appends: u64 = rates.iter().map(|&rate| warmup + samples_for_rate(rate, ceiling)).sum();
        let minimum = appends as usize * COMMAND_FRAME_BYTES;
        let required = repl_log_capacity_for_sweep(rates, ceiling, warmup);
        assert!(
            required >= minimum,
            "the sweep over {rates:?} (ceiling {ceiling}, warmup {warmup}) appends {appends} frames = \
             {minimum} bytes, so the required capacity must be at least that; got {required}. The log \
             NEVER wraps and `LogFull` is terminal, and box B's region must be at least as large or \
             `ReplError::Overflow` fails it closed mid-sweep (design §3 sizing)"
        );
    }
}

// ─── AC6b — the cross-process oracle, END TO END through the production entry point ──────────────────────

/// The `conclave-follower` child plus the address it announced. Killed on drop so no peer leaks.
struct FollowerPeer {
    child: Child,
    addr: SocketAddr,
    /// The child's stdout reader, KEPT ALIVE for the peer's whole lifetime and never read again.
    ///
    /// ★ Load-bearing, and not obvious: ★ dropping it closes the pipe's READ end, and the follower's very
    /// next stdout write — the `LISTEN identity …` line it prints after the address — would then take
    /// SIGPIPE and kill the peer mid-test. Rust resets SIGPIPE to its default (terminate) in a spawned
    /// child, so this is a real death, not a swallowed error, and it would surface as a mysterious
    /// connect failure in whichever test happened to race it.
    _stdout: BufReader<ChildStdout>,
}

impl FollowerPeer {
    /// Wait for the follower process to exit within `timeout`, returning `Some(success)` — or `None` if it
    /// is STILL RUNNING at the deadline. A bounded condition wait, never a fixed sleep.
    fn wait_for_exit(mut self, timeout: Duration) -> Option<bool> {
        let deadline = Instant::now() + timeout;
        loop {
            match self.child.try_wait().expect("try_wait on the follower peer") {
                Some(status) => return Some(status.success()),
                None if Instant::now() >= deadline => return None,
                None => std::thread::sleep(EXIT_POLL_INTERVAL),
            }
        }
    }
}

impl Drop for FollowerPeer {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

/// Spawn the REAL `conclave-follower` binary on an ephemeral loopback port and read back the
/// `LISTEN addr=…` line it announces BEFORE it blocks (an ephemeral port has no other way of reaching
/// the driver — the `tcp-echo --listen` precedent).
fn spawn_follower_peer(log_capacity: usize, count: u64) -> FollowerPeer {
    spawn_follower_peer_with(log_capacity, count, RENDEZVOUS_TIMEOUT)
}

/// [`spawn_follower_peer`] with an explicit PER-ACCEPT deadline. The launcher gives box B a generous
/// `--accept-timeout` that must cover the cold box's boot before the FIRST connection and the re-bind gap
/// before each LATER one (`measure-cloud-pair.sh`'s `ACCEPT_TIMEOUT_SECS`), so the flag bounds EVERY accept in the
/// re-accept loop — which is what the short arm of the exact-`--count` contract relies on.
fn spawn_follower_peer_with(log_capacity: usize, count: u64, accept_timeout: Duration) -> FollowerPeer {
    let mut child = Command::new(env!("CARGO_BIN_EXE_conclave-follower"))
        .args([
            "--listen",
            "127.0.0.1:0",
            "--count",
            &count.to_string(),
            "--log-capacity",
            &log_capacity.to_string(),
            "--accept-timeout",
            &accept_timeout.as_secs().to_string(),
        ])
        .stdout(Stdio::piped())
        .spawn()
        .expect("the conclave-follower binary must be spawnable");

    let stdout = child.stdout.take().expect("piped stdout");
    let mut reader = BufReader::new(stdout);
    let mut line = String::new();
    reader
        .read_line(&mut line)
        .expect("conclave-follower must announce its bound address before it blocks");
    let addr = line
        .trim()
        .strip_prefix("LISTEN addr=")
        .unwrap_or_else(|| {
            panic!("conclave-follower's FIRST stdout line must be `LISTEN addr=<ip:port>`; got {line:?}")
        })
        .parse::<SocketAddr>()
        .expect("the announced address must parse");
    FollowerPeer {
        child,
        addr,
        _stdout: reader,
    }
}

/// Drive ONE complete rig connection against the follower at `peer`: connect (consuming the preamble),
/// offer `samples` frames, and pump until the follower's acked frontier reaches this connection's OWN
/// target. Returns the FIRST observed frontier at or above that target.
///
/// A fresh follower can never ack beyond the bytes it has received, so for a correct implementation the
/// returned value is EXACTLY `samples * 24`. That is what makes the equality assertions at the call sites
/// discriminate a fresh per-connection follower from a carried-over one.
fn drive_one_connection(peer: SocketAddr, required_bytes: usize, samples: u64) -> u64 {
    let mut probe = ReplAckProbe::connect_to_peer(peer, required_bytes, RENDEZVOUS_TIMEOUT)
        .expect("the rig must connect to the follower peer and consume its preamble");
    let target = samples * COMMAND_FRAME_BYTES as u64;
    for index in 0..samples {
        probe
            .offer()
            .unwrap_or_else(|error| panic!("offer {index} must append: {error}"));
    }
    let deadline = Instant::now() + RENDEZVOUS_TIMEOUT;
    loop {
        let frontier = probe
            .poll_completions()
            .expect("the rig must pump the replication duties without error");
        if frontier >= target {
            return frontier;
        }
        assert!(
            Instant::now() < deadline,
            "the follower never acked this connection's {samples} frames ({target} bytes) within \
             {RENDEZVOUS_TIMEOUT:?}; last observed frontier {frontier}. Either it never JOINed, or it \
             re-JOINed at a position CARRIED OVER from an earlier connection — which the leader's fresh \
             log refuses as PositionOutOfRange, closing the link and starving the ack (design §C4: \
             production reconnect at L4 is a FRESH FollowerNode joining at {{0,0}})"
        );
    }
}

/// A unique `floor --out` path, keyed by test tag + pid.
fn out_path(tag: &str) -> PathBuf {
    std::env::temp_dir().join(format!("conclave-l41b-follower-{}-{tag}.json", std::process::id()))
}

/// Run `floor --probe repl --peer <addr>` exactly as the launcher does, over the robust E2E anchor.
fn run_floor_repl(peer: SocketAddr, out: &Path, run_id: &str) -> std::process::Output {
    Command::new(env!("CARGO_BIN_EXE_floor"))
        .args([
            "--probe",
            "repl",
            "--peer",
            &peer.to_string(),
            "--rates",
            PIPELINE_RATES,
            "--out",
            out.to_str().unwrap(),
            "--n",
            &N.to_string(),
            "--warmup",
            "0",
            "--listen-timeout",
            &RENDEZVOUS_TIMEOUT.as_secs().to_string(),
            "--env-note",
            "l41b-capacity-oracle",
            "--run",
            run_id,
        ])
        .output()
        .expect("floor must be invocable")
}

/// PROVES (**AC6**, the load-bearing cross-process oracle): a follower announcing a capacity BELOW the
/// sweep's requirement makes the rig REFUSE **before measuring** — while the identical invocation
/// against a follower announcing a SUFFICIENT capacity measures and writes a real artifact.
///
/// ANTI-FAKE: (a) the two arms differ in exactly ONE number — box B's `--log-capacity` — so a rig that
/// always refused fails the control and a rig that never refused fails the refusal. (b) "Before
/// measuring" is proven by the ABSENCE of any `RUN` line and of the artifact file: a rig that started the
/// sweep and only failed later (`ReplError::Overflow` mid-sweep — the paid-cell burn) would print `RUN`
/// lines and write an artifact. (c) The bytes crossing the seam are the REAL follower binary's own
/// preamble, consumed by the REAL rig — the producer and consumer are two PROCESSES, so neither can be a
/// mirror of the other (rule 3).
#[test]
fn a_follower_announcing_too_small_a_region_makes_the_rig_refuse_before_measuring() {
    let _serial = common::floor_serial();
    let required = repl_log_capacity_for_sweep(PIPELINE_RATES_GRID, N, 0);

    // ARM 1 — the REFUSAL: box B announces a region far below the sweep's requirement.
    let peer = spawn_follower_peer(4096, 1);
    let out = out_path("too-small");
    let _ = std::fs::remove_file(&out);
    let refused = run_floor_repl(peer.addr, &out, "l41b-capacity-refuse");
    let refused_text = format!(
        "{}{}",
        String::from_utf8_lossy(&refused.stdout),
        String::from_utf8_lossy(&refused.stderr)
    );
    drop(peer);

    assert!(
        !refused.status.success(),
        "a sweep needing {required} bytes against a follower announcing 4096 must FAIL CLOSED; \
         floor exited {:?}. Output:\n{refused_text}",
        refused.status.code()
    );
    assert!(
        !refused_text.contains("RUN "),
        "the refusal must happen BEFORE any measurement — no `RUN VALID`/`RUN INVALID` line may be \
         printed. A rig that started the sweep and only discovered the shortfall mid-stream is exactly \
         the `ReplError::Overflow` that burns a paid cell. Output:\n{refused_text}"
    );
    assert!(
        !out.exists(),
        "a refused sweep must write NO artifact: an unmeasured cell is never reported as a run"
    );
    assert!(
        refused_text.contains("4096") && refused_text.contains(&required.to_string()),
        "the refusal must NAME both numbers (the announced 4096 and the required {required}) so an \
         operator can fix the launcher's `--log-capacity` without guessing. Output:\n{refused_text}"
    );

    // ARM 2 — the DIFFERENTIAL CONTROL: the same invocation, sufficient announced capacity.
    let peer = spawn_follower_peer(required, 1);
    let out = out_path("sufficient");
    let _ = std::fs::remove_file(&out);
    let measured = run_floor_repl(peer.addr, &out, "l41b-capacity-ok");
    let measured_text = format!(
        "{}{}",
        String::from_utf8_lossy(&measured.stdout),
        String::from_utf8_lossy(&measured.stderr)
    );
    drop(peer);

    assert!(
        measured_text.contains("RUN "),
        "with a SUFFICIENT announced capacity the same sweep must actually measure and print its `RUN` \
         machine lines — otherwise the refusal above proves nothing (a rig that refuses everything). \
         Output:\n{measured_text}"
    );
    assert!(
        out.exists(),
        "a sweep that ran must write its artifact (valid or not — an invalid run's artifact is the \
         record that the cell ran)"
    );
    let artifact = drift::load(&out).expect("the artifact floor wrote must load through the gate's own loader");
    assert_eq!(
        artifact.metric, REPL_ACK_LOOPBACK_METRIC,
        "a loopback replication sweep records the LOOPBACK metric — never the cross-node floor's name"
    );
    let _ = std::fs::remove_file(&out);
}

/// PROVES (**AC6**, the announcement is ENTANGLED with the real region, not a constant): the capacity the
/// follower announces over the socket tracks its `--log-capacity` across two different values, read back
/// through the REAL rig's own construction path.
///
/// ANTI-FAKE: a follower that announced a hard-coded huge constant while allocating a small region would
/// pass the refusal test above and then `Overflow` mid-sweep on the paid box — the exact directional
/// failure (the announcement says "plenty", reality says otherwise). Driving TWO different values proves
/// the announced number is read from the region the process actually built, and the second arm's REFUSAL
/// at a requirement just ABOVE the announced value proves the comparison is against that number and not
/// a constant threshold.
#[test]
fn the_announced_capacity_tracks_the_followers_real_log_capacity() {
    for announced in [65_536usize, 262_144] {
        // Requiring EXACTLY the announced capacity must be admitted (the boundary is inclusive: a region
        // that holds the sweep is sufficient).
        let peer = spawn_follower_peer(announced, 1);
        match ReplAckProbe::connect_to_peer(peer.addr, announced, RENDEZVOUS_TIMEOUT) {
            Ok(probe) => drop(probe),
            Err(error) => panic!(
                "a follower announcing {announced} bytes must ADMIT a sweep requiring exactly \
                 {announced} (the boundary is inclusive — a region that holds the sweep is \
                 sufficient); it refused with: {error}"
            ),
        }
        drop(peer);

        // Requiring ONE byte more than the announcement must be refused — proving the comparison reads
        // the announced number rather than a constant threshold.
        let peer = spawn_follower_peer(announced, 1);
        let probe = ReplAckProbe::connect_to_peer(peer.addr, announced + 1, RENDEZVOUS_TIMEOUT);
        assert!(
            probe.is_err(),
            "a follower announcing {announced} bytes must REFUSE a sweep requiring {}: the oracle \
             compares against the ANNOUNCED number, so a rig that admitted this is comparing against \
             something else (a constant, or nothing at all)",
            announced + 1
        );
        drop(peer);
    }
}

// ─── AC6 — the RE-ACCEPT LOOP: one process, `--count` connections, a FRESH follower for each ─────────────

/// PROVES (**AC6 / design §4 + §C4**, the fresh-per-connection requirement): ONE `conclave-follower`
/// process serves `--count` SEQUENTIAL connections, and each one gets a FRESH `FollowerNode` — the second
/// connection's acked frontier reflects ONLY its own stream, with nothing carried over from the first.
///
/// This is the shape the launcher actually drives: box B is ONE process across `COUNT = 1 warmup + M
/// measured` iterations, each a NEW connection from a NEW rig (`measure-cloud-pair.sh`'s box-B block, the
/// committed `tcp-echo` precedent). C4 established that production reconnect at L4 IS a fresh follower —
/// `FollowerNode::new` unconditionally sends `REPL_JOIN {0,0}` and `Follower::rejoin_at` has no production
/// caller — so a peer that reuses one `Follower` across connections is not the shape the design ratified.
///
/// ANTI-FAKE: the two connections carry DIFFERENT sample counts (7 then 3), so a carried-over follower is
/// observably WRONG rather than merely larger. With one `Follower` reused, connection 2's bytes splice at
/// the log's existing `append_position` (168) instead of 0, so the first ack the leader decodes is at
/// least 192 — more than double the correct 72 — and the EXACT-equality assertion reds. The other reuse
/// shape reds too: a peer that re-JOINed at its carried position (168) is refused by the fresh leader's
/// `validate_join` as `PositionOutOfRange`, the link closes, no ack ever arrives, and
/// [`drive_one_connection`]'s deadline fires with that hazard named. Neither failure is observable with
/// `--count 1`, and neither would surface until the SECOND run of a PAID pair — exactly the class rule 3b
/// exists to catch on the laptop.
///
/// (The observable is the acked frontier the follower puts on the wire, read through the REAL rig. A
/// fresh follower can never ack beyond the bytes of its own connection, so equality is decisive. The
/// follower's applied STATE is not separately observable from outside the process — see the note in the
/// report — but the frontier IS the applied frontier by the AC8 oracle, so a fresh log implies both.)
#[test]
fn one_follower_process_serves_each_connection_with_a_fresh_follower() {
    const FIRST_SAMPLES: u64 = 7;
    const SECOND_SAMPLES: u64 = 3;

    let capacity = repl_log_capacity_for_sweep(PIPELINE_RATES_GRID, N, 0);
    let peer = spawn_follower_peer(capacity, 2);

    let first = drive_one_connection(peer.addr, capacity, FIRST_SAMPLES);
    assert_eq!(
        first,
        FIRST_SAMPLES * COMMAND_FRAME_BYTES as u64,
        "the FIRST connection's follower starts at position 0, so its acked frontier is exactly its own \
         {FIRST_SAMPLES} frames"
    );

    // The SAME process, a NEW connection — the launcher's warmup-then-measured shape.
    let second = drive_one_connection(peer.addr, capacity, SECOND_SAMPLES);
    assert_eq!(
        second,
        SECOND_SAMPLES * COMMAND_FRAME_BYTES as u64,
        "★ the SECOND connection must get a FRESH FollowerNode (fresh log, REPL_JOIN{{0,0}}) ★ — its \
         acked frontier must be exactly its OWN {SECOND_SAMPLES} frames ({} bytes), not {} (connection \
         1's {FIRST_SAMPLES} frames carried over plus its own). A follower constructed ONCE outside the \
         re-accept loop splices connection 2's bytes at the log's existing append_position, so the leader \
         completes samples against a frontier that covers bytes it never sent — a silent byte-identity \
         fork, or ReplError::Overflow, on the SECOND run of a paid pair",
        SECOND_SAMPLES * COMMAND_FRAME_BYTES as u64,
        (FIRST_SAMPLES + SECOND_SAMPLES) * COMMAND_FRAME_BYTES as u64
    );

    drop(peer);
}

/// PROVES (**AC6 / design §4**, the exact-`--count` exit contract): the follower runs EXACTLY `--count`
/// iterations and then exits ZERO — and does NOT exit zero having served fewer.
///
/// The launcher gates the whole cell on this status: `measure-cloud-pair.sh`'s `wait "$ECHO_PID"` reaps box B's loop
/// and REFUSES to publish the measurement if it did not serve all `COUNT` runs cleanly. A peer that
/// exited early would let a campaign publish M runs of which some were never served, and a peer that
/// lingered would hang the launcher's `wait` past the cloud-init self-destruct backstop.
///
/// ANTI-FAKE: a DIFFERENTIAL on the count, with both arms bounded condition waits and no fixed sleeps.
/// Arm A serves exactly `--count` connections and requires exit ZERO within the deadline — a peer still
/// awaiting an (N+1)th connection is reported as a LINGER, distinctly from a non-zero exit. Arm B serves
/// one connection FEWER against the same `--count` and requires the exit NOT to be zero — so an
/// implementation that ignores `--count` and exits after the first connection (the simplest way to pass
/// arm A) reds here. Arm B's short per-accept deadline is what bounds it, so the missing connection
/// becomes a fail-closed exit rather than a hang.
#[test]
fn the_follower_serves_exactly_count_connections_then_exits_zero() {
    const SAMPLES: u64 = 4;
    let capacity = repl_log_capacity_for_sweep(PIPELINE_RATES_GRID, N, 0);

    // ARM A — EXACTLY `--count` connections: the loop completes and the process exits ZERO.
    let peer = spawn_follower_peer(capacity, 2);
    let addr = peer.addr;
    drive_one_connection(addr, capacity, SAMPLES);
    drive_one_connection(addr, capacity, SAMPLES);
    match peer.wait_for_exit(EXIT_TIMEOUT) {
        Some(true) => {}
        Some(false) => panic!(
            "a follower that served all 2 of its `--count` connections must exit ZERO: the launcher \
             REFUSES to publish a pair whose peer exited non-zero (it reaps the loop and checks the \
             status), so a \
             non-zero exit here throws away a paid, correctly-measured cell"
        ),
        None => panic!(
            "the follower was STILL RUNNING {EXIT_TIMEOUT:?} after serving all 2 of its `--count` \
             connections — it must run EXACTLY that many iterations and then exit, never linger awaiting \
             a third. A lingering peer hangs the launcher's `wait` until the cloud-init self-destruct \
             backstop terminates the box mid-campaign"
        ),
    }

    // ARM B — one connection SHORT of `--count`: the process must NOT exit zero.
    let peer = spawn_follower_peer_with(capacity, 2, SHORT_ACCEPT_TIMEOUT);
    let addr = peer.addr;
    drive_one_connection(addr, capacity, SAMPLES);
    match peer.wait_for_exit(EXIT_TIMEOUT) {
        Some(false) => {}
        Some(true) => panic!(
            "the follower exited ZERO after serving only 1 of its 2 `--count` connections. `--count` is \
             the contract that makes the peer's exit status mean 'I served every run of this pair' — a \
             peer that exits successfully after the first connection lets the launcher publish a campaign \
             whose later runs were never served at all"
        ),
        None => panic!(
            "the follower neither served its second connection nor failed closed within {EXIT_TIMEOUT:?} \
             (its per-accept deadline is {SHORT_ACCEPT_TIMEOUT:?}): a peer that waits forever for a rig \
             that never arrives hangs the launcher instead of refusing the cell"
        ),
    }
}

// ─── B1 — box B's WAIT REGIME is a ratified parameter, so an ORACLE binds it (rule 7) ────────────────────

// The THIRD rule-7 bind — that the committed pair launcher PINS and PASSES this regime — lives in
// `shell_invocations.rs::the_pair_launcher_pins_and_passes_the_ratified_peer_idle_regime`, with the other
// claims about committed scripts. It is not here for a structural reason: only ONE test file may name
// the launcher's path at all (`assert_no_test_can_launch_a_paid_pair` enforces it), because a `cargo
// test` run that reaches that script's paid section creates EC2 instances.

/// How long a CONNECTED-but-silent peer's CPU consumption is observed. Long enough that `ps`'s coarsest
/// resolution (whole seconds) still separates the arms (the `l3c_node_cli` precedent).
///
/// # ★ WIDENED 3 s → 5 s by the repo's flake triage, and the bounds were NOT touched (FIND-5-11) ★
///
/// This assertion is load-coupled — a spinning peer's accrued CPU falls with contention — which is the
/// L3.C-4 flake class, so it went through the arbiter: 10 isolated serial runs, then 5 runs under 2×
/// synthetic oversubscription (20 busy loops on 10 cores). MEASURED:
///
/// | condition | spin (bound 0.8) | park (bound 0.4) |
/// |---|---|---|
/// | isolated, ×10 | 2.97 – 3.00 | 0.02 |
/// | 2× oversubscribed, ×5 | 1.55 – 1.60 | 0.03 |
///
/// It does not clip: ~1.9× margin even at 2× oversubscription. The rest of the arbiter agrees — three
/// consecutive quiet `just test` runs green (109 binaries, 0 failures each), and this whole file re-run
/// under 10 busy loops on 10 cores *plus* the parallel suite passed 8/8. (At that same load a DIFFERENT,
/// pre-existing test clips — `l3c_cadence_probe.rs`'s `cpu >= 0.5 * wall`, which demands a 0.5 core-share
/// against this test's 0.16 — reported to the board rather than quietly loosened, since it is another
/// slice's anti-fake bound and it passes in isolation and in every quiet run.)
///
/// **The widening is for a different reason the triage surfaced — the VENUE, not the load.** `ps -o time=` is centisecond-resolution on macOS
/// (`M:SS.ss`, where those figures were taken) but WHOLE SECONDS on Linux (`[DD-]HH:MM:SS`), which is the
/// D10 venue and CI. Under whole-second truncation, clearing a 0.8 bound requires a TRUE value ≥ 1.0 s,
/// so the 3 s window's real Linux margin at 2× oversubscription was 1.55×, not 1.9×. Widening the window
/// scales the observed quantity linearly while leaving the bounds — and therefore the arms' separation —
/// exactly as ratified: at 5 s the same 2× load yields ≈2.6 s true (reads `2`), a 2.5× margin, and the
/// parked arm still reads `0`. **Widening, never lowering:** dropping the spin bound toward the parked
/// arm's figure would collapse the differential this test exists to establish.
const IDLE_WINDOW: Duration = Duration::from_secs(5);

/// CPU seconds a SPINNING peer must have burned over [`IDLE_WINDOW`]. Deliberately far below what a
/// spinner really accrues, so even an oversubscribed box cannot push a genuinely spinning peer under it.
/// UNCHANGED by the FIND-5-11 triage — the window moved, the bound did not.
const SPIN_MIN_CPU_SECONDS: f64 = 0.8;

/// CPU seconds a PARKED (Backoff) peer must stay under across the same window. Its real figure is a few
/// milliseconds (it wakes at most once per 1 ms park); 0.4 s is orders of magnitude of slack and still
/// 2x below the spin bound, so the two arms cannot be confused. UNCHANGED by the FIND-5-11 triage: a
/// parked peer accrues proportionally more over the wider window (0.02 s → ≈0.03 s measured), which is
/// still ~12× inside this bound and reads as `0` under Linux's whole-second `ps`.
const BACKOFF_MAX_CPU_SECONDS: f64 = 0.4;

/// CPU seconds a process has accumulated, via `ps -o time=` (the `l3c_node_cli` precedent).
fn cpu_seconds(pid: u32) -> f64 {
    let out = Command::new("ps")
        .args(["-o", "time=", "-p", &pid.to_string()])
        .output()
        .expect("ps must be invocable");
    let text = String::from_utf8_lossy(&out.stdout);
    let field = text.trim();
    assert!(
        !field.is_empty(),
        "ps reported no CPU time for pid {pid} — the follower process died during the observation window"
    );
    // Days are separated by '-' on Linux (`DD-HH:MM:SS`); a few-second window never reaches them, but
    // parse defensively rather than silently mis-reading a value.
    let colon_part = field.rsplit('-').next().unwrap_or(field);
    colon_part.split(':').fold(0.0f64, |acc, part| {
        acc * 60.0 + part.trim().parse::<f64>().unwrap_or(0.0)
    })
}

/// Spawn `conclave-follower` with EXTRA args appended, reading back its announced address.
fn spawn_follower_peer_extra(extra: &[&str]) -> FollowerPeer {
    let mut child = Command::new(env!("CARGO_BIN_EXE_conclave-follower"))
        .args([
            "--listen",
            "127.0.0.1:0",
            "--count",
            "1",
            "--log-capacity",
            &(1usize << 20).to_string(),
            "--accept-timeout",
            &RENDEZVOUS_TIMEOUT.as_secs().to_string(),
        ])
        .args(extra)
        .stdout(Stdio::piped())
        .spawn()
        .expect("the conclave-follower binary must be spawnable");
    let stdout = child.stdout.take().expect("piped stdout");
    let mut reader = BufReader::new(stdout);
    let mut line = String::new();
    reader
        .read_line(&mut line)
        .expect("conclave-follower must announce its bound address before it blocks");
    let addr = line
        .trim()
        .strip_prefix("LISTEN addr=")
        .unwrap_or_else(|| panic!("conclave-follower's FIRST stdout line must be `LISTEN addr=…`; got {line:?}"))
        .parse::<SocketAddr>()
        .expect("the announced address must parse");
    FollowerPeer {
        child,
        addr,
        _stdout: reader,
    }
}

/// PROVES (**rule 7, half 1 — the DEFAULT REGIME**): `conclave-follower` with no `--idle` flag serves a
/// connection with a SPINNING duty loop, and `--idle backoff` really parks it.
///
/// ANTI-FAKE: the observable is KERNEL-ACCOUNTED CPU TIME, which is the one thing a peer that ignored the
/// flag cannot fake — a parked follower serves a stream exactly like a spinning one, so every functional
/// test in this file passes against either. The peer must be CONNECTED for the measurement to mean
/// anything: `--idle` governs the per-connection serve loop, while an un-connected peer sits in a 1 ms
/// poll inside `accept_external` regardless of regime, so an idle-window measurement before the connect
/// would be blind to the very parameter under test.
///
/// The DEFAULT arm is the load-bearing half. `IdleStrategy::backoff()` is the product-wide default
/// (`FollowerNode::new`), so "make the peer consistent with the product" is a tempting one-token edit —
/// and it would put that ladder's park (up to 1 ms) onto a D4 basis whose p99.9 is 68-86 us, INVISIBLY to
/// both D4 axes, because at saturation the ladder never escalates. That is finding B1 verbatim.
#[test]
fn the_follower_peer_spins_by_default_and_parks_only_when_asked() {
    let spinning = spawn_follower_peer_extra(&[]);
    let parked = spawn_follower_peer_extra(&["--idle", "backoff"]);

    // CONNECT to each, then send nothing: the peer's serve loop is now running with no work to do, which
    // is the only state in which the wait regime is observable.
    let _spin_link = TcpStream::connect(spinning.addr).expect("connect to the spinning peer");
    let _park_link = TcpStream::connect(parked.addr).expect("connect to the parked peer");

    let observed = Instant::now();
    while observed.elapsed() < IDLE_WINDOW {
        std::thread::sleep(EXIT_POLL_INTERVAL);
    }
    let spinning_cpu = cpu_seconds(spinning.child.id());
    let parked_cpu = cpu_seconds(parked.child.id());
    drop(spinning);
    drop(parked);

    assert!(
        parked_cpu <= BACKOFF_MAX_CPU_SECONDS,
        "`--idle backoff` must PARK the peer's duty loop: over a {IDLE_WINDOW:?} idle window it burned \
         {parked_cpu:.2} CPU-seconds (bound {BACKOFF_MAX_CPU_SECONDS})"
    );
    assert!(
        spinning_cpu >= SPIN_MIN_CPU_SECONDS,
        "the DEFAULT peer must SPIN — the regime the campaign's D4 basis requires, since \
         `tcp-crossnode-rt`'s peer blocks in `read_exact` and is kernel-woken. It burned \
         {spinning_cpu:.2} CPU-seconds over {IDLE_WINDOW:?} (bound {SPIN_MIN_CPU_SECONDS}); a parked \
         default would add up to 1 ms of arrival-blind park to a p99.9 of 68-86 us, invisibly to both D4 \
         axes and to every other test in this file"
    );
}

/// PROVES (**rule 7, half 2 — FAIL-CLOSED on the VALUE**): a bad `--idle` value is REFUSED, so a cell
/// that asked for one regime can never silently measure under the other.
///
/// ANTI-FAKE: the positive control is in the same test — a WELL-FORMED `--idle` invocation is accepted
/// (the peer binds and announces, which is what `spawn_follower_peer_extra` returning proves) — so
/// "refused" is a claim about a parser that discriminates on the VALUE, not one that rejects the flag
/// outright. The `conclave-node --idle` fail-closed precedent, applied to the peer for the same stated
/// reason: a cell that asked for `backoff`, silently got spin, and published a plausible curve is a
/// result manufactured by the instrument.
#[test]
fn the_follower_peer_refuses_a_bad_idle_value() {
    drop(spawn_follower_peer_extra(&["--idle", "backoff"])); // POSITIVE CONTROL

    for (tag, args) in [
        ("unknown", vec!["--idle", "yield"]),
        ("empty", vec!["--idle", ""]),
        ("valueless", vec!["--idle"]),
    ] {
        let output = Command::new(env!("CARGO_BIN_EXE_conclave-follower"))
            .args(["--listen", "127.0.0.1:0", "--accept-timeout", "1"])
            .args(&args)
            .output()
            .expect("conclave-follower must be invocable");
        assert!(
            !output.status.success(),
            "a {tag} --idle value must be REFUSED before any socket work: a peer that asked for one wait \
             regime and silently measured under the other manufactures the result it publishes"
        );
    }
}

/// PROVES (the Step-5.5 auditor's disclosure, now a standing mechanism): `check_log_capacity` REFUSES
/// exactly the capacities `Log::with_capacity` would PANIC on — a BICONDITIONAL against the real
/// constructor, not a restatement of two constants.
///
/// # Why this exists at all
///
/// `Log::with_capacity` asserts its two preconditions, and **an assert on a paid box is not a refusal —
/// it is a burnt cell with a backtrace.** `check_log_capacity` is the fail-closed pre-check every sizing
/// path runs first (`ReplAckProbe::connect_to_peer`, and the CLI mirrors in `conclave-follower` /
/// `conclave-node` / the launcher). The wiring audit authenticated it LIVE (`--rates 90000000 --n
/// 3000000000` produced a refusal naming the `i32` bound rather than a panic) and disclosed that it had
/// no test; this is that authentication made repeatable.
///
/// ANTI-FAKE: each capacity is put to BOTH implementations in the same loop, so the test cannot drift
/// into asserting bounds the constructor no longer has. A guard that refused MORE than the constructor
/// rejects would turn legitimate campaigns away; one that refused LESS would let the panic through — the
/// two directions are why this is an iff and not a one-sided check. The constructor's asserts run BEFORE
/// its allocation, so probing `i32::MAX + 1` costs nothing.
#[test]
fn the_capacity_pre_check_refuses_exactly_what_the_log_constructor_panics_on() {
    use conclave_core::frame::FRAME_HEADER_LEN;
    use conclave_core::log::Log;

    for capacity in [
        0usize,
        1,
        FRAME_HEADER_LEN - 1, // one byte short of a header
        FRAME_HEADER_LEN,     // the exact lower bound — legal
        4096,
        1 << 20,
        i32::MAX as usize,     // the exact upper bound — legal
        i32::MAX as usize + 1, // one past the i32 frame-length word
    ] {
        let pre_check_ok = check_log_capacity(capacity).is_ok();
        let constructs = std::panic::catch_unwind(|| {
            // Only the ASSERTS are under test; drop the region immediately so the legal 2 GiB arm does
            // not hold memory. (`i32::MAX` allocates and pre-touches — it is the one slow arm, and it is
            // the bound a paid sweep can genuinely ask for.)
            drop(Log::with_capacity(capacity));
        })
        .is_ok();

        assert_eq!(
            pre_check_ok,
            constructs,
            "check_log_capacity({capacity}) returned ok={pre_check_ok} while Log::with_capacity({capacity}) \
             {} — the pre-check exists precisely so a paid box gets a REFUSAL instead of a panic, and it \
             can only do that while it agrees with the constructor in BOTH directions",
            if constructs { "succeeded" } else { "PANICKED" }
        );
    }
}

/// PROVES (**FIND-10-1**, SPEC §7): `conclave-follower` REFUSES every spelling of the WILDCARD listen
/// address — including the IPv4-mapped form a naive `is_unspecified()` misses.
///
/// # Why this binary needs the test its siblings already have
///
/// `conclave-follower` is **the only binary in this tree whose listener applies attacker-supplied bytes
/// to replicated state**: an accepted connection is handed straight to a `FollowerNode`, which splices
/// what it receives into its log region and applies it. Binding the wildcard exposes that on every
/// interface of the box, unauthenticated. The guard existed and worked, and NOTHING held it: deleting it,
/// or writing `if false &&`, left `just ci` fully green. Both siblings are covered — `tcp-echo --listen
/// 0.0.0.0` at `l3c_pod2pod_geometry.rs`, and `floor --listen-addr` for `0.0.0.0` and `::` in the same
/// file — so this was the one §7 boundary control in the slice with no oracle at all.
///
/// The source-scanning oracle in `probes::tcp` cannot cover it either, and the reason is worth stating:
/// that guard flags a naive predicate SUBSTITUTED FOR the helper, and a deletion leaves no predicate to
/// find. A rule over the source cannot see an absence.
///
/// ANTI-FAKE: the DIFFERENTIAL is on the REFUSAL REASON, not the exit status, because a concrete address
/// under `--accept-timeout 1` also exits non-zero (no driver arrives) — a status-only assertion would
/// pass against a binary that refused every address. So the control asserts the concrete arm's stderr
/// does NOT name the wildcard, and then that it gets far enough to BIND AND ANNOUNCE.
///
/// ★ DISCLOSED RESIDUAL — this pins the refusal, NOT its ORDER relative to the bind. ★ A guard moved
/// AFTER `TcpListener::bind` would still refuse, still name the wildcard, and still pass here, while
/// momentarily exposing the listener. Two obvious ordering probes were tried and BOTH were measured NOT
/// to discriminate on this tree, which is why the residual is disclosed rather than covered: (a) holding
/// `127.0.0.1:P` and invoking the wildcard on `P` — the wildcard bind SUCCEEDS anyway (std sets
/// `SO_REUSEADDR`); (b) a privileged port — this box binds `0.0.0.0:80` as an ordinary user, so the probe
/// silently degrades to the plain refusal on one of the two venues and would be measuring different
/// things on each. Stating a compensating control that does not compensate is the FIND-10-2 defect, so
/// none is claimed here.
#[test]
fn the_follower_peer_refuses_every_wildcard_listen_address() {
    for wildcard in ["0.0.0.0:9000", "[::]:9000", "[::ffff:0.0.0.0]:9000"] {
        let output = Command::new(env!("CARGO_BIN_EXE_conclave-follower"))
            .args(["--listen", wildcard, "--count", "1", "--accept-timeout", "1"])
            .output()
            .expect("conclave-follower must be invocable");
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(
            !output.status.success(),
            "conclave-follower --listen {wildcard} must exit NON-ZERO. This peer hands every accepted \
             connection to a FollowerNode that applies the bytes it receives to replicated state, so the \
             wildcard is an unauthenticated, state-applying listener on every interface of the box \
             (SPEC §7). stderr: {stderr}"
        );
        assert!(
            stderr.contains("WILDCARD"),
            "the refusal of {wildcard} must NAME the wildcard, so it is attributable to this control and \
             not to some unrelated failure that happens to exit non-zero. stderr: {stderr}"
        );
    }

    // DIFFERENTIAL CONTROL (a) — ONE variable, the address. A concrete address is not refused for being
    // a wildcard; it exits non-zero only because no driver arrives inside `--accept-timeout`, and its
    // stderr names THAT instead. This is what makes the three assertions above a claim about a guard
    // that DISCRIMINATES rather than one that refuses every address.
    let control = Command::new(env!("CARGO_BIN_EXE_conclave-follower"))
        .args(["--listen", "127.0.0.1:0", "--count", "1", "--accept-timeout", "1"])
        .output()
        .expect("conclave-follower must be invocable");
    let stderr = String::from_utf8_lossy(&control.stderr);
    assert!(
        !stderr.contains("WILDCARD"),
        "a CONCRETE listen address must never be refused as the wildcard — a guard that refused \
         everything would satisfy the assertions above while making this peer unusable. stderr: {stderr}"
    );

    // DIFFERENTIAL CONTROL (b) — and it gets past the guard far enough to BIND and ANNOUNCE its address
    // (the helper reads and parses the `LISTEN addr=` line, so returning IS the proof).
    drop(spawn_follower_peer_extra(&[]));
}
