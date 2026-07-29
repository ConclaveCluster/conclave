//! L5.0 fix round — the BOUNDED NO-PROGRESS BUDGET on the back-pressure activity signal (FIND-4.6-5,
//! item 2), proven exactly on the real [`conclave_core::liveness::StalledAbortBudget`] API.
//!
//! # What this exists to stop, and why a bound is needed at all
//!
//! `IngressActivity::BackPressured` means *"we are holding a complete, authenticated frame we refused"*.
//! That is evidence the client was alive WHEN IT SENT IT — not evidence it is alive NOW. And while the
//! ABORT is pinned the node can be structurally unable to learn otherwise: the ABORT path takes an
//! EOF-detecting `read()`, but once the client has filled all `MAX_WIRE_FRAME` bytes there is no free
//! tail, that read no-ops, and the peer's FIN is physically unobservable again. **An activity signal is
//! only as good as the syscall that would have CONTRADICTED it**, and an unfalsifiable one held forever
//! is how a connection becomes an immortal zombie — a duty loop that never returns, a process a
//! supervisor never restarts, a node that (at this rung) can never serve anyone else.
//!
//! So the signal is trusted for a bounded number of consecutive no-progress cycles and then stops being
//! trusted, handing the connection back to the ordinary D14 deadline. This file is that bound's oracle.
//!
//! # Why a pure API test and not only a wire test
//!
//! The budget is `MAX_STALLED_ABORT_CYCLES` = 1e8 cycles. No socket-driven test can spend that (the
//! sibling wire arms in `l5_bend_not_break.rs` run 20 000), so a wire test can only ever prove the signal
//! is *retained* — the half that was already proven. The BOUND itself is reachable only by driving the
//! real `observe` API directly, which is exactly what the L3.1b stale-anchor suite does for the deadline
//! it guards. Nothing here is a mock: it is the shipped type, the shipped constant, and the shipped
//! transition.

use conclave_core::connection::IngressActivity;
use conclave_core::liveness::{MAX_STALLED_ABORT_CYCLES, StalledAbortBudget};

/// Drive `cycles` consecutive REFUSED, NO-PROGRESS cycles and return the last activity reported.
fn refuse_without_progress(budget: &mut StalledAbortBudget, cycles: u64) -> IngressActivity {
    let mut last = IngressActivity::BackPressured;
    for _ in 0..cycles {
        last = budget.observe(IngressActivity::BackPressured, false);
    }
    last
}

/// PROVES (FIND-4.6-5 item 2, the BOUND): a back-pressure ABORT keeps its deadline alive for exactly
/// `MAX_STALLED_ABORT_CYCLES` consecutive no-progress cycles and is reported as `None` from the next one
/// on, so the D14 deadline governs again.
///
/// ANTI-FAKE, and it is two-sided on purpose. A budget that expired EARLY would re-open the round-1
/// BLOCKER — the node evicting a live client it is back-pressuring — so the last in-budget cycle is
/// asserted to still report `BackPressured`. A budget that never expired is the immortal zombie, so the
/// first out-of-budget cycle is asserted to report `None`. Neither assertion can be satisfied by a stub
/// that always answers one way.
#[test]
fn the_back_pressure_signal_is_trusted_for_exactly_the_budget_and_not_one_cycle_longer() {
    let mut budget = StalledAbortBudget::new();

    assert_eq!(
        refuse_without_progress(&mut budget, MAX_STALLED_ABORT_CYCLES),
        IngressActivity::BackPressured,
        "the LAST cycle inside the budget must still report BackPressured. Expiring early is the round-1 \
         BLOCKER back: the node would evict a client whose complete, authenticated frame it is holding, \
         which is measuring its OWN inability to progress as its CLIENT's silence"
    );
    assert_eq!(
        budget.observe(IngressActivity::BackPressured, false),
        IngressActivity::None,
        "and the FIRST cycle past the budget must report None, handing the connection back to the D14 \
         deadline. A budget that never expires leaves an unfalsifiable 'the peer is alive' held forever — \
         once the client has filled the receive buffer the ABORT path's EOF read no-ops, so a hung-up \
         client is indistinguishable from a saturating one and the duty loop never returns"
    );
    assert_eq!(
        budget.observe(IngressActivity::BackPressured, false),
        IngressActivity::None,
        "a spent budget STAYS spent while nothing resets it — otherwise the connection would flap between \
         governed and ungoverned and never actually time out"
    );
}

/// PROVES (the three RESETS): apply progress, a dispatched frame, and an idle cycle each return the
/// budget to full — so a pairing that is making progress, or hearing from its client, can never spend it.
///
/// ★ THE APPLY-PROGRESS RESET IS WHAT MAKES `LogFull` SAFE, and it is the reason option 3 was rejected. ★
/// `LogFull` is TERMINAL at this rung (nothing frees a region byte; truncation is L8), so it is tempting
/// to treat that ABORT as `None` immediately and let the client be evicted. But a node with a full log can
/// still APPLY and ANSWER everything already appended, and closing the connection there abandons accepted
/// commands the node was perfectly able to answer — a self-inflicted conservation loss. Because a draining
/// backlog IS apply progress, this reset keeps the client alive for exactly as long as the node still owes
/// it something, and lets the budget expire only once the node is demonstrably useless to it.
///
/// ANTI-FAKE: each case first spends the WHOLE budget, so a reset that did not really happen is
/// immediately visible — the next refused cycle would report `None` instead of `BackPressured`. Asserting
/// the reset any other way (reading a counter) would be inspecting an internal rather than the behaviour.
#[test]
fn apply_progress_a_dispatched_frame_and_an_idle_cycle_each_restore_the_whole_budget() {
    for (name, reset) in [
        ("apply progress on an otherwise refused cycle", None),
        ("a dispatched COMMAND", Some(IngressActivity::Command)),
        ("a dispatched KEEPALIVE", Some(IngressActivity::Keepalive)),
        ("an idle cycle (nothing heard at all)", Some(IngressActivity::None)),
    ] {
        let mut budget = StalledAbortBudget::new();
        refuse_without_progress(&mut budget, MAX_STALLED_ABORT_CYCLES);

        // Spend the budget completely, then apply the reset under test.
        match reset {
            // Apply progress on a cycle that ALSO refused a frame — the `LogFull`-draining shape.
            None => assert_eq!(
                budget.observe(IngressActivity::BackPressured, true),
                IngressActivity::BackPressured,
                "{name}: a refused cycle that nonetheless APPLIED a frame is progress, so it must report \
                 BackPressured and reset the budget"
            ),
            Some(activity) => assert_eq!(
                budget.observe(activity, false),
                activity,
                "{name}: every non-BackPressured activity must pass through the budget UNCHANGED — the \
                 budget bounds one signal and must never invent, suppress or relabel another"
            ),
        }

        assert_eq!(
            refuse_without_progress(&mut budget, MAX_STALLED_ABORT_CYCLES),
            IngressActivity::BackPressured,
            "{name} must restore the WHOLE budget: after it, a further {MAX_STALLED_ABORT_CYCLES} refused \
             cycles must all still be trusted. A reset that only decremented, or that reset to a partial \
             value, would let a client the node IS serving be reclaimed after a long enough run"
        );
    }
}

/// PROVES (the budget is a bound on ONE signal): `Command`, `Keepalive` and `None` are returned verbatim
/// however long the run, so the budget can never manufacture activity or suppress a genuine timeout.
///
/// ANTI-FAKE: the mandatory negative for the budget itself. If `None` were ever reported as anything else,
/// a silent session, a silent pre-auth squatter and an incomplete-frame dribbler would all stop timing out
/// — trading the immortal-zombie defect this budget fixes for the false RETENTION the D14 safe default and
/// the D15 one-slot DoS defense both depend on closing.
#[test]
fn the_budget_never_alters_any_activity_other_than_a_refusal() {
    let mut budget = StalledAbortBudget::new();
    for cycle in 0..1_000u64 {
        for activity in [
            IngressActivity::None,
            IngressActivity::Command,
            IngressActivity::Keepalive,
        ] {
            assert_eq!(
                budget.observe(activity, cycle % 2 == 0),
                activity,
                "{activity:?} must pass through unchanged on cycle {cycle}, with or without apply progress"
            );
        }
    }
}
