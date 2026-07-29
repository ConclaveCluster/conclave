//! L5.0 **AC4** (the monotone watermark + regression reported-never-applied) + the **AC9** quiesce
//! identity — `deploy/l5/L5-LAYER-DESIGN.md` §5, §2.2 "Exclusion lowers the ESTIMATE, never the
//! WATERMARK".
//!
//! ★ THIS FILE WAS WRITTEN RED-BY-CONSTRUCTION, before the L5 surface it names existed — it did not
//! compile against the tree it was written against. ★ That surface SHIPPED at L5.0, so the note is kept
//! in the PAST TENSE rather than deleted (the provenance is worth keeping; the present-tense claim goes
//! false the moment the slice commits). The authoritative statement of the surface lives in the header of
//! `l5_three_node_quorum.rs`; it is deliberately not restated here.
//!
//! # The property, and the schedule that produces it
//!
//! The quorum ESTIMATE is recomputed from scratch every duty cycle, so it can fall — a member is
//! excluded on EOF and the k-th largest of a smaller bag is smaller. The commit WATERMARK is monotone:
//! `commit = max(commit, estimate)`. Design §2.2 works the case exactly:
//!
//! ```text
//! {L=192, F1=192 -> closed, F2=96}  =>  estimate falls 192 -> 96, commit STAYS 192,
//!                                       and the backtrack is COUNTED (once per distinct backtrack)
//! ```
//!
//! Why the watermark must not follow the estimate down: a lowered commit would UN-commit a command the
//! client has already been answered for, which is the one thing a commit watermark may never do. And why
//! exclusion-on-EOF is load-bearing anyway (§2.2): under Branch B at its weakest, an in-memory ack dies
//! with its process, so a dead link's frozen position must stop counting toward NEW commits. The inherent
//! Branch-B window — ack, then die, after commit — is **D7's priced risk, not L5's bug**; this file
//! pins the watermark's behavior, it does not claim to close that window.
//!
//! # ★ Why "exactly once per distinct backtrack" is the load-bearing half ★
//!
//! A counter that increments on every duty cycle in which the estimate sits below the watermark is not
//! an observation, it is a spin-rate meter: after a permanent exclusion it climbs forever, so nothing
//! downstream could ever use it to tell one exclusion event from a hundred. Aeron guards exactly this
//! with `lastQuorumBacktrackCommitPosition` (`ConsensusModuleAgent.java:2853-2859`). The assertion below
//! therefore drives 20 000 cycles in the backtracked state and requires the count to still be **1**.
//!
//! ★ MEASURED, not predicted: removing the distinct-backtrack guard makes that assertion read exactly
//! `left: 20000, right: 1`. ★ The full mutation matrix for the L5.0 suite — which mutation reds which
//! test, and which arms correctly stay green — lives in ONE place: the header of
//! `l5_three_node_quorum.rs`. Deliberately not restated here so the two cannot drift.

mod l5_support;

use conclave_core::log::Log;
use conclave_core::repl_node::LeaderNode;
use conclave_core::replication::FollowerLink;
use conclave_core::session::ConstantToken;

use l5_support::{
    COMMAND_FRAME_BYTES, ClientWire, FixedClock, LOG_CAPACITY, MAX_DRIVE_ITERS, NODE_TOKEN, SETTLE_ITERS,
    ScriptedFollower, expected_values, loopback_pair, workload,
};

/// PROVES (**AC4**): excluding a member LOWERS the quorum estimate below the commit watermark, and the
/// watermark does not move — the regression is OBSERVED (counted exactly once for that distinct
/// backtrack) and never applied.
///
/// ANTI-FAKE, in four parts:
///
///  * **The lowered estimate is real, not hypothetical.** The schedule puts the two followers at
///    DIFFERENT positions (F1 at the whole workload, F2 four frames behind) and then kills F1, so the
///    2nd largest of the surviving bag genuinely drops from 192 to 96. A test where both followers sat
///    at the same position could not distinguish "the watermark held" from "the estimate never fell".
///  * **The client's responses are the corroborating observable.** If the watermark followed the
///    estimate down, the already-answered commands would be un-committed — and the response count is
///    asserted to stay at the full workload, so a watermark that regressed would have to answer them
///    again (a duplicate `seq`, which the assertion catches) or the leader would have to hide it.
///  * **The count is asserted after 20 000 further cycles.** A per-cycle counter reads ~20 000 here;
///    only a distinct-backtrack guard reads 1.
///  * **A second, DIFFERENT exclusion follows.** Killing F2 as well drops the estimate again (to 0, the
///    fewer-than-k floor), and the watermark must STILL be 192. The count is bounded rather than pinned
///    for that step — whether an estimate of 0 is itself recorded as a second distinct backtrack is not
///    something the design fixes, and asserting a number it does not fix would be inventing a contract.
///    What IS asserted is the part the design fixes: still not per-cycle, and the watermark never moved.
#[test]
fn an_excluded_member_lowers_the_quorum_estimate_but_never_the_commit_watermark() {
    const COMMANDS: usize = 8;
    /// How far behind the second follower is held (frames) — so the two followers occupy DIFFERENT
    /// positions and excluding the leading one genuinely lowers the k-th largest.
    const LAGGARD_FRAMES: u64 = 4;

    let commands = workload(COMMANDS);
    let expected = expected_values(&commands);
    let frontier = COMMANDS as u64 * COMMAND_FRAME_BYTES;
    let laggard = LAGGARD_FRAMES * COMMAND_FRAME_BYTES;

    let (client_end, node_client) = loopback_pair();
    let (node_leading, leading_end) = loopback_pair();
    let (node_laggard, laggard_end) = loopback_pair();

    let mut client = ClientWire::attach(client_end);
    client.preload_session(NODE_TOKEN, &commands);
    client.start();

    let mut leader = LeaderNode::with_links(
        node_client,
        vec![FollowerLink::new(node_leading), FollowerLink::new(node_laggard)],
        Log::with_capacity(LOG_CAPACITY),
        ConstantToken::new(NODE_TOKEN.to_vec()),
        FixedClock,
    );
    let mut leading = ScriptedFollower::join(leading_end);
    let mut behind = ScriptedFollower::join(laggard_end);

    // ── Phase 1: the LEADING follower acks everything; the laggard stops at four frames. ──
    let mut committed = false;
    for _ in 0..MAX_DRIVE_ITERS {
        leader.service_cycle();
        leading.pump();
        leading.ack_received_boundary();
        behind.pump();
        if behind.received() >= laggard && behind.last_acked() < laggard {
            behind.ack(laggard);
        }
        client.drain();
        if client.responses.len() >= COMMANDS {
            committed = true;
            break;
        }
    }
    assert!(
        committed,
        "with the leader and the leading follower both at the frontier, a majority of 3 holds every \
         command and all {COMMANDS} responses must be emitted; {} arrived",
        client.responses.len()
    );
    assert_eq!(
        leader.commit_position(),
        frontier,
        "the commit watermark is the 2nd largest of {{append={frontier}, leading={frontier}, \
         laggard={laggard}}} = {frontier}"
    );
    assert_eq!(
        leader.quorum_backtracks(),
        0,
        "no member has been excluded yet, so no backtrack may have been observed"
    );

    // ── Phase 2: exclude the LEADING follower; the estimate falls to the laggard's position. ──
    leading.kill();
    let mut excluded = false;
    for _ in 0..MAX_DRIVE_ITERS {
        leader.service_cycle();
        behind.pump();
        client.drain();
        if leader.closed_follower_links() == 1 {
            excluded = true;
            break;
        }
    }
    assert!(
        excluded,
        "the leader must exclude the dead leading follower within the drive bound; it observed {} closed \
         link(s)",
        leader.closed_follower_links()
    );

    for _ in 0..SETTLE_ITERS {
        leader.service_cycle();
        behind.pump();
        client.drain();
    }

    assert_eq!(
        leader.commit_position(),
        frontier,
        "★ AC4. ★ Excluding the leading follower drops the quorum ESTIMATE to the laggard's {laggard}, \
         but the commit WATERMARK is monotone and must stay at {frontier}. A watermark that followed the \
         estimate down would UN-COMMIT commands the client has already been answered for — the one thing \
         a commit position may never do"
    );
    assert_eq!(
        leader.quorum_backtracks(),
        1,
        "★ AC4, the load-bearing half. ★ ONE distinct backtrack occurred, and it must be counted ONCE — \
         not once per duty cycle. This assertion follows {SETTLE_ITERS} further cycles in the backtracked \
         state, so a per-cycle counter reads about {SETTLE_ITERS} here and only a distinct-backtrack \
         guard (Aeron's `lastQuorumBacktrackCommitPosition`) reads 1"
    );
    assert_eq!(
        client.responses.len(),
        COMMANDS,
        "and no command is answered a second time: the watermark did not regress and re-advance"
    );
    assert_eq!(
        client.values(),
        expected,
        "the response sequence is unchanged by the exclusion — exactly once each, in order"
    );

    // ── Phase 3: exclude the laggard too; the estimate falls to the fewer-than-k floor of 0. ──
    behind.kill();
    let mut both_excluded = false;
    for _ in 0..MAX_DRIVE_ITERS {
        leader.service_cycle();
        client.drain();
        if leader.closed_follower_links() == 2 {
            both_excluded = true;
            break;
        }
    }
    assert!(
        both_excluded,
        "the leader must exclude both dead followers within the drive bound; it observed {} closed \
         link(s)",
        leader.closed_follower_links()
    );
    for _ in 0..SETTLE_ITERS {
        leader.service_cycle();
        client.drain();
    }

    assert_eq!(
        leader.commit_position(),
        frontier,
        "★ AC4. ★ With fewer than k positions the estimate is 0 — and 0 is exactly the value that cannot \
         lower a monotone watermark. The commit position must STILL be {frontier}"
    );
    let backtracks = leader.quorum_backtracks();
    assert!(
        (1..=2).contains(&backtracks),
        "after two distinct exclusions the backtrack observation must be 1 or 2 — one per DISTINCT \
         backtrack, never one per duty cycle (it read {backtracks} after {} cycles in the backtracked \
         state). Whether an estimate of 0 is itself recorded as a second distinct backtrack is not fixed \
         by the design, so it is bounded here rather than pinned",
        2 * SETTLE_ITERS
    );
    assert_eq!(
        client.responses.len(),
        COMMANDS,
        "and still no command is answered twice"
    );
}

/// PROVES (**AC9**, the quiesce identity): after a clean drain, `commit == append` and every offered
/// command has been appended, applied and responded EXACTLY ONCE, in order.
///
/// ANTI-FAKE: the three quantities are read from three independent places — the leader's own append
/// cursor, the leader's commit watermark, and the client's wire responses checked against a reference
/// `State`. Equality of all three is what "conservation" means operationally, and the response VALUES
/// are order-sensitive so a duplicate apply or a reorder changes them even when the COUNTS still line
/// up. The backtrack observation is asserted to be zero: a run in which nothing was ever excluded must
/// not have recorded a regression, or the counter is measuring something other than a backtrack.
#[test]
fn at_quiesce_commit_equals_append_and_every_command_is_responded_exactly_once() {
    const COMMANDS: usize = 64;
    let commands = workload(COMMANDS);
    let expected = expected_values(&commands);
    let frontier = COMMANDS as u64 * COMMAND_FRAME_BYTES;

    let (client_end, node_client) = loopback_pair();
    let (node_follower, follower_end) = loopback_pair();

    let mut client = ClientWire::attach(client_end);
    client.preload_session(NODE_TOKEN, &commands);
    client.start();

    let mut leader = LeaderNode::new(
        node_client,
        node_follower,
        Log::with_capacity(LOG_CAPACITY),
        ConstantToken::new(NODE_TOKEN.to_vec()),
        FixedClock,
    );
    let mut follower = ScriptedFollower::join(follower_end);

    let mut drained = false;
    for _ in 0..MAX_DRIVE_ITERS {
        leader.service_cycle();
        follower.pump();
        follower.ack_received_boundary();
        client.drain();
        if client.responses.len() >= COMMANDS {
            drained = true;
            break;
        }
    }
    assert!(
        drained,
        "the workload must drain within the bound: {} of {COMMANDS} responses",
        client.responses.len()
    );

    assert_eq!(
        leader.append_position(),
        frontier,
        "★ AC9. ★ Every offered command is appended exactly once"
    );
    assert_eq!(
        leader.commit_position(),
        frontier,
        "★ AC9. ★ At quiesce the commit watermark equals the append frontier — nothing is left \
         appended-but-uncommitted once the majority has caught up"
    );
    assert_eq!(
        client.values(),
        expected,
        "★ AC9. ★ Applied exactly once, in order — the order-sensitive post-apply register trajectory"
    );
    assert_eq!(
        client.seqs(),
        (1..=COMMANDS as u64).collect::<Vec<_>>(),
        "★ AC9. ★ Responded exactly once each, in seq order"
    );
    assert_eq!(
        leader.quorum_backtracks(),
        0,
        "nothing was ever excluded in this run, so no backtrack may have been observed — a counter that \
         ticks here is measuring something other than a quorum regression"
    );
}
