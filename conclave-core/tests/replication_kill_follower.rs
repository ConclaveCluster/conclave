//! L4.1a-AC6 (SOCKET HALF) — the D17-L4 kill-follower resilience over REAL loopback sockets, against the
//! settled `LeaderNode` two-connection composition (SPEC §12 rung L4, §8 D17-L4; design §D20 §2).
//!
//! D17-L4: "a dead follower does NOT stall the leader or commit." The composition-independent resource +
//! convergence half is proven in-process by `replication_resilience.rs`; THIS file proves the half that
//! needs the composed leader runtime: kill the follower's TCP connection mid-stream and assert the leader
//! DETECTS the dead link (`FollowerLink`'s EOF/socket-error `closed=true` branches fire) WHILE it keeps
//! serving its CLIENT UNIMPAIRED — the identical response sequence a no-follower leader produces, no loss,
//! no client close, no stall.
//!
//! DETERMINISTIC by construction (the `replication_loopback.rs` pattern — zero threads, zero sleeps, zero
//! timing assertions): the duty CYCLES are single-thread-driven over non-blocking loopback sockets to a
//! fixed point; a bounded iteration cap turns any BUG (a stalled leader) into a LOUD hang-failure, never a
//! flake (a loopback FIN is delivered, so the leader observes the close within the bound).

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
/// only guards a BUG from hanging the suite (a stalled leader is a loud failure, never a flake).
const MAX_DRIVE_ITERS: usize = 100_000;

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

/// The ordered post-apply register values `commands` produce — the NO-FOLLOWER BASELINE the client must
/// receive whether or not a follower is attached (leader-local commit; proven independently by
/// `replication_loopback.rs::leader_node_run_serves_a_client_to_eof_and_self_terminates`).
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

/// PROVES (**L4.1a-AC6 / D17-L4**, the load-bearing kill-follower assertion): a follower killed MID-STREAM
/// (its TCP connection dropped after it was alive and acking) is DETECTED by the leader — `FollowerLink`'s
/// EOF/socket-error `closed=true` branch fires (`follower_link_closed()` becomes true) — WHILE the leader
/// keeps serving its CLIENT UNIMPAIRED: the client connection never closes, and the client receives EVERY
/// remaining post-apply response, in order, identical to the no-follower baseline. A dead follower does not
/// stall the leader or its commit.
///
/// ANTI-FAKE / MUTATION-PROOF: the kill happens AFTER the follower has genuinely acked a boundary (proven
/// alive) and BEFORE all client work is done (responses remain), so the leader must serve real client
/// commands with a dead follower link. A mutation that stalled the client duty on a closed follower link —
/// e.g. `service_cycle` early-returning when `link.is_closed()`, or gating commit on the follower — leaves
/// the client short of `commands.len()` responses and RED. Asserting `!leader.is_closed()` EVERY cycle after
/// the kill rules out the leader tearing down the client when the follower died. The response sequence is
/// the order-sensitive running register value (state-entangled), so a skipped/duplicated apply also reds.
#[test]
fn a_follower_killed_mid_stream_does_not_stall_the_leader_which_keeps_serving_its_client() {
    let token = b"kill-follower-token".to_vec();
    // Two client batches: batch 1 flows before/around the kill; batch 2 is submitted only AFTER the dead
    // link is CONFIRMED, so serving it proves the leader serves its client with a known-dead follower.
    let batch1 = [set_cmd(0, 0xAAAA), add_cmd(0, 5), set_cmd(1, 0xBEEF), add_cmd(0, 7)];
    let batch2 = [set_cmd(2, 11), add_cmd(0, 13), set_cmd(3, 0xF00D), add_cmd(0, 17)];
    let all: Vec<[u8; 16]> = batch1.iter().chain(batch2.iter()).copied().collect();
    let expected = expected_responses(&all);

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

    // Phase 1: drive leader + follower until the follower is provably ALIVE (acked a boundary) and at least
    // one client response has flowed — the pre-kill healthy state.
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
        if acked > 0 && !responses.is_empty() {
            alive = true;
            break;
        }
    }
    assert!(
        alive,
        "the follower must have been alive and acking a boundary before the kill"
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

    // Phase 2: drive the LEADER ONLY (the follower is gone). Once the dead link is CONFIRMED, submit batch 2
    // and require the client to be served to completion — the clean D17 discriminator. `!is_closed()` is
    // asserted EVERY cycle (a dead follower must never tear down the client). The FIN is delivered + durable
    // on loopback, so the close is observed within the bound; the bound only guards a stalled-leader BUG.
    let mut link_closed_observed = false;
    let mut batch2_submitted = false;
    let mut converged = false;
    for _ in 0..MAX_DRIVE_ITERS {
        leader.service_cycle();
        drain_client(&mut client, &mut recv, &mut responses, &mut opened);
        // THE load-bearing D17 assertion: the CLIENT session is never torn down by the follower's death.
        assert!(
            !leader.is_closed(),
            "the leader CLOSED its client session when the FOLLOWER died — a dead follower must not impair \
             the client path (D17-L4)"
        );
        if leader.follower_link_closed() {
            link_closed_observed = true;
            if !batch2_submitted {
                // The link is now CONFIRMED dead. Submit more client work — it MUST still be served. A
                // leader that stalled its client on the dead follower link leaves these unserved (RED).
                for (i, c) in batch2.iter().enumerate() {
                    let seq = (batch1.len() + i + 1) as u64;
                    nb_write_all(&mut client, &encode_command(1, seq, c));
                }
                batch2_submitted = true;
            }
        }
        if batch2_submitted && responses.len() == all.len() {
            converged = true;
            break;
        }
    }
    assert!(
        link_closed_observed,
        "the leader must DETECT the dead follower — FollowerLink's EOF/socket-error close branch must fire \
         (follower_link_closed() becomes true)"
    );
    assert!(
        converged,
        "with the follower link CONFIRMED dead, the client must STILL be served to completion (every \
         response, no loss, no stall) — a leader that stalled its client on the dead link never converges here"
    );
    assert_eq!(
        responses, expected,
        "the client's response sequence must be IDENTICAL to the no-follower baseline (the ordered \
         post-apply register values) — a dead follower changes nothing the client observes"
    );
    assert!(
        !leader.is_closed(),
        "the client session is still open after serving every command"
    );
    assert!(
        leader.follower_link_closed(),
        "the follower link stays closed (it is not resurrected)"
    );
}

// ─── AC6 socket half — the run-loop must not exit on a dead follower ──────────────────────────────────────

/// PROVES (**L4.1a-AC6 / D17-L4**, the production `run` loop ignores a dead follower): `LeaderNode::run`
/// serves its client to EOF and self-terminates on the CLIENT close ONLY — a follower that JOINed then died
/// (its link `closed=true` during the run) does NOT end the loop. The client receives every response.
///
/// ANTI-FAKE / MUTATION-PROOF: the follower socket is closed before `run` (it sends its JOIN, then drops),
/// so `follower_link_closed()` becomes true DURING the run. A mutation adding `if self.follower_link_closed()
/// { return; }` (or otherwise ending `run`/`service_cycle` on the follower close) would return `run` before
/// serving all client commands, leaving the drained response sequence short of the workload — RED. The test
/// asserts both that `run` returned on the CLIENT EOF (`is_closed()`), that the follower link DID close, and
/// that every ordered post-apply response was delivered despite it.
#[test]
fn leader_run_serves_the_client_to_eof_despite_a_follower_that_joined_then_died() {
    let token = b"run-dead-follower".to_vec();
    let commands = [
        set_cmd(0, 100),
        add_cmd(0, 5),
        set_cmd(1, 9),
        add_cmd(0, 2),
        set_cmd(2, 77),
    ];
    let expected = expected_responses(&commands);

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
    leader.run(&stop); // must serve the client to EOF DESPITE the dead follower, then self-terminate.

    assert!(
        leader.is_closed(),
        "run returns on the CLIENT EOF (its purpose is serving the client)"
    );
    assert!(
        leader.follower_link_closed(),
        "the follower link MUST have closed during the run (the follower died) — proving run kept serving \
         DESPITE a closed follower link, not because the follower stayed alive"
    );

    // Drain the client to EOF: every response was written before the leader closed its client end.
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
    assert!(opened, "the client must have received the SESSION_EVENT open");
    assert_eq!(
        responses, expected,
        "LeaderNode::run must respond to EVERY command in order despite the dead follower (leader-local \
         commit, D17-L4 keep-serving)"
    );
}
