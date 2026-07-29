//! L5.0 **AC3** (the fixed-k mutation oracle, configured n=3) + **AC6** (byte-identical state across a
//! REAL three-member cluster) — `deploy/l5/L5-LAYER-DESIGN.md` §5, §2.2, claim-register row 2.
//!
//! ★ THIS FILE WAS WRITTEN RED-BY-CONSTRUCTION, before the L5 surface existed, AND IT REMAINS THE
//! AUTHORITATIVE STATEMENT OF THAT SURFACE. ★ It did not compile against the tree it was written against;
//! the surface SHIPPED at L5.0, so the first half is kept in the PAST TENSE rather than deleted (the
//! provenance is worth keeping; the present-tense claim goes false the moment the slice commits). The
//! second half is UNCHANGED and still live: every other L5 file that names one of these symbols points
//! HERE rather than restating the contract, so the two can never drift (the L4.1b FIND-0-3 lesson: a
//! mutation/contract claim lives in exactly ONE place and every other site points at it).
//!
//! # THE SURFACE (ratified at Step 2, SHIPPED at Step 3)
//!
//! The design fixed the SEMANTICS (§2.2, §5, §6 step 3); the NAMES below were this suite's proposal and
//! were the only thing the implementer could renegotiate — by changing them here and in the three files
//! that use them, never by weakening an assertion. They were accepted as written and are now the shipped
//! API, so this block is a CONTRACT to hold rather than a negotiation to conclude.
//!
//! ```text
//! conclave_core::quorum
//!   pub fn quorum_threshold(configured_members: usize) -> usize
//!       == (configured_members >> 1) + 1.
//!
//!   pub fn quorum_position(positions: &[Position], threshold: usize, ranked: &mut [Position]) -> Position
//!       The `threshold`-th largest of `positions`, counting equal values by MULTIPLICITY;
//!       0 when `positions.len() < threshold`. `ranked` is CALLER-owned scratch of length
//!       `threshold` (Aeron's `rankedPositions`, allocated once at the configured size and
//!       zeroed per call). Pure: no clock, no RNG, no allocation.
//!
//! conclave_core::repl_node::LeaderNode
//!   pub fn with_links(client: TcpStream, links: Vec<FollowerLink>, log: Log, authenticator: A,
//!                     clock: C) -> LeaderNode<A, C>
//!       Configured cluster size == links.len() + 1. The existing `new` / `with_link`
//!       constructors take exactly one link and therefore configure n = 2.
//!
//!   pub fn commit_position(&self) -> Position     // the monotone commit watermark
//!   pub fn quorum_backtracks(&self) -> u64        // distinct backtracks OBSERVED, never applied
//!   pub fn closed_follower_links(&self) -> usize  // how many links have failed closed
//! ```
//!
//! `closed_follower_links` is not decoration: the fixed-k defect is only REACHABLE once a link has been
//! excluded, so a test that asserts the stall before the leader has observed the deaths would pass under
//! the defect it exists to catch (worked below). The existing single-link `follower_link_closed()` is
//! left untouched.
//!
//! # ★ The arithmetic AC3 turns on, worked (design §2.2, claim-register row 2) ★
//!
//! Configured n=3 ⇒ `k = (3 >> 1) + 1 = 2`.
//!
//! | moment | FIXED k (correct) | DYNAMIC k (the defect) |
//! |---|---|---|
//! | both followers alive | positions `{A, F1, F2}`, k=2 ⇒ 2nd largest | same |
//! | ONE follower dead + excluded | positions `{A, F2}`, k=2 ⇒ **F2** — commit follows the survivor | open members = 2 ⇒ k=2 ⇒ **F2** — identical |
//! | BOTH dead + excluded | positions `{A}`, 1 < k=2 ⇒ estimate **0** ⇒ the watermark cannot rise ⇒ **STALL** | open members = 1 ⇒ k = (1>>1)+1 = **1** ⇒ 1st largest of `{A}` = **A** ⇒ commit = the leader's own append ⇒ **leader-local commit, reported as a majority** |
//!
//! So the kill-ONE arm is the DIFFERENTIAL CONTROL (both formulations agree; it proves the stall arm is
//! not simply a leader that stops) and the kill-BOTH arm is the discriminator. Stated once, here.
//!
//! # Why the deaths must be OBSERVED before the stall is asserted
//!
//! Before a dead link is excluded its `follower_durable` is merely FROZEN, and a frozen position stalls
//! commit under BOTH formulations — so an assertion taken too early passes under dynamic-k. Both arms
//! therefore poll `closed_follower_links()` to the expected count before submitting the batch whose fate
//! they measure, and that batch is written with a bare non-blocking socket write that does not drive the
//! leader.
//!
//! # ★ THE MUTATION MATRIX — MEASURED, and the AUTHORITATIVE copy for the whole L5.0 suite ★
//!
//! Every other L5 file points HERE instead of restating a row, because a mutation claim that lives in
//! two places drifts (L4.1b FIND-0-3/FIND-2-1). Rows **E** and **G** were measured against the SHIPPED
//! tree; rows **A–D** and **F** were measured by applying each mutation to a throwaway reference
//! implementation of the surface above, built outside the repo purely to execute these tests before Step
//! 3 exists. Recorded as WHICH TESTS RED — never as pass/fail counts, which rot the moment an arm is
//! added.
//!
//! ★ THE TABLE USES TWO SCOPES. ~~"AND EXACTLY ONE ROW IS ALLOWED TO CLAIM THE WIDER ONE"~~ — **STRUCK: a
//! CAP ON THE COUNT WAS NEVER THE RULE**, and row **H** is the counter-example this headline outlived. ★
//! Rows **A–F** are measured over the `conclave-core` **L5 binaries only**; rows **G** and **H** declare
//! **TREE-WIDE** scope and carry measured sets. *(A ★-headline is what a reader trusts before reaching the
//! correction 17 lines below it, which is why this one is struck here rather than only amended there — and
//! it is the SCOPE field, whose ambiguity produced six rounds of row-A errors.)* That is not
//! cosmetic — an *"and ONLY those two"* is a claim about a SCOPE, and read at the wrong one it invites a
//! future re-measurement to file a correction that was really a scope mismatch. Some of those binaries were
//! re-pointed at L5 semantics at Step 3.5, so *"is this an L5 test?"* has no answer the artifact gives,
//! which is exactly why the scope has to be STATED rather than inferred.
//!
//! ★ TWO TREE-WIDE ENUMERATIONS USED TO LIVE HERE — one in this paragraph, one in row A's own clause — AND
//! BOTH ARE STRUCK AS **MEASURED INCOMPLETE**, not as a matter of style. ★ Each named the arms of one other
//! binary and stopped there; re-measured, each was a STRICT SUBSET of row A's real tree-wide set. They are
//! described rather than quoted here **on purpose**: reproducing either list would re-seed the very thing
//! being removed, so the correction stays auditable without the enumeration coming back with it.
//!
//! **The fix was not to extend the lists — it was to stop volunteering them here.** This row class has now
//! been wrong SIX times and every single failure was a tree-wide list that was a strict subset of the
//! truth. **A strict subset is indistinguishable from a correct answer from the inside**, so extending one
//! preserves the failure mode for a seventh round; deleting it converts row A into the shape rows **B** and
//! **F** already use, which has never been wrong. **The rule is not "one row may be tree-wide" — it is that
//! a tree-wide set is a ROW'S OWN SCOPE, measured with `cargo test --all --no-fail-fast`, never an aside
//! volunteered by a row measured at L5 scope.** Rows **G** and **H** declare that scope and carry measured
//! sets; every other row is L5-binary scope and enumerates nothing wider — including this paragraph, which
//! volunteered its own subset while explaining the hazard.
//!
//! | # | mutation | which L5 tests go RED |
//! |---|---|---|
//! | **A** | `k` recomputed from the currently OPEN links (dynamic-k, the row-2 defect) | `l5_commit_gate::killing_the_only_follower_freezes_…` **and** `l5_three_node_quorum::killing_both_followers_stalls_…` — and ONLY those two, **within the L5 binaries** (this row's scope, as for every row but **G** and **H**). ~~a tree-wide clause naming one other binary's arms~~ **STRUCK as MEASURED INCOMPLETE**; ~~row **G** is the sole tree-wide authority~~ **STRUCK — row H declares tree-wide scope too.** The rule is the scope note's: a tree-wide set is a row's OWN declared scope, never an aside volunteered by an L5-scope row. |
//! | **B** | the watermark FOLLOWS the estimate (`commit = estimate`, non-monotone) | `l5_watermark_monotonicity::an_excluded_member_lowers_…` **and** `l5_three_node_quorum::killing_both_followers_stalls_…` |
//! | **C** | the backtrack is counted every cycle (the distinct-backtrack guard removed) | `l5_watermark_monotonicity::an_excluded_member_lowers_…` alone — it reads **20 000** where **1** is required |
//! | **D** | the boundary cursor is replaced by a walk-from-ZERO validator | `l5_ack_contract::an_ack_below_the_position_the_follower_joined_at_is_refused` alone |
//! | **E** | no boundary check at all (**the L4.1b tip**) | both `l5_ack_contract` boundary arms (`…one_byte_off_a_frame_boundary_…`, `…below_the_position_the_follower_joined_at_…`) |
//! | **F** | fewer-than-k answers the LARGEST offered position instead of 0 | `l5_quorum_position::fewer_than_k_positions_is_zero_…`, `l5_commit_gate::killing_the_only_follower_freezes_…`, `l5_three_node_quorum::killing_both_followers_stalls_…` |
//! | **G** | no commit gate at all (**the L4.1b tip**: `limit = append_position`) | the measured list below, tree-wide |
//! | **H** | the commit bound is read BEFORE ingress instead of after (`SessionNode::run` passing `CommitBound::Quorum(self.log.append_position())` in place of `CommitBound::OwnAppend`) | **`l5_commit_read_order::a_single_member_cluster_answers_in_the_same_cycle_it_appends` — that test ALONE, tree-wide.** SOLE COVER. |
//!
//! ★ WHY ROW H EXISTS AS A ROW, HAVING LIVED ONLY IN PROSE. ★ It is the mutation covering the property
//! that justifies **reusing** the committed `session-tcp-rt` baseline instead of re-recording it — a
//! performance claim, and the one thing in this slice with a single test standing behind it. A sole-cover
//! mutation recorded only in a paragraph is one deletion away from being uncovered with the matrix still
//! looking complete. **Measured tree-wide, both arms of the full workspace suite: exactly one verdict
//! changes, and it is that file's own.** Independently re-measured by both process seats — unchanged from
//! v3, and still sole cover after its own file was rewritten around it, which is the check that matters
//! since a rewritten oracle is where cover is silently lost.
//! ★ ROWS E AND G SAY "the L4.1b tip", NOT "the shipped tree". ★ They meant the same thing when the matrix
//! was written and stopped meaning it the moment L5.0 shipped; a future reader applying them to the
//! ACTUAL shipped tree would derive the wrong mutation for both.
//!
//! ★ ROW G, RE-MEASURED — and the count is gone for good, because it has now been wrong FIVE times. ★
//! Four of those ("both … and both", "six in all", "4 of 5", "FIVE") were numbers inherited across an
//! edit that added arms to `l5_bend_not_break.rs`. **The fifth was written by the sentence announcing the
//! count's removal** — an earlier version of THIS paragraph said the list was "15 tests across 7
//! binaries", which cited a figure while declaring that figures were banned, and the figure was itself
//! wrong (it counted the flaky `replication_loopback` entry as a plain member; see below). A declaration
//! is not a mechanism. So what follows is the measured LIST, the header's rule now applies to row G too,
//! and no total appears anywhere in it.
//!
//! **Scope: TREE-WIDE, `cargo test --all --no-fail-fast`** — with plain `cargo test` the run fail-fasts at
//! the first red BINARY and reports a fraction of the truth (measured: one test, not the full list).
//! Mutation applied:
//! `CommitBound::Quorum(_) => self.log.append_position()`. RED:
//!
//! | binary | tests |
//! |---|---|
//! | `l5_bend_not_break` | `…back_pressures_the_client_socket`, `…never_evicts_the_client_it_is_back_pressuring`, `…retains_a_bounded_backlog_then_drains_…`, `a_waiting_client_survives_a_stall_only_by_keeping_alive`, `a_client_that_hangs_up_while_the_in_flight_cap_pins_its_frame_is_reclaimed` |
//! | `l5_commit_gate` | `a_client_response_is_withheld_…`, `killing_the_only_follower_freezes_…` |
//! | `l5_three_node_quorum` | `killing_both_followers_stalls_commit_…`, `a_three_member_cluster_converges_on_byte_identical_state_…` |
//! | `l5_watermark_monotonicity` | `an_excluded_member_lowers_the_quorum_estimate_…`, `at_quiesce_commit_equals_append_…` |
//! | `replication_kill_follower` | `a_follower_killed_mid_stream_…`, `leader_run_ends_on_the_client_eof_…` |
//! | `replication_loopback` | `leader_node_run_serves_a_client_to_eof_and_self_terminates` — ★ **NON-DETERMINISTIC; see below** ★ |
//! | `l41b_cell2_leader` (bench) | `a_follower_that_dies_mid_run_fails_the_cell_…` |
//!
//! ★ THE `replication_loopback` ENTRY IS FLAKY UNDER THIS MUTATION, AND THAT IS THE ENTRY, NOT A
//! MEASUREMENT ERROR. ★ Measured 9 consecutive runs of that binary under the row-G mutation: **8 RED, 1
//! green**. A reviewer who ran it once and got the green sample concluded it "PASSES deterministically"
//! and moved to delete this row; a reviewer who ran it once and got a red sample (as the first
//! measurement here did) records it as a plain member. **Both single-sample readings are wrong, and a
//! bare list entry cannot express which.**
//!
//! The mechanism: that test drives `run()` to CLIENT EOF on a thread, and its L5 assertion is on the
//! WATERMARK (`commit_position()` reaching the append frontier at line 454, observed `0` where `96` is
//! required). Under the mutation the leader answers leader-locally, so the client gets every response and
//! hangs up BEFORE the follower's ack necessarily lands — whether the watermark was raised at all by the
//! time the loop exits is a race the mutation creates. It is a REAL sensitivity to the commit gate, and
//! it is not a reliable oracle for it.
//!
//! **So: do not delete this entry, and do not rely on it.** Deleting it loses a real signal and invites
//! the next re-measurement that happens to see a red sample to add it back — a further correction of the
//! same row. What the artifact owes the reader is the rate and the mechanism, which is what is here.
//!
//! Two arms of `l5_bend_not_break` stay GREEN under row G, both correctly, and saying why is what stops
//! the next reader filing them as holes: `…hangs_up_while_a_full_log_pins_its_frame_is_reclaimed` runs an
//! HONEST majority and its frame is pinned by a full LOG, which no commit rule can free; and
//! `a_peer_flooding_non_advancing_acks_…` is about the ack duty's WORK COUNT, which the commit rule does
//! not touch. The in-flight-cap reclaim arm reds on its PRECONDITION rather than on its reclaim (with
//! apply unblocked the ceiling is never reached, so no frame is ever pinned) — a red for the right
//! reason, not commit-gate coverage.
//!
//! **Read the asymmetries before calling any green arm a hole.** `a_client_response_is_withheld_…` (AC1)
//! stays GREEN under A, B, D and F — correctly: it pins that the gate EXISTS, not which `k` formulation
//! produced it, and row G is where it bites. `killing_one_of_two_followers_…` stays green under every
//! row: it is the differential control, and both formulations agree there by construction (see the
//! arithmetic table above). Rows A and F red the SAME two behavioral arms because both defects have the
//! same effect — a cluster with no live majority answering anyway — reached by different arithmetic;
//! that redundancy is defence in depth, not duplication.

mod l5_support;

use conclave_core::log::Log;
use conclave_core::repl_node::LeaderNode;
use conclave_core::replication::{FollowerLink, FollowerNode};
use conclave_core::session::ConstantToken;

use l5_support::{
    COMMAND_FRAME_BYTES, ClientWire, FIRST_SESSION_ID, FixedClock, LOG_CAPACITY, MAX_DRIVE_ITERS, NODE_TOKEN,
    SETTLE_ITERS, ScriptedFollower, encode_command, expected_state, expected_values, loopback_pair, workload,
};

/// Assemble a configured THREE-member cluster — a leader plus two scripted follower peers, both JOINed
/// at `{0, 0}` — with `commands` pre-loaded on the client wire.
fn three_member_cluster(
    commands: &[[u8; 16]],
) -> (
    LeaderNode<ConstantToken, FixedClock>,
    ClientWire,
    ScriptedFollower,
    ScriptedFollower,
) {
    let (client_end, node_client) = loopback_pair();
    let (node_first, first_end) = loopback_pair();
    let (node_second, second_end) = loopback_pair();

    let mut client = ClientWire::attach(client_end);
    client.preload_session(NODE_TOKEN, commands);
    client.start();

    let leader = LeaderNode::with_links(
        node_client,
        vec![FollowerLink::new(node_first), FollowerLink::new(node_second)],
        Log::with_capacity(LOG_CAPACITY),
        ConstantToken::new(NODE_TOKEN.to_vec()),
        FixedClock,
    );
    (
        leader,
        client,
        ScriptedFollower::join(first_end),
        ScriptedFollower::join(second_end),
    )
}

/// Write `commands` (numbered from `first_seq`) straight at the client socket WITHOUT driving the
/// leader, so the leader cannot serve them in the same breath as the test submits them.
fn submit_without_driving(client: &mut ClientWire, commands: &[[u8; 16]], first_seq: u64) {
    let mut bytes = Vec::with_capacity(commands.len() * 40);
    for (index, record) in commands.iter().enumerate() {
        bytes.extend_from_slice(&encode_command(FIRST_SESSION_ID, first_seq + index as u64, record));
    }
    let accepted = client.try_write_all(&bytes);
    assert_eq!(
        accepted,
        bytes.len(),
        "the {} submitted bytes must fit the socket buffers — this is SETUP, not the assertion",
        bytes.len()
    );
}

/// PROVES (**AC3**, the differential control at configured n=3): killing ONE of two followers leaves a
/// live majority (the leader + the survivor = 2 of 3 = k), so commit CONTINUES and later commands are
/// still answered.
///
/// ANTI-FAKE / SCOPE, stated plainly: both the fixed-k and the dynamic-k formulations agree here (see
/// this file's header table), so this arm does NOT discriminate between them and claiming it did would
/// be a false rationale. Its job is the other half of the differential: without it, the kill-BOTH arm
/// below is satisfiable by a leader that simply stops committing the moment ANY link closes — which
/// would be a D17 break dressed up as a safety property. This arm refuses that reading, and it is
/// therefore GREEN both before and after the slice.
#[test]
fn killing_one_of_two_followers_keeps_commit_advancing_on_the_surviving_majority() {
    const BATCH: usize = 4;
    let commands = workload(2 * BATCH);
    let expected = expected_values(&commands);

    let (mut leader, mut client, mut first, mut second) = three_member_cluster(&commands[..BATCH]);

    // Batch 1 flows with BOTH followers acking honestly.
    let mut served = false;
    for _ in 0..MAX_DRIVE_ITERS {
        leader.service_cycle();
        first.pump();
        first.ack_received_boundary();
        second.pump();
        second.ack_received_boundary();
        client.drain();
        if client.responses.len() >= BATCH {
            served = true;
            break;
        }
    }
    assert!(
        served,
        "batch 1 must be served while both followers ack — {} of {BATCH} arrived",
        client.responses.len()
    );

    // Kill ONE follower and wait until the leader has EXCLUDED it.
    first.kill();
    let mut excluded = false;
    for _ in 0..MAX_DRIVE_ITERS {
        leader.service_cycle();
        second.pump();
        second.ack_received_boundary();
        client.drain();
        assert!(
            !leader.is_closed(),
            "a dead follower must never close the client session"
        );
        if leader.closed_follower_links() == 1 {
            excluded = true;
            break;
        }
    }
    assert!(
        excluded,
        "the leader must observe exactly one closed follower link within the drive bound; it observed {}",
        leader.closed_follower_links()
    );

    // Batch 2, submitted only now, must still be committed by the surviving majority.
    submit_without_driving(&mut client, &commands[BATCH..], BATCH as u64 + 1);
    let mut drained = false;
    for _ in 0..MAX_DRIVE_ITERS {
        leader.service_cycle();
        second.pump();
        second.ack_received_boundary();
        client.drain();
        if client.responses.len() >= commands.len() {
            drained = true;
            break;
        }
    }
    assert!(
        drained,
        "★ AC3, the surviving-majority control. ★ Configured n=3 with ONE follower dead still has a live \
         majority (the leader + the survivor = 2 = k), so every batch-2 command must be committed and \
         answered; {} of {} arrived. A leader that stalls whenever ANY link closes is a D17 BREAK, and it \
         would make the kill-BOTH arm below pass for entirely the wrong reason",
        client.responses.len(),
        commands.len()
    );
    assert_eq!(
        client.values(),
        expected,
        "and every response is the post-apply register value, in order, exactly once"
    );
    assert_eq!(
        leader.closed_follower_links(),
        1,
        "exactly one link is closed — the survivor carried the majority"
    );
    assert!(!leader.is_closed(), "the client session stayed open throughout");
}

/// PROVES (**AC3** — ★ THE MUTATION ORACLE FOR CLAIM-REGISTER ROW 2, and the file's mandatory negative
/// ★): at configured n=3 with BOTH followers dead, commit STALLS. The leader must NOT advance its
/// watermark to its own append position even though it is, trivially, a majority of the links that are
/// still open.
///
/// ANTI-FAKE: the mutation this refuses is `k` recomputed from the currently OPEN links, and the
/// arithmetic that makes it bite is worked in this file's header table — deliberately not restated here.
/// The construction that makes the mutation REACHABLE is the part that is easy to get wrong: a frozen
/// (dead but not-yet-excluded) position stalls commit under BOTH formulations, so the batch whose fate
/// is measured is submitted only after `closed_follower_links() == 2`, with a write that does not drive
/// the leader.
///
/// `append_position` is asserted alongside, so "no responses" cannot be a leader that stopped consuming
/// its client: the batch-2 commands MUST reach the log and MUST NOT be applied. That is also the D17
/// bend-not-break shape and the §9 "all inputs travel through the log" invariant in one observation.
#[test]
fn killing_both_followers_stalls_commit_even_though_the_leader_alone_is_a_majority_of_the_open_links() {
    const BATCH: usize = 4;
    let commands = workload(2 * BATCH);
    let expected = expected_values(&commands);

    let (mut leader, mut client, mut first, mut second) = three_member_cluster(&commands[..BATCH]);

    let mut served = false;
    for _ in 0..MAX_DRIVE_ITERS {
        leader.service_cycle();
        first.pump();
        first.ack_received_boundary();
        second.pump();
        second.ack_received_boundary();
        client.drain();
        if client.responses.len() >= BATCH {
            served = true;
            break;
        }
    }
    assert!(
        served,
        "batch 1 must be served while both followers ack — {} of {BATCH} arrived. Without this control \
         the stall below proves nothing",
        client.responses.len()
    );

    // Kill BOTH followers and wait until the leader has excluded both.
    first.kill();
    second.kill();
    let mut excluded = false;
    for _ in 0..MAX_DRIVE_ITERS {
        leader.service_cycle();
        client.drain();
        assert!(
            !leader.is_closed(),
            "dead followers must never close the CLIENT session (D17-L4): the leader bends, it does not \
             break"
        );
        if leader.closed_follower_links() == 2 {
            excluded = true;
            break;
        }
    }
    assert!(
        excluded,
        "the leader must observe BOTH follower links closed within the drive bound; it observed {}. The \
         stall assertion below is only a mutation oracle once the links are EXCLUDED — a frozen position \
         stalls commit under the defect too",
        leader.closed_follower_links()
    );

    submit_without_driving(&mut client, &commands[BATCH..], BATCH as u64 + 1);
    for _ in 0..SETTLE_ITERS {
        leader.service_cycle();
        client.drain();
    }

    assert_eq!(
        leader.append_position(),
        commands.len() as u64 * COMMAND_FRAME_BYTES,
        "batch 2 must reach the LOG — a lost majority gates APPLY, not ingress, and no ACCEPTED command \
         may be dropped (§9, AC8)"
    );
    assert_eq!(
        client.responses.len(),
        BATCH,
        "★ AC3 / claim-register row 2. ★ Configured n=3 with BOTH followers dead has NO live majority, so \
         the monotone watermark must freeze at batch 1's frontier — yet the client received {} responses. \
         A cluster that answers here has silently reverted to leader-local commit while reporting a \
         majority, which is precisely the failure majority commit exists to prevent (the header table \
         works the arithmetic)",
        client.responses.len()
    );
    assert_eq!(
        client.values(),
        expected[..BATCH].to_vec(),
        "and the responses that WERE emitted stay exactly batch 1's — the watermark never regresses"
    );
    assert_eq!(
        leader.commit_position(),
        BATCH as u64 * COMMAND_FRAME_BYTES,
        "the commit watermark itself must sit at batch 1's frontier — neither advanced to the append \
         position nor regressed to zero"
    );
    assert!(
        !leader.is_closed(),
        "and the client session is still open (BEND, not break)"
    );
}

/// PROVES (**AC6**, through the real three-member composition): a leader and TWO real `FollowerNode`s,
/// driven over real sockets, converge on BYTE-IDENTICAL applied state, and the leader's commit watermark
/// reaches its append frontier.
///
/// ANTI-FAKE: the convergence is polled on the ACTUAL APPLIED VALUES of every node — each follower's
/// serialized register file, compared against an independent reference `State` — never on an internal
/// progress index. The two followers share no state with the leader or with each other; each holds only
/// the bytes its own socket delivered, under its own arbitrary chunking, so byte-identity is possible
/// only if the apply path is a pure function of the log bytes (§9). The client's response sequence is
/// checked in the same run, so the leader's own trajectory is pinned too and all three nodes are shown
/// to agree.
///
/// This is also the AC1 pipeline proof at n=3: the responses can only appear once TWO of the three
/// members hold each command, and the followers here are the real runtime — not the scripted peer the
/// negative tests use — so the whole path (append → stream → follower apply → real `REPL_ACK` → quorum →
/// leader apply → response) runs end to end through the production entry point.
#[test]
fn a_three_member_cluster_converges_on_byte_identical_state_on_every_node() {
    const COMMANDS: usize = 24;
    let commands = workload(COMMANDS);
    let expected_values_in_order = expected_values(&commands);
    let expected_registers = expected_state(&commands);
    let frontier = COMMANDS as u64 * COMMAND_FRAME_BYTES;

    let (client_end, node_client) = loopback_pair();
    let (node_first, first_end) = loopback_pair();
    let (node_second, second_end) = loopback_pair();

    let mut client = ClientWire::attach(client_end);
    client.preload_session(NODE_TOKEN, &commands);
    client.start();

    let mut leader = LeaderNode::with_links(
        node_client,
        vec![FollowerLink::new(node_first), FollowerLink::new(node_second)],
        Log::with_capacity(LOG_CAPACITY),
        ConstantToken::new(NODE_TOKEN.to_vec()),
        FixedClock,
    );
    let mut first = FollowerNode::new(first_end, LOG_CAPACITY).expect("the first follower connects + JOINs");
    let mut second = FollowerNode::new(second_end, LOG_CAPACITY).expect("the second follower connects + JOINs");

    let mut converged = false;
    for _ in 0..MAX_DRIVE_ITERS {
        leader.service_cycle();
        first.service_cycle();
        second.service_cycle();
        client.drain();
        assert!(
            !leader.is_closed(),
            "the client session must stay open on a valid stream"
        );
        assert!(
            !first.is_closed(),
            "the first follower must not close on a valid stream"
        );
        assert!(
            !second.is_closed(),
            "the second follower must not close on a valid stream"
        );
        if client.responses.len() >= COMMANDS
            && first.acked_position() == frontier
            && second.acked_position() == frontier
        {
            converged = true;
            break;
        }
    }
    assert!(
        converged,
        "the three-member cluster must converge within the drive bound: {} of {COMMANDS} responses, \
         follower frontiers {} and {} of {frontier}",
        client.responses.len(),
        first.acked_position(),
        second.acked_position()
    );

    assert_eq!(
        first.state_serialized(),
        expected_registers,
        "★ AC6. ★ The FIRST follower's applied register file must be byte-identical to applying the same \
         ordered commands (the §9 cross-node determinism spine)"
    );
    assert_eq!(
        second.state_serialized(),
        expected_registers,
        "★ AC6. ★ The SECOND follower's applied register file must be byte-identical too — three nodes, \
         one state, polled on the ACTUAL applied values rather than on any progress index"
    );
    assert_eq!(
        client.values(),
        expected_values_in_order,
        "and the leader's own trajectory agrees: every response is the post-apply register value, in \
         order, exactly once"
    );
    assert_eq!(
        leader.commit_position(),
        frontier,
        "at quiesce the commit watermark has reached the append frontier — every command is held by a \
         majority"
    );
    assert_eq!(
        leader.append_position(),
        frontier,
        "and the append frontier is the whole workload"
    );
    assert_eq!(
        leader.quorum_backtracks(),
        0,
        "a healthy cluster whose members only ever advance must observe NO quorum backtrack — the \
         backtrack counter is not incremented by ordinary operation (the counterweight to \
         `l5_watermark_monotonicity.rs`, where it must increment exactly once)"
    );
}
