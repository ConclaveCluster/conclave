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
//! non-blocking loopback sockets to a fixed point (`follower_durable == append_position`); the FOLLOWER's
//! run-loop proof pre-buffers a whole stream (+ an EOF) so `run` self-terminates on the peer EOF. NO
//! sleeps, NO timing assertions — so it is flake-free (zero-flaky standard).
//!
//! ONE test — the LEADER's run-loop proof — runs its duty loops on their own threads, and only since
//! L5.0. Under leader-local commit a client could pre-buffer `CONNECT + commands + EOF` and let `run`
//! drive itself to termination single-threaded, because a command was applied in the cycle it was
//! appended. At L5 a response waits for a MAJORITY ack while `run` returns the moment ingress reads the
//! client's EOF, so a pre-buffered EOF would end the loop with the last responses still uncommitted. The
//! client must hold its write half open until it HAS its responses, which makes it concurrent with `run`.
//! Every wait there is still a bounded condition wait on a real observable — never a sleep as
//! synchronization — so the flake-free property is preserved; see that test's own doc for the derivation.
//!
//! The socket-half of the D17 kill-follower resilience (AC6) is written by the test-writer against this
//! settled composition API; this file proves the compositions replicate and their production `run` loops
//! serve + terminate.

use std::io::{ErrorKind, Read, Write};
use std::net::{Shutdown, TcpListener, TcpStream};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread;
use std::time::Duration;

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
/// The deadline on the ONE proof that runs its duty loops on their own threads (the `run` proof): how long
/// the client waits for a response before declaring the leader stuck. A bound on a REAL condition (the
/// socket), never a sleep used as synchronization — generously above any loopback round trip, so it can
/// only fire on a leader that has genuinely stopped answering.
const RESPONSE_DEADLINE: Duration = Duration::from_secs(20);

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
/// over a loopback socket to a `LeaderNode`, which — on ONE thread — applies + responds AND replicates to
/// a `FollowerNode`; the client receives every post-apply response AND the follower converges to the
/// leader's byte-identical state. This reaches the composed leader run cycle
/// (`SessionNode::service_cycle` + `replicate_poll` + `ack_poll`) through real sockets.
///
/// ★ UPDATED AT L5.0 — the ANTI-FAKE RATIONALE HERE WAS INVERTED BY THE RUNG (SPEC v1.21 §10). ★ It read
/// *"a leader that gated commit on the follower ack would hang the client (leader-local commit is what
/// lets both proceed)"*. Under quorum commit the leader DOES gate on the ack, and the client does not
/// hang — because this follower is HONEST: it JOINs, receives, applies and acks, so its position enters
/// the quorum bag and raises the watermark. **The responses arriving is now the proof the ack round-trip
/// COMPLETED**, which is a strictly stronger statement than the old one, not a weaker one. The
/// stall-when-the-ack-is-withheld half belongs to `l5_commit_gate.rs` and `l5_bend_not_break.rs`, which
/// use a scripted follower that can withhold on cue — something a cooperating `FollowerNode` cannot be
/// made to do.
///
/// ANTI-FAKE, restated: the client and the follower are SEPARATE endpoints; the client's responses come
/// only from the leader's apply path and the follower's state comes only from the replicated bytes. A
/// composition that dropped the replication duties would leave the follower at the zero state AND (from
/// L5.0) stall the client's responses, so the two observables now fail together rather than independently.
/// Both are the order-sensitive running register values, so neither can be satisfied by a stub.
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
    // The client's responses are the post-apply register values, in order. From L5.0 their ARRIVAL is
    // also the proof that this honest follower's ack reached the quorum bag and raised the watermark.
    let mut ref_state = State::default();
    let expected_responses: Vec<u64> = commands
        .iter()
        .map(|c| ref_state.apply(Command::decode(c).unwrap()))
        .collect();
    assert_eq!(
        responses, expected_responses,
        "the client must receive every post-apply response, in order. Under L5 quorum commit each one is \
         emitted only once a majority held that frame, so this ALSO proves the honest follower's ack \
         completed its round trip and raised the leader's watermark"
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
/// — applying + responding to every command, now through the REAL L5 majority-commit path — and
/// SELF-TERMINATES when the client connection closes. This exercises the production loop (`run`'s
/// stop/close/idle wiring), complementing the service-cycle convergence proof above and the follower-side
/// `run` proof.
///
/// ★ FIXTURE STRENGTHENED AT L5.0 (SPEC v1.21 §10; the operator-ratified one-commit-rule fork). ★ The OLD
/// fixture handed the leader a follower socket whose peer never JOINed, on the reasoning that "this test
/// drives only the CLIENT path, so the leader never joins a follower". Under leader-local commit that was
/// true. At L5 `LeaderNode::new` configures a TWO-member cluster (`k = 2`), and a link that never JOINed
/// contributes `follower_durable = 0` to the quorum bag, so the watermark can never rise and the client is
/// answered nothing. The ORIGINAL assertions — the ordered post-apply values, the SESSION_EVENT open, and
/// self-termination on the client EOF — are all kept EXACTLY, and are now reached through a real majority:
/// the peer is a real `FollowerNode` that JOINs and ACKs, so every response the client receives is one a
/// majority of the configured cluster held. Weakening the assertions would have been the wrong move when
/// strengthening the fixture keeps every one of them.
///
/// WHY THIS TEST NOW USES THREADS, and why that does not cost determinism. Under leader-local commit the
/// client could pre-buffer `CONNECT + commands + EOF` and let `run` drive itself to termination
/// single-threaded, because a command was applied in the very cycle it was appended. At L5 the response
/// waits for a follower ack, while `run` returns the moment ingress reads the client's EOF — so a
/// pre-buffered EOF would end the loop with the last responses still uncommitted. The client must
/// therefore hold its write half open until it HAS its responses, which makes it concurrent with `run`.
/// There is still NO sleep used as synchronization and NO timing assertion: the client blocks on a REAL
/// condition (its own socket) under a deadline, so a leader that never answers is a LOUD failure rather
/// than a hang, and the follower's `run` self-terminates on the leader's EOF.
///
/// ANTI-FAKE: the client responses are the order-sensitive post-apply register values — a `run` that
/// applied out of order, dropped a command, or duplicated one would fail. `commit_position()` is asserted
/// to have reached the append frontier, which is what proves the responses came from a MAJORITY rather
/// than from a leader that answered on its own.
#[test]
fn leader_node_run_serves_a_client_to_eof_and_self_terminates() {
    let token = b"run-token".to_vec();
    let commands = [set_cmd(0, 500), add_cmd(0, 5), set_cmd(1, 9), add_cmd(0, 2)];

    let (mut client, node_client) = loopback_pair();
    let (node_follower, follower_end) = loopback_pair();

    // A REAL follower peer: it JOINs on construction and acks each boundary it applies, so the leader's
    // majority-commit watermark can actually advance. Its own `run` self-terminates on the leader's EOF.
    let mut follower = FollowerNode::new(follower_end, CAPACITY).expect("the follower connects + JOINs");
    let mut leader = LeaderNode::new(
        node_client,
        node_follower,
        Log::with_capacity(CAPACITY),
        ConstantToken::new(token.clone()),
        FixedClock,
    );

    let leader_stop = Arc::new(AtomicBool::new(false));
    let follower_stop = Arc::new(AtomicBool::new(false));
    let leader_thread = {
        let stop = Arc::clone(&leader_stop);
        thread::spawn(move || {
            leader.run(&stop); // returns on the CLIENT close — the property under test
            leader
        })
    };
    let follower_thread = {
        let stop = Arc::clone(&follower_stop);
        thread::spawn(move || follower.run(&stop))
    };

    client.write_all(&encode_connect(&token)).expect("send CONNECT");
    for (i, c) in commands.iter().enumerate() {
        client
            .write_all(&encode_command(1, (i + 1) as u64, c))
            .expect("send COMMAND");
    }

    // Read until every response has arrived, THEN EOF the write half — the leader must not be told the
    // client is finished while commands are still awaiting a majority.
    let drained = read_until_responses(&mut client, commands.len());
    if drained.is_err() {
        // Never leave a spinning duty loop behind on the failure path.
        leader_stop.store(true, Ordering::Release);
        follower_stop.store(true, Ordering::Release);
    }
    let (opened, responses) = drained.unwrap_or_else(|error| panic!("{error}"));
    client
        .shutdown(Shutdown::Write)
        .expect("EOF the client after its responses have arrived");

    let leader = leader_thread.join().expect("the leader duty thread must not panic");
    assert!(
        leader.is_closed(),
        "run returns when the client connection closes (EOF)"
    );
    assert!(opened, "the client must have received the SESSION_EVENT open");
    let mut ref_state = State::default();
    let expected_responses: Vec<u64> = commands
        .iter()
        .map(|c| ref_state.apply(Command::decode(c).unwrap()))
        .collect();
    assert_eq!(
        responses, expected_responses,
        "LeaderNode::run must respond to every command in order"
    );
    assert_eq!(
        leader.commit_position(),
        commands.len() as u64 * COMMAND_FRAME_BYTES,
        "★ THE L5 HALF. ★ Every one of those responses is majority-committed: the watermark reached the \
         append frontier, which at `k = 2` is only possible once the follower acked it"
    );

    drop(leader); // close the follower link so the follower's own run self-terminates on EOF
    follower_stop.store(true, Ordering::Release);
    follower_thread.join().expect("the follower duty thread must not panic");
}

/// Read the client socket until `wanted` `SESSION_RESPONSE` frames have arrived, returning whether the
/// session opened and the ordered post-apply values. A BOUNDED condition wait on a real observable (the
/// socket), never a sleep used as synchronization: the deadline is a read timeout, so a leader that stops
/// answering is a loud `Err` rather than a hung suite.
fn read_until_responses(client: &mut TcpStream, wanted: usize) -> Result<(bool, Vec<u64>), String> {
    client
        .set_read_timeout(Some(RESPONSE_DEADLINE))
        .expect("client read timeout");
    let mut recv = Vec::new();
    let mut buf = [0u8; 4096];
    loop {
        let (opened, responses) = parse_node_frames(&recv);
        if responses.len() >= wanted {
            return Ok((opened, responses));
        }
        match client.read(&mut buf) {
            Ok(0) => {
                return Err(format!(
                    "the node closed the connection after {} of {wanted} responses",
                    responses.len()
                ));
            }
            Ok(n) => recv.extend_from_slice(&buf[..n]),
            Err(error) => {
                return Err(format!(
                    "the client received only {} of {wanted} responses within {RESPONSE_DEADLINE:?} \
                     ({error}). Under L5 a response waits for a MAJORITY ack, so a leader whose follower \
                     never joined — or whose quorum arithmetic never advances — stops here",
                    responses.len()
                ));
            }
        }
    }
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
