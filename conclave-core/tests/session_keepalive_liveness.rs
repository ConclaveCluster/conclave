//! L3.1b — the thin-client LIVENESS layer, proven at its observable boundary: whether the node keeps
//! an idle-but-kept-alive session OPEN, and whether it CLOSES a session that has been silent past its
//! timeout (the client observes EOF). The clock is a test-injected [`ManualClock`] the test advances in
//! LOGICAL time (no wall-clock, no fixed sleep) so the timeout is deterministic (L3.1b design §4/§5/§6).
//!
//! The properties proven (L3.1b design §1–§6, Ambiguity Sweep axes 3/4/5):
//!   * A silent session stays open BELOW the timeout and CLOSES once idle past it (a real threshold,
//!     not close-always — the `assert_still_open` counterweight pins that).
//!   * KEEP-ALIVES alone keep a SILENT session open FAR beyond the timeout — and are load-bearing: a
//!     no-op keep-alive handler fails, because each round advances the clock and only a keep-alive that
//!     actually refreshes `last_activity` survives the next round (a race-free ratchet: each advance is
//!     < timeout, and the bounded `assert_still_open` gives the node real time to process the keepalive).
//!   * A keep-alive is UNLOGGED and changes NO applied state (no reply, the running register sum does
//!     not jump across a keepalive burst) — Ambiguity Sweep axis 2.
//!   * The DEFAULT session timeout is the D14 safe zero-config default.
//!   * A pre-auth connection that never authenticates ALSO times out (connection-level seed — DoS
//!     defense for the 1-slot cap, Ambiguity Sweep axis 3).
//!
//! INTENDED RED until Step 3 lands `conclave_core::clock`, `conclave_core::liveness`, the
//! `TYP_SESSION_KEEPALIVE` typ, and the L3.1b `SessionNode` clock/timeout wiring. Every assertion is on
//! wire-observable behavior (a frame, a running value, an EOF) — never a node internal (the prime
//! directive). All synchronization is a deterministic condition wait with a bounded deadline.

#[path = "session_wire/mod.rs"]
mod wire;

use std::time::Duration;

use conclave_core::liveness::DEFAULT_SESSION_TIMEOUT;

use wire::{SessionHarness, add_cmd};

/// A generous SessionNode log capacity (each command appends a small frame; plenty fit).
const LOG_CAPACITY: usize = 1 << 20;

/// The (logical) idle timeout these tests inject via `with_timeout`. Because the clock is a
/// [`wire::ManualClock`], advancing "past the timeout" consumes NO wall-clock time — the test drives
/// the timeout in logical nanoseconds.
const TEST_TIMEOUT: Duration = Duration::from_secs(10);

/// The timeout in nanoseconds, for advancing the manual clock in fractions of it.
fn timeout_nanos() -> u64 {
    TEST_TIMEOUT.as_nanos() as u64
}

/// PROVES (L3.1b design §5/§6, the timeout threshold is REAL): an authenticated but idle session stays
/// OPEN while the logical clock is below the timeout, and CLOSES once the clock is advanced past it —
/// the client observing EOF.
///
/// ANTI-FAKE: the two-sided check makes both a NEVER-close node and a CLOSE-ALWAYS node fail. A node
/// that ignores the clock / never times out fails `assert_closed` (still open at 1.1×timeout). A node
/// that closes an idle session immediately (or seeds the timeout at 0) fails `assert_still_open` (it
/// closed at 0.9×timeout, inside the window). The prior L3.1a layer had NO timeout at all, so a session
/// idle past 1.1×timeout would stay open forever — this test is RED against it. The clock is logical,
/// so the close is driven by a deterministic advance, never a wall-clock sleep.
#[test]
fn an_idle_session_stays_open_below_the_timeout_then_closes_past_it() {
    let (mut node, clock) = SessionHarness::start_manual(wire::NODE_TOKEN, LOG_CAPACITY, TEST_TIMEOUT);
    let _session_id = node.open_session();
    let t = timeout_nanos();

    // Close the cadence window the handshake's dispatched frame sits in BEFORE leaping the logical clock
    // (see `ManualClock::await_sample`): the liveness duty has no clock reading between a dispatched
    // frame and its next cadence sample, so a leap inside that same window is an ambiguity the node
    // cannot resolve and must treat conservatively. Setup only — no assertion below changes.
    clock.await_sample();

    // Just BELOW the timeout: the session must still be open.
    clock.set(t * 9 / 10);
    node.assert_still_open("an idle session below its timeout must stay OPEN (the timeout is not close-always)");

    // Past the timeout: the node must close the idle session (client observes EOF).
    clock.set(t + t / 10);
    node.assert_closed("an idle session advanced PAST its timeout must be CLOSED by the node (design §5/§6)");
}

/// PROVES (L3.1b design §5/§6, the deliverable liveness feature — keep-alives keep a SILENT session
/// alive AND are load-bearing): a session that sends ONLY keep-alives (no commands), each within the
/// timeout, stays OPEN across a logical span several times the timeout.
///
/// ANTI-FAKE: this is a race-free ISOLATING ratchet. Each round advances the clock by half the timeout
/// and sends a single keep-alive; `assert_still_open` (a bounded 250 ms real-time probe) both asserts
/// "not closed" AND gives the node ample real time to process that round's keep-alive before the next
/// advance. Because each advance is only half the timeout from the LAST refreshed activity, no idle
/// cycle can ever legitimately close a session whose keep-alives are working — so a working impl never
/// flakes closed. But a keep-alive handler that is a NO-OP (does not refresh `last_activity`) leaves the
/// deadline pinned at the connect time: by round 2 the cumulative advance reaches a full timeout and the
/// node closes — `assert_still_open` then observes EOF and FAILS. So the test passes ONLY if a valid
/// keep-alive genuinely refreshes the liveness deadline. No command is sent, so nothing but the
/// keep-alive can be keeping the session alive.
#[test]
fn keepalives_alone_keep_a_silent_session_open_far_beyond_the_timeout() {
    let (mut node, clock) = SessionHarness::start_manual(wire::NODE_TOKEN, LOG_CAPACITY, TEST_TIMEOUT);
    let session_id = node.open_session();
    let t = timeout_nanos();
    let half = t / 2;

    // Six rounds ⇒ a logical span of 3× the timeout. A no-op keep-alive dies at round 2 (clock reaches
    // a full timeout since connect); a working keep-alive keeps refreshing and survives every round.
    const ROUNDS: u64 = 6;
    for round in 1..=ROUNDS {
        clock.advance(half); // < timeout from the last keep-alive's refreshed deadline — never a false close
        node.send_keepalive(session_id);
        node.assert_still_open(&format!(
            "round {round}/{ROUNDS}: a keep-alive within the timeout must keep the SILENT session open \
             (cumulative logical age = {round} half-timeouts, past a full timeout from round 2 on) — a \
             keep-alive that does not refresh liveness closes here"
        ));
    }
}

/// PROVES (L3.1b design §1/§3/§9, Ambiguity Sweep axis 2 — a keep-alive is UNLOGGED, has NO reply, and
/// changes NO applied state): across a burst of keep-alives sent between two commands, the node sends NO
/// frame for any keep-alive and the running register value does not jump — the second command's value is
/// exactly the sum of the two commands.
///
/// ANTI-FAKE: the first command establishes `reg[0] = 10` (observed as its response value). Then 200
/// keep-alives are sent. The VERY NEXT frame the client reads must be the SECOND command's response
/// (`seq == 2`) with value `15` (= 10 + 5). Two forbidden behaviors are caught at the wire:
///   * a keep-alive that REPLIES — the next `read_response` would see a non-RESPONSE frame (its typ
///     assertion fails) or a spurious response with the wrong seq, so `seq == 2` fails.
///   * a keep-alive that is LOGGED/APPLIED — it would perturb `reg[0]`, so the value would not be exactly
///     15 (a keep-alive mis-dispatched as a command, or an accidental append, moves the sum).
///
/// The default harness injects a large timeout, so the keep-alives never trigger a close here — the
/// subject is strictly "no reply, no state change", not the timeout.
#[test]
fn a_keepalive_burst_is_unlogged_produces_no_reply_and_changes_no_state() {
    let mut node = SessionHarness::start(wire::NODE_TOKEN, LOG_CAPACITY);
    let session_id = node.open_session();

    node.send_command(session_id, 1, add_cmd(10));
    let (seq1, value1) = node.read_response().expect("the first command must be answered");
    assert_eq!(seq1, 1, "the first response echoes seq=1");
    assert_eq!(value1, 10, "the first ADD applies once (reg[0] = 10)");

    // A burst of well-formed keep-alives — none may produce a frame or touch applied state.
    for _ in 0..200 {
        node.send_keepalive(session_id);
    }

    // The next command; its response must be the VERY NEXT frame (no keep-alive produced one) and its
    // value must be exactly 10 + 5 (no keep-alive was appended/applied).
    node.send_command(session_id, 2, add_cmd(5));
    let (seq2, value2) = node
        .read_response()
        .expect("the second command must be answered — the keep-alives must not have closed the session");
    assert_eq!(
        seq2, 2,
        "the next frame after the keep-alive burst must be command seq=2 — a keep-alive that REPLIED \
         would surface a stray frame here (a keep-alive is fire-and-forget, no reply)"
    );
    assert_eq!(
        value2, 15,
        "the running register value must be exactly 10 + 5 = 15 — a keep-alive appended to the log or \
         applied as a command would move the sum (keep-alives are UNLOGGED, design §9)"
    );
}

/// PROVES (L3.1b design §5, the D14 safe zero-config default): a `SessionNode` built with NO explicit
/// `with_timeout` override times out an idle session at the CONSTRUCTOR default,
/// `DEFAULT_SESSION_TIMEOUT`, and that default is the design-pinned 10 seconds.
///
/// ANTI-FAKE: the harness constructs the node WITHOUT calling `with_timeout`, so only the constructor
/// default governs. The session stays open just below `DEFAULT_SESSION_TIMEOUT` and closes just past it —
/// a node that defaulted to an infinite/absent timeout fails `assert_closed`; one that defaulted to 0
/// fails `assert_still_open`. The exact-value assertion pins the D14 safe default at 10 s so it cannot
/// silently drift to an unsafe value. Because the clock is logical, this asserts on the DEFAULT constant,
/// not on 10 s of wall time.
#[test]
fn the_default_session_timeout_is_the_d14_safe_default_of_ten_seconds() {
    assert_eq!(
        DEFAULT_SESSION_TIMEOUT,
        Duration::from_secs(10),
        "DEFAULT_SESSION_TIMEOUT is the D14 safe zero-config default (10 s) — a drift here is a product change"
    );

    let (mut node, clock) = SessionHarness::start_manual_default(wire::NODE_TOKEN, LOG_CAPACITY);
    let _session_id = node.open_session();
    let t = DEFAULT_SESSION_TIMEOUT.as_nanos() as u64;

    // Close the handshake frame's cadence window before leaping the logical clock (see
    // `ManualClock::await_sample`) — setup only; the assertions below are unchanged.
    clock.await_sample();

    clock.set(t * 9 / 10);
    node.assert_still_open("below DEFAULT_SESSION_TIMEOUT an idle session must stay open");
    clock.set(t + t / 10);
    node.assert_closed(
        "past DEFAULT_SESSION_TIMEOUT an idle session must close — the node built without with_timeout \
         must use the constructor's D14 default",
    );
}

/// PROVES (L3.1b design §3/§6, Ambiguity Sweep axis 3 — connection-level seed): a connection that opens
/// the TCP socket but NEVER authenticates is ALSO closed once the clock is advanced past the timeout —
/// the liveness deadline is seeded at construction, so a silent pre-auth squatter cannot hold the
/// single-session slot indefinitely.
///
/// ANTI-FAKE: no `SESSION_CONNECT` is ever sent — the session is never established. A node that only
/// started its liveness timer AFTER authentication (seeding on OPEN, not on construction) would leave
/// this connection open forever, failing `assert_closed`. The prior L3.1a layer had no timeout at all,
/// so an unauthenticated silent connection stayed open — this is RED against it. The close is driven by a
/// deterministic clock advance, no wall-clock sleep.
#[test]
fn a_preauth_connection_that_never_authenticates_times_out_and_closes() {
    let (mut node, clock) = SessionHarness::start_manual(wire::NODE_TOKEN, LOG_CAPACITY, TEST_TIMEOUT);
    // Deliberately do NOT authenticate — just hold the socket open and go silent.
    let t = timeout_nanos();

    clock.set(t + t / 10);
    node.assert_closed(
        "a connection that opened the socket but never authenticated must time out and CLOSE \
         (connection-level liveness seed — DoS defense for the 1-slot cap, design §3)",
    );
}
