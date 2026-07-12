//! L3.1b — the MANDATORY NEGATIVES for the keep-alive wire typ: every malformed / unauthorized
//! keep-alive CLOSES the connection fail-closed (client observes EOF), and a keep-alive is never a
//! bypass of the D15 handshake seam (L3.1b design §2/§3, §7). Each test trips EXACTLY ONE axis and
//! asserts the specific close, driving the REAL `SessionNode` over a real loopback connection and
//! shaping adversarial keep-alive bytes a well-behaved client never would.
//!
//! The enumerated keep-alive violations (design §2/§3): a keep-alive bearing a WRONG `session_id`; a
//! keep-alive whose payload length is not exactly 8 (too short / too long); and a keep-alive as the
//! FIRST frame on a fresh, unauthenticated connection (the only accepted first typ is CONNECT). A
//! non-vacuous counterweight proves a CORRECT keep-alive does NOT close an authenticated session — so
//! the reject proofs are real validation, not a close-on-any-keepalive stub.
//!
//! INTENDED RED until Step 3. Asserts on wire-observable close/response only — never a node internal.

#[path = "session_wire/mod.rs"]
mod wire;

use wire::{SessionHarness, add_cmd};

/// A generous SessionNode log capacity for the keep-alive negative tests.
const LOG_CAPACITY: usize = 256 * 1024;

/// PROVES (L3.1b design §3, fail-closed on a WRONG keep-alive `session_id`): an authenticated
/// connection that receives a `SESSION_KEEPALIVE` whose `session_id` is not the assigned one is CLOSED.
///
/// ANTI-FAKE: the keep-alive is well-formed in every other respect (right typ, right length); ONLY the
/// `session_id` is wrong (the assigned id flipped in one bit). A node that ignored the keep-alive's
/// `session_id` (session-confusion, or a keep-alive handler that just refreshes liveness without
/// validating) would leave the connection open; the close is the specific proof the per-connection
/// session binding is enforced on the keep-alive path too. `assert_closed` fails on any stray reply or a
/// still-open connection. A no-op keep-alive handler (the way an implementer fakes the liveness feature)
/// does NOT validate the id and so cannot close here — this is RED against it.
#[test]
fn a_keepalive_with_a_wrong_session_id_closes_the_connection() {
    let mut node = SessionHarness::start(wire::NODE_TOKEN, LOG_CAPACITY);
    let session_id = node.open_session();

    node.send_keepalive(session_id ^ 1);
    node.assert_closed("a SESSION_KEEPALIVE with a session_id != the assigned one must CLOSE the connection");
}

/// PROVES (L3.1b design §1/§3, fail-closed on a SHORT keep-alive payload): a `SESSION_KEEPALIVE` whose
/// payload is fewer than the required 8 bytes is CLOSED.
///
/// ANTI-FAKE: the payload is 7 bytes, one short of `SESSION_KEEPALIVE_PAYLOAD_LEN` (8). A node that read
/// the `session_id` without checking the exact length (e.g. reading 8 bytes past a 7-byte payload, or
/// treating any keep-alive as valid) would either misread across the frame boundary or accept it and
/// stay open; the close proves the fixed 8-byte payload is validated. `assert_closed` catches a
/// still-open connection.
#[test]
fn a_keepalive_with_a_short_payload_closes_the_connection() {
    let mut node = SessionHarness::start(wire::NODE_TOKEN, LOG_CAPACITY);
    let _session_id = node.open_session();

    node.send_keepalive_raw(&[0u8; 7]); // one byte short of the required 8
    node.assert_closed("a SESSION_KEEPALIVE with a 7-byte payload (not exactly 8) must CLOSE the connection");
}

/// PROVES (L3.1b design §1/§3, fail-closed on a LONG keep-alive payload): a `SESSION_KEEPALIVE` whose
/// payload exceeds the required 8 bytes is CLOSED.
///
/// ANTI-FAKE: the payload is 16 bytes, twice the required length. A node that read only the first 8
/// bytes and ignored the surplus (a lax length check) would accept it and leave 8 stray bytes to be
/// mis-parsed as a later frame's header; the required-EXACT-length check must reject it. `assert_closed`
/// catches the still-open (or mis-parsing) node.
#[test]
fn a_keepalive_with_a_long_payload_closes_the_connection() {
    let mut node = SessionHarness::start(wire::NODE_TOKEN, LOG_CAPACITY);
    let session_id = node.open_session();

    let mut over = session_id.to_le_bytes().to_vec();
    over.extend_from_slice(&[0u8; 8]); // 16 bytes — twice the required payload
    node.send_keepalive_raw(&over);
    node.assert_closed("a SESSION_KEEPALIVE with a 16-byte payload (not exactly 8) must CLOSE the connection");
}

/// PROVES (L3.1b design §2, the keep-alive is NOT a handshake bypass): a `SESSION_KEEPALIVE` sent as the
/// FIRST frame on a fresh, unauthenticated connection CLOSES the connection with NO reply — the only
/// accepted first frame is `SESSION_CONNECT`.
///
/// ANTI-FAKE: this is the "unauthenticated keep-alive" attack — an attempt to use the new typ to reach
/// the authenticated path or to reset a liveness timer without ever presenting a credential. A node that
/// dispatched the keep-alive before authentication (fail-open on the handshake state machine) would
/// either refresh liveness silently and stay open, or reply — both caught: `assert_closed` treats a
/// still-open connection and any sent byte as failures. A correct node closes on the "not authenticated
/// yet" rule before looking at the keep-alive's fields. The keep-alive's `session_id` is arbitrary here
/// precisely because it must be refused on the handshake rule first.
#[test]
fn a_keepalive_as_the_first_frame_closes_the_connection_with_no_reply() {
    let mut node = SessionHarness::start(wire::NODE_TOKEN, LOG_CAPACITY);

    // A keep-alive as the very first frame (no SESSION_CONNECT yet). The id is arbitrary.
    node.send_keepalive(0xDEAD_BEEF);
    node.assert_closed(
        "a SESSION_KEEPALIVE sent as the FIRST frame (before authentication) must CLOSE the connection \
         with no reply — a keep-alive is not a handshake bypass (design §2)",
    );
}

/// PROVES (L3.1b design §3, the non-vacuous COUNTERWEIGHT): a CORRECT keep-alive (right typ, right
/// length, matching `session_id`) does NOT close an authenticated session — a subsequent command is
/// still answered.
///
/// ANTI-FAKE: without this, a node that closed on EVERY keep-alive (the trivial way to pass all four
/// negatives above) would look "fail-closed" while being useless. Sending a VALID keep-alive and then a
/// command that is answered forces the keep-alive path to distinguish a valid keep-alive from an invalid
/// one — the valid one must be consumed silently and the session kept usable. The command's response
/// (`seq == 1`, `value == 7`) is the wire-observable proof the session survived the keep-alive.
#[test]
fn a_correct_keepalive_does_not_close_an_authenticated_session() {
    let mut node = SessionHarness::start(wire::NODE_TOKEN, LOG_CAPACITY);
    let session_id = node.open_session();

    node.send_keepalive(session_id); // a well-formed, matching keep-alive
    node.send_command(session_id, 1, add_cmd(7));
    let (seq, value) = node
        .read_response()
        .expect("a VALID keep-alive must NOT close the session — the following command must be answered");
    assert_eq!(
        seq, 1,
        "the command after a valid keep-alive is answered with its echoed seq"
    );
    assert_eq!(
        value, 7,
        "the command applies normally after a valid keep-alive (reg[0] = 7)"
    );
}
