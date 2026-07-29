//! L5.0 **AC1** (the commit gate) + **AC3, configured n=2** (the fixed-k mutation oracle's two-node arm)
//! — `deploy/l5/L5-LAYER-DESIGN.md` §5, §2.2.
//!
//! ★ EVERY TEST IN THIS FILE WAS RED AGAINST THE L4.1b TIP, AND THAT WAS THE POINT. ★ The gate SHIPPED
//! at L5.0, so the claim is kept in the PAST TENSE rather than deleted: the red-first provenance is what
//! makes these existence proofs rather than re-descriptions, and the present tense goes false the moment
//! the slice commits.
//!
//! This file compiles against the L4.1b tip — it names NO new symbol — so its failures are ASSERTION
//! failures with a readable message, not `error[E0433]: failed to resolve`. That distinction is the whole
//! value of the file: a compile error proves nothing about behavior, whereas
//!
//! ```text
//! ★ THE COMMIT GATE ★ the client received 8 responses while the follower had acked 0 frames
//! ```
//!
//! is an EXISTENCE PROOF that the gate is real and not a re-description of what L4 already did. L4's
//! commit was LEADER-LOCAL (`session_node.rs`, `let limit = self.log.append_position()`), so the L4.1b
//! leader answered every command the instant it applied it, with or without a follower.
//!
//! # The RED transcript, per test (recorded BEFORE the implementer started, against the L4.1b tip)
//!
//! | test | L4.1b-tip failure |
//! |---|---|
//! | `a_client_response_is_withheld_until_a_majority_ack_covers_that_commands_frame` | the first assertion after the un-acked settle: **8** responses observed, **0** required |
//! | `killing_the_only_follower_freezes_the_commit_watermark_and_the_client_stops_being_answered` | the post-kill assertion: **8** responses observed, **4** required (batch 2 was answered with no follower alive at all) |
//! | `the_l5_commit_guards_are_registered_as_must_survive_guards` | the guard-registry rows did not exist yet |
//!
//! # ★ The arithmetic that makes the negative bite (design §2.2, claim-register row 2) ★
//!
//! `LeaderNode::new(client, follower, …)` configures a **two-member** cluster (the leader + one
//! follower), so `k = quorum_threshold(2) = (2 >> 1) + 1 = 2`. Once the only follower's link fails
//! closed it is EXCLUDED from `positions`, leaving `positions = { leader.append_position }` — **one**
//! position, fewer than `k`, so the quorum estimate is **0** and the monotone watermark cannot rise.
//! Commit freezes at batch 1's frontier and batch 2 is appended but never applied.
//!
//! Under the tempting **dynamic-k** formulation (`k` recomputed from the links currently OPEN) the same
//! moment reads: open members = 1 ⇒ `k = (1 >> 1) + 1 = 1` ⇒ the 1st largest of `{append_position}` IS
//! `append_position` ⇒ **the cluster silently reverts to leader-local commit while reporting a
//! majority**, batch 2 is answered, and this test goes RED. That is precisely the failure majority
//! commit exists to prevent, and it is why `k` must come from the CONFIGURED size. The three-member arms
//! of the same oracle live in `l5_three_node_quorum.rs`.
//!
//! ★ The MEASURED mutation matrix for the whole L5.0 suite — which mutation reds which test, including
//! the arms that stay GREEN and why that is correct — lives in ONE place: the header of
//! `l5_three_node_quorum.rs`. It is deliberately not restated here so the two cannot drift.
//!
//! # Why the kill is confirmed BEFORE batch 2 is submitted
//!
//! Submitting both batches up front and killing mid-stream does NOT reliably discriminate: on loopback
//! the client's work often converges before the leader observes the peer's FIN, so a leader that
//! commits leader-locally after the death still looks correct. Batch 2 is therefore written only after
//! `follower_link_closed()` is true, and it is written with a bare non-blocking socket write that does
//! NOT drive the leader — so the leader cannot serve it "on the way past" while the test is looking
//! elsewhere.

mod l5_support;

use conclave_core::log::Log;
use conclave_core::repl_node::LeaderNode;
use conclave_core::session::ConstantToken;

use l5_support::{
    COMMAND_FRAME_BYTES, ClientWire, FIRST_SESSION_ID, FixedClock, LOG_CAPACITY, MAX_DRIVE_ITERS, NODE_TOKEN,
    SETTLE_ITERS, ScriptedFollower, encode_command, expected_values, loopback_pair, workload,
};

/// Assemble the two-member (leader + one follower) cluster this file's proofs run on: a real
/// `LeaderNode` over real loopback sockets, a raw client wire, and a scripted follower that has JOINed
/// at `{0, 0}` but has acked NOTHING.
fn two_member_cluster(commands: &[[u8; 16]]) -> (LeaderNode<ConstantToken, FixedClock>, ClientWire, ScriptedFollower) {
    let (client_end, node_client) = loopback_pair();
    let (node_follower, follower_end) = loopback_pair();

    let mut client = ClientWire::attach(client_end);
    client.preload_session(NODE_TOKEN, commands);
    client.start();

    let leader = LeaderNode::new(
        node_client,
        node_follower,
        Log::with_capacity(LOG_CAPACITY),
        ConstantToken::new(NODE_TOKEN.to_vec()),
        FixedClock,
    );
    let follower = ScriptedFollower::join(follower_end);
    (leader, client, follower)
}

/// PROVES (**AC1**, the commit gate): the client's response for the command whose frame ENDS at `P` is
/// emitted only after a majority ack `>= P` has been consumed — never before, and never for a command
/// whose frame ends beyond the acked frontier.
///
/// ANTI-FAKE. The observable is the bytes on the client's socket, and the decisive observation is the
/// ones that are ABSENT: while the follower has acked nothing, a correct leader must send ZERO
/// `SESSION_RESPONSE` frames no matter how long it is driven. Three constructions keep that from being
/// satisfiable by a broken leader:
///
///  * `append_position()` is asserted to have reached the whole workload, so the withholding is proven
///    to be at COMMIT and not at ingress — a leader that simply stopped reading its client would fail
///    here, not pass;
///  * the follower's OWN received-byte count is asserted to have reached the whole workload, so the
///    leader is proven to be replicating — the withheld ack is the test's choice, not a link that never
///    came up;
///  * the gate is then opened at a MID-workload boundary (3 of 8 frames) and the response count must be
///    EXACTLY 3 and stay 3 across a long settle, before the full ack releases the rest. A leader that
///    committed on ANY ack (rather than on the acked POSITION) would answer all 8 and red; a leader that
///    never commits would answer none and red at the differential control.
///
/// The values are checked against an independent reference `State` applying the same order-sensitive
/// workload, so an out-of-order, duplicated or dropped apply cannot produce them.
#[test]
fn a_client_response_is_withheld_until_a_majority_ack_covers_that_commands_frame() {
    const COMMANDS: usize = 8;
    let commands = workload(COMMANDS);
    let expected = expected_values(&commands);
    let workload_bytes = COMMANDS as u64 * COMMAND_FRAME_BYTES;

    let (mut leader, mut client, mut follower) = two_member_cluster(&commands);

    // ── Phase 1: the follower JOINs and consumes the stream, but acks NOTHING. ──
    for _ in 0..SETTLE_ITERS {
        leader.service_cycle();
        follower.pump();
        client.drain();
    }

    assert!(
        client.opened,
        "the session must still OPEN while commit is stalled — the handshake reply is enqueued by \
         ingress, never by the apply path, so a closed session here means the node died rather than \
         withheld"
    );
    assert_eq!(
        leader.append_position(),
        workload_bytes,
        "every submitted command must reach the LOG even while commit is stalled: the L5 gate binds \
         APPLY, not ingress (§9 — all inputs travel through the log). A short append means the leader \
         stopped reading its client, which would make the response assertion below pass for the wrong \
         reason"
    );
    assert_eq!(
        follower.received(),
        workload_bytes,
        "the leader must have STREAMED the whole log to the follower — otherwise the withheld ack below \
         is a link that never came up rather than a peer that chose not to ack"
    );
    assert!(
        client.responses.is_empty(),
        "★ THE COMMIT GATE (AC1). ★ The follower has acked NOTHING, so no command is held by a majority \
         and NO response may be emitted — yet the client received {} response(s) after {SETTLE_ITERS} \
         duty cycles. Shipped L4 commit is leader-local (`session_node.rs`: `let limit = \
         self.log.append_position()`), which is exactly this failure: the client's response still means \
         \"applied on one process\" instead of \"held by a majority\"",
        client.responses.len()
    );

    // ── Phase 2: open the gate to a MID-workload frame boundary. ──
    const GATE_FRAMES: usize = 3;
    let gate = GATE_FRAMES as u64 * COMMAND_FRAME_BYTES;
    follower.ack(gate);

    let mut released = false;
    for _ in 0..MAX_DRIVE_ITERS {
        leader.service_cycle();
        follower.pump();
        client.drain();
        if client.responses.len() >= GATE_FRAMES {
            released = true;
            break;
        }
    }
    assert!(
        released,
        "acking the frame boundary at {gate} must release exactly the {GATE_FRAMES} commands whose \
         frames END at or below it; the client received {} instead. A gate that never opens is as wrong \
         as one that never closes",
        client.responses.len()
    );
    for _ in 0..SETTLE_ITERS {
        leader.service_cycle();
        follower.pump();
        client.drain();
    }
    assert_eq!(
        client.responses.len(),
        GATE_FRAMES,
        "the acked frontier {gate} covers exactly {GATE_FRAMES} frames, so exactly {GATE_FRAMES} \
         responses may ever be emitted for it — the commit bound is the acked POSITION, not the mere \
         fact that an ack arrived"
    );
    assert_eq!(
        client.values(),
        expected[..GATE_FRAMES].to_vec(),
        "the released responses must be the post-apply register values of the FIRST {GATE_FRAMES} \
         commands, in order (an independent reference `State` applying the same order-sensitive workload)"
    );

    // ── Phase 3: ack the whole stream; the rest must be released, in order, exactly once. ──
    follower.ack(workload_bytes);
    let mut drained = false;
    for _ in 0..MAX_DRIVE_ITERS {
        leader.service_cycle();
        follower.pump();
        client.drain();
        if client.responses.len() >= COMMANDS {
            drained = true;
            break;
        }
    }
    assert!(
        drained,
        "acking the whole streamed log must release every remaining command; the client received {} of \
         {COMMANDS}",
        client.responses.len()
    );
    assert_eq!(
        client.values(),
        expected,
        "every response, in order, exactly once — the order-sensitive register trajectory of the whole \
         workload"
    );
    assert_eq!(
        client.seqs(),
        (1..=COMMANDS as u64).collect::<Vec<_>>(),
        "and each is correlated with its own client `seq` (the FIFO pairing is untouched by L5)"
    );
    assert_eq!(
        leader.follower_durable(),
        workload_bytes,
        "the leader's observed durable frontier is the position the follower actually acked"
    );
}

/// PROVES (**AC3 at configured n=2 — ★ THE MANDATORY NEGATIVE ★**): with the ONLY follower dead, the
/// commit watermark FREEZES. Commands submitted afterwards are appended to the log and are never
/// applied, never answered — and the client connection is not closed, so the leader BENDS rather than
/// breaks (D17).
///
/// This is the "remove the new component" test: take away the acks that constitute the majority and the
/// externally observable output must change. If deleting the replication half left every response
/// flowing, the commit gate would be phantom-wired.
///
/// ANTI-FAKE, in three parts:
///
///  * **A differential control comes first.** Batch 1 is served to completion WHILE the follower acks
///    honestly, so "no responses" afterwards cannot be a leader that never worked.
///  * **The kill is CONFIRMED before batch 2 exists.** `follower_link_closed()` is polled to a bound
///    (asserting the client stays open every cycle), and only then is batch 2 written — with a bare
///    non-blocking socket write that does not drive the leader, so the leader cannot serve it in the
///    same breath. Without this ordering a loopback race lets a leader-local mutant pass.
///  * **`append_position()` separates the two ways to be silent.** Batch 2 MUST reach the log; a leader
///    that stopped consuming ingress would also produce zero responses, and this assertion refuses that
///    reading.
///
/// ★ WHICH MUTATION REDS THIS: `k` computed from the currently-OPEN links instead of the CONFIGURED
/// cluster size. ★ The arithmetic is worked in this file's module header — the authoritative statement
/// lives there and is deliberately not restated here, so the two cannot drift.
#[test]
fn killing_the_only_follower_freezes_the_commit_watermark_and_the_client_stops_being_answered() {
    const BATCH: usize = 4;
    let commands = workload(2 * BATCH);
    let expected = expected_values(&commands);

    // Only batch 1 is pre-loaded; batch 2 is written by hand after the kill is confirmed.
    let (mut leader, mut client, mut follower) = two_member_cluster(&commands[..BATCH]);

    // ── Batch 1 flows end to end while the follower is alive (the differential control). ──
    let mut served = false;
    for _ in 0..MAX_DRIVE_ITERS {
        leader.service_cycle();
        follower.pump();
        follower.ack_received_boundary();
        client.drain();
        if client.responses.len() >= BATCH {
            served = true;
            break;
        }
    }
    assert!(
        served,
        "batch 1 must be served while the follower acks honestly — {} of {BATCH} arrived. Without this \
         control the stall below would prove nothing about the majority and everything about a broken \
         leader",
        client.responses.len()
    );
    assert_eq!(
        client.values(),
        expected[..BATCH].to_vec(),
        "batch 1's responses are the post-apply register values, in order"
    );

    // ── Kill the only follower and CONFIRM the leader has observed it. ──
    follower.kill();
    let mut dead = false;
    for _ in 0..MAX_DRIVE_ITERS {
        leader.service_cycle();
        client.drain();
        assert!(
            !leader.is_closed(),
            "a dead FOLLOWER must never close the CLIENT connection (D17-L4): the leader bends, it does \
             not break"
        );
        if leader.follower_link_closed() {
            dead = true;
            break;
        }
    }
    assert!(
        dead,
        "the leader must observe the dead follower link within the drive bound (EOF on `ack_poll` or a \
         write error on `replicate_poll` — either branch, the D17 property is the same)"
    );

    // ── ONLY NOW submit batch 2, with a write that does NOT drive the leader. ──
    let mut batch_two = Vec::new();
    for (index, record) in commands[BATCH..].iter().enumerate() {
        batch_two.extend_from_slice(&encode_command(FIRST_SESSION_ID, (BATCH + index + 1) as u64, record));
    }
    let accepted = client.try_write_all(&batch_two);
    assert_eq!(
        accepted,
        batch_two.len(),
        "the {} batch-2 bytes must fit the socket buffers — this is SETUP, not the assertion; a partial \
         write here means the test never delivered the commands whose fate it is measuring",
        batch_two.len()
    );

    for _ in 0..SETTLE_ITERS {
        leader.service_cycle();
        client.drain();
    }

    assert_eq!(
        leader.append_position(),
        commands.len() as u64 * COMMAND_FRAME_BYTES,
        "batch 2 must reach the LOG: a majority stall gates APPLY, not ingress. If the leader stopped \
         appending, the response assertion below would pass for the wrong reason — and no ACCEPTED \
         command may be lost (AC8)"
    );
    assert_eq!(
        client.responses.len(),
        BATCH,
        "★ THE MANDATORY NEGATIVE (AC3, configured n=2). ★ The only follower is dead, so no command can \
         be held by a majority and the monotone watermark must FREEZE at batch 1's frontier — yet the \
         client received {} responses (batch 2 was answered by a cluster with no live majority). See \
         this file's module header for the fixed-k arithmetic this refuses",
        client.responses.len()
    );
    assert_eq!(
        client.values(),
        expected[..BATCH].to_vec(),
        "and the responses that WERE emitted stay exactly batch 1's — the watermark never regresses and \
         never re-answers"
    );
    assert!(
        !leader.is_closed(),
        "the client session must remain OPEN under a stalled majority — BEND, not break (D17). Closing \
         the client because a follower died would be a break, and a break is a BLOCKER"
    );
}

/// PROVES (**CLAUDE.md rule 1b**, design claim-register row 11): the two L5 commit guards this slice
/// introduces are registered as must-survive guards in `deploy/l3c/guard-registry.json`, so deleting
/// either one shows up as a DELETED REGISTRY ROW — a diff a reviewer sees.
///
/// ANTI-FAKE: rule 1b exists because a guard was once deleted in order to fix a bug INSIDE it. The two
/// tests above are the only executable things binding *"the client's response means held by a majority"*
/// to shipped code; unregistered, either can be removed in one line while `just ci` stays green and the
/// product silently returns to leader-local commit. Registering them makes removal a hazard-proof
/// obligation instead of a deletion. (`bench/tests/guard_registry.rs` then enforces that every named row
/// still resolves to a real test, so the registration cannot rot in the other direction either.)
#[test]
fn the_l5_commit_guards_are_registered_as_must_survive_guards() {
    let registry = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../deploy/l3c/guard-registry.json");
    let text = std::fs::read_to_string(&registry)
        .unwrap_or_else(|error| panic!("the guard registry {} must be readable: {error}", registry.display()));
    for name in [
        "a_client_response_is_withheld_until_a_majority_ack_covers_that_commands_frame",
        "killing_the_only_follower_freezes_the_commit_watermark_and_the_client_stops_being_answered",
    ] {
        assert!(
            text.contains(name),
            "the L5 commit-gate guard `{name}` must be registered as a must-survive guard in {}, with a \
             hazard statement naming what it guards (rule 1b). These two tests are the ONLY executable \
             mechanism binding the majority-commit contract to the shipped client path",
            registry.display()
        );
    }
}
