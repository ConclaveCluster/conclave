#![cfg(unix)]
//! L4.1b — the CELL-2 **DRIVER** seam: `floor --probe session --follower-peer <ip:port>`
//! (`deploy/l4/L4.1b-RIG-DESIGN.md` §F2, §F4, §4).
//!
//! The AC7 suite (`l41b_cell2_leader.rs`) binds the leader CHILD: its JOIN-before-serve ordering, its
//! exit report, and its non-zero exit when replication did not happen. This file binds the other half —
//! the DRIVER that box A actually runs, and the two facts the paid campaign's cell-2 arm rests on:
//!
//! 1. **The ARTIFACT's metric is DERIVED, not chosen.** Only the child talks to box B, so it announces
//!    the peer's IMDS-authenticated identity and the driver runs `session_repl_metric` over that fact
//!    plus its own IMDS read (RC8 — facts travel, labels are derived). A cell-2 curve must therefore
//!    wear a `session-tcp-repl-…` id, NEVER the committed `session-tcp-rt` one: the differ keys on
//!    `metric`, so a client edge measured while the leader replicates, filed under the plain session
//!    baseline's name, would be diffed against a curve recorded WITHOUT replication — and either pass
//!    as a phantom or, worse, be mistaken for a re-record of that baseline.
//! 2. **The child's refusal reaches the launcher.** The child exits non-zero when its follower link
//!    died or never acked; `floor` reaps it, RELAYS its `REPL …` report, and fails the run — otherwise
//!    the launcher would publish a cell whose replication label is false.
//!
//! # The anti-fake axes
//!
//! * **DIFFERENTIAL over ONE variable.** The same invocation with and without `--follower-peer` must
//!   produce DIFFERENT metric ids from the same loopback box, so a driver that ignored the flag (or
//!   hard-coded either id) fails one arm or the other.
//! * **The relayed report is ENTANGLED with the run**, not printed: `append=` must equal the byte count
//!   of the sweep's OWN command stream, computed here from the public per-rate sample budget.
//! * **The MANDATORY NEGATIVE removes the component entirely**: with box B absent the cell must FAIL
//!   and write no valid artifact — if deleting the follower peer still left a publishable cell, the
//!   whole cell-2 seam would be phantom.

use std::io::{BufRead, BufReader, Write};
use std::net::{SocketAddr, TcpListener};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdout, Command, Output, Stdio};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use conclave_bench::drift;
use conclave_bench::harness::samples_for_rate;
use conclave_bench::probes::repl::{
    SESSION_REPL_QUORUM_LOOPBACK_METRIC, render_capacity_preamble, repl_log_capacity_for_sweep,
};
use conclave_bench::probes::session_tcp::{SESSION_TCP_METRIC, session_log_capacity_for_sweep};
use conclave_bench::probes::tcp::{ImdsField, VenueIdentity, identity_preamble_line};
use conclave_core::replication::encode_repl_join;

// The cross-binary `floor` spawn serializer (DEBT-3, prong 2) — this file spawns `floor`.
#[path = "common/mod.rs"]
mod common;

/// The robust low offered-rate anchor the whole `floor_*_probe` family uses: these tests prove ROUTING
/// and LABELLING, never the dev box's throughput.
const PIPELINE_RATES: &str = "10,25";
/// [`PIPELINE_RATES`] as a slice.
const PIPELINE_RATES_GRID: &[u64] = &[10, 25];
/// Per-rate sample ceiling — small; every assertion here is an identity or a presence property.
const N: u64 = 5;
/// One client command appends one 24-byte DATA frame (8-byte header + 16-byte command record).
const COMMAND_FRAME_BYTES: u64 = 24;
/// Bound on the rendezvous between the driver's leader child and the follower peer.
const RENDEZVOUS_TIMEOUT: Duration = Duration::from_secs(20);

/// The `conclave-follower` child plus its announced address; killed on drop so no peer leaks.
struct FollowerPeer {
    child: Child,
    addr: SocketAddr,
    /// ★ The stdout reader is RETAINED for the peer's whole lifetime, and that is not bookkeeping. ★
    /// Dropping it closes this end of the pipe, and any LATER write by the peer then fails EPIPE — which
    /// killed the peer mid-test until the announcement became a single write (see
    /// `probes::repl::follower_listen`). Holding the reader is the second, independent guard: even if the
    /// peer grows a third stdout line, no reader lifetime here can kill it. The sibling helper in
    /// `l41b_follower_peer.rs` already did this; this one did not, and the asymmetry is what let a real
    /// two-write defect reach a `just ci` run.
    _stdout: BufReader<ChildStdout>,
}

impl Drop for FollowerPeer {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

/// Spawn the REAL `conclave-follower` on an ephemeral loopback port and read back its announced address.
fn spawn_follower_peer(log_capacity: usize, count: u64) -> FollowerPeer {
    let mut child = Command::new(env!("CARGO_BIN_EXE_conclave-follower"))
        .args([
            "--listen",
            "127.0.0.1:0",
            "--count",
            &count.to_string(),
            "--log-capacity",
            &log_capacity.to_string(),
            "--accept-timeout",
            &RENDEZVOUS_TIMEOUT.as_secs().to_string(),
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
        .unwrap_or_else(|| panic!("conclave-follower's first stdout line must be `LISTEN addr=…`; got {line:?}"))
        .parse::<SocketAddr>()
        .expect("the announced address must parse");
    FollowerPeer {
        child,
        addr,
        _stdout: reader,
    }
}

/// A unique `floor --out` path keyed by tag + pid.
fn out_path(tag: &str) -> PathBuf {
    std::env::temp_dir().join(format!("conclave-l41b-cell2-driver-{}-{tag}.json", std::process::id()))
}

/// Run `floor --probe session [--follower-peer <addr>]` exactly as the launcher's cell-2 arm does.
fn run_floor_session(follower_peer: Option<SocketAddr>, out: &Path, run_id: &str) -> Output {
    let mut command = Command::new(env!("CARGO_BIN_EXE_floor"));
    command.args([
        "--probe",
        "session",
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
        "l41b-cell2-driver",
        "--run",
        run_id,
    ]);
    if let Some(peer) = follower_peer {
        command.args(["--follower-peer", &peer.to_string()]);
    }
    command.output().expect("floor must be invocable")
}

/// stdout + stderr of a `floor` invocation, joined.
fn text(output: &Output) -> String {
    format!(
        "{}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    )
}

/// PROVES (design §F2/§F4): the SAME loopback invocation records the DERIVED replication id WITH
/// `--follower-peer` and the committed `session-tcp-rt` WITHOUT it — and the cell-2 run relays the
/// leader child's `REPL …` exit report, whose `append=` equals the sweep's own command stream.
///
/// ★ UPDATED AT L5.0 — a RATIFIED CHANGE TO THE DERIVED ID, not an assertion bent to match new output. ★
/// The replicating arm now derives `session-tcp-repl-quorum-loopback-rt` rather than
/// `session-tcp-repl-loopback-rt`, because the id gained a SECOND axis: the commit rule
/// (`probes::repl::CommitRule`, round-2 drift finding F3). A `--follower-peer` child configures a
/// 2-member cluster, so from L5.0 its client's response waits for a majority ack — a materially
/// different measurement from the leader-local one the committed L4.1b baseline holds, and one that must
/// not be able to wear that baseline's name. **Every assertion in this test is kept exactly**, including
/// the differential and the relayed-report checks; only the expected id moved, and it moved because the
/// geometry did.
///
/// ANTI-FAKE: a DIFFERENTIAL over one flag, from one box, so neither id can be hard-coded. The relayed
/// report's `append=` is derived HERE from the public per-rate sample budget, so a constant or a
/// fabricated report fails; `follower_durable` past zero is unreachable without a real JOIN, real
/// streamed log bytes, a real follower apply and a real decoded `REPL_ACK`.
#[test]
fn the_cell_two_driver_derives_its_metric_and_relays_the_leader_childs_report() {
    let _serial = common::floor_serial();
    // Box B must hold at least what box A's leader child will append; the child REFUSES a smaller
    // announcement before it serves (the cross-process capacity oracle), so size it from the same
    // arithmetic and take the larger of the two sweep requirements.
    let session_bytes = session_log_capacity_for_sweep(PIPELINE_RATES_GRID, N, 0);
    let repl_bytes = repl_log_capacity_for_sweep(PIPELINE_RATES_GRID, N, 0);
    let capacity = session_bytes.max(repl_bytes);

    // ── ARM 1: WITH a follower peer — the cell-2 geometry.
    let peer = spawn_follower_peer(capacity, 1);
    let out = out_path("with-follower");
    let _ = std::fs::remove_file(&out);
    let replicated = run_floor_session(Some(peer.addr), &out, "l41b-cell2-driver-repl");
    let replicated_text = text(&replicated);
    drop(peer);

    let artifact = drift::load(&out).unwrap_or_else(|error| {
        panic!("the cell-2 sweep must write an artifact that loads through the gate's own loader: {error:?}\n{replicated_text}")
    });
    assert_eq!(
        artifact.metric, SESSION_REPL_QUORUM_LOOPBACK_METRIC,
        "a client edge measured WHILE the leader replicates is a DIFFERENT layer, so it must wear the \
         DERIVED replication id — never the committed `{SESSION_TCP_METRIC}` name, which the differ would \
         diff against a curve recorded with no replication at all.\n{replicated_text}"
    );

    let report = replicated_text
        .lines()
        .find(|line| line.starts_with("REPL "))
        .unwrap_or_else(|| {
            panic!(
                "floor must RELAY the leader child's `REPL follower_durable=… append=… drained=… \
                 link_closed=… follower_capacity=… venue=…` exit report onto its own stdout — that report \
                 is what the launcher reads to decide whether the cell replicated at all.\n{replicated_text}"
            )
        })
        .to_string();
    let field = |key: &str| -> String {
        let needle = format!("{key}=");
        report
            .split_whitespace()
            .find_map(|token| token.strip_prefix(&needle))
            .unwrap_or_else(|| panic!("the relayed REPL report is missing `{key}=`: {report:?}"))
            .to_string()
    };
    let commands: u64 = PIPELINE_RATES_GRID.iter().map(|&rate| samples_for_rate(rate, N)).sum();
    assert_eq!(
        field("append"),
        (commands * COMMAND_FRAME_BYTES).to_string(),
        "`append=` must be the leader's REAL append cursor: the sweep submitted {commands} commands, so it \
         is exactly {} bytes. A constant cannot track the sweep's own stream. Report: {report:?}",
        commands * COMMAND_FRAME_BYTES
    );
    let durable: u64 = field("follower_durable")
        .parse()
        .unwrap_or_else(|error| panic!("`follower_durable=` must be a u64 position: {error}; {report:?}"));
    assert!(
        durable > 0,
        "POSITIVE CONTROL: the follower must have acked — unreachable without a real JOIN, real streamed \
         log bytes, a real apply and a real decoded REPL_ACK. Report: {report:?}"
    );
    assert_eq!(
        field("link_closed"),
        "false",
        "the follower served the whole run, so the link must not be reported closed: {report:?}"
    );
    let _ = std::fs::remove_file(&out);

    // ── ARM 2: the DIFFERENTIAL CONTROL — the same invocation, no follower peer.
    let out = out_path("without-follower");
    let _ = std::fs::remove_file(&out);
    let plain = run_floor_session(None, &out, "l41b-cell2-driver-plain");
    let plain_text = text(&plain);
    let artifact = drift::load(&out)
        .unwrap_or_else(|error| panic!("the plain session sweep must write its artifact: {error:?}\n{plain_text}"));
    assert_eq!(
        artifact.metric, SESSION_TCP_METRIC,
        "absent `--follower-peer` the sweep is byte-for-byte today's session cell and must still record \
         the committed baseline's id — that is what keeps `session-tcp-rt` meaning what it meant.\n{plain_text}"
    );
    assert!(
        !plain_text.contains("REPL "),
        "a plain session sweep composes no leader child and must relay NO replication report.\n{plain_text}"
    );
    let _ = std::fs::remove_file(&out);
}

/// PROVES (**THE MANDATORY NEGATIVE**): with box B ABSENT the cell-2 driver FAILS — it writes no valid
/// artifact, so no curve can be published under the replication label.
///
/// ANTI-FAKE: this removes the new component entirely. If deleting the follower peer still left a green,
/// publishable cell, the whole cell-2 seam would be phantom — a plausible `session-tcp-repl-…` curve
/// that measured a plain `SessionNode`, which is the RC8 null this slice exists to close.
#[test]
fn a_cell_two_sweep_with_no_follower_peer_fails_and_publishes_no_curve() {
    let _serial = common::floor_serial();
    // Port 1 is privileged and unbound on every supported venue, so the child's dial is REFUSED, not hung.
    let absent: SocketAddr = "127.0.0.1:1".parse().expect("a literal socket address");
    let out = out_path("absent-follower");
    let _ = std::fs::remove_file(&out);

    let output = run_floor_session(Some(absent), &out, "l41b-cell2-driver-absent");
    let output_text = text(&output);

    assert!(
        !output.status.success(),
        "a cell-2 sweep whose follower peer never answered must FAIL CLOSED; floor exited {:?}.\n{output_text}",
        output.status.code()
    );
    if let Ok(artifact) = drift::load(&out) {
        assert!(
            !artifact.valid,
            "a cell-2 sweep with no replication behind it must never publish a VALID curve under the \
             replication label.\n{output_text}"
        );
    }
    let _ = std::fs::remove_file(&out);
}

// ─── The child's REFUSAL must reach the LAUNCHER (the `finish_leader_child` mutation) ────────────────────

/// A LOOPBACK venue identity: absent BY CONSTRUCTION, never a failed read.
fn loopback_identity() -> VenueIdentity {
    VenueIdentity {
        instance_id: ImdsField::AbsentByConstruction,
        az: ImdsField::AbsentByConstruction,
    }
}

/// Spawn a box B that JOINs and then DIES: it announces both real preamble lines, sends the real
/// `REPL_JOIN {0,0}`, and closes the connection.
///
/// The sequencing is DETERMINISTIC, with no timing assumption. The JOIN's 24 bytes are written before the
/// close, so the leader child's `ack_poll` reads a complete control frame and JOINs — its rendezvous
/// therefore SUCCEEDS and it goes on to serve its client. The EOF arrives on a LATER `ack_poll`
/// (`read` ⇒ `Ok(0)`), which fails the link closed mid-sweep. That is precisely the situation the exit
/// report exists to name: the product is unimpaired (D17-L4) and the LABEL is false.
fn spawn_follower_that_joins_then_dies() -> (SocketAddr, JoinHandle<()>) {
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind the follower listener");
    let addr = listener.local_addr().expect("follower addr");
    let handle = std::thread::spawn(move || {
        let (mut stream, _peer) = listener.accept().expect("the leader child must dial box B");
        stream
            .write_all(identity_preamble_line(&loopback_identity()).as_bytes())
            .expect("the identity preamble must be writable");
        stream
            .write_all(render_capacity_preamble(1 << 20).as_bytes())
            .expect("the capacity preamble must be writable");
        stream
            .write_all(&encode_repl_join(0, 0))
            .expect("the REPL_JOIN handshake must be writable");
        // …and DIE. Dropping the stream closes it; the leader's next `ack_poll` reads EOF.
    });
    (addr, handle)
}

/// PROVES (**the `finish_leader_child` mutation**): a cell-2 run whose follower link DIES mid-sweep is
/// REFUSED by `floor` — the child's non-zero exit is reaped, its report is relayed, and no artifact is
/// published — even though the sweep itself ran perfectly.
///
/// ANTI-FAKE: this is the one test that reds against replacing `finish_leader_child`'s failure branch
/// with `Ok(())`. Every other cell-2 test either has a healthy follower (arm 1 above) or fails at
/// CONSTRUCTION (the absent-peer negative, and the venue-refusal suite), so the function is never even
/// called on a path where its verdict matters. Here it is: the client is served normally start to finish
/// — the sweep prints its `RUN` lines and the product behaves exactly as D17-L4 requires — and the ONLY
/// thing standing between that green-looking sweep and a published `session-tcp-repl-…` curve is this
/// function propagating the child's refusal.
#[test]
fn a_cell_two_run_whose_follower_dies_mid_sweep_is_refused_by_the_driver() {
    let _serial = common::floor_serial();
    let (peer_addr, peer) = spawn_follower_that_joins_then_dies();
    let out = out_path("follower-dies");
    let _ = std::fs::remove_file(&out);

    let output = run_floor_session(Some(peer_addr), &out, "l41b-cell2-driver-death");
    let output_text = text(&output);
    peer.join().expect("the scripted follower thread must not panic");

    assert!(
        !output.status.success(),
        "a cell-2 run whose follower link died MID-SWEEP must FAIL: the product behaved correctly (D17 — \
         a dead follower never closes the client connection; from L5.0 a 2-member cluster that lost it \
         also stops ANSWERING until a majority returns), but the `session-tcp-repl-…` label would be \
         false, so the cell is refused. floor exited {:?}.\n{output_text}",
        output.status.code()
    );
    let report = output_text
        .lines()
        .find(|line| line.starts_with("REPL "))
        .unwrap_or_else(|| {
            panic!(
                "floor must RELAY the leader child's exit report even when the child FAILED — that report \
                 is how an operator learns WHY the cell was refused.\n{output_text}"
            )
        });
    assert!(
        report.contains("link_closed=true"),
        "the relayed report must say the link CLOSED — the field that distinguishes a real replicated \
         cell from one whose follower vanished mid-run; got {report:?}"
    );
    assert!(
        !out.exists(),
        "a refused cell must publish NO artifact: the sweep ran and its numbers are real, but they \
         describe a client edge with no replication behind it for most of the run.\n{output_text}"
    );
    let _ = std::fs::remove_file(&out);
}

/// PROVES (**W6 + W7**, the two report fields that were claims rather than observables): a CLEAN cell-2
/// run's relayed report shows the follower FULLY drained (`drained=true`, `follower_durable == append`)
/// and publishes the capacity box B actually announced.
///
/// ANTI-FAKE: `follower_durable > 0` — the weaker predicate the child gates on — passes a run that acked
/// ONE frame of two hundred thousand, so the strong form is asserted here where it can be (a healthy
/// loopback follower always drains). `follower_capacity` is asserted against the `--log-capacity` this
/// test passed box B, so the cross-process capacity oracle's peer-side number is entangled with a value
/// the test controls rather than being a constant the child could print without running the oracle.
#[test]
fn a_clean_cell_two_run_reports_a_fully_drained_follower_and_its_announced_capacity() {
    let _serial = common::floor_serial();
    let session_bytes = session_log_capacity_for_sweep(PIPELINE_RATES_GRID, N, 0);
    let repl_bytes = repl_log_capacity_for_sweep(PIPELINE_RATES_GRID, N, 0);
    // A capacity distinct from either sweep requirement, so `follower_capacity=` cannot match by accident.
    let capacity = session_bytes.max(repl_bytes) + 4096;

    let peer = spawn_follower_peer(capacity, 1);
    let out = out_path("drained");
    let _ = std::fs::remove_file(&out);
    let started = Instant::now();
    let output = run_floor_session(Some(peer.addr), &out, "l41b-cell2-driver-drained");
    let output_text = text(&output);
    drop(peer);
    assert!(
        started.elapsed() < Duration::from_secs(120),
        "the cell-2 rendezvous must complete well inside its composed deadline; it took {:?}",
        started.elapsed()
    );

    let report = output_text
        .lines()
        .find(|line| line.starts_with("REPL "))
        .unwrap_or_else(|| panic!("floor must relay the leader child's exit report.\n{output_text}"))
        .to_string();
    let field = |key: &str| -> String {
        let needle = format!("{key}=");
        report
            .split_whitespace()
            .find_map(|token| token.strip_prefix(&needle))
            .unwrap_or_else(|| panic!("the relayed REPL report is missing `{key}=`: {report:?}"))
            .to_string()
    };
    assert_eq!(
        field("drained"),
        "true",
        "a healthy loopback follower must have caught up to the leader's whole append cursor before the \
         child exited. `follower_durable > 0` — the predicate the child gates on — would also pass a run \
         that acked ONE frame of the sweep, which is why the STRONG form is asserted here: {report:?}"
    );
    assert_eq!(
        field("follower_durable"),
        field("append"),
        "`drained=true` means exactly this equality; the two must not be able to disagree: {report:?}"
    );
    assert_eq!(
        field("follower_capacity"),
        capacity.to_string(),
        "the report must publish the capacity box B ANNOUNCED, which is the peer-side half of the \
         cross-process oracle. Asserting it against the `--log-capacity` THIS test chose is what makes \
         the oracle observable — a constant could not track it: {report:?}"
    );
    assert!(
        output.status.success(),
        "a fully drained clean cell must exit zero.\n{output_text}"
    );
    let _ = std::fs::remove_file(&out);
}

// ─── FIND-2-4 — the `--follower-peer` REFUSALS fire, not merely exist ────────────────────────────────

/// Run `floor` with `args` and return stdout+stderr. Every invocation here is refused during argument
/// parsing, before any socket work, so none of them measures or spawns anything.
fn floor_rejects(args: &[&str]) -> String {
    let output = Command::new(env!("CARGO_BIN_EXE_floor"))
        .args(args)
        .output()
        .expect("floor must be invocable");
    format!(
        "{}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    )
}

/// PROVES (**W1 / FIND-2-4**): `--follower-peer` is REFUSED by every geometry that would silently ignore
/// it, and ACCEPTED by the one that reads it.
///
/// ANTI-FAKE: `shell_invocations.rs` proves the flag EXISTS (it is not "unexpected argument"); nothing
/// proved the refusal FIRES. That gap matters because the failure is silent and directional — under any
/// other `--probe`, or in `--listen` mode, there is no spawned child to configure, so the flag would be
/// dropped and the run would publish a replicating leader's client edge (or a plain floor curve) under
/// the committed `session-tcp-rt` id. The differ keys on `metric`, so that curve would be diffed against
/// a baseline recorded with no replication at all.
///
/// The DIFFERENTIAL CONTROL is in the same test: `--probe session --follower-peer` (the one geometry
/// that reads it) must NOT produce either refusal — it fails later, on a missing `--out`, which is a
/// different message. So "refused" is a claim about a parser that discriminates on the GEOMETRY.
#[test]
fn the_follower_peer_flag_is_refused_by_every_geometry_that_would_ignore_it() {
    let peer = "127.0.0.1:9000";

    // (a) A different probe: the replication LEG is `--probe repl --peer`, not `--follower-peer`.
    for probe in ["repl", "tcp", "ring", "log"] {
        let text = floor_rejects(&["--probe", probe, "--follower-peer", peer]);
        assert!(
            text.contains("CELL-2 selector") && text.contains("ONLY by `--probe session`"),
            "`--probe {probe} --follower-peer` must be REFUSED: no session child exists to configure, so \
             the flag would be silently dropped and the run would publish under a label whose geometry it \
             never had. Got:\n{text}"
        );
    }

    // (b) LISTEN mode: there is no spawned child at all, so there is nothing to configure.
    let text = floor_rejects(&["--probe", "session", "--listen", "0", "--follower-peer", peer]);
    assert!(
        text.contains("mutually exclusive"),
        "`--probe session --listen … --follower-peer` must be REFUSED: --listen awaits a node somebody \
         else started, so the flag configures nothing. Got:\n{text}"
    );

    // (c) DIFFERENTIAL CONTROL: the geometry that DOES read it is not refused for either reason.
    let text = floor_rejects(&["--probe", "session", "--follower-peer", peer]);
    assert!(
        !text.contains("CELL-2 selector") && !text.contains("mutually exclusive"),
        "`--probe session --follower-peer` is the cell-2 geometry and must NOT be refused by either \
         guard — otherwise the refusals above are a parser that rejects the flag outright rather than \
         one that discriminates on the geometry. Got:\n{text}"
    );
}
