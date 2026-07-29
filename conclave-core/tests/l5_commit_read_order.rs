//! L5.0 — the **READ ORDER** of a single-member cluster's commit bound, made executable.
//!
//! `session_node.rs::CommitBound` justifies being an enum rather than a plain `Position` with a
//! performance claim: a configured SINGLE-member cluster's frontier *"must be read AFTER ingress — exactly
//! as the L3.1a/L3.1b code does — or a command appended this cycle waits a whole duty cycle to apply,
//! adding one non-blocking socket poll to every command on the committed `session-tcp-rt` measured path."*
//!
//! That claim is the entire basis for REUSING the committed `session-tcp-rt` baseline instead of
//! re-recording it, and until this file nothing asserted it. Measured, not argued: mutating
//! `SessionNode::run` to pass `CommitBound::Quorum(self.log.append_position())` — i.e. reading the
//! frontier BEFORE `ingress_poll` instead of after — is functionally correct and adds a full duty cycle to
//! every command. Run over the WHOLE workspace suite, that mutation changes **exactly one verdict: this
//! file's.** Every other behavioural test passes in both arms. A performance property with no oracle is a
//! property only one of *"the doc says X"* and *"the code does X"* is true of.
//!
//! L3.1b faced the same situation when it reused the same baseline, and it DID ship a structural oracle
//! (the counting clock in `liveness_stale_anchor.rs`, which pins that a COMMAND cycle reads no clock).
//! This is that oracle's analogue for the apply frontier, and it is co-equal with the behavioural tests.
//!
//! # Why this is timing-free, and what it does with the one unavoidable wait
//!
//! The subject is a COUNT OF DUTY CYCLES, never a duration. The stepper is the PRODUCTION entry point:
//! `SessionNode::run` checks its stop flag AFTER running one `service_cycle`, so calling it with a flag
//! that is ALREADY set executes EXACTLY ONE duty cycle and returns. No visibility is widened, no
//! test-only seam is introduced, and the node under test is the shipping composition root.
//!
//! The node's output reaches the client through the kernel, so the test does bound-wait for delivery
//! between cycles. That wait is a FAILURE DEADLINE, never a settle: the node is NOT running during it, so
//! nothing it might still produce can arrive late — a response that has not been written cannot show up
//! no matter how long the wait is.
//!
//! # ★ ~~"A slow or loaded box only makes the wait longer; it cannot change the verdict."~~ FALSIFIED ★
//!
//! **This test FAILED on a loaded box while asserting that outcome was impossible.** The struck claim was
//! true of the DELIVERY wait it described, and false of the test — because the race is UPSTREAM of that
//! wait, on a boundary the sentence never considered. `preload_session` writes with a BLOCKING socket
//! write; `ingress_poll` reads with a NON-BLOCKING one; nothing made the bytes readable before the first
//! cycle. If cycle 1 consumed nothing, every later cycle was off by one and cycle 2 reported `0 of 1` —
//! a CORRECT node failing its own oracle, after burning the full deadline.
//!
//! **A load-bearing test carrying a false rationale is rule 1, and this rationale is precisely why nobody
//! looked here.** The setup boundary is no longer a phase at all: EVERY command is anchored on the
//! node-side fact `SessionNode::append_position()`, so the delivery race is removed from the control flow
//! rather than waited out. The sentence above is struck rather than deleted so the next reader sees which
//! assumption failed rather than only what replaced it. The general form is already crew memory:
//! **`write` returning `Ok(n)` does not mean the peer's next `read` will see the bytes** — wait on the
//! observable, bounded by iterations, never by wall-clock, and never by driving more cycles.
//!
//! ★ REPRODUCED DETERMINISTICALLY, after the race itself resisted ~24 attempts under load. ★ Trying to
//! WIN the race is the wrong instrument — a null from it is the probe's silence. Injecting its EFFECT is
//! not: drive the schedule's FIRST counted cycle against an EMPTY socket, then write the preload. That is
//! exactly "the kernel had not made the bytes readable yet", and it is a one-variable differential.
//!
//! ★ TWO DIFFERENT QUESTIONS. THE TABLE ANSWERS BOTH, AND THEY ARE INDEPENDENT. ★ The INJECTION
//! differential asks *"is this body flaky under the delivery race?"*; the MUTATION differential asks
//! *"does this body DISCRIMINATE the read order at all?"* **The superseded formulation is the proof that
//! neither implies the other: it is race-ROBUST and discrimination-WEAK.** Passing the injection was never
//! evidence that it worked, and reading only the first column is how it survived a round.
//!
//! | body | probe | measured |
//! |---|---|---|
//! | pre-fix — "fixed count from cycle 1" | injection | **FAILS 8/8**: *"After 2 duty cycles the client holds 0 of the 1 responses"*, after burning the full 10 s deadline — the observed transcript, verbatim, on a CORRECT node |
//! | pre-fix | none (attribution control) | passes 8/8 — so the red above is the INJECTION, not a faulty reconstruction of the old body |
//! | superseded — phase 0 + `base` + `.min()` | injection | passes 10/10 — phase 0 ABSORBS a blind first cycle by construction; it was the repair FOR this injection |
//! | superseded | read-order mutation, n=15 | **1 RED / 14 false-PASS = 6.7%** — how a softened oracle shipped looking green |
//! | **shipped** — per-command anchor | injection | passes 10/10; independently re-measured 5/5 by a second reviewer |
//! | **shipped** | read-order mutation | **RED 12/12** at command 1; independently re-measured 5/5 RED |
//! | **shipped** | mutation + TWO frames per cycle | **RED 6/6** at command 1 — the anchor does not depend on the ingress ration |
//!
//! The pre-fix row's quoted string is that body's message, not this one's: `await_responses` now reports
//! *"For command k"*, because the argument it prints is a command index and printing it as a cycle count
//! was itself off by one.
//!
//! An earlier injection attempt placed the blind cycles BEFORE the loop and reproduced nothing — the loop
//! still began with readable bytes. **Where the delay lands is the whole experiment**, which is worth
//! knowing before the next person tries to reproduce a scheduling race by adding load. The companion
//! lesson, learned a round later on the same injection: a positive control must be the body that FAILS the
//! probe, never merely an older one — **an ABSORBING subject and a DEAD harness produce the same null.**

mod l5_support;

use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Instant;

use conclave_core::log::Log;
use conclave_core::session::ConstantToken;
use conclave_core::session_node::SessionNode;

use l5_support::{
    COMMAND_FRAME_BYTES, ClientWire, FixedClock, LOG_CAPACITY, NODE_TOKEN, WIRE_DEADLINE, expected_values,
    loopback_pair, workload,
};

/// Bound on the per-command ANCHOR loop — an ITERATION count, never a duration. A correct node appends the
/// next command within a cycle or two (the second only when the kernel has not yet made the preloaded
/// bytes readable, which is the race this anchor exists to absorb); this is five orders of magnitude of
/// slack, so the bound asserts REACHABILITY and can never be reached by a box merely being slow.
const MAX_APPEND_CYCLES: usize = 100_000;

/// Commands driven through the cycle-by-cycle schedule. Comfortably below `MAX_IN_FLIGHT` (256) and below
/// the response ring's capacity, so NOTHING back-pressures: the schedule under test is the clean
/// one-frame-in / one-response-out pipeline, and any deviation from it is the defect rather than a bound
/// being hit. The whole batch pre-loads into the loopback socket buffers in one blocking write.
const COMMANDS: usize = 64;

/// Drive EXACTLY ONE duty cycle of the production `SessionNode::run` loop.
///
/// `run` evaluates its stop flag AFTER `service_cycle` and before the idle strategy, so a flag that is
/// already set yields precisely one cycle with no idle wait. This is the whole stepper: the node is the
/// shipping composition root, driven through its shipping entry point.
fn step_one_cycle(node: &mut SessionNode<ConstantToken, FixedClock>, stop: &AtomicBool) {
    debug_assert!(
        stop.load(Ordering::Acquire),
        "the stop flag must be pre-set to step ONE cycle"
    );
    node.run(stop);
}

/// Drain the client until it has received at least `want` responses, or fail on [`WIRE_DEADLINE`].
///
/// A failure deadline, NOT a settle (module docs): the node is stopped for the duration, so a response it
/// has not written cannot arrive however long this waits. Returns nothing — the caller asserts on
/// `client.responses`.
fn await_responses(client: &mut ClientWire, want: usize, command: usize) {
    let deadline = Instant::now() + WIRE_DEADLINE;
    while client.responses.len() < want {
        client.drain();
        assert!(
            Instant::now() < deadline,
            "★ READ-ORDER DRIFT. ★ For command {command} the client holds {} of the {want} responses \
             the schedule requires, and the node is STOPPED — so the missing one was never written and no \
             wait can produce it. A single-member cluster's apply frontier must be read AFTER ingress, so \
             a command appended in a cycle is applied and answered in that SAME cycle. Reading it BEFORE \
             ingress (a plain `Position` argument, or a frontier hoisted above `ingress_poll`) delays \
             every command by a whole duty cycle — one extra non-blocking socket poll per command on the \
             MEASURED `session-tcp-rt` path, which is the committed baseline this rung REUSES rather than \
             re-records (`session_node.rs::CommitBound`)",
            client.responses.len()
        );
    }
}

/// PROVES (the `CommitBound::OwnAppend` read-order claim, the executable form): in a configured
/// single-member cluster, the command a duty cycle APPENDS is applied and answered in that SAME cycle.
/// The subject is that per-command coincidence, NOT a total cycle count.
///
/// ★ "N commands in N + 1 cycles" IS TRUE OF THE UNRACED CASE ONLY — MEASURED BOTH WAYS, AND DELIBERATELY
/// NOT ASSERTED. ★ Instrumented,
/// the shipped schedule runs **exactly 65 duty cycles for 64 commands, 5/5** — the anchor breaks on its
/// first iteration every time. But it is true CONDITIONALLY: under the delivery race this anchor exists to
/// absorb, the same schedule runs **66, also 5/5**. The count is therefore not a property of the node; it
/// is a property of the node AND the kernel's timing, which is precisely why it is recorded here as a fact
/// and never asserted. An `N + 1` assertion is an assertion that the race did not happen — the coupling the
/// anchored rebuild removed, and the one the pre-fix formulation died of.
///
/// ★ WHICH ASSERTION CARRIES THE DISCRIMINATION — MEASURED against the mutant, not reasoned. ★ It is the
/// per-command `await_responses(&mut client, command, command)` check, and it fires at the FIRST command:
/// with the frontier read before ingress the node has written ZERO responses where the schedule requires
/// one, so the test reds at command 1 rather than drifting to the end (*"For command 1 the client holds 0
/// of the 1 responses"*, 12/12 runs). The final `== COMMANDS` equality is the anti-overshoot counterweight
/// (a node answering more than it was asked is a correlation defect), and the VALUE check entangles the
/// responses with real applied state so no counting stub can satisfy it.
///
/// ★ AND IT DISCRIMINATES AT EVERY COMMAND, NOT ONLY THE HEAD. ★ That is the property justifying the
/// per-command anchor over the head-only formulation it replaced — and every arm anyone had run probed
/// command 1, which a head-only oracle passes just as well, so none of them separated the two hypotheses.
/// One arm does: a mutation delaying ONLY command 32 by a single duty cycle (`CommitBound::OwnAppend`
/// returning `a - 24` when `a == 768`) reds **precisely at command 32, holding 31 of 32 — 5/5 runs**. The
/// anchor is therefore doing per-command work the whole way down, and that property is now an artifact
/// rather than an argument. Measured by the Step-4 round-6 review seat; re-measured here independently.
///
/// ANTI-FAKE: the expectation is not fitted, and — the part that carries the weight — it does not depend
/// on the ingress ration at all. The anchor breaks in whichever cycle carried `append_position` to command
/// `k`, and the discrimination is read THERE. Read AFTER ingress, that cycle's `limit` includes command
/// `k`, so it is applied and answered in the same cycle. Read BEFORE ingress, `limit` is the frontier as
/// it stood before the cycle's own appends, so whatever a cycle appends is necessarily unanswered when the
/// anchor fires — **at ANY frames-per-cycle**. The oracle therefore cannot be evaded by a node that
/// batches its ingress, and a cycle consuming NO frames simply spends another anchor iteration, which is
/// correct rather than a failure.
///
/// ★ ~~"A node consuming two frames in a cycle would run AHEAD of the anchor and break the final
/// equality."~~ REFUTED, MEASURED. ★ It does not. With `service_cycle` polling ingress TWICE, the clean
/// node is **6/6 GREEN** — the anchor simply breaks an iteration earlier and the count still lands on
/// exactly `COMMANDS` — and the read-order mutant is **6/6 RED at command 1**. The struck sentence was a
/// false rationale under an ANTI-FAKE heading, which is rule 1 in its worst position: the reader most
/// likely to trust it is the one auditing whether this oracle is fake. It is struck rather than deleted so
/// the next reader sees that ration-independence is MEASURED here, not assumed.
///
/// ★ THE PREVIOUS FORMULATION SOFTENED THIS ORACLE, AND ONLY RE-RUNNING THE MUTATION FOUND IT. ★ An
/// earlier repair synchronised on `client.opened` and then counted from a `base` response count with a
/// `.min()` clamp. Measured against the mutation at n=15: **1 RED / 14 false-PASS — a 6.7% detection
/// rate.** It had traded a false FAILURE for a false PASS, which is strictly worse. (The figure first
/// recorded here was *"1 RED in 3"*; that was an n=3 sample and optimistic by ~5×. 6.7% is the better
/// explanation of how a softened oracle shipped looking green.) The cause was not the clamp but the
/// anchor: `client.drain()` is
/// one non-blocking read taken right after the node's write, so the `SESSION_EVENT` frequently arrives
/// after it, the sync loop runs one more cycle, and **that cycle consumes command 1**. The mutant then
/// runs one-response-per-cycle for the whole schedule and its final cycle — which appends nothing but
/// still applies the last command — makes up the deficit exactly. GREEN meant the sync had overrun.
///
/// Both `base` and the clamp are deleted. The anchor is now a NODE-SIDE fact with no delivery in it,
/// which removes the race from the control flow instead of tolerating it — and it discriminates at EVERY
/// command rather than only the first, so it is strictly stronger than the formulation that preceded the
/// whole episode.
#[test]
fn a_single_member_cluster_answers_in_the_same_cycle_it_appends() {
    let commands = workload(COMMANDS);
    let expected = expected_values(&commands);

    let (client_end, node_end) = loopback_pair();
    let mut client = ClientWire::attach(client_end);
    client.preload_session(NODE_TOKEN, &commands);
    client.start();

    let mut node = SessionNode::new(
        node_end,
        Log::with_capacity(LOG_CAPACITY),
        ConstantToken::new(NODE_TOKEN.to_vec()),
        FixedClock,
    );

    // Pre-set: `run` checks this AFTER one `service_cycle`, so every call is exactly one duty cycle.
    let stop = AtomicBool::new(true);

    // Every command is anchored on the NODE's OWN frontier, then its answer is required. No client-side
    // delivery timing enters the control flow: `append_position` is a node-side fact, so "has command k
    // been appended yet" cannot be raced by the socket. Only the ANSWER is waited for, and that wait is a
    // sound failure deadline by this file's own argument -- the node is stopped, so a response it did not
    // write cannot arrive and one it did write will.
    for command in 1..=COMMANDS {
        let appended_through = command as u64 * COMMAND_FRAME_BYTES;

        // Drive until the NODE says it appended this command. Bounded by ITERATIONS, never wall-clock: a
        // slow box spends more cycles here and reaches the same verdict.
        let mut appended = false;
        for _ in 1..=MAX_APPEND_CYCLES {
            step_one_cycle(&mut node, &stop);
            if node.append_position() >= appended_through {
                appended = true;
                break;
            }
        }
        assert!(
            appended,
            "the node did not append command {command} within {MAX_APPEND_CYCLES} duty cycles — it is not \
             consuming its client at all, so the assertion below would be measuring nothing"
        );

        // ★ THE DISCRIMINATION, read at exactly the boundary where the two read orders differ. ★ The cycle
        // that APPENDED this command must also have ANSWERED it. Frontier read AFTER ingress: the command
        // appended this cycle is within `limit`, so it applies and its response is written in this same
        // cycle. Read BEFORE ingress: `limit` is the frontier as it stood BEFORE this command existed, so
        // this cycle answers the PREVIOUS command and this one waits — the response required here was
        // never written, and no wait can produce it.
        await_responses(&mut client, command, command);
    }
    assert_eq!(
        client.responses.len(),
        COMMANDS,
        "the client must hold EXACTLY the {COMMANDS} responses it asked for. More would mean the node \
         answered something it was never sent (a correlation defect); the per-command wait above already \
         refuses fewer"
    );
    assert_eq!(
        client.values(),
        expected,
        "and each response is the order-sensitive post-apply register value an independent reference \
         `State` computes — so the schedule above cannot be satisfied by a node that emits the right \
         NUMBER of frames at the right times without applying anything"
    );
    assert_eq!(
        client.seqs(),
        (1..=COMMANDS as u64).collect::<Vec<_>>(),
        "answered exactly once each, in seq order"
    );
}
