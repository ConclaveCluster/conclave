#![cfg(unix)]
//! L4.1b **FIND-0-1** — the CELL-2 driver REFUSES a run whose replication venue cannot be authenticated,
//! on the path a paid cell-2 arm actually takes (`deploy/l4/L4.1b-RIG-DESIGN.md` §F4, the
//! `IMDS LookupFailed (routable peer) ⇒ REFUSE` row).
//!
//! # The hole this closes
//!
//! `l41b_cell2_driver.rs::a_cell_two_sweep_with_no_follower_peer_fails_and_publishes_no_curve` is a valid
//! test of a WEAKER property. It points the child at `127.0.0.1:1`, so the CHILD's own dial is refused at
//! the socket and it dies BEFORE connecting back: construction fails at
//! `probes::session_tcp::accept_child`, nothing about the venue is ever evaluated, and a fail-OPEN
//! mutation of EITHER venue guard leaves that test green. This file adds the venue oracle it does not carry.
//!
//! # ★ WHAT MUTATION REDS THIS TEST — read this before concluding it is vacuous ★
//!
//! **BOTH venue guards must be mutated fail-open. Either one alone legitimately leaves this test GREEN,
//! and that green is CORRECT, not a hole** — the other guard still refuses, so the cell still fails
//! closed, which is the property being pinned. There are TWO guards enforcing the SAME predicate over the
//! SAME inputs, so neither is isolable by any test:
//!
//!  * **the CHILD's** — `probes::repl::dial_follower_peer` runs `derive_venue(peer, &identity,
//!    session_repl_metric)?` itself during the dial, so a child whose venue is unauthenticatable exits
//!    non-zero BEFORE it announces or connects back;
//!  * **the DRIVER's** — `probes::session_tcp::read_child_venue` re-derives INDEPENDENTLY from the
//!    child's relayed announcement plus its own IMDS read.
//!
//! (Both are named by FUNCTION, not by `file:line`. The fix round moved every one of the line numbers
//! this header originally carried, and a mutation table pointing at the wrong lines degrades the very
//! composed-property argument that is this test's only defence against being called vacuous.)
//!
//! Because the child refuses first, the driver's arm is unreachable with an unmodified child — MEASURED,
//! not reasoned. This test's own first run produced it:
//!
//! ```text
//! conclave-node: failed to dial the follower peer 192.168.1.165:53078: REFUSING the replication cell:
//!   the venue could not be authenticated (the replication venue was refused: LookupFailed). …
//! floor: failed to create the session-tcp probe: conclave-node child exited before connecting (status: 1)
//! ```
//!
//! The driver's arm is NOT dead code: it is live defence-in-depth against a child-side regression, and
//! removing it needs a hazard proof (CLAUDE.md rule 1b), not this test's silence.
//!
//! | mutation | result | why |
//! |---|---|---|
//! | child `dial_follower_peer`'s `derive_venue` fail-open | **green** | the driver refuses; the cell still fails closed |
//! | driver `read_child_venue`'s `derive_venue` fail-open | **green** | the child refuses; the cell still fails closed |
//! | **BOTH fail-open** | **RED** | nothing refuses; the cell publishes an unauthenticated venue |
//!
//! MEASURED, not reasoned (orchestrator Step-3.5 mutation-proof): with both guards fail-open, `floor`
//! exits 0 and prints `SUMMARY metric=session-tcp-repl-…-loopback-rt valid=true points=2` for a run whose
//! venue was never authenticated — design §F4's REFUSE row silently inverted. That is the RC8 shape
//! exactly: the failure is DIRECTIONAL, a null (no authenticatable identity) defaults to a plausible
//! LABEL, and the wrong DECISION (this cell is publishable) propagates.
//!
//! So what this file pins is the **COMPOSED property** — an unauthenticatable venue can never publish a
//! cell-2 curve — which is the property the paid campaign actually needs. Isolating either guard alone
//! would require a production fault-injection seam on `conclave-node`; that is a design decision, raised
//! rather than invented here.
//!
//! # Why the peer address must be ROUTABLE, and why that is not an artificial venue
//!
//! `probes::repl::derive_venue` treats a LOOPBACK peer address as the authoritative fact and
//! substitutes `AbsentByConstruction` for BOTH ends *before* any IMDS read — deliberately, so the `$0`
//! chain proof runs on a box with no IMDS and can never refuse. The consequence is that **on a loopback
//! peer no announced identity can ever cause a refusal**: the announcement is discarded. The only
//! remaining pre-derivation refusals in `read_child_venue` (EOF, a line missing its prefix or a field)
//! require the CHILD to misbehave, and an unmodified `conclave-node` always renders a well-formed line —
//! a child that cannot read box B's preamble dies before it connects back, which is the weak path again.
//!
//! So the venue-refusal path is reachable offline through exactly ONE geometry: a **routable** peer
//! address that a local process is listening on. That is not a contrivance — it is §F4's own row. The
//! peer is genuinely cross-node-shaped (routable), and the run refuses because the venue behind it cannot
//! be authenticated. The refusal REASON differs by venue and both are correct:
//!
//!  * on a dev box — IMDS is unreachable, so the driver's own read is `LookupFailed` ⇒ REFUSE;
//!  * on an EC2 box — box B and box A are the SAME instance, so the pair is `SameInstance` ⇒ REFUSE.
//!
//! The OBSERVABLE is identical either way, which is what makes this test venue-portable rather than
//! laptop-only.

use std::net::{IpAddr, Ipv4Addr, SocketAddr, UdpSocket};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdout, Command, Output, Stdio};
use std::time::{Duration, Instant};

use std::io::{BufRead, BufReader};

use conclave_bench::probes::repl::repl_log_capacity_for_sweep;
use conclave_bench::probes::session_tcp::session_log_capacity_for_sweep;

// The cross-binary `floor` spawn serializer (DEBT-3, prong 2) — this file spawns `floor`.
#[path = "common/mod.rs"]
mod common;

/// The robust low offered-rate anchor the whole `floor_*_probe` family uses. This test refuses BEFORE the
/// sweep, so the grid only has to be one the driver would accept.
const PIPELINE_RATES: &str = "10,25";
/// [`PIPELINE_RATES`] as a slice, for the capacity arithmetic.
const PIPELINE_RATES_GRID: &[u64] = &[10, 25];
/// Per-rate sample ceiling.
const N: u64 = 5;
/// Bound on the rendezvous between the leader child and box B.
const RENDEZVOUS_TIMEOUT: Duration = Duration::from_secs(20);
/// Bound on waiting for box B to finish its `--count` loop.
const EXIT_TIMEOUT: Duration = Duration::from_secs(20);
/// Poll backoff between `try_wait` checks — a POLL interval, never a synchronization sleep.
const EXIT_POLL_INTERVAL: Duration = Duration::from_millis(5);

/// TEST-NET-1 (RFC 5737): a documentation-only address that is never routed. Used ONLY as a UDP
/// `connect` target so the kernel selects the source address it WOULD use for an off-box route — no
/// packet is ever sent. This is how a non-loopback local address is obtained without a dependency.
const SOURCE_SELECT_TARGET: (Ipv4Addr, u16) = (Ipv4Addr::new(192, 0, 2, 1), 9);

/// This box's own non-loopback IPv4, or `None` when it has no route off-box at all.
fn routable_local_ipv4() -> Option<Ipv4Addr> {
    let socket = UdpSocket::bind((Ipv4Addr::UNSPECIFIED, 0)).ok()?;
    // UDP `connect` sends NOTHING: it fixes the peer so `local_addr` reports the source address the
    // kernel's routing table selects. A box with no default route fails here, which is reported (never
    // skipped) at the call site.
    socket.connect(SOURCE_SELECT_TARGET).ok()?;
    match socket.local_addr().ok()?.ip() {
        IpAddr::V4(addr) if !addr.is_loopback() && !addr.is_unspecified() => Some(addr),
        _ => None,
    }
}

/// Box B: a `conclave-follower` child plus the address it announced. Reaped on drop.
struct FollowerPeer {
    child: Child,
    addr: SocketAddr,
    /// The child's stdout reader, kept alive for the peer's lifetime.
    ///
    /// It is NOT load-bearing today, and the reason is worth writing down rather than assuming: box B
    /// emits `LISTEN addr=…` and `LISTEN identity …` in ONE stdout write (`probes::repl::follower_listen`) and never
    /// writes stdout again, so both lines are already in the pipe when the read below returns and there
    /// is no later write to SIGPIPE. Holding the reader keeps that a property of THIS test rather than a
    /// dependency on the producer's buffering: if box B ever gains a second stdout write, dropping the
    /// read end here would kill it mid-test (Rust resets SIGPIPE to its default — terminate — in a
    /// spawned child), and that failure would surface as a mysterious connect error, not as a clear one.
    _stdout: BufReader<ChildStdout>,
}

impl FollowerPeer {
    /// Wait for box B to exit within `timeout`: `Some(success)`, or `None` if it is STILL RUNNING at the
    /// deadline. A bounded condition wait, never a fixed sleep.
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

/// Spawn the REAL `conclave-follower` bound to `bind` (a ROUTABLE local address here, which the binary
/// accepts — it refuses only the WILDCARD) and read back its announced `LISTEN addr=` line.
fn spawn_follower_peer_on(bind: SocketAddr, log_capacity: usize, count: u64) -> FollowerPeer {
    let mut child = Command::new(env!("CARGO_BIN_EXE_conclave-follower"))
        .args([
            "--listen",
            &bind.to_string(),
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
    std::env::temp_dir().join(format!("conclave-l41b-venue-refusal-{}-{tag}.json", std::process::id()))
}

/// Run `floor --probe session --follower-peer <addr>` exactly as the launcher's cell-2 arm does.
fn run_floor_cell_two(follower_peer: SocketAddr, out: &Path, run_id: &str) -> Output {
    Command::new(env!("CARGO_BIN_EXE_floor"))
        .args([
            "--probe",
            "session",
            "--follower-peer",
            &follower_peer.to_string(),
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
            "l41b-cell2-venue-refusal",
            "--run",
            run_id,
        ])
        .output()
        .expect("floor must be invocable")
}

/// PROVES (**FIND-0-1**, the missing mandatory negative of the cell-2 venue seam): a cell-2 sweep whose
/// leader child REACHES AND IS SERVED BY box B, but whose replication venue cannot be authenticated,
/// FAILS CLOSED — no artifact, no curve, no `RUN` line — instead of publishing a plausible curve under
/// the replication label.
///
/// ★ WHICH MUTATION REDS THIS — **BOTH** venue guards fail-open, never either alone. The authoritative
/// statement, the reason, and the measured transcript are in THIS FILE'S MODULE HEADER; they are
/// deliberately not restated here, so the two cannot drift apart (which is the defect that produced this
/// note: a header that named a single-guard mutation the test does not actually red against). ★
///
/// # The distinguishing property from `a_cell_two_sweep_with_no_follower_peer_fails_and_publishes_no_curve`
///
/// That test points the child at `127.0.0.1:1`: the dial is REFUSED at the socket, box B does not exist,
/// and nothing about the venue is ever evaluated — a fail-open of EITHER guard leaves it green. Here the
/// child reaches a REAL box B, is served its preamble, and the run dies on the VENUE. Asserted two ways:
///
///  * **BEHAVIOURAL:** box B served its one `--count` connection and exited ZERO — impossible if the dial
///    had been refused, which is exactly what separates this run from the absent-peer one.
///  * **TEXTUAL:** the failure names the VENUE refusal (`derive_venue`'s own message). An absent peer
///    yields a bare connection error with no venue wording, so this phrase is the discriminator. The
///    wording is production code and the coupling is deliberate: it is what names WHICH refusal fired.
///
/// ANTI-FAKE beyond the mutation: the refusal is proven to precede any MEASUREMENT (no `RUN` line, no
/// artifact file at all), which separates a refused cell from one that swept and clipped.
#[test]
fn a_cell_two_sweep_whose_venue_cannot_be_authenticated_fails_after_the_child_connects_back() {
    let _serial = common::floor_serial();

    let Some(routable) = routable_local_ipv4() else {
        panic!(
            "this box has no non-loopback IPv4 address, so the cell-2 VENUE-REFUSAL path cannot be \
             exercised at all: `probes::repl::derive_venue` treats a loopback peer as authoritative and \
             refuses nothing, and the pre-derivation refusals need a child that misbehaves. \
             This is reported as a FAILURE rather than skipped on purpose — a silently-skipped mandatory \
             negative is the probe's silence (RC8), and it would leave the fail-open mutation of \
             `read_child_venue`'s `derive_venue` call unguarded. If this box legitimately cannot route \
             off-host, the seam needs a production fault-injection flag on `conclave-node` (the \
             `tcp-echo --corrupt` precedent; raised as a PLAN forward obligation) \
             rather than a test that quietly passes"
        )
    };

    // Box B must hold at least what the leader child will append, or the CHILD refuses on the capacity
    // oracle before it ever announces — a different (and already-covered) refusal. Size it from the same
    // arithmetic both ends use, taking the larger of the two sweep requirements.
    let capacity = session_log_capacity_for_sweep(PIPELINE_RATES_GRID, N, 0).max(repl_log_capacity_for_sweep(
        PIPELINE_RATES_GRID,
        N,
        0,
    ));

    // A ROUTABLE peer address on THIS box: the child really dials it and is really served, but the venue
    // behind it cannot be authenticated (no IMDS on a dev box; one instance on EC2).
    let peer = spawn_follower_peer_on(SocketAddr::new(IpAddr::V4(routable), 0), capacity, 1);
    let out = out_path("unauthenticatable");
    let _ = std::fs::remove_file(&out);

    let output = run_floor_cell_two(peer.addr, &out, "l41b-cell2-venue-refusal");
    let text = format!(
        "{}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );

    assert!(
        !output.status.success(),
        "a cell-2 sweep whose replication venue could not be AUTHENTICATED must FAIL CLOSED; floor exited \
         {:?}. A zero exit here is design §F4's REFUSE row inverted: the label a paid campaign publishes \
         would be asserted by an unauthenticated instrument (RC8).\n{text}",
        output.status.code()
    );
    assert!(
        !out.exists(),
        "a refused cell must write NO artifact — the refusal happens at construction, before the sweep, \
         so there is nothing to publish. An artifact here means the driver measured a venue it could not \
         name.\n{text}"
    );
    assert!(
        !text.contains("RUN "),
        "the refusal must precede any MEASUREMENT — no `RUN VALID`/`RUN INVALID` line may be printed. A \
         `RUN` line means the sweep started, i.e. the venue check did not gate it.\n{text}"
    );

    // ── THE DISTINGUISHING PROPERTY (behavioural): box B EXISTED and SERVED its one connection, so the
    //    child's dial genuinely succeeded and the run died on the venue — not on a refused socket, which
    //    is the only thing the absent-peer negative exercises.
    match peer.wait_for_exit(EXIT_TIMEOUT) {
        Some(true) => {}
        Some(false) => panic!(
            "box B did NOT serve its one connection cleanly, so the leader child never reached it — this \
             run then failed at the same weak point as `a_cell_two_sweep_with_no_follower_peer_fails_and_\
             publishes_no_curve` and proves NOTHING about the venue seam. The premise of this test is \
             that box B IS reached and the VENUE is what refuses.\n{text}"
        ),
        None => panic!(
            "box B was still running {EXIT_TIMEOUT:?} after floor exited — it never completed its one \
             `--count` iteration, so the child's connection cannot be assumed to have happened.\n{text}"
        ),
    }

    // ── THE DISTINGUISHING PROPERTY (textual): the failure names the VENUE refusal, not a bare socket
    //    error. The wording is production code (`derive_venue`'s message, raised by whichever of the two
    //    redundant guards ran first — see this test's docstring on what that does and does not isolate).
    assert!(
        text.contains("venue could not be authenticated"),
        "the failure must name the VENUE refusal `derive_venue` raises — that is the §F4 row this test \
         pins. An absent peer yields a bare connection error with NO venue wording, so this phrase is \
         what distinguishes a run refused for its venue from one refused for its socket. Any other error \
         means the run died before the venue was ever evaluated, leaving BOTH `derive_venue` call \
         sites (in `dial_follower_peer` and in `read_child_venue`) unguarded.\n{text}"
    );
}
