//! L3.1a — the decode-halt-CLOSE edge (design §5.4 / §7): on an AUTHENTICATED connection, every
//! malformed / unauthorized / out-of-order wire input CLOSES the connection (fail-closed-loud),
//! observed by the client as EOF. Each test trips EXACTLY ONE axis, and asserts the SPECIFIC
//! close behavior (not merely "an error"). This is the first untrusted-input boundary (SPEC §7):
//! every wire byte is adversary-shaped, so each guard is exercised through the real wire.
//!
//! The enumerated violations (design §1 / §5.4): a bad frame `version`, an unknown `typ`, a non-zero
//! header pad, a `len` exceeding the max-frame bound, a wrong `session_id`, a non-monotonic `seq`
//! (replay/reorder), and a second `SESSION_CONNECT` on an already-authenticated connection. Each must
//! CLOSE and admit no command; where a command precedes the violation, exactly-once is preserved.
//!
//! INTENDED RED until Step 3. Drives the shared `session_wire` harness; asserts on wire-observable
//! close/response, never a node internal.

#[path = "session_wire/mod.rs"]
mod wire;

use wire::{
    FRAME_VERSION, SessionHarness, TYP_SESSION_COMMAND, TYP_SESSION_CONNECT, add_cmd, command_payload, frame,
    frame_bytes,
};

/// A generous SessionNode log capacity for the violation tests.
const LOG_CAPACITY: usize = 256 * 1024;

/// PROVES (design §5.4, fail-closed on a bad frame VERSION): an authenticated connection that
/// receives a `SESSION_COMMAND` framed with an unknown `version` byte is CLOSED — the wire decoder
/// rejects the frame fail-closed.
///
/// ANTI-FAKE: the frame is otherwise perfectly valid (right typ, right session_id, right seq, valid
/// command) — ONLY `version` is wrong (2, not 1), so the close can come ONLY from the version check.
/// A node that ignored `version` (accepting future/garbage framings) would apply the command and send
/// a RESPONSE; `assert_closed` treats any sent byte as a failure, catching that. The bad version is
/// injected via the header seam the clean `frame` can never emit.
#[test]
fn a_bad_frame_version_closes_the_connection() {
    let mut node = SessionHarness::start(wire::NODE_TOKEN, LOG_CAPACITY);
    let session_id = node.open_session();

    let payload = command_payload(session_id, 1, add_cmd(1));
    let bad_version = frame_bytes(
        (8 + payload.len()) as i32,
        FRAME_VERSION + 1,
        TYP_SESSION_COMMAND,
        [0, 0],
        &payload,
    );
    node.send(&bad_version);
    node.assert_closed("a SESSION_COMMAND with an unknown frame version must CLOSE the connection (fail-closed)");
}

/// PROVES (design §5.4, fail-closed on an unknown `typ`): an authenticated connection that receives a
/// frame with a `typ` outside the client→node set is CLOSED.
///
/// ANTI-FAKE: typ 99 is not in {CONNECT=3, COMMAND=5}; the node must reject it rather than mis-route
/// it. A node with a permissive/catch-all typ dispatch could silently drop it (leaving the connection
/// open) or mis-handle it; the close is the specific fail-closed observable. `assert_closed` fails if
/// the connection stays open (WouldBlock/timeout).
#[test]
fn an_unknown_frame_typ_closes_the_connection() {
    let mut node = SessionHarness::start(wire::NODE_TOKEN, LOG_CAPACITY);
    let _session_id = node.open_session();

    node.send(&frame(99, &[0u8; 8]));
    node.assert_closed("a frame with an unknown typ (99) must CLOSE the connection (fail-closed)");
}

/// PROVES (design §1, fail-closed on a NON-ZERO header pad — the canonical-wire pin): an authenticated
/// connection that receives a frame whose two header pad bytes are non-zero is CLOSED.
///
/// ANTI-FAKE: the design pins the header pad as REQUIRE-ZERO on the wire (a canonical form — the only
/// valid encoding). Everything else about the frame is valid; ONLY pad byte @6 is 1. A node that
/// ignored the pad (the lax choice) would accept the frame and answer it; the close proves the
/// require-zero pad is enforced. Injected via the header seam the clean `frame` (which always writes
/// zero pad) cannot produce.
#[test]
fn a_non_zero_header_pad_closes_the_connection() {
    let mut node = SessionHarness::start(wire::NODE_TOKEN, LOG_CAPACITY);
    let session_id = node.open_session();

    let payload = command_payload(session_id, 1, add_cmd(1));
    let nonzero_pad = frame_bytes(
        (8 + payload.len()) as i32,
        FRAME_VERSION,
        TYP_SESSION_COMMAND,
        [1, 0],
        &payload,
    );
    node.send(&nonzero_pad);
    node.assert_closed("a frame with a NON-ZERO header pad must CLOSE the connection (require-zero pad, design §1)");
}

/// PROVES (design §5.1, the max-frame bound — the huge-length DoS defense): an authenticated
/// connection that receives a frame header declaring a `len` far above the max-frame bound is CLOSED,
/// WITHOUT the node blocking to read the (never-sent) oversized payload.
///
/// ANTI-FAKE: only the 8-byte header is sent — it declares a ~1 MB payload that never arrives. A node
/// that HONORED the declared length (no max-frame bound, design §5.1 not discharged) would block in
/// `read` waiting for a megabyte that never comes; the client's `assert_closed` would then time out
/// with the connection still open — a FAILURE that exactly flags the missing bound. A correct node
/// rejects on the header (`len > MAX_WIRE_FRAME`) BEFORE reading/allocating the payload and closes.
/// So this single test catches both "no bound ⇒ hang" and the correct fail-closed reject.
#[test]
fn an_oversized_frame_len_closes_the_connection_without_reading_the_payload() {
    let mut node = SessionHarness::start(wire::NODE_TOKEN, LOG_CAPACITY);
    let _session_id = node.open_session();

    // A header declaring a ~1 MB payload (far above any MAX_WIRE_FRAME = 8 + max(command, credentials
    // bound, …)); send ONLY the 8-byte header, no payload.
    let oversized_header = frame_bytes(8 + 1_000_000, FRAME_VERSION, TYP_SESSION_COMMAND, [0, 0], &[]);
    node.send(&oversized_header);
    node.assert_closed(
        "an oversized declared frame len must CLOSE the connection on the header (max-frame bound, \
         design §5.1) — never block reading the payload (a hang here means the bound is missing)",
    );
}

/// PROVES (design §1 step 3, fail-closed on a WRONG `session_id`): an authenticated connection that
/// receives a `SESSION_COMMAND` bearing a `session_id` other than the one the node assigned is CLOSED.
///
/// ANTI-FAKE: the command is valid in every other respect (right frame, right seq, valid ADD); ONLY
/// the `session_id` is wrong (the assigned id flipped in one bit). A node that did not check the
/// session_id (session-confusion) would apply it and answer; the close is the specific proof the
/// per-connection session binding is enforced. `assert_closed` fails on any stray reply.
#[test]
fn a_wrong_session_id_closes_the_connection() {
    let mut node = SessionHarness::start(wire::NODE_TOKEN, LOG_CAPACITY);
    let session_id = node.open_session();

    node.send_command(session_id ^ 1, 1, add_cmd(1));
    node.assert_closed("a SESSION_COMMAND with a session_id != the assigned one must CLOSE the connection");
}

/// PROVES (design §1 step 3, the exactly-once FOUNDATION — fail-closed on a NON-MONOTONIC seq): after
/// a valid command at seq=1 is answered, a REPLAY of seq=1 (not strictly greater than last_seq) CLOSES
/// the connection and produces NO second response — a replay/reorder never double-applies.
///
/// ANTI-FAKE: seq must be STRICTLY greater than the last accepted seq (design §1). The first seq=1 is
/// accepted and answered (proving the connection was healthy); the replayed seq=1 is rejected. A node
/// that accepted a non-increasing seq would emit a SECOND response (double-apply) — the
/// `read_response().is_none()` assertion catches that, and `assert_closed` proves the replay closed
/// the connection rather than silently ignoring it. This is the dedup/exactly-once foundation the
/// design mandates (deeper dedup → L9), asserted at the wire boundary.
#[test]
fn a_non_monotonic_seq_replay_closes_the_connection_and_never_double_applies() {
    let mut node = SessionHarness::start(wire::NODE_TOKEN, LOG_CAPACITY);
    let session_id = node.open_session();

    // seq=1 is accepted and answered.
    node.send_command(session_id, 1, add_cmd(7));
    let (echoed, value) = node
        .read_response()
        .expect("the first command (seq=1) must be answered");
    assert_eq!(echoed, 1, "the first response echoes seq=1");
    assert_eq!(value, 7, "the first ADD applies once (reg[0] = 7)");

    // Replay seq=1 (not strictly greater than last_seq=1): must be rejected + close, never a 2nd apply.
    node.send_command(session_id, 1, add_cmd(7));
    assert!(
        node.read_response().is_none(),
        "a replayed seq=1 must NOT be answered — a second SESSION_RESPONSE here proves the command \
         double-applied (the exactly-once foundation broke)"
    );
    node.assert_closed("a non-monotonic (replayed) seq must CLOSE the connection (fail-closed, design §1)");
}

/// PROVES (design §1 step 3, one-session-per-connection): a second `SESSION_CONNECT` on an
/// already-authenticated connection CLOSES the connection (the hard session cap of 1).
///
/// ANTI-FAKE: the first CONNECT OPENs the session; a second CONNECT is not a re-auth or a new session
/// on the same wire — the design caps a connection at one session, so it must close. A node that
/// treated a repeat CONNECT as harmless (re-OPEN, or silently ignore) would either answer a second
/// EVENT or leave the connection open; both are caught (`assert_closed` fails on a stray byte or a
/// still-open connection). This is the cgroup-bound single-session discharge (design §5.5) at the
/// wire boundary.
#[test]
fn a_second_connect_on_an_authenticated_connection_closes_it() {
    let mut node = SessionHarness::start(wire::NODE_TOKEN, LOG_CAPACITY);
    let _session_id = node.open_session();

    node.send(&frame(TYP_SESSION_CONNECT, wire::NODE_TOKEN));
    node.assert_closed(
        "a second SESSION_CONNECT on an already-authenticated connection must CLOSE it (one session \
         per connection, the hard cap of 1)",
    );
}
