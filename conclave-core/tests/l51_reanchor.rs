//! L5.1 **AC4 — THE v1.17 RE-ANCHOR RULE, NOW BINDING ON THE PEER DEADLINES** (SPEC §10 L5.1-AC4;
//! `deploy/l5/L5.1-LAYER-DESIGN.md` §1; the L3.1b fix this generalizes:
//! `conclave-core/tests/session_liveness_freeze_recovery.rs`).
//!
//! ★ THIS FILE COMPILES AGAINST THE SHIPPED TREE — IT NAMES NO NEW SYMBOL. ★ Two of its three tests are
//! GREEN at HEAD by construction (nothing is excluded at HEAD, and the leader reads no clock for a link) and
//! must STILL be green after the slice; the third is behaviour-RED. That mix is deliberate: AC4 is a
//! constraint on HOW the timeout may fire, so most of its force is anti-regression, and its RED arm exists
//! so *"never exclude anything"* cannot satisfy the file.
//!
//! # The invariant, restated for a PEER deadline
//!
//! L3.1b/v1.17 established it for the CLIENT's session, and the generalization is exact:
//!
//! > **A detector's timeout measures the SUBJECT's silence, never the DETECTOR's own unavailability.**
//! > If any frame from a peer was OBSERVED in the window since the previous clock sample, the sample that
//! > CLOSES that window re-anchors that peer's deadline to its fresh reading.
//!
//! Without it, a leader that was itself off-CPU — a SIGSTOP, a KVM pause / live migration, the k8s freezer
//! cgroup used for pod checkpoint-restore, extreme vCPU steal, heavy swap — comes back holding a STALE
//! cached clock, installs a reading that leapt by the whole frozen span, compares it against per-link
//! anchors stamped BEFORE the freeze, and **declares every live peer dead in one cycle.** At n >= 3 that is
//! not a slow recovery, it is a self-inflicted total loss of quorum, caused by the detector rather than
//! observed by it.
//!
//! # How the freeze is modelled — deterministically, with no thread, no gate and no sleep
//!
//! These rigs drive the leader ONE duty cycle at a time, so *"the leader is off-CPU"* is modelled by simply
//! NOT CALLING `service_cycle`. While it is not being driven the leader polls no socket, so a peer's frames
//! pile up in the TCP receive buffer exactly as during a real freeze; the injected [`ManualClock`] is then
//! advanced across the frozen span, so the leader resumes carrying a stale cached reading, exactly as a
//! process resumed by `SIGCONT` does. Nothing here depends on wall-clock timing.
//!
//! ★ THE POSITIVE CONTROL IS PART OF THE PROBE (RC8). ★ Both freeze arms assert that the leader's clock
//! READ COUNT advanced across the post-resume settle. Without it, *"the leader did not evict anyone"* would
//! be indistinguishable from *"the leader never looked at its clock"* — a null from a probe that never
//! produced a positive is the probe's silence, not a fact.
//!
//! ★ The MEASURED mutation matrix for the whole L5.1 suite lives in ONE place: the header of
//! `l51_arrival_observation.rs`. It is deliberately not restated here so the two cannot drift.

mod l51_support;

use std::time::Duration;

use conclave_core::liveness::{CLOCK_REFRESH_CYCLES, LINK_PROGRESS_TIMEOUT};

use l51_support::base::{COMMAND_FRAME_BYTES, MAX_DRIVE_ITERS, SETTLE_ITERS, expected_values, workload};
use l51_support::{LEADER_FREEZE, LiveLeaderRig, RESUME_STEPS};

/// One clock-refresh window at its SHORTEST (derived) value, in nanoseconds — the same 985 ms
/// `l51_measured_terms.rs` re-derives and re-measures. Used ONLY to size the quiet span's margin: taking
/// the shortest makes that margin the smallest, which is the conservative direction for an arm that must
/// not false-fail.
const DERIVED_REFRESH_WINDOW_NANOS: u64 = 985_000_000;

/// ★ The ONLY wall-clock wait in this suite. ★ It stands in for the freeze's REAL duration, which the
/// harness collapses to zero (a "freeze" here is just declining to call `service_cycle`), and it is used by
/// exactly one arm — `the_liveness_tick_observes_arrivals_before_it_judges_them_even_at_a_window_boundary`,
/// whose discriminating condition requires the peer's frames to be DELIVERED but UNCONSUMED when the
/// sampling cycle runs. See that arm for the worked argument that no bounded-condition formulation exists
/// at this granularity, and for the measured flake rate without it (15/30).
///
/// ★ THIS ARM IS PROBABILISTIC BY CONSTRUCTION, WHICH IS A COST WORTH SEEING RATHER THAN A BUG TO HIDE. ★
/// It is the ONLY test in this suite whose correctness rests on a wall-clock span instead of a bounded
/// condition, because the property it guards — the ORDER of two steps inside one duty cycle — is observable
/// only in a one-cycle window that no public observable exposes. **Measured:** 15/30 failures with no span;
/// 1/180 at 100 ms (that one immediately after a rebuild, i.e. under build load); 0 at the value below,
/// both isolated and under an 8-way CPU load. The span is set two-and-a-half orders of magnitude above a
/// 216-byte loopback delivery so the residual is dominated by scheduler pathology rather than by delivery.
/// If it ever flakes in CI, the answer is to DELETE the arm and record the ordering as an unguarded hazard —
/// **not to widen this constant**, which would only move the probability without changing its shape.
const FREEZE_DELIVERY_SPAN: Duration = Duration::from_millis(250);

/// The workload every freeze arm submits.
const COMMANDS: usize = 20;
/// Frames acked before the freeze — half the workload, so the client's response count is a sharp
/// mid-workload observable.
const ACKED_FRAMES: usize = 10;
/// Heartbeats the peer writes INTO THE FROZEN LEADER's receive buffer during the freeze. More than one, so
/// the arm cannot turn on a single frame landing in a lucky cycle.
const FROZEN_HEARTBEATS: usize = 8;

/// The burst used by the clock-read oracle. Sized so the whole `SESSION_CONNECT` + command stream
/// (500 x 40 = 20 000 bytes) fits comfortably inside a loopback socket buffer at preload time — the
/// blocking preload must not itself block — while still being two orders of magnitude above the
/// `CLOCK_REFRESH_CYCLES` cadence, which is what gives the ceiling below its wide, non-flaky margin.
const BURST: usize = 500;

/// Bring a two-member cluster to the shared pre-state: whole workload appended and streamed, follower
/// JOINed, [`ACKED_FRAMES`] acked and answered, no backtrack yet.
fn served_then_stalled() -> (LiveLeaderRig, Vec<u64>) {
    let commands = workload(COMMANDS);
    let expected = expected_values(&commands);
    let mut rig = LiveLeaderRig::two_member(&commands);

    let streamed = rig.drive_until(MAX_DRIVE_ITERS, |rig| {
        rig.followers[0].received() >= COMMANDS as u64 * COMMAND_FRAME_BYTES
    });
    assert!(streamed, "the leader must stream the whole workload before the freeze");
    rig.followers[0].ack(ACKED_FRAMES as u64 * COMMAND_FRAME_BYTES);
    let served = rig.drive_until(MAX_DRIVE_ITERS, |rig| rig.client.responses.len() >= ACKED_FRAMES);
    assert!(
        served,
        "the client must be served {ACKED_FRAMES} responses before the freeze; it holds {} — a rig that \
         never worked cannot measure a recovery",
        rig.client.responses.len()
    );
    assert_eq!(
        rig.leader.quorum_backtracks(),
        0,
        "no backtrack may have been observed before the freeze — the arms read this counter as the \
         exclusion observable"
    );
    (rig, expected)
}

/// PROVES (**AC4**, the invariant): a leader that comes back from a 30-minute freeze of its OWN — holding a
/// stale cached clock, then installing a reading that leapt by the whole frozen span — does NOT evict a
/// follower that kept sending frames throughout.
///
/// ANTI-FAKE:
///
///  * **It catches the coarse failure: a detector that never re-anchors at all.** With the deadline anchor
///    left in the PRE-freeze epoch and the cache holding the POST-freeze one, `cached − anchor` is the whole
///    30-minute freeze, which exceeds every admissible `T` by orders of magnitude — so it evicts a peer
///    whose frames it is holding in its own receive buffer.
///
///    ★ **AND WHAT THIS ARM DOES *NOT* CATCH, MEASURED — the sentence that used to stand here was a FALSE
///    RATIONALE.** ★ It claimed *"only the re-anchor rule survives this"*, i.e. that any anchor stamped from
///    a CACHED value would red here. **The Step-4 process seat measured otherwise:** an implementation that
///    re-anchors to the window's OPENING reading rather than its CLOSING one passes this arm, and passes the
///    whole 159-test suite, while falsely evicting a live peer. **Because this arm keeps the peer
///    CONTINUOUSLY heartbeating, every window re-anchors and an anchor that is merely ONE WINDOW STALE never
///    accumulates.** A quiet gap is what exposes it, and that is what
///    `a_peer_that_heartbeats_then_goes_quiet_for_less_than_the_timeout_is_not_excluded` below exists for.
///    The claim is corrected rather than deleted, because a false rationale in an ANTI-FAKE bullet is worse
///    than no bullet: it tells the next reader a defect class is covered when it is not (rule 1).
///  * **A POSITIVE CONTROL proves the probe fired.** The clock read count is asserted to have advanced
///    across the post-resume settle, so "nobody was evicted" cannot mean "the leader never read its clock".
///  * **The peer's liveness is proven by USE, not by a flag.** After the recovery it acks the whole log and
///    the client must receive every remaining response, checked against an independent reference `State`.
///    An implementation that "keeps" the link in some internal sense but has stopped honouring its acks
///    fails there.
///  * **It cannot be satisfied by never excluding anything** —
///    `a_follower_genuinely_silent_across_the_same_leader_freeze_is_still_excluded` is the same rig, the
///    same freeze and the same clock leap, with the heartbeats removed.
#[test]
fn a_leader_recovering_from_its_own_freeze_does_not_evict_a_follower_that_kept_sending() {
    let (mut rig, expected) = served_then_stalled();

    // ── THE FREEZE: the leader is not driven at all. Its peer keeps sending; those frames pile up in the
    //    leader's TCP receive buffer, exactly as during a SIGSTOP / VM pause / cgroup freeze. ──
    for _ in 0..FROZEN_HEARTBEATS {
        rig.heartbeat(0);
    }
    rig.clock.advance(LEADER_FREEZE);

    // ── RESUME: the leader runs again, carrying a stale cached clock, while the peer keeps heartbeating.
    let reads_before = rig.clock.reads();
    rig.run_schedule(RESUME_STEPS, true);
    let reads_after = rig.clock.reads();

    assert!(
        reads_after > reads_before,
        "POSITIVE CONTROL FAILED: the leader read its injected clock {reads_before} times before the \
         post-resume settle and {reads_after} times after — it never sampled at all, so the verdict below \
         would be this probe's SILENCE rather than a fact about the re-anchor rule (RC8)"
    );
    assert_eq!(
        rig.leader.quorum_backtracks(),
        0,
        "★ THE RE-ANCHOR RULE (AC4). ★ The LEADER was off-CPU for {LEADER_FREEZE:?} of logical time while \
         its follower kept sending heartbeats into its receive buffer — the leader was holding that peer's \
         frames — and on recovery it dropped the peer out of the quorum bag ({} backtracks). A per-link \
         deadline anchored in the PRE-freeze clock epoch and compared against the POST-freeze cache \
         measures the NODE's unavailability, not the PEER's silence; at n >= 3 that is a self-inflicted \
         total loss of quorum caused by the detector rather than observed by it. The sample that CLOSES a \
         window in which a peer frame was observed must RE-ANCHOR that peer's deadline to its fresh \
         reading (SPEC v1.17, generalized to peer deadlines)",
        rig.leader.quorum_backtracks()
    );

    // ── The retained link must still WORK, not merely be un-excluded. ──
    let whole = COMMANDS as u64 * COMMAND_FRAME_BYTES;
    rig.followers[0].ack(whole);
    let drained = rig.drive_until(MAX_DRIVE_ITERS, |rig| rig.client.responses.len() >= COMMANDS);
    assert!(
        drained,
        "a follower retained across the leader's own freeze must still be able to complete the majority: \
         the client received {} of {COMMANDS} responses after the peer acked the whole log at {whole}",
        rig.client.responses.len()
    );
    assert_eq!(
        rig.client.values(),
        expected,
        "and every response, in order, exactly once — the order-sensitive register trajectory of the whole \
         workload, from an independent reference `State`. A 30-minute clock leap must change nothing about \
         the applied state (the determinism spine: the clock never enters the log, a response, or the \
         serialized state)"
    );
    assert!(
        !rig.leader.is_closed(),
        "and the CLIENT session survives its node's freeze — the v1.17 property this rung inherits rather \
         than re-earns"
    );
}

/// PROVES (**AC4**, ★ THE ARM THE CONTINUOUS-HEARTBEAT ARM CANNOT BE — a ONE-WINDOW-STALE anchor ★): a peer
/// that heartbeats across a leader freeze and then goes QUIET for a span strictly below `T` is still not
/// excluded.
///
/// ANTI-FAKE — ★ THE QUIET SPAN IS DERIVED SO THAT ONE STALE WINDOW IS DETECTABLE, WHICH IS THE WHOLE
/// POINT. ★ Its sibling above keeps the peer sending in every window, so an anchor that lags by exactly one
/// refresh window never accumulates a visible error and an off-by-one-window implementation passes — the
/// Step-4 process seat MEASURED that (159/159 green while falsely evicting a live peer). Here the quiet span
/// is `T − ½ × one refresh window`:
///
/// | implementation | `cached − anchor` after the quiet span | verdict at `T` |
/// |---|---|---|
/// | anchor = the window's CLOSING (fresh) reading | `T − ½ window` | alive — correct |
/// | anchor = the window's OPENING reading (one window stale) | `T + ½ window` | **EVICTED — RED** |
///
/// The margin to `T` is deliberately HALF a window, i.e. strictly less than the staleness being hunted, so
/// the two outcomes straddle the timeout. It cannot false-fail a correct implementation: the injected clock
/// is advanced once and then held, so the leader's sampling granularity adds nothing to the measured span.
///
/// This is also the arm that makes AC4 bite on the CLASS rather than on one spelling — the required-surface
/// note in `l51_arrival_observation.rs` explicitly permits an implementation that keeps the clock inside the
/// link, and that shape is exactly where a window-open anchor is natural to write.
#[test]
fn a_peer_that_heartbeats_then_goes_quiet_for_less_than_the_timeout_is_not_excluded() {
    let (mut rig, _expected) = served_then_stalled();

    // The same freeze as the sibling arm: buffered heartbeats, a 30-minute leap, then a heartbeating resume.
    for _ in 0..FROZEN_HEARTBEATS {
        rig.heartbeat(0);
    }
    rig.clock.advance(LEADER_FREEZE);
    rig.run_schedule(RESUME_STEPS, true);
    assert_eq!(
        rig.leader.quorum_backtracks(),
        0,
        "the heartbeating resume must not evict (the sibling arm's property) before this arm's quiet span \
         can mean anything"
    );

    // ── THE QUIET SPAN: below `T`, but by less than one refresh window. ──
    let half_window = Duration::from_nanos(DERIVED_REFRESH_WINDOW_NANOS / 2);
    let quiet = LINK_PROGRESS_TIMEOUT - half_window;
    let reads_before = rig.clock.reads();
    rig.clock.advance(quiet);
    rig.settle(SETTLE_ITERS);

    assert!(
        rig.clock.reads() > reads_before,
        "POSITIVE CONTROL FAILED: the leader sampled its clock zero times across the quiet span, so the \
         verdict below would be this probe's silence rather than a fact (RC8)"
    );
    assert_eq!(
        rig.leader.quorum_backtracks(),
        0,
        "★ A ONE-WINDOW-STALE ANCHOR (AC4). ★ The peer heartbeated, then went quiet for {quiet:?} — strictly \
         below the {LINK_PROGRESS_TIMEOUT:?} timeout — and the leader excluded it ({} backtracks). An \
         implementation that re-anchors to the window's OPENING reading instead of its CLOSING one measures \
         {quiet:?} + one window here and crosses `T`, while passing every continuously-heartbeating arm in \
         this suite because there the staleness never accumulates. The anchor must be the FRESH reading \
         taken by the sample that closes the window in which the frame was observed",
        rig.leader.quorum_backtracks()
    );
}

/// PROVES (**AC4**, hole 6 — the duty-cycle ORDERING, at the one phase where it is observable): the liveness
/// tick observes this cycle's arrivals BEFORE it judges them, even when the cadence sample lands on the very
/// cycle that consumes the peer's first post-freeze frame.
///
/// ANTI-FAKE — three constructions, each closing a way this arm could pass vacuously:
///
///  1. **The cadence is PHASE-ALIGNED, and only after a window has already closed.** The first window close
///     after any arrival takes the re-anchor branch unconditionally, so a version that freezes inside the
///     first window passes whatever the ordering is. This drives past one full close, then aligns so the
///     NEXT cycle is the sampling one — measured against the injected clock's READ COUNT, which is the only
///     externally visible marker of a sample.
///  2. **DELIVERY IS ESTABLISHED BY A BOUNDED CONDITION WAIT, NOT BY A SLEEP.** The naive probe races: on
///     the sampling cycle `ack_poll` can return `WouldBlock` with the peer's frame arriving one cycle later,
///     which fails a CORRECT implementation. The fix is ordering, not waiting — the peer writes its
///     heartbeats and then, LAST, one ADVANCING ack. TCP is ordered and the leader consumes one control
///     frame per cycle in order, so `follower_durable()` reaching that boundary PROVES every heartbeat ahead
///     of it was already consumed. A real observable, bounded by an iteration count, with no wall-clock
///     anywhere.
///  3. **The freeze is modelled by not driving**, so the buffered frames sit in the leader's receive queue
///     exactly as during a real off-CPU span — which is the case the ordering has to survive.
///
/// A tick that judges deadlines BEFORE consuming acks evicts here: at the aligned phase it evaluates a
/// pre-freeze anchor against a post-freeze cache while the peer's frames sit unread in its own socket.
#[test]
fn the_liveness_tick_observes_arrivals_before_it_judges_them_even_at_a_window_boundary() {
    let (mut rig, _expected) = served_then_stalled();
    let whole = COMMANDS as u64 * COMMAND_FRAME_BYTES;

    // ── (1) Drive past at least one full window close, then align so the NEXT cycle samples. ──
    let after_first_close = rig.clock.reads();
    let closed = rig.drive_until(MAX_DRIVE_ITERS, |rig| rig.clock.reads() > after_first_close);
    assert!(
        closed,
        "the leader must close at least one clock-refresh window before the arm begins"
    );
    let aligned_at = rig.clock.reads();
    for _ in 0..(CLOCK_REFRESH_CYCLES - 1) {
        rig.cycle();
    }
    assert_eq!(
        rig.clock.reads(),
        aligned_at,
        "PHASE ALIGNMENT FAILED: the leader sampled its clock inside the alignment run, so the next cycle is \
         not the sampling one and this arm would be measuring an arbitrary phase"
    );

    // ── (3) FREEZE. Heartbeats first, then LAST an ADVANCING ack — the ordered delivery barrier. ──
    for _ in 0..FROZEN_HEARTBEATS {
        rig.heartbeat(0);
    }
    rig.followers[0].ack(whole);
    rig.clock.advance(LEADER_FREEZE);

    // ★ THE ONE WALL-CLOCK WAIT IN THIS SUITE, AND IT IS NOT SYNCHRONISING A RACE IN THE CODE UNDER TEST.
    // IT RESTORES A PHYSICAL PROPERTY THE MODEL DROPS. ★
    //
    // A real off-CPU span lasts seconds to minutes, so a peer's frames are LONG since delivered when the
    // node resumes. This harness collapses that span to zero wall-clock time — the "freeze" is just "stop
    // calling `service_cycle`" — so without this the bytes may still be in flight on the very cycle that
    // must consume them, and a CORRECT implementation fails. MEASURED before it was added: **15 failures in
    // 30 isolated serial runs**, a coin flip, on shipped code.
    //
    // ★ AND A BOUNDED CONDITION WAIT IS NOT AVAILABLE HERE — worked, not assumed. ★ The discriminating
    // condition is a window whose ONLY arrival is consumed by the sampling cycle itself. Every alternative
    // destroys it: confirming delivery by driving CONSUMES the frame (and the alignment drive would consume
    // it too, so the sampling cycle's window already has an arrival and BOTH orderings re-anchor); writing
    // more frames than the alignment has cycles puts arrivals in the window for the same reason; and
    // confirming delivery after the fact — which is what the `follower_durable` barrier below does — cannot
    // establish anything about the cycle that already ran. Delivery must be established BEFORE the sampling
    // cycle, and no observable exposes "bytes are readable but unconsumed".
    //
    // So the wait is honest and bounded: it is a lower bound on the freeze's real duration, not a guess at a
    // delivery latency, and 100 ms is ~3 orders of magnitude above a 216-byte loopback delivery.
    std::thread::sleep(FREEZE_DELIVERY_SPAN);

    // ── (2) Resume. The FIRST cycle both consumes a frame and samples. The barrier below is a POSTCONDITION
    //    (it proves every heartbeat ahead of the last-written ack was consumed), never the synchronisation.
    let consumed = rig.drive_until(MAX_DRIVE_ITERS, |rig| rig.leader.follower_durable() == whole);
    assert!(
        consumed,
        "the leader must consume the buffered control frames after the freeze — `follower_durable()` reached \
         {} of {whole}. That ack was written LAST, so reaching it proves every heartbeat ahead of it was \
         consumed too; without the barrier this arm would race loopback delivery",
        rig.leader.follower_durable()
    );
    rig.settle(SETTLE_ITERS);

    assert_eq!(
        rig.leader.quorum_backtracks(),
        0,
        "★ THE TICK MUST OBSERVE BEFORE IT JUDGES (AC4, hole 6). ★ The cadence sample landed on the very \
         cycle that consumed the peer's first post-freeze frame, and the leader excluded it ({} backtracks). \
         A liveness tick that evaluates deadlines BEFORE the cycle's `ack_poll` compares a PRE-freeze anchor \
         against a POST-freeze cache while the peer's frames sit unread in its own socket — it evicts a peer \
         whose evidence of life it is holding. The ordering is only observable at this phase, which is why \
         the alignment above is part of the test rather than incidental to it",
        rig.leader.quorum_backtracks()
    );
}

/// PROVES (**AC4**, ★ THE MANDATORY NEGATIVE TWIN — the rescue is not immunity ★): a follower that sent
/// NOTHING across the same leader freeze, on the same still-open socket, IS still excluded once the leader
/// recovers.
///
/// ANTI-FAKE: this is the arm that kills the lazy fix in the exact scenario the lazy fix would be written
/// for. It is byte-for-byte the sibling above — same cluster, same workload, same 30-minute leap, same
/// post-resume schedule — with ONE variable removed: the peer's heartbeats. An implementation that
/// re-anchors unconditionally on the cadence, or that suppresses the timeout for a window after a leap, or
/// that simply never excludes anything, passes the sibling and FAILS here. The pair therefore pins the
/// discriminator exactly: *"did a frame from this peer ARRIVE in the window since the previous sample?"* —
/// not *"was this link ever alive"* (this one was: it JOINed, streamed and acked before the freeze) and not
/// *"has the clock leapt"*.
///
/// It is behaviour-RED at HEAD: L5.0 excludes a link only on EOF / a malformed frame / a refused JOIN.
///
/// The bound it proves, stated honestly: exclusion for any ratified `T` below ~30 minutes of logical time.
#[test]
fn a_follower_genuinely_silent_across_the_same_leader_freeze_is_still_excluded() {
    let (mut rig, _expected) = served_then_stalled();

    // The SAME freeze and the SAME clock leap — but this peer sends nothing across it, and nothing after.
    rig.clock.advance(LEADER_FREEZE);

    let reads_before = rig.clock.reads();
    rig.run_schedule(RESUME_STEPS, false);
    let reads_after = rig.clock.reads();

    assert!(
        reads_after > reads_before,
        "POSITIVE CONTROL FAILED: the leader read its injected clock {reads_before} times before the \
         post-resume settle and {reads_after} after — it never sampled, so an absent exclusion below would \
         be this probe's silence rather than a fact (RC8)"
    );
    assert!(
        rig.leader.quorum_backtracks() >= 1,
        "★ THE RE-ANCHOR MUST NOT BECOME IMMUNITY. ★ This follower sent NO frame across a \
         {LEADER_FREEZE:?} freeze and none for {RESUME_STEPS} steps after it, and the leader still counts \
         it in the quorum bag ({} backtracks). A fix for the false eviction that re-anchors \
         unconditionally — or that suspends the timeout whenever the clock leaps — trades a false eviction \
         for a worse false RETENTION: a frozen in-memory ack that dies with its process would keep \
         counting toward NEW commits forever. The discriminator is whether a frame ARRIVED, nothing else",
        rig.leader.quorum_backtracks()
    );
    assert!(
        !rig.leader.is_closed(),
        "excluding the peer must still never break the client (D17)"
    );
}

/// PROVES (**AC4**, *"zero command-path clock reads; the baseline is REUSED, not re-recorded"* — the
/// structural half, and the slice's protection for a measurement it does not re-record): adding a per-link
/// progress timeout must not put a clock read on the leader's duty cycle.
///
/// ANTI-FAKE — ★ WRITE THE RATIO (rule 1). ★ The ceiling is stated against the CYCLES driven, not against
/// the commands served, because that is the denominator a per-link timeout would scale with:
///
/// | implementation | reads | vs the ceiling `reads * 4 < cycles` |
/// |---|---|---|
/// | shipped cached clock (`CLOCK_REFRESH_CYCLES` = 1024) | `cycles / 1024` | `cycles / 256 < cycles` — PASSES with a 256x margin |
/// | one real read per duty cycle for the link deadline | `cycles` | `4 * cycles < cycles` — FAILS |
/// | one real read per LINK per cycle | `N * cycles` | FAILS harder as the cluster widens |
/// | a read every 4th cycle | `cycles / 4` | `cycles < cycles` — FAILS (the ceiling sits here) |
///
/// So the ceiling admits everything from the shipped cadence up to 256x more frequent sampling and refuses
/// anything at or above one read per four cycles: a wide, non-flaky structural bound rather than an exact
/// count. The second assertion states the same property in AC4's own language against the COMMAND count,
/// which is what the reused `session-tcp-rt` / `session-tcp-repl-rt` baselines were recorded under — those
/// curves priced a command path with NO clock read on it, and this slice reuses them rather than paying to
/// re-record. A positive control (`reads >= 1`) keeps a leader that never reads its clock at all from
/// passing vacuously — an unwired clock is a phantom liveness duty, not a fast one.
///
/// GREEN at HEAD (there is no link timeout yet) and it must still be green after; a leader instrumented to
/// read its real clock once per cycle reds it immediately.
#[test]
fn the_per_link_progress_timeout_adds_no_clock_read_to_the_client_command_path() {
    let commands = workload(BURST);
    let expected = expected_values(&commands);
    let mut rig = LiveLeaderRig::two_member(&commands);

    let mut cycles = 0usize;
    let mut drained = false;
    for _ in 0..MAX_DRIVE_ITERS {
        rig.honest_cycle();
        cycles += 1;
        if rig.client.responses.len() >= BURST {
            drained = true;
            break;
        }
    }
    assert!(
        drained,
        "the honest two-member cluster must serve the whole {BURST}-command burst; the client received {} \
         after {cycles} duty cycles — the clock-read ceiling below means nothing over a run that did not \
         do the work",
        rig.client.responses.len()
    );
    assert_eq!(
        rig.client.values(),
        expected,
        "and the responses are the order-sensitive register trajectory — this is a real committing burst, \
         not an idle spin"
    );

    let reads = rig.clock.reads();
    assert!(
        reads >= 1,
        "POSITIVE CONTROL FAILED: the leader read its injected clock ZERO times across {cycles} duty \
         cycles. An unwired clock is a phantom liveness duty, and the ceiling below would be measuring \
         nothing (RC8)"
    );
    assert!(
        reads * 4 < cycles as u64,
        "★ NO CLOCK READ ON THE DUTY CYCLE (AC4). ★ The leader read its real clock {reads} times across \
         {cycles} duty cycles — at or above one read per four cycles, i.e. at least 256x the shipped \
         CLOCK_REFRESH_CYCLES cadence. A per-link progress timeout that samples the real clock per cycle \
         (or per link per cycle) puts a `clock_gettime` on the measured duty cycle, and this slice REUSES \
         the committed `session-tcp-rt` / `session-tcp-repl-rt` curves instead of re-recording them — a \
         baseline reused over a changed hot path is a fabricated number. The deadline must be read from \
         the CACHED value, on the existing cadence"
    );
    assert!(
        reads * 4 < BURST as u64,
        "and the same bound in AC4's own language: {reads} real clock reads for {BURST} commands is on the \
         order of a per-COMMAND clock read, which is precisely what the L3.1b cached-clock discipline \
         exists to forbid on the measured path"
    );
}
