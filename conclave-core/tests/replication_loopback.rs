//! L4.1a — the leader/follower loopback NODE COMPOSITION wiring proof (SPEC §12 rung L4, §9; design §D20).
//!
//! The pre-written behavioral suite (`replication_*.rs`) drives the `Log`/`Follower`/codec surfaces in
//! process; THIS file proves the composed NODE runtimes are production-wired — the leader duties
//! (`FollowerLink::{replicate_poll, ack_poll}`) and the `FollowerNode`/`LeaderNode` compositions are
//! REACHED and drive a follower to BYTE-IDENTICAL state over REAL loopback `TcpStream`s, the same socket
//! surface the L4.1b bench pair will drive. Without this the leader duties + the compositions would be
//! phantom (100% unit coverage, zero production callers).
//!
//! DETERMINISTIC by construction: the convergence proofs single-thread-drive the duty CYCLES over
//! non-blocking loopback sockets to a fixed point (`follower_durable == append_position`); the run-loop
//! proofs pre-buffer a whole stream (+ an EOF) so `run` self-terminates on the peer EOF. NO threads, NO
//! sleeps, NO timing assertions — so it is flake-free (zero-flaky standard). The socket-half of the D17
//! kill-follower resilience (AC6) is written by the test-writer against this settled composition API; this
//! file proves the compositions replicate and their production `run` loops serve + terminate.

use std::io::{ErrorKind, Read, Write};
use std::net::{Shutdown, TcpListener, TcpStream};
use std::sync::atomic::AtomicBool;

use conclave_core::clock::Clock;
use conclave_core::command::{Command, State};
use conclave_core::log::Log;
use conclave_core::repl_node::LeaderNode;
use conclave_core::replication::{FollowerLink, FollowerNode};
use conclave_core::session::ConstantToken;

/// A DATA frame carrying a 16-byte command is 24 bytes (8 header + 16), already 8-aligned.
const COMMAND_FRAME_BYTES: u64 = 24;
/// A generous loopback log capacity (the workloads here are a handful of frames).
const CAPACITY: usize = 1 << 16;
/// The bound on the deterministic convergence loop — a valid stream converges in a few iterations; the
/// bound only guards a BUG from hanging the suite (a livelock is a loud failure, never a flake).
const MAX_DRIVE_ITERS: usize = 100_000;

// ─── shared wire helpers (design §4 command record + design §1 session frames — design-pinned literals) ──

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

/// The serialized state after applying `commands` in order — the leader's byte-identical ground truth.
fn expected_state(commands: &[[u8; 16]]) -> [u8; 64] {
    let mut state = State::default();
    for c in commands {
        state.apply(Command::decode(c).expect("valid command"));
    }
    state.serialize()
}

/// An 8-byte frame header (LE `len`, `version`, `typ`, require-zero pad) for a session frame of `len` bytes.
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

/// A connected loopback TCP pair (both ends blocking on return; the compositions set their own end
/// non-blocking internally). The listener is dropped after the accept — the pair outlives it.
fn loopback_pair() -> (TcpStream, TcpStream) {
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind loopback");
    let addr = listener.local_addr().expect("local addr");
    let a = TcpStream::connect(addr).expect("connect loopback");
    let (b, _peer) = listener.accept().expect("accept loopback");
    (a, b)
}

/// A fixed monotonic clock reading 0 forever — the client liveness never fires during the manual drive
/// (no wall-clock enters the test; determinism, SPEC §1/§6). The follower reads no clock at all.
struct FixedClock;
impl Clock for FixedClock {
    fn now_nanos(&self) -> u64 {
        0
    }
}

// ─── the wiring proofs ───────────────────────────────────────────────────────────────────────────────────

/// PROVES (**L4.1a wiring**, the leader duties + the follower runtime over real sockets): a leader `Log`
/// with committed frames, streamed by a `FollowerLink` to a `FollowerNode` over loopback, drives the
/// follower to BYTE-IDENTICAL state; the leader's OBSERVED `follower_durable` advances to the append
/// frontier via the follower's acks. This reaches `replicate_poll` / `ack_poll` (the composable leader
/// duties) and the whole `FollowerNode` receive+apply+ack loop through real TCP.
///
/// ANTI-FAKE: the follower is a SEPARATE `FollowerNode` fed ONLY the bytes the `FollowerLink` streams over
/// the socket (no shared state) — convergence to `expected_state` is possible only if the real duties moved
/// the real bytes and the real apply produced byte-identical state. `follower_durable == append_position`
/// is possible only if the follower's real acks were parsed by the real `ack_poll`.
#[test]
fn a_follower_link_streams_the_retained_log_to_a_follower_node_and_converges() {
    let commands = [
        set_cmd(0, 0xAAAA_BBBB),
        add_cmd(0, 5),
        set_cmd(3, 0xDEAD_BEEF),
        add_cmd(0, 7),
        set_cmd(1, 42),
        add_cmd(3, 0x1111),
    ];
    let mut log = Log::with_capacity(CAPACITY);
    for c in &commands {
        log.append(c).expect("leader capacity");
    }
    let target = log.append_position();
    assert_eq!(target, commands.len() as u64 * COMMAND_FRAME_BYTES);

    let (leader_end, follower_end) = loopback_pair();
    let mut link = FollowerLink::new(leader_end);
    let mut follower = FollowerNode::new(follower_end, CAPACITY).expect("the follower connects + JOINs");

    let mut converged = false;
    for _ in 0..MAX_DRIVE_ITERS {
        link.ack_poll(&log); // read the JOIN handshake, then ACKs
        link.replicate_poll(&log); // stream the retained log bytes
        follower.receive_poll(); // read leader bytes → feed + apply
        follower.ack_poll(); // send an ACK for the latest boundary
        assert!(!link.is_closed(), "the follower link must not close on a valid stream");
        assert!(
            !follower.is_closed(),
            "the follower node must not close on a valid stream"
        );
        if link.follower_durable() == target && follower.acked_position() == target {
            converged = true;
            break;
        }
    }
    assert!(
        converged,
        "the leader and follower must converge within the iteration bound"
    );
    assert_eq!(
        follower.state_serialized(),
        expected_state(&commands),
        "the follower must reach the leader's BYTE-IDENTICAL state (the §9 cross-node spine)"
    );
}

/// PROVES (**L4.1a wiring**, the full `LeaderNode` composition end-to-end): a real client submits commands
/// over a loopback socket to a `LeaderNode`, which — on ONE thread — applies + responds (leader-local
/// commit) AND replicates to a `FollowerNode`; the client receives every post-apply response AND the
/// follower converges to the leader's byte-identical state. This reaches the composed leader run cycle
/// (`SessionNode::service_cycle` + `replicate_poll` + `ack_poll`) through real sockets.
///
/// ANTI-FAKE: the client and the follower are SEPARATE endpoints; the client's responses come only from
/// the leader's apply path and the follower's state comes only from the replicated bytes. A leader that
/// gated commit on the follower ack would hang the client (leader-local commit is what lets both proceed);
/// a composition that dropped the replication duties would leave the follower at the zero state. Both the
/// client responses AND the follower state are the order-sensitive running register values.
#[test]
fn a_leader_node_serves_a_client_and_replicates_to_a_follower() {
    let token = b"l4-node-token".to_vec();
    let commands = [
        set_cmd(0, 1000),
        add_cmd(0, 5),
        set_cmd(2, 0xCAFE),
        add_cmd(0, 3),
        set_cmd(5, 77),
    ];
    let expected = expected_state(&commands);

    let (mut client, node_client) = loopback_pair();
    let (leader_follower_end, follower_end) = loopback_pair();

    let mut leader = LeaderNode::new(
        node_client,
        leader_follower_end,
        Log::with_capacity(CAPACITY),
        ConstantToken::new(token.clone()),
        FixedClock,
    );
    let mut follower = FollowerNode::new(follower_end, CAPACITY).expect("the follower connects + JOINs");

    // Submit the handshake + every command up front (the session id is the design-pinned first id 1 — a
    // deterministic node-local counter, so no need to read the EVENT before framing commands). The kernel
    // buffers them; the node drains one frame per cycle. Written while blocking, then switch to non-blocking.
    client.write_all(&encode_connect(&token)).expect("send CONNECT");
    for (i, c) in commands.iter().enumerate() {
        client
            .write_all(&encode_command(1, (i + 1) as u64, c))
            .expect("send COMMAND");
    }
    client.set_nonblocking(true).expect("client non-blocking");

    let target = commands.len() as u64 * COMMAND_FRAME_BYTES;
    let mut recv: Vec<u8> = Vec::new();
    let mut responses: Vec<u64> = Vec::new();
    let mut opened = false;

    let mut converged = false;
    for _ in 0..MAX_DRIVE_ITERS {
        leader.service_cycle(); // client ingress + apply + respond + replicate + ack
        follower.receive_poll();
        follower.ack_poll();
        drain_client(&mut client, &mut recv, &mut responses, &mut opened);

        assert!(
            !leader.is_closed(),
            "the client connection must stay open on a valid stream"
        );
        assert!(
            !leader.follower_link_closed(),
            "the follower link must not close on a valid stream"
        );
        assert!(!follower.is_closed(), "the follower must not close on a valid stream");

        if responses.len() == commands.len() && follower.acked_position() == target {
            converged = true;
            break;
        }
    }
    assert!(
        converged,
        "the client responses and the follower state must converge within the bound"
    );
    assert!(opened, "the client must have received the SESSION_EVENT open");

    // The follower is byte-identical to the leader (replication through the composed node).
    assert_eq!(
        follower.state_serialized(),
        expected,
        "the follower must reach the leader's byte-identical state via the composed LeaderNode"
    );
    // The client's responses are the post-apply register values, in order (leader-local commit).
    let mut ref_state = State::default();
    let expected_responses: Vec<u64> = commands
        .iter()
        .map(|c| ref_state.apply(Command::decode(c).unwrap()))
        .collect();
    assert_eq!(
        responses, expected_responses,
        "the client must receive every post-apply response (leader-local commit — never gated on the ack)"
    );
}

/// The verbatim committed bytes of a leader `Log` driven by `commands` — the wire a follower receives.
fn leader_committed_bytes(commands: &[[u8; 16]]) -> Vec<u8> {
    let mut log = Log::with_capacity(CAPACITY);
    for c in commands {
        log.append(c).expect("leader capacity");
    }
    log.committed_bytes().to_vec()
}

/// PROVES (**L4.1a wiring**, the `FollowerNode::run` production loop): the follower's run loop applies a
/// buffered leader stream and SELF-TERMINATES on EOF (the leader gone), reaching byte-identical state. The
/// whole stream + an EOF are pre-buffered, so `run` reads all, applies, then closes on the EOF read — no
/// thread, no sleep, no external stop (deterministic, flake-free).
///
/// ANTI-FAKE: `run` is the production loop the L4.1b bench + the D17 kill test drive; this exercises it
/// end to end (receive → feed → apply → terminate) rather than only its single-cycle duties. A `run` that
/// ignored EOF would hang (the bounded iteration is the loud failure), and a `run` that mis-drove `feed`
/// would diverge from `expected_state`.
#[test]
fn follower_node_run_applies_a_buffered_stream_then_self_terminates_on_eof() {
    let commands = [set_cmd(0, 7), add_cmd(0, 5), set_cmd(2, 99), add_cmd(0, 11)];
    let stream = leader_committed_bytes(&commands);

    let (mut leader_end, follower_end) = loopback_pair();
    // Construct the follower (sends its JOIN to leader_end, which we ignore), then buffer the ENTIRE
    // stream and EOF the leader→follower direction so `run` reads all, applies, and closes on EOF.
    let mut follower = FollowerNode::new(follower_end, CAPACITY).expect("the follower connects + JOINs");
    leader_end.write_all(&stream).expect("buffer the whole stream");
    leader_end
        .shutdown(Shutdown::Write)
        .expect("EOF the leader→follower direction");

    let stop = AtomicBool::new(false);
    follower.run(&stop); // self-terminates when receive_poll reads EOF
    assert!(
        follower.is_closed(),
        "run must return with the follower closed (the leader EOF'd)"
    );
    assert_eq!(
        follower.state_serialized(),
        expected_state(&commands),
        "FollowerNode::run must apply the whole buffered stream to byte-identical state"
    );
}

/// PROVES (**L4.1a wiring**, the `LeaderNode::run` production loop): the leader's run loop serves a client
/// to EOF — applying + responding to every command (leader-local commit) — and SELF-TERMINATES when the
/// client connection closes. The client's CONNECT + commands + a write-half EOF are pre-buffered, so `run`
/// drives itself to termination single-threaded (no thread, no sleep, no external stop). This exercises the
/// production loop (`run`'s stop/close/idle wiring), complementing the service-cycle convergence proof above
/// and the follower-side `run` proof. (The follower-stream convergence through the composed node is proven
/// deterministically by the service-cycle test above; it is NOT re-asserted here because `run` terminates on
/// the CLIENT's EOF regardless of a follower's join timing — asserting it against `run` would be racy.)
///
/// ANTI-FAKE: the client responses are the order-sensitive post-apply register values, drained to EOF after
/// the leader closes — a `run` that applied out of order, dropped a command, or never terminated would fail
/// (a non-terminating `run` hangs the test — a loud failure, never a silent pass).
#[test]
fn leader_node_run_serves_a_client_to_eof_and_self_terminates() {
    let token = b"run-token".to_vec();
    let commands = [set_cmd(0, 500), add_cmd(0, 5), set_cmd(1, 9), add_cmd(0, 2)];

    let (mut client, node_client) = loopback_pair();
    // The follower socket is required by the composition; this test drives only the CLIENT path, so the
    // leader never joins a follower (its client-serving + termination is independent of the follower).
    let (_peer_follower, node_follower) = loopback_pair();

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
        node_follower,
        Log::with_capacity(CAPACITY),
        ConstantToken::new(token.clone()),
        FixedClock,
    );
    let stop = AtomicBool::new(false);
    leader.run(&stop); // serves the client to EOF, then self-terminates
    assert!(
        leader.is_closed(),
        "run returns when the client connection closes (EOF)"
    );
    drop(leader); // close the leader's client end so the client reads EOF after the buffered responses

    // Blocking-drain the client to EOF: every response was written before the leader closed.
    let mut recv = Vec::new();
    let mut buf = [0u8; 4096];
    loop {
        match client.read(&mut buf) {
            Ok(0) => break,
            Ok(n) => recv.extend_from_slice(&buf[..n]),
            Err(e) => panic!("client read error: {e}"),
        }
    }
    let (opened, responses) = parse_node_frames(&recv);
    assert!(opened, "the client must have received the SESSION_EVENT open");
    let mut ref_state = State::default();
    let expected_responses: Vec<u64> = commands
        .iter()
        .map(|c| ref_state.apply(Command::decode(c).unwrap()))
        .collect();
    assert_eq!(
        responses, expected_responses,
        "LeaderNode::run must respond to every command in order (leader-local commit)"
    );
}

/// Parse every complete `SESSION_EVENT` / `SESSION_RESPONSE` frame from a COMPLETE node→client buffer,
/// returning whether the session opened and the ordered post-apply response values.
fn parse_node_frames(bytes: &[u8]) -> (bool, Vec<u64>) {
    let mut opened = false;
    let mut responses = Vec::new();
    let mut offset = 0usize;
    while bytes.len() - offset >= 8 {
        let len = i32::from_le_bytes(bytes[offset..offset + 4].try_into().unwrap()) as usize;
        assert!(len >= 8 && bytes.len() - offset >= len, "a complete node frame");
        let typ = bytes[offset + 5];
        let payload = &bytes[offset + 8..offset + len];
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
    (opened, responses)
}

/// Non-blocking-read whatever the node has sent the client, parsing complete `SESSION_EVENT` /
/// `SESSION_RESPONSE` frames out of the running receive buffer: an EVENT (reason OPEN) sets `opened`; each
/// RESPONSE's post-apply `value` is pushed to `responses`.
fn drain_client(client: &mut TcpStream, recv: &mut Vec<u8>, responses: &mut Vec<u64>, opened: &mut bool) {
    let mut scratch = [0u8; 4096];
    match client.read(&mut scratch) {
        Ok(0) => {}
        Ok(n) => recv.extend_from_slice(&scratch[..n]),
        Err(ref e) if e.kind() == ErrorKind::WouldBlock => {}
        Err(e) => panic!("client read error: {e}"),
    }
    // Pull complete frames (each is header(8) + a fixed 16-byte payload here) from the front.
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
                let reason = payload[8];
                assert_eq!(reason, 0, "the session must open (REASON_OPEN)");
                *opened = true;
            }
            TYP_SESSION_RESPONSE => {
                let value = u64::from_le_bytes(payload[8..16].try_into().unwrap());
                responses.push(value);
            }
            other => panic!("unexpected node frame typ {other}"),
        }
        offset += len;
    }
    recv.drain(..offset);
}
