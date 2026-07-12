//! L3.1a — the D15 fail-closed session handshake, THE MANDATORY NEGATIVE for this slice, proven at
//! its observable boundary: the `SESSION_EVENT` reason the client reads back and whether the node
//! CLOSES the connection. Fail-open is a BLOCKER (design §2), so these are the most important
//! behavioral tests in the L3.1a suite — disabling the auth check flips every one of them.
//!
//! The proof (design §1 handshake state machine / §2 the D15 seam): a `SESSION_CONNECT` with the
//! WRONG or EMPTY credentials must be answered `SESSION_EVENT{session_id=0, REASON_REJECTED}` and the
//! connection CLOSED — no command can apply on a rejected connection. A non-`SESSION_CONNECT` first
//! frame (the only accepted first typ is CONNECT) must CLOSE with no reply. The correct token is the
//! non-vacuous counterweight (it OPENs), so the reject proofs are real rejections, not a
//! reject-everything stub.
//!
//! Drives the REAL `SessionNode` over a real loopback TCP connection through the shared
//! `session_wire` harness (INTENDED RED until Step 3). Every assertion is on wire-observable
//! behavior — never a node internal (the prime directive).

#[path = "session_wire/mod.rs"]
mod wire;

use wire::{REASON_REJECTED, SessionHarness, TYP_SESSION_COMMAND, command_payload};

/// A generous SessionNode log capacity for the handshake tests (few/no commands appended).
const LOG_CAPACITY: usize = 64 * 1024;

/// PROVES (D15 / SPEC §7, THE MANDATORY NEGATIVE — fail-closed auth): a `SESSION_CONNECT` bearing
/// the WRONG credentials is answered `SESSION_EVENT{REASON_REJECTED, session_id=0}` and the node then
/// CLOSES the connection; no session is opened, so no command can ever apply.
///
/// ANTI-FAKE: this removes/negates the auth check the hardest way an outside observer can. If the
/// node fails OPEN (the BLOCKER the design forbids), a wrong-credential CONNECT would be answered
/// `REASON_OPEN` with a non-zero `session_id` and the connection would stay up — this test's
/// `reason == REASON_REJECTED`, `session_id == 0`, and "connection closed" assertions each go RED.
/// The reason byte and the subsequent close are wire-observable, not internal state; a node that
/// authenticated everything (Aeron's shipped default, which SPEC §7 forbids) cannot satisfy them.
/// Paired with the correct-token counterweight below, this pins the auth to a real EXACT-token
/// compare, not a rubber stamp.
#[test]
fn wrong_credentials_are_rejected_and_the_connection_closes_no_command_admitted() {
    let mut node = SessionHarness::start(wire::NODE_TOKEN, LOG_CAPACITY);

    let (reason, session_id) = node.connect(b"the-wrong-token-entirely");
    assert_eq!(
        reason, REASON_REJECTED,
        "a wrong-credential SESSION_CONNECT MUST be answered REASON_REJECTED (fail-closed, D15); a \
         REASON_OPEN here means the node authenticated everything (fail-open) — the BLOCKER SPEC §7 forbids"
    );
    assert_eq!(
        session_id, 0,
        "a REJECTED SESSION_EVENT must carry session_id == 0 (no session was assigned)"
    );
    node.assert_closed("after rejecting a wrong-credential CONNECT the node must CLOSE the connection");
}

/// PROVES (D15, fail-closed on EMPTY credentials): a `SESSION_CONNECT` with a zero-length credential
/// is likewise REJECTED and closed — an empty/absent token is not a bypass.
///
/// ANTI-FAKE: the empty-credential case is the classic fail-open hole (a `credentials.is_empty()`
/// short-circuit that admits, or a compare that treats "" as a wildcard). The node token is
/// non-empty, so an empty credential can only be REASON_REJECTED under a real EXACT compare; a node
/// that admitted the empty credential answers REASON_OPEN and fails here.
#[test]
fn empty_credentials_are_rejected_and_the_connection_closes() {
    let mut node = SessionHarness::start(wire::NODE_TOKEN, LOG_CAPACITY);

    let (reason, session_id) = node.connect(b"");
    assert_eq!(
        reason, REASON_REJECTED,
        "an EMPTY-credential SESSION_CONNECT must be REJECTED (fail-closed) — an empty token is not a bypass"
    );
    assert_eq!(session_id, 0, "a REJECTED SESSION_EVENT carries session_id == 0");
    node.assert_closed("after rejecting an empty-credential CONNECT the node must CLOSE the connection");
}

/// PROVES (design §1 handshake state machine, cold-boot axis 3): the ONLY accepted first frame on a
/// fresh connection is `SESSION_CONNECT` — a `SESSION_COMMAND` sent as the FIRST frame (before any
/// authentication) is refused: the node CLOSES with NO reply and applies nothing.
///
/// ANTI-FAKE: this is the "unauthenticated command" attack. A node that processed a command on an
/// un-established session (fail-open on the state machine) would either apply it and send a
/// `SESSION_RESPONSE` (caught by `assert_closed`, which treats any sent byte as a failure) or answer
/// an event; a correct fail-closed node dispatches nothing and closes. The command's `session_id`/`seq`
/// are arbitrary here precisely because the node must reject it on the "not authenticated yet" rule
/// BEFORE looking at them.
#[test]
fn a_non_connect_first_frame_closes_the_connection_with_no_reply() {
    let mut node = SessionHarness::start(wire::NODE_TOKEN, LOG_CAPACITY);

    // A COMMAND as the very first frame (no SESSION_CONNECT yet). session_id/seq are arbitrary — the
    // node must refuse it on the handshake-state rule, never look at its fields.
    let command = wire::frame(TYP_SESSION_COMMAND, &command_payload(1, 1, wire::add_cmd(1)));
    node.send(&command);
    node.assert_closed(
        "a SESSION_COMMAND sent as the FIRST frame (before authentication) must CLOSE the connection \
         with no reply — an unauthenticated command must never be admitted or answered",
    );
}

/// PROVES (D15, the non-vacuous COUNTERWEIGHT): the CORRECT node token OPENs the session with a
/// non-zero `session_id` — so the rejects above are genuine rejections, not a reject-everything stub.
///
/// ANTI-FAKE: without this, a node that ANSWERED every CONNECT with REASON_REJECTED (the trivial way
/// to pass the two reject tests) would look "fail-closed" while being useless. The correct-token OPEN
/// forces the auth to distinguish the right token from the wrong one; `session_id != 0` (asserted in
/// `open_session`) proves a real session was assigned, not the reject sentinel.
#[test]
fn the_correct_token_opens_a_session_so_rejection_is_not_vacuous() {
    let mut node = SessionHarness::start(wire::NODE_TOKEN, LOG_CAPACITY);
    let session_id = node.open_session();
    // open_session already asserts REASON_OPEN and session_id != 0; bind it so the intent is explicit.
    assert_ne!(session_id, 0, "the OPEN session must carry a real, non-zero session_id");
}

/// PROVES (D15 + §7, fail-open detection with EXTRA teeth): after a wrong-credential rejection, an
/// attempt to send a command yields NO `SESSION_RESPONSE` — the rejected connection admits nothing.
///
/// ANTI-FAKE: this doubles the mandatory negative. Even if a buggy node sent a REJECTED event but
/// then (fail-open) kept the connection usable, sending a command afterward would produce a
/// RESPONSE — which `read_response` would return and this test would reject. A correct node has
/// already closed, so the write either errors or is discarded and the read returns EOF (no response).
/// `reason == REJECTED` is asserted first so this is specifically the post-rejection no-admit proof.
#[test]
fn a_rejected_connection_never_answers_a_subsequent_command() {
    let mut node = SessionHarness::start(wire::NODE_TOKEN, LOG_CAPACITY);

    let (reason, _sid) = node.connect(b"still-the-wrong-token");
    assert_eq!(reason, REASON_REJECTED, "precondition: the wrong token is rejected");

    // Best-effort: try to push a command onto the (now-closed) connection. A correct node has closed,
    // so this either errors or is dropped by the kernel — either way no RESPONSE can come back.
    let command = wire::frame(TYP_SESSION_COMMAND, &command_payload(1, 1, wire::add_cmd(9)));
    node.try_send(&command);

    assert!(
        node.read_response().is_none(),
        "a rejected connection must NEVER answer a command with a SESSION_RESPONSE — a response here \
         proves the node stayed usable after a failed auth (fail-open)"
    );
}
