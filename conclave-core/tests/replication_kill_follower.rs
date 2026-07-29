//! L4.1a-AC6 (SOCKET HALF) — the D17 kill-follower resilience over REAL loopback sockets, against the
//! settled `LeaderNode` two-connection composition (SPEC §12 rungs L4/L5, §8 D17; design §D20 §2).
//!
//! ★ UPDATED AT L5.0 — a RATIFIED SEMANTIC CHANGE, not an assertion bent to match new output. ★
//!
//! Authority: **SPEC v1.21 §10 (rung L5)** and the operator-ratified fork *"`new` / `with_link` /
//! `with_links` ALL configure `n = links + 1`; a leader with one follower IS a 2-node cluster; do NOT
//! introduce a second commit mode."*
//!
//! THE OLD CONTRACT, and why it no longer holds. Until L4.1b these tests read D17-L4 as *"a dead follower
//! does NOT stall the leader **or commit**"*, and asserted it the strongest possible way: after the kill,
//! the client received *every* remaining response, identical to a no-follower baseline. That was true
//! because commit was LEADER-LOCAL — `session_node.rs` applied to the node's own `append_position`, so a
//! follower was an observer and nothing more. At L5 the client's response means **"held by a majority"**,
//! `k = quorum_threshold(2) = 2`, and a dead-and-excluded only follower leaves ONE position in the quorum
//! bag — fewer than `k`, so the estimate is 0, and 0 cannot raise a monotone watermark. Commit FREEZES.
//! The old assertion is now the exact defect `l5_commit_gate.rs` exists to refuse, so it cannot stand.
//!
//! WHAT SURVIVES — the INTENT, which was never "answered" but **"a dead follower must not BREAK the
//! leader"**. D17 is unchanged and is asserted here in the form L5 gives it (design §5 AC8, "BEND, not
//! break"): the client session is NEVER closed for a follower's death, commands are still ACCEPTED and
//! appended, no accepted command is lost, the dead link IS detected, and `run` still exits on the CLIENT
//! close alone. What is NEW — and what makes these L5 tests rather than deleted L4 ones — is the positive
//! assertion that the client is **not answered** while quorum is unavailable, and that the watermark
//! freezes at the last majority-held frontier rather than advancing or regressing.
//!
//! The REJOIN half of BEND ("the majority returns and the backlog drains to full conservation") is not
//! reachable through this fixture — `LeaderNode` has no re-accept path, so a killed link stays killed —
//! and is proven instead by `l5_bend_not_break.rs`, which withholds and then resumes acks on a live link.
//! The bounded-memory half (`append_position` capped at the in-flight ceiling) needs a workload larger
//! than the in-flight cap and is proven there too. Stated rather than silently omitted.
//!
//! DETERMINISTIC by construction (the `replication_loopback.rs` pattern — zero threads, zero sleeps, zero
//! timing assertions): the duty CYCLES are single-thread-driven over non-blocking loopback sockets to a
//! fixed point; a bounded iteration cap turns any BUG (a livelocked leader) into a LOUD hang-failure, never
//! a flake (a loopback FIN is delivered, so the leader observes the close within the bound).

use std::io::{ErrorKind, Read, Write};
use std::net::{Shutdown, TcpListener, TcpStream};
use std::sync::atomic::AtomicBool;

use conclave_core::clock::Clock;
use conclave_core::command::{Command, State};
use conclave_core::log::Log;
use conclave_core::repl_node::LeaderNode;
use conclave_core::replication::FollowerNode;
use conclave_core::session::ConstantToken;

/// A DATA frame carrying a 16-byte command is 24 bytes (8 header + 16), already 8-aligned.
const COMMAND_FRAME_BYTES: u64 = 24;
/// A generous loopback log capacity (the workloads here are a handful of frames).
const CAPACITY: usize = 1 << 16;
/// The bound on every deterministic drive loop — a valid stream converges in a few iterations; the bound
/// only guards a BUG from hanging the suite (a livelocked leader is a loud failure, never a flake).
const MAX_DRIVE_ITERS: usize = 100_000;
/// How many cycles an "and it STAYS that way" assertion drives after reaching its observation. Large
/// enough that a leader which merely answers LATE (rather than not at all) is caught, small enough to stay
/// instant. Chosen against the drive loop's shape, never against a wall-clock.
const SETTLE_ITERS: usize = 20_000;

const FRAME_VERSION: u8 = 1;
const TYP_SESSION_CONNECT: u8 = 3;
const TYP_SESSION_EVENT: u8 = 4;
const TYP_SESSION_COMMAND: u8 = 5;
const TYP_SESSION_RESPONSE: u8 = 6;
const OP_SET: u8 = 1;
const OP_ADD: u8 = 2;

/// Build a 16-byte `SET key=operand` command wire record (opcode@0, key@1, require-zero pad@2..8, LE
/// operand@8..16).
fn set_cmd(key: u8, operand: u64) -> [u8; 16] {
    let mut c = [0u8; 16];
    c[0] = OP_SET;
    c[1] = key;
    c[8..16].copy_from_slice(&operand.to_le_bytes());
    c
}

/// Build a 16-byte `ADD key=operand` command wire record.
fn add_cmd(key: u8, operand: u64) -> [u8; 16] {
    let mut c = [0u8; 16];
    c[0] = OP_ADD;
    c[1] = key;
    c[8..16].copy_from_slice(&operand.to_le_bytes());
    c
}

/// The ordered post-apply register values `commands` produce, computed by an INDEPENDENT reference
/// [`State`] applying the same order-sensitive workload — so a response sequence that matches it cannot
/// have been produced by an out-of-order, duplicated or dropped apply. At L5 this is the trajectory of the
/// commands a MAJORITY held; the commands appended after the majority was lost have no entry here at all.
fn expected_responses(commands: &[[u8; 16]]) -> Vec<u64> {
    let mut state = State::default();
    commands
        .iter()
        .map(|c| state.apply(Command::decode(c).expect("valid command")))
        .collect()
}

fn frame_header(len: usize, typ: u8) -> [u8; 8] {
    let mut header = [0u8; 8];
    header[0..4].copy_from_slice(&(len as i32).to_le_bytes());
    header[4] = FRAME_VERSION;
    header[5] = typ;
    header
}

/// Encode a `SESSION_CONNECT` frame carrying `credentials` (design §1).
fn encode_connect(credentials: &[u8]) -> Vec<u8> {
    let len = 8 + credentials.len();
    let mut frame = Vec::with_capacity(len);
    frame.extend_from_slice(&frame_header(len, TYP_SESSION_CONNECT));
    frame.extend_from_slice(credentials);
    frame
}

/// Encode a `SESSION_COMMAND {session_id, seq, command}` frame (design §1): 8 header + 32 payload.
fn encode_command(session_id: u64, seq: u64, command16: &[u8; 16]) -> [u8; 40] {
    let mut frame = [0u8; 40];
    frame[0..8].copy_from_slice(&frame_header(40, TYP_SESSION_COMMAND));
    frame[8..16].copy_from_slice(&session_id.to_le_bytes());
    frame[16..24].copy_from_slice(&seq.to_le_bytes());
    frame[24..40].copy_from_slice(command16);
    frame
}

/// Write `bytes` to a NON-BLOCKING `stream`, retrying on `WouldBlock` (a bounded busy-retry — NO sleep,
/// NO leader drive, so it does not mask a stalled leader). The batches here are a few small frames that fit
/// the socket send buffer, so this completes immediately; the bound only guards a stuck buffer as a loud
/// failure. Deliberately does NOT drive the leader — the point is that the WRITE succeeds independently, so
/// the subsequent drive is what proves the leader SERVES the buffered commands.
fn nb_write_all(stream: &mut TcpStream, mut bytes: &[u8]) {
    for _ in 0..MAX_DRIVE_ITERS {
        if bytes.is_empty() {
            return;
        }
        match stream.write(bytes) {
            Ok(0) => panic!("client write returned 0 (peer gone)"),
            Ok(n) => bytes = &bytes[n..],
            Err(ref e) if e.kind() == ErrorKind::WouldBlock => {}
            Err(e) => panic!("client write error: {e}"),
        }
    }
    panic!("could not write the client batch within the bound (send buffer stuck)");
}

/// A connected loopback TCP pair (both ends blocking on return; the compositions set their own end
/// non-blocking internally). The listener is dropped after the accept — the pair outlives it.
fn loopback_pair() -> (TcpStream, TcpStream) {
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind loopback");
    let addr = listener.local_addr().expect("local addr");
    let a = TcpStream::connect(addr).expect("connect loopback");
    let (b, _peer) = listener.accept().expect("accept loopback");
    (a, b)
}

/// A fixed monotonic clock reading 0 forever — the client liveness never fires during the manual drive (no
/// wall-clock enters the test; determinism, SPEC §1/§6).
struct FixedClock;
impl Clock for FixedClock {
    fn now_nanos(&self) -> u64 {
        0
    }
}

/// Non-blocking-read whatever the node sent the client, parsing complete `SESSION_EVENT`/`SESSION_RESPONSE`
/// frames out of the running buffer: an EVENT (reason OPEN) sets `opened`; each RESPONSE's post-apply value
/// is pushed to `responses`.
fn drain_client(client: &mut TcpStream, recv: &mut Vec<u8>, responses: &mut Vec<u64>, opened: &mut bool) {
    let mut scratch = [0u8; 4096];
    match client.read(&mut scratch) {
        Ok(0) => {}
        Ok(n) => recv.extend_from_slice(&scratch[..n]),
        Err(ref e) if e.kind() == ErrorKind::WouldBlock => {}
        Err(e) => panic!("client read error: {e}"),
    }
    let mut offset = 0usize;
    while recv.len() - offset >= 8 {
        let len = i32::from_le_bytes(recv[offset..offset + 4].try_into().unwrap()) as usize;
        assert!(len >= 8, "a node frame length must be at least a header");
        if recv.len() - offset < len {
            break; // the rest of this frame has not arrived yet
        }
        let typ = recv[offset + 5];
        let payload = &recv[offset + 8..offset + len];
        match typ {
            TYP_SESSION_EVENT => {
                assert_eq!(payload[8], 0, "the session must open (REASON_OPEN)");
                *opened = true;
            }
            TYP_SESSION_RESPONSE => responses.push(u64::from_le_bytes(payload[8..16].try_into().unwrap())),
            other => panic!("unexpected node frame typ {other}"),
        }
        offset += len;
    }
    recv.drain(..offset);
}

// ─── AC6 socket half — the load-bearing D17 assertion ────────────────────────────────────────────────────

/// PROVES (**L4.1a-AC6 / D17, in its L5 form** — the load-bearing kill-follower assertion): a follower
/// killed MID-STREAM (its TCP connection dropped after it was alive and acking) is DETECTED by the leader
/// — `FollowerLink`'s EOF/socket-error `closed=true` branch fires — and the leader BENDS: the CLIENT
/// session is never closed, commands submitted after the death are still ACCEPTED and appended, none is
/// lost, and the commit watermark FREEZES at the last majority-held frontier rather than advancing to the
/// leader's own append cursor or regressing.
///
/// ★ UPDATED AT L5.0 (SPEC v1.21 §10; the operator-ratified one-commit-rule fork). ★ The OLD assertion
/// here was that the client receives EVERY remaining response after the kill — true under leader-local
/// commit, and now the exact defect `l5_commit_gate.rs` exists to refuse: with the only follower dead the
/// configured 2-member cluster has no majority, so answering would mean answering without one. See this
/// file's header for the full old-vs-new contract.
///
/// ANTI-FAKE / MUTATION-PROOF, in four parts:
///
///  * **A differential control comes first.** Batch 1 is served to COMPLETION while the follower acks
///    honestly, so the silence afterwards cannot be a leader that never worked. (Strengthened at L5.0 from
///    "at least one response" to "all of batch 1", which also gives the post-kill assertions a
///    deterministic frontier to be measured against.)
///  * **The kill is CONFIRMED before batch 2 exists.** `follower_link_closed()` is polled to a bound and
///    only then is batch 2 written, with a write that does not drive the leader — a dead-but-not-yet-
///    excluded link merely FREEZES its position, which stalls commit under a dynamic-`k` implementation
///    too, so an assertion taken too early would pass under the defect it exists to catch.
///  * **`append_position()` separates the two ways to be silent.** Batch 2 MUST reach the log; a leader
///    that stopped consuming ingress would also produce no responses, and that reading is refused here.
///  * **`!leader.is_closed()` is asserted EVERY cycle after the kill**, which is the BREAK the whole rung
///    forbids: a leader that tore down its client because a follower died would be a D17 break, and a
///    break is a BLOCKER.
#[test]
fn a_follower_killed_mid_stream_never_breaks_the_leader_which_keeps_accepting_but_stops_answering() {
    let token = b"kill-follower-token".to_vec();
    // Two client batches: batch 1 flows before/around the kill; batch 2 is submitted only AFTER the dead
    // link is CONFIRMED, so serving it proves the leader serves its client with a known-dead follower.
    let batch1 = [set_cmd(0, 0xAAAA), add_cmd(0, 5), set_cmd(1, 0xBEEF), add_cmd(0, 7)];
    let batch2 = [set_cmd(2, 11), add_cmd(0, 13), set_cmd(3, 0xF00D), add_cmd(0, 17)];
    let all: Vec<[u8; 16]> = batch1.iter().chain(batch2.iter()).copied().collect();
    // Only batch 1 is ever answered: it is the range a MAJORITY held. The reference trajectory is
    // therefore batch 1's prefix, computed over the same order-sensitive workload.
    let expected_batch1 = expected_responses(&batch1);

    let (mut client, node_client) = loopback_pair();
    let (leader_follower_end, follower_end) = loopback_pair();
    let mut leader = LeaderNode::new(
        node_client,
        leader_follower_end,
        Log::with_capacity(CAPACITY),
        ConstantToken::new(token.clone()),
        FixedClock,
    );
    let mut follower = Some(FollowerNode::new(follower_end, CAPACITY).expect("the follower connects + JOINs"));

    // Buffer the handshake + batch 1 up front (blocking), then switch to non-blocking so the drive loop
    // never blocks — the leader drains one command per cycle from the kernel buffer.
    client.write_all(&encode_connect(&token)).expect("send CONNECT");
    for (i, c) in batch1.iter().enumerate() {
        client
            .write_all(&encode_command(1, (i + 1) as u64, c))
            .expect("send COMMAND");
    }
    client.set_nonblocking(true).expect("client non-blocking");

    // Phase 1: drive leader + follower until batch 1 is served IN FULL — the pre-kill healthy state, and
    // the differential control the post-kill silence is measured against. Every one of these responses is
    // majority-committed: the leader's watermark can only reach batch 1's frontier once the follower has
    // acked it, which is the L5 half this control now also proves.
    let mut recv: Vec<u8> = Vec::new();
    let mut responses: Vec<u64> = Vec::new();
    let mut opened = false;
    let mut alive = false;
    for _ in 0..MAX_DRIVE_ITERS {
        leader.service_cycle();
        if let Some(f) = follower.as_mut() {
            f.receive_poll();
            f.ack_poll();
        }
        drain_client(&mut client, &mut recv, &mut responses, &mut opened);
        let acked = follower.as_ref().map(|f| f.acked_position()).unwrap_or(0);
        if acked > 0 && responses.len() == batch1.len() {
            alive = true;
            break;
        }
    }
    assert!(
        alive,
        "batch 1 must be served IN FULL while the follower is alive and acking a boundary — {} of {} \
         responses arrived. Without this control the silence after the kill would prove nothing about the \
         majority and everything about a broken leader",
        responses.len(),
        batch1.len()
    );
    assert_eq!(
        responses, expected_batch1,
        "batch 1's responses are the post-apply register values, in order"
    );
    assert!(opened, "the client session must have opened before the kill");
    assert!(
        !leader.follower_link_closed(),
        "the follower link must be HEALTHY before the kill"
    );
    assert!(!leader.is_closed(), "the client session must be open before the kill");
    let acked_before_kill = follower.as_ref().unwrap().acked_position();
    assert!(
        acked_before_kill >= COMMAND_FRAME_BYTES,
        "the follower applied at least one whole frame"
    );

    // ── KILL the follower mid-stream: drop its runtime, closing the socket (the leader will see EOF/RST). ──
    drop(follower.take());

    // Phase 2: drive the LEADER ONLY (the follower is gone) until the dead link is CONFIRMED. `!is_closed()`
    // is asserted EVERY cycle (a dead follower must never tear down the client). The FIN is delivered +
    // durable on loopback, so the close is observed within the bound; the bound only guards a livelock BUG.
    let mut link_closed_observed = false;
    for _ in 0..MAX_DRIVE_ITERS {
        leader.service_cycle();
        drain_client(&mut client, &mut recv, &mut responses, &mut opened);
        // THE load-bearing D17 assertion: the CLIENT session is never torn down by the follower's death.
        assert!(
            !leader.is_closed(),
            "the leader CLOSED its client session when the FOLLOWER died — a dead follower must BEND the \
             leader (commit stalls), never BREAK it (D17). A break is a BLOCKER"
        );
        if leader.follower_link_closed() {
            link_closed_observed = true;
            break;
        }
    }
    assert!(
        link_closed_observed,
        "the leader must DETECT the dead follower — FollowerLink's EOF/socket-error close branch must fire \
         (follower_link_closed() becomes true). Until it does, the link's position is merely FROZEN, which \
         stalls commit under a dynamic-`k` implementation too — so the assertions below would pass under \
         the very defect they exist to catch"
    );

    // Phase 3: ONLY NOW submit batch 2, with a write that does NOT drive the leader, and settle. The
    // configured cluster is 2 members and one is dead, so there is no majority: every batch-2 command must
    // reach the LOG and NONE of them may be answered.
    for (i, c) in batch2.iter().enumerate() {
        let seq = (batch1.len() + i + 1) as u64;
        nb_write_all(&mut client, &encode_command(1, seq, c));
    }
    for _ in 0..SETTLE_ITERS {
        leader.service_cycle();
        drain_client(&mut client, &mut recv, &mut responses, &mut opened);
        assert!(
            !leader.is_closed(),
            "the client session must stay OPEN across the whole settle — BEND, not break (D17)"
        );
    }

    assert_eq!(
        leader.append_position(),
        all.len() as u64 * COMMAND_FRAME_BYTES,
        "★ D17 in its L5 form: a lost majority gates APPLY, not INGRESS. ★ Every batch-2 command must reach \
         the log — no ACCEPTED command may be lost, and a leader that stopped consuming its client would \
         make the response assertion below pass for entirely the wrong reason"
    );
    assert_eq!(
        responses, expected_batch1,
        "★ THE L5 CONTRACT (SPEC v1.21 §10). ★ With the only follower dead the configured 2-member cluster \
         has no majority (`k = 2`, one position left), so the monotone watermark FREEZES at batch 1's \
         frontier: the responses stay exactly batch 1's, and batch 2 is appended but never answered. The \
         OLD L4 assertion here was `responses == expected(batch1 ++ batch2)`, which is leader-local commit — \
         answering a client for commands no majority holds"
    );
    assert_eq!(
        leader.commit_position(),
        batch1.len() as u64 * COMMAND_FRAME_BYTES,
        "and the watermark itself sits at batch 1's frontier — neither advanced to the leader's own append \
         position ({} bytes) nor regressed",
        leader.append_position()
    );
    assert!(
        !leader.is_closed(),
        "the client session is still open after the settle (BEND, not break)"
    );
    assert!(
        leader.follower_link_closed(),
        "the follower link stays closed (it is not resurrected)"
    );
}

// ─── AC6 socket half — the run-loop must not exit on a dead follower ──────────────────────────────────────

/// PROVES (**L4.1a-AC6 / D17, in its L5 form** — the production `run` loop is not ended by a dead
/// follower): `LeaderNode::run` exits on the CLIENT close and on nothing else. A follower that JOINed then
/// died (its link `closed=true` during the run) does NOT end the loop, does NOT close the client session,
/// and does NOT stop ingress — every command still reaches the log. What it DOES stop is COMMIT: with no
/// majority the client is answered nothing at all.
///
/// ★ UPDATED AT L5.0 (SPEC v1.21 §10; the operator-ratified one-commit-rule fork). ★ The OLD assertion was
/// that every ordered post-apply response is delivered despite the dead follower — leader-local commit.
/// The INTENT was never "answered": it was *"`run` keeps going, and terminates on the CLIENT"*, which is
/// what a mutation adding `if self.follower_link_closed() { return; }` would break. That intent is intact
/// and is now proven by a stronger pair of observations than the old one, because "no responses" alone
/// would also be produced by a leader that exited early — and `append_position` refuses that reading.
///
/// ANTI-FAKE / MUTATION-PROOF, in three parts:
///
///  * **`append_position()` replaces the response vector as the mutation oracle.** It must equal the WHOLE
///    workload: `run` consumed every buffered command before the client's EOF ended it. ★ MEASURED, not
///    reasoned: adding `if self.follower_link_closed() { return; }` to `LeaderNode::run` reds this test
///    twice over — `is_closed()` fires first (`run` returned while the client was still open) and
///    `append_position` reads **24**, one frame of the required 120, because the mutant dies as soon as the
///    JOIN-then-EOF lands. ★ That is the mutation this test has always existed to catch; the old test
///    caught it through the response sequence, which is empty by design at L5, so this is what carries it.
///  * **`opened` is the alive-not-dead control.** The `SESSION_EVENT{OPEN}` is enqueued by INGRESS and
///    flushed by egress, never by the apply path, so it arrives even with commit frozen. Without it,
///    "zero responses" could not be told apart from a node that never worked.
///  * **The response vector must be EMPTY**, not merely short: the configured 2-member cluster lost its
///    only follower before any ack, so NO command was ever held by a majority and none may be answered.
#[test]
fn leader_run_ends_on_the_client_eof_not_on_a_dead_follower_and_answers_nothing_without_a_majority() {
    let token = b"run-dead-follower".to_vec();
    let commands = [
        set_cmd(0, 100),
        add_cmd(0, 5),
        set_cmd(1, 9),
        add_cmd(0, 2),
        set_cmd(2, 77),
    ];

    let (mut client, node_client) = loopback_pair();
    let (leader_follower_end, follower_end) = loopback_pair();

    // A follower that JOINs (sends its handshake) then immediately DIES: its socket closes, so the leader
    // reads the JOIN then hits EOF during the run — the link closes mid-run.
    let follower = FollowerNode::new(follower_end, CAPACITY).expect("the follower connects + JOINs");
    drop(follower); // the JOIN is already in the leader's socket buffer; the FIN follows it in order.

    // Pre-buffer the client's whole request stream + a write-half EOF, so `run` self-terminates on the
    // CLIENT close (single-threaded, no external stop — the loopback pattern).
    client.write_all(&encode_connect(&token)).expect("send CONNECT");
    for (i, c) in commands.iter().enumerate() {
        client
            .write_all(&encode_command(1, (i + 1) as u64, c))
            .expect("send COMMAND");
    }
    client
        .shutdown(Shutdown::Write)
        .expect("EOF the client after the commands");

    let mut leader = LeaderNode::new(
        node_client,
        leader_follower_end,
        Log::with_capacity(CAPACITY),
        ConstantToken::new(token.clone()),
        FixedClock,
    );
    let stop = AtomicBool::new(false);
    leader.run(&stop); // must consume the client's whole stream to EOF DESPITE the dead follower, then end.

    assert!(
        leader.is_closed(),
        "run returns on the CLIENT EOF (its purpose is serving the client)"
    );
    assert!(
        leader.follower_link_closed(),
        "the follower link MUST have closed during the run (the follower died) — proving run kept RUNNING \
         with a closed follower link, not that the follower stayed alive"
    );
    assert_eq!(
        leader.append_position(),
        commands.len() as u64 * COMMAND_FRAME_BYTES,
        "★ THE MUTATION ORACLE. ★ `run` must have consumed the client's WHOLE buffered stream before the \
         EOF ended it: a dead follower stops COMMIT, never INGRESS. A `run` (or `service_cycle`) that \
         returned early on `follower_link_closed()` dies partway through the buffered commands and shows a \
         SHORT append frontier here"
    );
    assert_eq!(
        leader.commit_position(),
        0,
        "and the commit watermark never left zero: the only follower died before acking anything, so the \
         configured 2-member cluster never had a majority"
    );

    // Drain the client to EOF: whatever the leader wrote was written before it closed its client end.
    drop(leader);
    let mut recv = Vec::new();
    let mut buf = [0u8; 4096];
    loop {
        match client.read(&mut buf) {
            Ok(0) => break,
            Ok(n) => recv.extend_from_slice(&buf[..n]),
            Err(e) => panic!("client read error: {e}"),
        }
    }
    let mut responses = Vec::new();
    let mut opened = false;
    let mut offset = 0usize;
    while recv.len() - offset >= 8 {
        let len = i32::from_le_bytes(recv[offset..offset + 4].try_into().unwrap()) as usize;
        assert!(len >= 8 && recv.len() - offset >= len, "a complete node frame");
        let typ = recv[offset + 5];
        let payload = &recv[offset + 8..offset + len];
        match typ {
            TYP_SESSION_EVENT => {
                assert_eq!(payload[8], 0, "the session must open (REASON_OPEN)");
                opened = true;
            }
            TYP_SESSION_RESPONSE => responses.push(u64::from_le_bytes(payload[8..16].try_into().unwrap())),
            other => panic!("unexpected node frame typ {other}"),
        }
        offset += len;
    }
    assert!(
        opened,
        "the client must have received the SESSION_EVENT open — it is enqueued by INGRESS and flushed by \
         egress, never by the apply path, so it arrives even with commit frozen. Without it, the empty \
         response vector below could not be told apart from a node that never worked at all"
    );
    assert!(
        responses.is_empty(),
        "★ THE L5 CONTRACT (SPEC v1.21 §10). ★ The only follower died before acking anything, so no command \
         was EVER held by a majority and none may be answered — yet the client received {} response(s). The \
         OLD L4 assertion here was `responses == expected_responses(&commands)`, which is leader-local \
         commit: answering a client for commands only this one process holds",
        responses.len()
    );
}
