//! L5.1 **AC3 — THE LEADER'S PER-LINK PROGRESS TIMEOUT, AND WHAT IT MUST NOT DO** (SPEC §10 L5.1-AC3;
//! `deploy/l5/L5.1-LAYER-DESIGN.md` §4).
//!
//! ★ THIS FILE COMPILES AGAINST THE SHIPPED TREE — IT NAMES NO NEW SYMBOL — SO ITS FAILURES ARE ASSERTION
//! FAILURES WITH A READABLE MESSAGE, NOT `error[E0433]: failed to resolve`. ★ That distinction is the whole
//! value of the file: a compile error proves nothing about behaviour, whereas
//!
//! ```text
//! ★ THE PROGRESS TIMEOUT (AC3). ★ ... the leader observed 0 quorum backtracks after 300 s of logical
//! silence, so the wedged link is still in the bag
//! ```
//!
//! is an EXISTENCE PROOF that the timeout is real and not a re-description of what L5.0 already did (L5.0
//! excludes a link only on EOF / a malformed frame / a refused JOIN — a link that is merely SILENT stays in
//! the quorum bag forever).
//!
//! # ★ THE TWO ARMS ARE CO-EQUAL, AND THE SECOND ONE IS THE DANGEROUS DIRECTION ★
//!
//! Heartbeat acks exist precisely BECAUSE a container routinely makes a peer unresponsive-but-alive — a
//! rolling restart, a reschedule, a drain, a MEASURED 50–89 ms CFS-quota window, a 167–224 ms gVisor spin
//! tail. So a suite that proves only *"exclusion works"* has proven the half that cannot hurt anyone:
//!
//! > **A live-but-throttled member MUST STAY in the quorum bag at its stale position. Only a member whose
//! > FRAMES have stopped is a candidate for exclusion.** Excluding a merely-throttled member at n >= 3 is a
//! > self-inflicted majority loss.
//!
//! # ★ WHY `quorum_backtracks()` IS THE EXCLUSION OBSERVABLE — THE RATIO, WRITTEN OUT (rule 1) ★
//!
//! It is tempting to assert on `commit_position()` and wrong: **exclusion can never move the watermark.**
//! A wedged member contributes a FROZEN position, adding a frozen element to the bag can only push the
//! k-th largest UP, and the watermark is a monotone running MAX — so the estimate a wedged member
//! contributed was already absorbed before any timeout could elapse, and removing it lowers only the
//! ESTIMATE. Asserting on commit would therefore pass identically with and without the feature. What the
//! leader DOES publish is the lowered estimate itself, once per distinct backtrack.
//!
//! At the configured n=2 these rigs run (`k = quorum_threshold(2) = (2 >> 1) + 1 = 2`):
//!
//! | link state | `positions` | estimate = 2nd largest | vs `commit = 240` |
//! |---|---|---|---|
//! | IN the bag | `{480, 240}` | **240** | equal ⇒ no backtrack, ever |
//! | OUT of the bag | `{480}` | fewer than `k` ⇒ **0** | below ⇒ **one distinct backtrack** |
//!
//! and the converse holds too, which is what makes it a biconditional rather than a hopeful correlation:
//! the follower's position is FROZEN at 240 and `ack_poll` refuses a rewind, the leader's own append
//! cursor only rises, and the link is never closed (no EOF, nothing malformed, no refused JOIN), so **no
//! other mechanism in the shipped tree can lower the estimate below the watermark.** `quorum_backtracks()
//! >= 1` therefore means the link left the bag, and `== 0` means it did not.
//!
//! It is also mechanism-AGNOSTIC, deliberately: an implementation that excludes by CLOSING the link, one
//! that keeps a separate liveness flag, and one that contributes `0` for a stale link all produce the same
//! observation — so this file constrains the AC and not the design. (`closed_follower_links()` is asserted
//! only in the NEGATIVE arms, where "not closed" is required under every mechanism.)
//!
//! # RED STATUS at HEAD, per test
//!
//! | test | HEAD |
//! |---|---|
//! | `a_link_whose_frames_stopped_leaves_the_quorum_bag_once_the_progress_timeout_elapses` | **RED** — no timeout exists; `quorum_backtracks()` stays 0 |
//! | `a_link_heartbeating_at_a_stale_position_stays_in_the_quorum_bag` | GREEN — the co-equal NEGATIVE; it must still be green after |
//! | `a_throttled_member_that_resumes_still_commits_the_backlog_its_client_is_waiting_on` | GREEN — the client-visible form of the same negative |
//! | `at_three_members_a_throttled_survivor_and_a_dead_peer_still_recover_a_majority` | GREEN — the same negative at the membership where it is a MAJORITY loss |
//! | `at_three_members_the_progress_timeout_is_per_link_not_per_cluster` | **RED** — no timeout exists, so the silent peer never leaves the bag |
//! | `the_l51_liveness_guards_are_registered_as_must_survive_guards` | **RED** — the registry rows do not exist yet |
//!
//! ★ The MEASURED mutation matrix for the whole L5.1 suite — which mutation reds which test, including the
//! arms that stay GREEN and why that is correct — lives in ONE place: the header of
//! `l51_arrival_observation.rs`. It is deliberately not restated here so the two cannot drift.

mod l51_support;

use l51_support::base::{COMMAND_FRAME_BYTES, MAX_DRIVE_ITERS, SETTLE_ITERS, expected_values, workload};
use l51_support::{HEARTBEAT_STEP, LiveLeaderRig, SILENCE_STEPS};

/// The workload every arm here submits: 20 commands = 480 bytes of log.
const COMMANDS: usize = 20;
/// The frame count the follower acks BEFORE it stalls — half the workload, so the client's response count
/// is a sharp mid-workload observable rather than "all" or "none".
const ACKED_FRAMES: usize = 10;

/// Bring a two-member cluster to the shared pre-state every arm starts from: the whole workload appended,
/// the follower JOINed and streaming, exactly [`ACKED_FRAMES`] commands acked and answered, and no
/// backtrack observed yet. Returns the rig and the independently computed expected response values.
///
/// The differential controls live HERE so every arm inherits them: a rig that reached this state cannot be
/// a leader that never worked, a link that never joined, or a client that was never served.
fn stalled_at_half_the_workload() -> (LiveLeaderRig, Vec<u64>) {
    let commands = workload(COMMANDS);
    let expected = expected_values(&commands);
    let mut rig = LiveLeaderRig::two_member(&commands);

    let frontier = ACKED_FRAMES as u64 * COMMAND_FRAME_BYTES;
    let streamed = rig.drive_until(MAX_DRIVE_ITERS, |rig| {
        rig.followers[0].received() >= COMMANDS as u64 * COMMAND_FRAME_BYTES
    });
    assert!(
        streamed,
        "the leader must stream the whole workload to its follower before any arm runs — otherwise the \
         withheld ack below is a link that never came up rather than a peer that stalled"
    );
    rig.followers[0].ack(frontier);
    let served = rig.drive_until(MAX_DRIVE_ITERS, |rig| rig.client.responses.len() >= ACKED_FRAMES);
    assert!(
        served,
        "acking {frontier} must commit and answer exactly the first {ACKED_FRAMES} commands; the client \
         received {} — a rig that never served its client cannot measure a liveness decision",
        rig.client.responses.len()
    );

    assert_eq!(
        rig.leader.append_position(),
        COMMANDS as u64 * COMMAND_FRAME_BYTES,
        "every submitted command must have reached the LOG (the L5 gate binds APPLY, not ingress)"
    );
    assert_eq!(
        rig.leader.commit_position(),
        frontier,
        "the majority-commit watermark must stand at the acked frontier before the arm begins"
    );
    assert_eq!(
        rig.leader.quorum_backtracks(),
        0,
        "no backtrack may have been observed yet — the arms below read this counter as the exclusion \
         observable, so a non-zero pre-state would make every verdict unattributable"
    );
    assert_eq!(
        rig.leader.closed_follower_links(),
        0,
        "and the link must be OPEN: an EOF/malformed close would exclude it for a reason that has nothing \
         to do with a progress timeout"
    );
    (rig, expected)
}

/// PROVES (**AC3**, the positive arm — ★ THE MANDATORY NEGATIVE OF THE WHOLE SLICE: remove the new
/// component and the observable output changes ★): a follower link whose CONTROL FRAMES have stopped, on a
/// socket that is still open and still being drained, is EXCLUDED from the quorum set once the progress
/// timeout elapses.
///
/// ANTI-FAKE, in four parts:
///
///  * **It is RED against the shipped tree.** L5.0 excludes a link only on EOF, a malformed frame, or a
///    refused JOIN; a link that is merely SILENT stays in the bag forever, so `quorum_backtracks()` stays
///    `0` and this test reports it. Delete the timeout after implementing it and the same red returns.
///  * **The peer is provably NOT dead at the socket.** It keeps DRAINING the leader's log stream every
///    cycle, so there is no EOF, no write error, and no `Ok(0)` anywhere — the ONLY thing that stopped is
///    the arrival of control frames, which is precisely the fact AC1 has to make observable and
///    `ack_poll`'s work count no longer can.
///  * **`quorum_backtracks()` is a biconditional here, not a correlation** — the derivation is in this
///    file's header, and it is why the assertion is on the estimate's collapse rather than on
///    `commit_position()` (which exclusion can never move) or on `closed_follower_links()` (which would
///    pin one implementation of exclusion).
///  * **D17 is asserted alongside it.** A wedged FOLLOWER must never break the CLIENT: the session stays
///    open and the log keeps every accepted command. An implementation that reclaimed the link by tearing
///    down the node would pass the first assertion and fail these.
#[test]
fn a_link_whose_frames_stopped_leaves_the_quorum_bag_once_the_progress_timeout_elapses() {
    let (mut rig, _expected) = stalled_at_half_the_workload();
    let logical_span = HEARTBEAT_STEP * SILENCE_STEPS as u32;

    // The peer stops sending control frames. It keeps DRAINING the log stream every cycle (that is what
    // `LiveLeaderRig::cycle` does), so the socket stays healthy in both directions and the ONLY variable
    // is the arrival of frames.
    rig.run_silence_schedule(false);

    assert!(
        rig.leader.quorum_backtracks() >= 1,
        "★ THE PROGRESS TIMEOUT (AC3). ★ The follower sent NO control frame for {logical_span:?} of \
         logical time across {} duty cycles — while its socket stayed open and it drained every byte the \
         leader streamed — and the leader observed {} quorum backtracks, so the wedged link is STILL in \
         the quorum bag. At the configured n=2 the estimate over `{{append 480, frozen 240}}` is 240 = \
         commit, so an excluded link is the ONLY thing that can lower the estimate below the watermark \
         (see this file's header for the derivation). A frozen in-memory ack dies with its process: a \
         member that has stopped sending frames must stop counting toward NEW commits",
        SILENCE_STEPS * l51_support::CYCLES_PER_STEP,
        rig.leader.quorum_backtracks()
    );

    // ── D17: it BENDS, it does not break. ──
    assert!(
        !rig.leader.is_closed(),
        "excluding a wedged FOLLOWER must never close the CLIENT connection (D17) — the leader keeps \
         consuming and appending its client's commands with or without a majority"
    );
    assert_eq!(
        rig.leader.append_position(),
        COMMANDS as u64 * COMMAND_FRAME_BYTES,
        "and no ACCEPTED command may be lost when a member is excluded: the log still holds all \
         {COMMANDS}"
    );
    assert_eq!(
        rig.client.responses.len(),
        ACKED_FRAMES,
        "the client must still hold exactly the {ACKED_FRAMES} responses a majority covered, and not one \
         more — exclusion lowers the ESTIMATE and must never raise the WATERMARK (a raised watermark here \
         would mean the leader answered for commands no majority holds)"
    );
}

/// PROVES (**AC3**, ★ THE CO-EQUAL NEGATIVE ARM — THE DANGEROUS DIRECTION ★): a link that is HEARTBEATING
/// at a STALE position — alive, sending, advancing nothing — STAYS in the quorum bag, however long it
/// stalls.
///
/// ANTI-FAKE: this is a ONE-VARIABLE DIFFERENTIAL against its sibling above. Same cluster, same workload,
/// same total logical span, same duty-cycle count, same open and drained socket; the ONLY difference is
/// that `run_silence_schedule(true)` re-sends the follower's latest boundary once per step. Since L5.0's
/// security fix that frame reports work `0` — identical to sending nothing — so an implementation that
/// keys the timeout on `ack_poll`'s work count, on `follower_durable` advancing, or on commit moving
/// passes the positive arm and REDs here, which is exactly the failure mode the rung exists to prevent.
///
/// The heartbeat step is DERIVED, not chosen: 100 ms is below the MEASURED 213–215 ms TCP retransmit
/// floor, and SPEC §10 binds every admissible `T` to be strictly above that floor — so a peer heartbeating
/// on this step can never be legitimately "too slow" for any timeout this slice may ratify. That is what
/// keeps this arm from silently degenerating into a test of whichever number the implementer picked.
///
/// Excluding a merely-throttled member is not a cosmetic error: at n >= 3 it is a SELF-INFLICTED MAJORITY
/// LOSS, the restart-storm shape of the L10 obligation arriving one rung early.
#[test]
fn a_link_heartbeating_at_a_stale_position_stays_in_the_quorum_bag() {
    let (mut rig, _expected) = stalled_at_half_the_workload();
    let logical_span = HEARTBEAT_STEP * SILENCE_STEPS as u32;

    rig.run_silence_schedule(true);

    assert_eq!(
        rig.leader.quorum_backtracks(),
        0,
        "★ A THROTTLED MEMBER IS NOT A DEAD ONE (AC3, the negative arm). ★ The follower re-sent its latest \
         boundary every {HEARTBEAT_STEP:?} of logical time for {logical_span:?} — it was ALIVE and SENDING \
         the whole time — and the leader still dropped it out of the quorum bag ({} backtracks). Since \
         L5.0 a heartbeat ack reports work 0, identical to silence, so a timeout keyed on the WORK COUNT \
         (or on the frontier advancing, or on commit moving) evicts exactly the members a container \
         routinely makes unresponsive-but-alive: a rolling restart, a reschedule, a drain, a measured \
         50–89 ms CFS window, a 167–224 ms gVisor spin tail. At n >= 3 that is a self-inflicted majority \
         loss. The timeout must key on the ARRIVAL of frames (AC1)",
        rig.leader.quorum_backtracks()
    );
    assert_eq!(
        rig.leader.closed_follower_links(),
        0,
        "and a heartbeating link must not be CLOSED either — every frame it sent was well-formed and \
         in-contract (a repeat ack is accepted by design: the monotonicity clause is `<`, not `<=`)"
    );
    assert_eq!(
        rig.leader.commit_position(),
        ACKED_FRAMES as u64 * COMMAND_FRAME_BYTES,
        "a heartbeat advances NOTHING, so the watermark must stand exactly where the last real ack left it \
         — a leader that let heartbeats move commit would answer its client for commands no majority holds"
    );
    assert_eq!(
        rig.client.responses.len(),
        ACKED_FRAMES,
        "and the client's response count is unchanged for the same reason"
    );
    assert!(
        !rig.leader.is_closed(),
        "the client session must survive a long stall (D17), which is what makes the resume arm reachable"
    );
}

/// PROVES (**AC3**, the negative arm's CLIENT-VISIBLE form — the one that says what the retention is FOR):
/// a member that stalled, heartbeated through the whole stall, and then RESUMED still completes the
/// majority, and the client gets every response it was waiting on.
///
/// ANTI-FAKE: retention is only worth anything if the retained member can still DO something, and the
/// wire observable is the decisive one — the `SESSION_RESPONSE` frames the client receives, checked
/// against an INDEPENDENT reference `State` applying the same order-sensitive workload, so an
/// out-of-order, duplicated or dropped apply cannot produce them. An implementation that excluded the
/// heartbeating member (and, like every exclusion in the shipped tree, excluded it PERMANENTLY) passes
/// `a_link_heartbeating_at_a_stale_position_stays_in_the_quorum_bag`'s counter check only by luck and
/// fails HERE, because the resumed ack no longer commits anything: the client would sit on
/// {ACKED_FRAMES} responses forever with a live peer acking a frontier that covers all {COMMANDS}.
///
/// It is also the arm that makes the whole rung falsifiable from the client's side: at HEAD it is GREEN
/// (nothing is ever excluded), and it must be green after — so it is the standing proof that the new
/// timeout did not buy detection by breaking recovery.
#[test]
fn a_throttled_member_that_resumes_still_commits_the_backlog_its_client_is_waiting_on() {
    let (mut rig, expected) = stalled_at_half_the_workload();
    let logical_span = HEARTBEAT_STEP * SILENCE_STEPS as u32;

    rig.run_silence_schedule(true);

    // The throttle lifts: the member acks the whole streamed log, exactly as a peer resuming after a CFS
    // stall or a reschedule does.
    let whole = COMMANDS as u64 * COMMAND_FRAME_BYTES;
    rig.followers[0].ack(whole);
    let drained = rig.drive_until(MAX_DRIVE_ITERS, |rig| rig.client.responses.len() >= COMMANDS);
    assert!(
        drained,
        "★ RETENTION MUST BUY RECOVERY. ★ A member that heartbeated through a {logical_span:?} stall and \
         then acked the whole log at {whole} must complete the majority — the client received {} of \
         {COMMANDS} responses. If it was excluded for stalling, its resumed ack commits nothing (every \
         exclusion in this tree is permanent), and the cluster has answered a throttle with a permanent \
         loss of quorum",
        rig.client.responses.len()
    );
    assert_eq!(
        rig.client.values(),
        expected,
        "and every response, in order, exactly once — the order-sensitive register trajectory of the whole \
         workload, computed by an independent reference `State`"
    );
    assert_eq!(
        rig.client.seqs(),
        (1..=COMMANDS as u64).collect::<Vec<_>>(),
        "each correlated with its own client `seq` (the FIFO pairing is untouched by L5.1)"
    );
    assert_eq!(
        rig.leader.commit_position(),
        whole,
        "the watermark reaches the resumed member's frontier"
    );

    // And it STAYS correct: no duplicate release once the backlog has drained.
    rig.settle(SETTLE_ITERS);
    assert_eq!(
        rig.client.responses.len(),
        COMMANDS,
        "exactly {COMMANDS} responses, and not one more, across a further {SETTLE_ITERS} duty cycles"
    );
}

/// PROVES (**AC3**, ★ THE NEGATIVE ARM AT THE MEMBERSHIP WHERE IT IS A MAJORITY LOSS ★): at a configured
/// n=3 with one member already DEAD, a second member that is merely THROTTLED — heartbeating at a stale
/// position — must stay in the quorum bag, so that when it resumes the cluster still has a majority and
/// the client is served.
///
/// ANTI-FAKE: the arms above run at n=2, where the whole membership is one link and the failure reads as
/// *"the cluster stopped"*. This is the configuration SPEC §10 actually names — *"excluding a
/// merely-throttled member at n >= 3 is a self-inflicted majority loss"* — and it is client-visible by
/// ARITHMETIC rather than by analogy:
///
/// | membership | `positions` | `k = quorum_threshold(3) = 2` | client |
/// |---|---|---|---|
/// | leader + dead peer excluded + throttled peer RETAINED, then resumed | `{480, 480}` | 2nd largest = **480** | all {COMMANDS} responses |
/// | leader + dead peer excluded + throttled peer WRONGLY excluded | `{480}` | fewer than `k` ⇒ **0** | stuck at {ACKED_FRAMES}, forever |
///
/// So a detector that reads a heartbeat's work count of `0` as death takes a cluster that lost ONE member
/// to a real failure and loses its majority to its own timeout — and, because every exclusion in this tree
/// is permanent, it never gets it back. The dead peer is killed BEFORE the stall and its exclusion is
/// CONFIRMED through `closed_follower_links()`, so the surviving member is provably the last one standing
/// while it heartbeats.
#[test]
fn at_three_members_a_throttled_survivor_and_a_dead_peer_still_recover_a_majority() {
    let commands = workload(COMMANDS);
    let expected = expected_values(&commands);
    let mut rig = LiveLeaderRig::three_member(&commands);
    let whole = COMMANDS as u64 * COMMAND_FRAME_BYTES;
    let frontier = ACKED_FRAMES as u64 * COMMAND_FRAME_BYTES;

    let streamed = rig.drive_until(MAX_DRIVE_ITERS, |rig| {
        rig.followers.iter().all(|follower| follower.received() >= whole)
    });
    assert!(streamed, "the leader must stream the whole workload to BOTH followers");
    rig.followers[0].ack(frontier);
    rig.followers[1].ack(frontier);
    let served = rig.drive_until(MAX_DRIVE_ITERS, |rig| rig.client.responses.len() >= ACKED_FRAMES);
    assert!(
        served,
        "a three-member cluster with both followers acking {frontier} must serve {ACKED_FRAMES} responses; \
         the client received {}",
        rig.client.responses.len()
    );

    // ── One member dies for real. The cluster is now leader + ONE surviving follower, exactly `k`. ──
    rig.followers.remove(1).kill();
    let observed = rig.drive_until(MAX_DRIVE_ITERS, |rig| rig.leader.closed_follower_links() == 1);
    assert!(
        observed,
        "the killed peer's EOF must be OBSERVED before the stall begins — otherwise the surviving member is \
         not provably the last one standing and the majority-loss arithmetic below does not apply"
    );

    // ── The SURVIVOR is throttled: alive, sending, advancing nothing, for 300 s of logical time. ──
    rig.run_silence_schedule(true);
    assert_eq!(
        rig.leader.closed_follower_links(),
        1,
        "only the DEAD peer may be closed — the throttled survivor's frames are all well-formed"
    );

    // ── The throttle lifts. With the survivor retained, leader + survivor is still a majority of 3. ──
    rig.followers[0].ack(whole);
    let recovered = rig.drive_until(MAX_DRIVE_ITERS, |rig| rig.client.responses.len() >= COMMANDS);
    assert!(
        recovered,
        "★ A SELF-INFLICTED MAJORITY LOSS (AC3 at n=3). ★ One member died and the OTHER merely stalled \
         while heartbeating; when it resumed and acked {whole}, leader + survivor is 2 of 3 = `k`, so the \
         whole backlog must commit. The client received {} of {COMMANDS}. A detector that read the \
         survivor's heartbeat (work count 0 since L5.0) as death excluded it too, leaving 1 < k positions, \
         an estimate of 0, and a watermark that can never rise again — the cluster answering a container \
         throttle with a permanent loss of quorum it inflicted on itself",
        rig.client.responses.len()
    );
    assert_eq!(
        rig.client.values(),
        expected,
        "and every response, in order, exactly once — the order-sensitive register trajectory from an \
         independent reference `State`"
    );
}

/// PROVES (**AC3**, that the timeout is PER LINK and not per cluster): with one peer silent and another
/// heartbeating on the same leader, the silent one leaves the quorum bag and the heartbeating one stays.
///
/// ANTI-FAKE — ★ WRITE THE RATIO (rule 1), because a single-link rig CANNOT see this. ★ Every other arm in
/// this file runs with exactly one candidate for exclusion, so an implementation holding ONE cluster-wide
/// deadline — refreshed whenever ANY peer sends — passes all of them: with one link, "any link" and "this
/// link" are the same quantity. Two links with DIFFERENT frontiers separate them, and the two assertions
/// below are what make the separation a biconditional rather than a hopeful correlation:
///
/// | fact needed | assertion | why it follows |
/// |---|---|---|
/// | the SILENT peer left | `quorum_backtracks() >= 1` | positions start `{480, 120, 240}`, `k=2` ⇒ estimate 240 = commit; dropping the silent peer at 240 leaves `{480, 120}` ⇒ 120 < 240 ⇒ one distinct backtrack. Nothing else can lower it: the leader's append only rises, `ack_poll` refuses a rewind, and no link is EOF-closed |
/// | the HEARTBEATING peer stayed | the client receives all {COMMANDS} after it acks the whole log | with it retained, `{480, 480}` ⇒ 2nd largest 480 ⇒ commit 480. If it had ALSO been excluded, `{480}` is fewer than `k` ⇒ estimate 0 ⇒ the watermark never rises and the client sits at {ACKED_FRAMES} forever |
///
/// The backtrack alone is deliberately NOT claimed to identify WHICH peer left (excluding both produces one
/// too) — the second assertion is what pins it, and a transient exclusion of the heartbeating peer is
/// forbidden separately by `a_link_heartbeating_at_a_stale_position_stays_in_the_quorum_bag`, which
/// requires ZERO backtracks under continuous heartbeats at n=2.
///
/// `closed_follower_links()` is deliberately NOT asserted: whether exclusion is implemented by closing the
/// link or by a separate liveness flag is the implementer's choice, and this file constrains the AC, not
/// the design.
#[test]
fn at_three_members_the_progress_timeout_is_per_link_not_per_cluster() {
    /// The heartbeating peer's frontier — deliberately BEHIND the silent peer's, so that dropping the
    /// SILENT one lowers the k-th largest and is therefore observable at all.
    const HEARTBEATING_FRAMES: usize = 5;

    let commands = workload(COMMANDS);
    let expected = expected_values(&commands);
    let mut rig = LiveLeaderRig::three_member(&commands);
    let whole = COMMANDS as u64 * COMMAND_FRAME_BYTES;

    let streamed = rig.drive_until(MAX_DRIVE_ITERS, |rig| {
        rig.followers.iter().all(|follower| follower.received() >= whole)
    });
    assert!(streamed, "the leader must stream the whole workload to BOTH followers");
    rig.followers[0].ack(HEARTBEATING_FRAMES as u64 * COMMAND_FRAME_BYTES);
    rig.followers[1].ack(ACKED_FRAMES as u64 * COMMAND_FRAME_BYTES);
    let served = rig.drive_until(MAX_DRIVE_ITERS, |rig| rig.client.responses.len() >= ACKED_FRAMES);
    assert!(
        served,
        "the k-th largest of {{480, 120, 240}} is 240, so exactly {ACKED_FRAMES} responses must be \
         released; the client received {}",
        rig.client.responses.len()
    );
    assert_eq!(
        rig.leader.quorum_backtracks(),
        0,
        "no backtrack may have been observed before the stall"
    );

    // ── Follower 0 HEARTBEATS at its stale frontier; follower 1 goes silent on an open, drained socket. ──
    rig.run_silence_schedule(true);

    assert!(
        rig.leader.quorum_backtracks() >= 1,
        "★ THE TIMEOUT MUST BE PER LINK. ★ One peer went silent for 300 s of logical time while ANOTHER \
         heartbeated on the same leader, and the leader observed {} quorum backtracks — the silent peer is \
         still in the bag. A single cluster-wide deadline refreshed by ANY peer's traffic passes every \
         single-link arm in this file and fails here, and it means one chatty member can keep every dead \
         member counted toward the majority indefinitely",
        rig.leader.quorum_backtracks()
    );

    // ── The heartbeating peer resumes: leader + it is 2 of 3 = k, so the backlog must commit. ──
    rig.followers[0].ack(whole);
    let recovered = rig.drive_until(MAX_DRIVE_ITERS, |rig| rig.client.responses.len() >= COMMANDS);
    assert!(
        recovered,
        "and the HEARTBEATING peer must have been kept: when it acked {whole}, leader + it is a majority of \
         3, so every command must commit. The client received {} of {COMMANDS}. This is the other half of \
         the biconditional — without it, the backtrack above would be satisfied by a detector that dropped \
         BOTH peers, which is the self-inflicted majority loss rather than the per-link discrimination",
        rig.client.responses.len()
    );
    assert_eq!(
        rig.client.values(),
        expected,
        "and every response, in order, exactly once — the order-sensitive register trajectory from an \
         independent reference `State`"
    );
}

/// PROVES (CLAUDE.md rule 1b — mechanism deletion requires a hazard proof): the L5.1 liveness guards are
/// registered as must-survive guards, so deleting one shows up as a DELETED REGISTRY ROW — a diff a
/// reviewer sees, with the hazard it protected written next to it.
///
/// ANTI-FAKE: without the registry a guard can be deleted in one commit and its justification in another,
/// and nothing goes red. These ELEVEN are the ONLY executable mechanisms binding the L5.1 liveness contract:
/// the arrival observation, both co-equal arms of the progress timeout, the client-visible recovery, both
/// n=3 arms (the majority-loss shape and the per-link discrimination), the re-anchor rule, **both** reused
/// baselines' structural protections — the LEADER's client path and the FOLLOWER's receive path, which are
/// two different curves and two different clocks — the AC6 preservation oracle, and the COMPOSED arm,
/// which the process seat measured to be the SOLE cover for the v1.17 re-anchor rule.
///
/// ★ THE NINTH ROW BINDS THE GUARD, NOT ITS DATA, AND THAT DISTINCTION IS WHY IT IS HERE. ★
/// `every_committed_baseline_is_byte_untouched_and_none_was_added_by_the_l51_liveness_slice` is the only
/// guard on the COMPLETENESS strengthening (an offline slice must not gain a baseline), so deleting it is a
/// silent capability loss — exactly rule 1b. At L5.2, a PAID recording slice, its completeness arm will
/// LEGITIMATELY red; the correct response is to update its expected set, **never** to remove the row. A
/// registry row makes that a visible diff instead of a quiet deletion, which is the whole mechanism.
///
/// *(The registry rows land when the implementation compiles, not before: `guard_registry.rs` greps SOURCE
/// text, so registering a guard whose file is compile-RED would satisfy "the guard still exists" for a test
/// that cannot run — a manufactured green. This test is therefore RED until then, by construction.)*
#[test]
fn the_l51_liveness_guards_are_registered_as_must_survive_guards() {
    let registry = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../deploy/l3c/guard-registry.json");
    let text = std::fs::read_to_string(&registry)
        .unwrap_or_else(|error| panic!("the guard registry {} must be readable: {error}", registry.display()));
    for name in [
        "a_stale_heartbeat_and_a_silent_cycle_are_distinguishable_though_both_report_zero_work",
        "a_link_whose_frames_stopped_leaves_the_quorum_bag_once_the_progress_timeout_elapses",
        "a_link_heartbeating_at_a_stale_position_stays_in_the_quorum_bag",
        "a_throttled_member_that_resumes_still_commits_the_backlog_its_client_is_waiting_on",
        "at_three_members_a_throttled_survivor_and_a_dead_peer_still_recover_a_majority",
        "at_three_members_the_progress_timeout_is_per_link_not_per_cluster",
        "a_leader_recovering_from_its_own_freeze_does_not_evict_a_follower_that_kept_sending",
        "the_per_link_progress_timeout_adds_no_clock_read_to_the_client_command_path",
        // The FOLLOWER-side half of the same structural protection (drift seat L51-W3). It guards the
        // `repl-ack-rt` curve, which is where the follower's BRAND-NEW clock actually sits — measured at
        // the instruction level, `conclave-follower` went from 0 to 1 `bl now_nanos`. Registering only the
        // leader-side arm left the reused baseline whose regime CHANGED the unguarded one.
        "the_followers_new_clock_costs_its_receive_path_no_per_frame_clock_read",
        // The ELEVENTH (process seat): MEASURED to be the SOLE cover for the re-anchor rule — 1 of 159
        // reds under the no-re-anchor mutant — while the registry had attached that hazard to a test that
        // provably SURVIVES it. A guard registered against the wrong hazard is worse than an unregistered
        // one: it reports coverage that does not exist.
        "a_real_follower_heartbeating_into_a_real_leader_keeps_an_idle_clusters_link_alive",
        // Operator-ratified as the ninth: the AC6 preservation oracle. It lives in `bench/tests/`, which
        // `guard_registry.rs` walks, and it is the only guard on the completeness strengthening.
        "every_committed_baseline_is_byte_untouched_and_none_was_added_by_the_l51_liveness_slice",
    ] {
        assert!(
            text.contains(name),
            "the L5.1 liveness guard `{name}` must be registered as a must-survive guard in {}, with a \
             hazard statement naming what it guards (rule 1b). The negative arms in particular are the \
             ONLY thing standing between this rung and a detector that evicts every throttled member it \
             was built to keep",
            registry.display()
        );
    }
}
