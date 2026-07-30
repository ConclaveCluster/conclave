//! L5.1 **AC5 — THE DERIVATION IS EXECUTABLE** (SPEC §10 L5.1-AC5; CLAUDE.md rule 7; the DEBT-7 canary
//! precedent, `conclave-core/tests/session_liveness_clock_drift.rs::the_debt7_false_fail_line_derivation_pins_the_canary_margin`).
//!
//! > *"The drift gate binds performance; the tests bind behaviour; NOTHING bound a ratified PLAN decision to
//! > the artifact meant to implement it. `The plan says X` and `the code does X` are two different facts —
//! > until something checks them against each other, only one of them is true."*
//!
//! So `I` ([`HEARTBEAT_INTERVAL`]) and `T` ([`LINK_PROGRESS_TIMEOUT`]) are RE-DERIVED here from the recorded
//! terms every run. Edit either constant without redoing its derivation and this file reds.
//!
//! ★ COMPILE-RED at HEAD — the two constants do not exist. ★ Their required home and shape are stated
//! authoritatively in `l51_arrival_observation.rs`'s header. The INPUTS to the derivation are authenticated
//! separately by `l51_measured_terms.rs`, which compiles and passes at HEAD; read that file first, because a
//! derivation is only as good as the facts under it.
//!
//! # ★ THE INPUT TABLE IS A TAGGED ENUM, NOT AN `Option`, AND THE GATE REFUSES THE UNVERIFIED ROW ★
//!
//! Rule 5: `absent` is not `null` is not `0`, and an evidence field must NAME its states. Rule 6: a cell
//! may be GATED on only where its outcome is PHYSICS, never where it is the HYPOTHESIS — *"always ask which
//! legitimate experiment this guard forbids."* Both are mechanisms here rather than exhortations:
//! [`Input::gated_ns`] PANICS when it is asked for a value whose status is [`InputStatus::Unverified`], so
//! a future author cannot quietly bind a shipped constant to a question this rung carries OPEN.
//! `gating_a_constant_on_an_unverified_input_is_refused_by_construction` is that mechanism's own proof.
//!
//! # ★ EVERY CONSTANT NAMES WHICH **EVENT** IT RESTS ON — TLP AND RTO ARE NOT ONE "RETRANSMIT FLOOR" ★
//!
//! The kernel's counters resolved it: the leading interval is a **Tail Loss Probe** (the earliest recovery
//! attempt) and the second is the **first RTO** (the retransmit timeout). `TCPLossProbes +1` and
//! `TCPTimeouts +4` account for all 5 retransmits with no residual — `l51_measured_terms.rs` re-derives that
//! identity. **They COINCIDE on this venue (~208 vs ~210 ms) only because loopback SRTT is microseconds**,
//! so each lands on its own floor; on a larger-SRTT venue they would be expected to diverge, and nobody has
//! measured that. Therefore:
//!
//!  * the table below carries [`RTO_FLOOR`] and [`TLP_FLOOR`] as **two `Measured` rows**, never one;
//!  * every gating clause takes its value from the **RTO** — the timeout that governs a repair, and the
//!    SLOWER of the two, so the bound cannot be shaved by deriving against the faster mechanism. The TLP
//!    appears only to prove that ordering, never as a value a bound rests on;
//!  * ***"first retransmit"* is never written as *"RTO elapsed"*** — not in a name, a comment, or a message;
//!  * and the **coincidence itself is the UNVERIFIED row** ([`TLP_AND_RTO_COINCIDE_OFF_LOOPBACK`]), so the
//!    rule-6 gate has a live subject and the derivation is structurally prevented from coming to rest on a
//!    property of the venue it was measured on.
//!
//! # What this file does NOT bind, stated so nobody mistakes silence for coverage
//!
//! **`I` is bound from ABOVE (through `T`) and, apart from one physics floor, NOT from below.** SPEC §10
//! carries the consult's opening `I ≈ 100 ms` as **OPEN, not ratified**, precisely because it sits BELOW
//! both measured network floors — so *"is `I` too fast?"* is the rung's open QUESTION, and a guard that
//! answered it here would delete the finding either way it was written. What is gated is the one physics
//! floor (`I` must exceed the sender's own duty-cycle resolution, or it is not an interval) and the
//! RELATION `T` must hold to `I` whatever `I` turns out to be.
//!
//! ★ The MEASURED mutation matrix for the whole L5.1 suite lives in ONE place: the header of
//! `l51_arrival_observation.rs`. It is deliberately not restated here so the two cannot drift.

mod l51_support;

use conclave_core::liveness::{HEARTBEAT_INTERVAL, LINK_PROGRESS_TIMEOUT};

use l51_support::{HEARTBEAT_STEP, SILENCE_STEPS};

/// What KIND of fact an input to the derivation is. A non-defaulting tagged enum that NAMES its states, so
/// *"a measurement"*, *"a consequence of shipped constants"* and *"a question nobody has answered"* can
/// never collapse into one indistinguishable number (rule 5).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum InputStatus {
    /// Established by a probe against a real producer, with a transcript and a positive control.
    Measured,
    /// A consequence of constants this repo ships, re-derivable from them and re-derived by
    /// `l51_measured_terms.rs`.
    Derived,
    /// Carried OPEN. A shipped constant may NOT be gated on it (rule 6) — only disclosed.
    Unverified,
}

/// One input to the `I`/`T` derivation, with its status attached at the point of use rather than in prose.
struct Input {
    /// What it is, for the failure message.
    name: &'static str,
    /// Its value in nanoseconds.
    nanos: u64,
    /// What KIND of fact it is.
    status: InputStatus,
    /// Where it came from — the provenance a reader needs before believing the number.
    provenance: &'static str,
}

impl Input {
    /// The value, for use in a GATING assertion.
    ///
    /// # Panics
    /// Panics if the input's status is [`InputStatus::Unverified`]. This is rule 6 as a MECHANISM: gating a
    /// shipped constant on an unanswered question deletes the refutation that answering it might produce,
    /// and an exhortation not to do it is exactly the kind of rule this repo has already watched fail.
    fn gated_ns(&self) -> u64 {
        assert_ne!(
            self.status,
            InputStatus::Unverified,
            "★ RULE 6. ★ `{}` is UNVERIFIED ({}), so no shipped constant may be GATED on it — only \
             DISCLOSED. Gating on a hypothesis deletes the refutation, which is the single most valuable \
             result an experiment can produce. If this input has since been resolved, change its STATUS \
             deliberately (a diff a reviewer sees) rather than reading past it here",
            self.name,
            self.provenance
        );
        self.nanos
    }
}

/// ★ MEASURED. ★ The **RTO** floor — the retransmit TIMEOUT, i.e. the first interval of the ×2 backoff
/// ladder — at the worst (largest) end of the two recorded captures. THE value every gating clause here
/// takes, because it is the timeout that governs a repair and the slower of the two network mechanisms.
const RTO_FLOOR: Input = Input {
    name: "the TCP RTO floor (the retransmit timeout)",
    nanos: 215_000_000,
    status: InputStatus::Measured,
    provenance: "the FIRST interval of the x2 ladder in two captures (215 / 210 ms), attributed by the \
                 kernel's own counters: TCPLossProbes +1 and TCPTimeouts +4 account for all 5 retransmits \
                 with no residual. NOT ss -ti's rto: field, which is REFUTED as an instrument",
};

/// ★ MEASURED — A DIFFERENT MECHANISM. ★ The **TLP** floor: the earliest recovery attempt, the LEADING
/// interval that precedes the RTO ladder. Carried as its own row so it can never be folded into a single
/// "retransmit floor", and READ here only to prove the ordering — no bound is ever taken against it.
const TLP_FLOOR: Input = Input {
    name: "the Tail Loss Probe floor (the earliest recovery attempt)",
    nanos: 213_000_000,
    status: InputStatus::Measured,
    provenance: "the LEADING interval in two captures (213 / 208 ms), ~1% below the first RTO rather than \
                 half of it; attributed by TCPLossProbes +1 in the same capture as the RTO ladder",
};

/// ★ DERIVED. ★ One clock-refresh window of the shipped backoff ladder — the detector's own resolution,
/// at its SHORTEST. Retained for the ratio that states the rung's finding (ours dominates the network); it
/// is deliberately NOT the term the `T` bound rests on — see [`WORST_REFRESH_WINDOW`].
const DETECTOR_CADENCE: Input = Input {
    name: "the detector's own idle cadence (derived, shortest)",
    nanos: 985_000_000,
    status: InputStatus::Derived,
    provenance: "CLOCK_REFRESH_CYCLES = 1024 over the backoff ladder (10 spins, 20 yields, park 1 µs \
                 doubling to a 1 ms cap); re-derived AND re-measured by l51_measured_terms.rs",
};

/// ★ MEASURED — and the term the `T` bound must rest on, because a bound takes the WORST case. ★ One
/// clock-refresh window at the LONGEST value observed anywhere: **1.32 s** on the macOS dev box, against
/// 1.05–1.08 s on the runc/gVisor container venues (`MAX_STALLED_ABORT_CYCLES`'s `cadence-backoff` table)
/// and 985 ms DERIVED from the ladder.
///
/// **Taking the largest is the conservative direction and the reason is directional:** over-stating this
/// term only DELAYS a verdict, while under-stating it EVICTS A HEALTHY MEMBER. Using the derived 985 ms —
/// the SHORTEST of the three — is exactly the error FIND-1-3 found in this file.
///
/// ★ THE CONTAINER FIGURES COME FROM `max_read_gap_ns`, NOT `cycle_cost_ns` — the instrument matters. ★
/// `cycle_cost_ns` is computed from an integer `iterations_per_sec` and is therefore QUANTIZED: it is
/// byte-identical across all 18 runc records, and **a field that cannot vary confirms nothing** (the
/// "observed twice independently" trap, one level up). `max_read_gap_ns` is the largest observed gap
/// between consecutive clock samples — i.e. the worst cadence window actually observed, which is precisely
/// the quantity `T` rests on.
///
/// ★ FIND-4-8 — THIS ROW WAS `Measured` ON AN UNRECORDED DEV-BOX OBSERVATION, WHICH IS THE RULE-8 SHAPE. ★
/// It carried **1.32 s**, sourced to *"the macOS dev box"*. **D10 rules the dev laptop OUT as an
/// authoritative measurement venue** and **D3 requires every recorded number to name its harness,
/// environment and run artifact** — 1.29–1.32 s names none, and `l51_measured_terms.rs` bounds that quantity
/// only from BELOW (900 ms), so the figure is recorded nowhere. The direction was conservative, so it was
/// never a correctness risk; **the `Measured` LABEL was the defect.** Re-based on the COMMITTED, CITABLE
/// container figures instead of re-labelling, because a bound is more useful resting on evidence than on an
/// anecdote.
///
/// **The re-base does not lose coverage, and that is checked rather than hoped:** the resulting minimum is
/// `2 × 1.08 + 3 × 0.215 = 2.805 s`, which still exceeds the dev box's own healthy idle gap of
/// `2 × 1.32 = 2.64 s`. And what actually binds THIS box at run time is not a constant at all — it is
/// `l51_measured_terms.rs`'s live gate `measured < LINK_PROGRESS_TIMEOUT` (FIND-C-1), which sees whatever
/// window the machine in front of you really produces. The citable constant feeds the derivation; the live
/// gate covers the venue.
///
/// *(The dev-box observation is retained here as an OBSERVATION — D3's "unarchived, magnitude only" label,
/// the same one `MAX_STALLED_ABORT_CYCLES` uses — and it parameterises nothing.)*
const WORST_REFRESH_WINDOW: Input = Input {
    name: "one clock-refresh window at its LONGEST measured value",
    nanos: 1_080_000_000,
    status: InputStatus::Measured,
    provenance: "ENVELOPE §1d container venues via max_read_gap_ns, n=9 per arm — runc cpu:1 \
                 1.0792-1.0805 s, runc cpu:0.5 1.0789-1.0809 s, gVisor cpu:1 1.0955-1.0993 s, gVisor \
                 cpu:0.5 1.0944-1.1030 s; quota-invariant to <0.4% because the loop is park-dominated \
                 (0.26% duty) and a wall-clock sleep spends no quota. NOT cycle_cost_ns, which is \
                 quantized and cannot vary. The dev box observes 1.29-1.32 s but is D10-excluded and D3-\
                 unrecorded, so it is an OBSERVATION (magnitude only) and is not the value taken",
};

/// ★ FIND-1-3's ROOT SHAPE, GUARDED AT COMPILE TIME. ★ The window the `T` bound rests on must be the
/// LONGEST MEASURED value, strictly above the SHORTEST DERIVED one. If the two are ever made equal, the
/// bound has silently been re-based onto the derived figure — the exact substitution that let a `T` of
/// 1.5 s pass every clause in this file while breaking the rung on the container venue
/// (`2 × 1.05 s = 2.1 s > 1.5 s` ⇒ every healthy idle member falsely excluded at once).
///
/// A pure-constant ordering, so it refuses to BUILD rather than waiting to be run — the same form, and for
/// the same reason, as the `RTO >= TLP` ordering in `l51_measured_terms.rs`. Over-stating this term only
/// delays a verdict; under-stating it evicts a healthy member, so the asymmetry is the whole argument.
const _: () = assert!(
    WORST_REFRESH_WINDOW.nanos > DETECTOR_CADENCE.nanos,
    "the `T` bound's refresh window has been re-based onto the DERIVED (shortest) cadence instead of the \
     LONGEST MEASURED one — FIND-1-3's root shape, which admits a timeout that falsely excludes every \
     healthy idle member simultaneously"
);

/// ★ DERIVED. ★ The follower's own worst duty-cycle wait — its resolution as a heartbeat SENDER.
const SENDER_PARK_CAP: Input = Input {
    name: "the follower's maximum idle park",
    nanos: 1_000_000,
    status: InputStatus::Derived,
    provenance: "idle.rs DEFAULT_PARK_MAX_NS = 1 ms, the cap of the hard-wired backoff() ladder the \
                 FollowerNode runs; bounded from below by l51_measured_terms.rs's measured window",
};

/// ★ UNVERIFIED, and deliberately so — the row that REPLACED the resolved TLP-versus-RTO question. ★ That
/// the two mechanisms stay within ~1% of each other OFF loopback. They coincide on the measured venue only
/// because its SRTT is microseconds, so each lands on its own floor; a venue with a real SRTT would be
/// expected to separate them, and nobody has measured one. Nothing may be gated on it — which is precisely
/// why the two floors above are two rows and the bounds below take the RTO explicitly.
const TLP_AND_RTO_COINCIDE_OFF_LOOPBACK: Input = Input {
    name: "the claim that the TLP and the RTO floors also coincide off loopback",
    nanos: 215_000_000,
    status: InputStatus::Unverified,
    provenance: "both captures are loopback, where SRTT is microseconds and each mechanism lands on its own \
                 floor (~208-213 vs ~210-215 ms). The TLP is SRTT-derived and the RTO is not, so on a venue \
                 with a real SRTT they would be expected to diverge — an expectation, not a measurement",
};

/// PROVES (**AC5**): the progress timeout `T` clears the measured **RTO** floor and the detector's own
/// cadence, by a derivation that fails the moment either input or `T` itself is edited alone.
///
/// THE DERIVATION, and it names its EVENT in every clause:
///
///  * **`T > the measured RTO floor`** — the retransmit TIMEOUT, not the earliest recovery attempt. SPEC
///    §10: *"a progress timeout below the measured floor MANUFACTURES the failures it detects"* — one
///    dropped segment would evict a healthy follower, and at n=3 that is a self-inflicted majority loss.
///    Taken at the WORST (largest) end across both captures (215 ms), because the optimistic end would
///    shave the margin by the measurement's own width.
///  * **The RTO, not the TLP, and that choice is load-bearing.** A lost heartbeat may be recovered by the
///    Tail Loss Probe — but a TLP can itself be lost, and the RTO is the timeout that GOVERNS the repair.
///    It is also the SLOWER of the two, so deriving against it is the conservative direction; deriving
///    against the TLP would silently shave ~2 ms of margin today and an unknown amount on a venue where the
///    two do not coincide. The ordering `RTO >= TLP` is asserted below so a future author cannot swap the
///    rows and get the weaker bound by accident.
///  * ★ **`T >= 2 × the WORST refresh window + 3 × the RTO floor`** — the clause FIND-1-3 replaced, and
///    both multipliers are derived. ★
///
///    **The `2 ×` is the healthy IDLE beat gap.** A follower can only notice that `I` elapsed at ITS
///    cadence sample, and the leader can only evaluate a deadline at ITS OWN — two windows that are
///    INDEPENDENTLY PHASED. So a perfectly healthy idle peer's observed gap between anchor refreshes runs
///    to `follower_window + leader_window`. A `T` below that **falsely excludes every idle member at once**,
///    and at n ≥ 3 the survivors fall below `k` ⇒ estimate 0 ⇒ total commit stall on a healthy cluster.
///
///    **The window is taken at its LONGEST measured value, not its derived shortest** ([`WORST_REFRESH_WINDOW`]).
///    This is the exact hole FIND-1-3 opened: the previous clause used `1 × 985 ms` where the hazard needs
///    `2 ×` the longest measured window — and it admitted `T = 1.5 s`, which breaks the rung on the
///    container venue (`2 × 1.05 = 2.1 s > 1.5 s`).
///
///    **The `3 ×` is a GEOMETRIC sum, not three attempts.** Tolerating two consecutive losses costs
///    `RTO + 2·RTO` because RTO backoff **DOUBLES** — the ×2 ladder
///    `both_recorded_captures_show_a_doubling_rto_ladder_behind_a_non_doubling_leading_probe` asserts. So
///    it is `215 + 430 = 645 ms`, and writing it as `2 × 215 = 430 ms` under-counts the margin by 215 ms by
///    forgetting the very doubling this suite proves.
///
///    `2 × 1080 + 3 × 215 = 2 805 ms` is the floor of the floor, DERIVED, not chosen — and it still
///    exceeds the dev box's own `2 × 1.32 = 2.64 s` healthy gap, which FIND-4-8's re-base checks rather
///    than assumes.
///
/// ANTI-FAKE: every input is read through [`Input::gated_ns`], so the derivation cannot silently come to
/// rest on the UNVERIFIED venue-coincidence row; and the inputs are the same constants
/// `l51_measured_terms.rs` re-derives and re-measures against the shipped ladder and the kernel's own
/// counters, so none can drift out from under this bound.
///
/// ★ **THE CLAUSE BINDS THE PARAMETER, NOT THE PROSE — WHICH IS THE WHOLE OF RULE 7.** ★ An earlier version
/// of this test disclosed in its docstring that it was *"a floor under the floor"*, weaker than the real
/// derivation. That disclosure was honest and it was **not a substitute for the clause**: AC5's deliverable
/// is the BINDING, and a test that accepts a `T` which breaks the design does not deliver it however
/// candidly it says so. The single dominant term of a ratified parameter must not be bound by a sentence.
#[test]
fn the_progress_timeout_clears_the_measured_rto_floor_and_the_detectors_own_cadence() {
    let timeout_ns = LINK_PROGRESS_TIMEOUT.as_nanos() as u64;
    let floor_ns = RTO_FLOOR.gated_ns();

    assert!(
        floor_ns >= TLP_FLOOR.gated_ns(),
        "★ THE BOUND MUST REST ON THE SLOWER MECHANISM. ★ The RTO floor ({floor_ns} ns) is below the Tail \
         Loss Probe floor ({} ns), so the two rows have been swapped or mis-attributed. The TLP is the \
         EARLIEST recovery attempt and the RTO is the timeout that governs a repair — deriving `T` against \
         the TLP takes the faster of two DIFFERENT mechanisms and shaves the margin, by ~2 ms on this venue \
         and by an unmeasured amount on any venue where they do not coincide",
        TLP_FLOOR.gated_ns()
    );

    assert!(
        timeout_ns > floor_ns,
        "★ A PROGRESS TIMEOUT BELOW THE MEASURED RTO FLOOR MANUFACTURES THE FAILURES IT DETECTS. ★ \
         LINK_PROGRESS_TIMEOUT is {timeout_ns} ns, at or below the MEASURED RTO floor of {floor_ns} ns \
         ({}). One dropped segment then evicts a healthy follower, and at n=3 that is a self-inflicted \
         majority loss — the restart-storm shape of the L10 obligation, arriving early and self-inflicted",
        RTO_FLOOR.provenance
    );

    // ★ FIND-1-3. ★ The healthy IDLE beat gap (2 x the WORST window, independently phased) plus two
    // consecutive losses repaired under DOUBLING backoff (RTO + 2*RTO). Both multipliers are derived in
    // this test's docstring; the window is the LONGEST measured, never the shortest derived.
    let window_ns = WORST_REFRESH_WINDOW.gated_ns();
    let healthy_idle_beat_gap_ns = 2 * window_ns;
    let two_losses_ns = floor_ns + 2 * floor_ns;
    let derived_minimum = healthy_idle_beat_gap_ns + two_losses_ns;
    assert!(
        timeout_ns >= derived_minimum,
        "★ THE DERIVED MARGIN, NOT A CHOSEN ONE (FIND-1-3). ★ LINK_PROGRESS_TIMEOUT is {timeout_ns} ns, \
         below the {derived_minimum} ns this rung's own MEASURED terms imply.\n  \
         healthy idle beat gap = 2 x {window_ns} ns = {healthy_idle_beat_gap_ns} ns — a follower notices `I` \
         only at ITS cadence sample and the leader evaluates only at ITS OWN, and the two windows are \
         INDEPENDENTLY PHASED, so a perfectly healthy idle peer's observed gap runs to two of them. A `T` \
         below this falsely excludes EVERY idle member simultaneously; at n >= 3 the survivors fall below \
         `k`, the estimate is 0, and a healthy cluster stalls commit permanently.\n  \
         two consecutive losses = {floor_ns} + 2 x {floor_ns} = {two_losses_ns} ns — RTO backoff DOUBLES \
         (the x2 ladder this suite asserts), so two attempts cost THREE times the base, not twice.\n  \
         If the timeout is meant to be shorter, the thing to change is our IDLE STRATEGY — the window is \
         the dominant term and it is ours (a D13 question the drift gate arbitrates), not the network"
    );
    // The superseded clause `T >= DETECTOR_CADENCE + RTO` (1 200 ns-scale) is strictly implied by the bound
    // above at these constants and is deliberately NOT re-asserted: a clause that cannot fail independently
    // reads as a check and is a tautology (rule 1 — the same defect this file already fixed once, at the
    // dominance assertion in `l51_measured_terms.rs`). `DETECTOR_CADENCE` keeps its row in the input table
    // because the rung's FINDING — ours dominates the network — is stated as a ratio against it.
}

/// PROVES (**AC5**, the relation between the two constants): `T` covers one whole heartbeat interval PLUS
/// one **RTO-governed** repair, so a SINGLE lost heartbeat can never evict a healthy member.
///
/// THE DERIVATION, with its event named: a peer heartbeats every `I`. If one heartbeat is lost to a dropped
/// segment, the recovery is attempted at the TLP and GOVERNED by the RTO — and since the probe can itself be
/// lost, the interval a bound may rely on is the RTO. So the earliest the leader can RELY on seeing anything
/// from that peer is `I + RTO floor`, and `T < I + RTO` evicts a perfectly healthy member on one dropped
/// packet: the same manufactured failure as a sub-floor `T`, arriving through the heartbeat arm instead of
/// directly.
///
/// ANTI-FAKE — this is the clause that makes the two constants a PAIR rather than two independent numbers.
/// Raising `I` without raising `T` reds here; lowering `T` without lowering `I` reds here. That is exactly
/// the rule-7 hazard: a ratified parameter and the artifact implementing it are two different facts until
/// something checks them against each other. Tolerating more than one lost heartbeat is a stricter DESIGN
/// choice and is deliberately not gated — the one-loss bound is the part that is physics.
#[test]
fn the_progress_timeout_covers_a_heartbeat_interval_plus_one_rto_governed_repair() {
    let timeout_ns = LINK_PROGRESS_TIMEOUT.as_nanos() as u64;
    let interval_ns = HEARTBEAT_INTERVAL.as_nanos() as u64;
    let floor_ns = RTO_FLOOR.gated_ns();

    assert!(
        interval_ns > 0,
        "HEARTBEAT_INTERVAL must be a positive interval — a zero interval is a per-cycle flood, which is \
         the peer-controlled cycle-rate channel L5.0's security fix closed"
    );
    assert!(
        timeout_ns >= interval_ns + floor_ns,
        "★ ONE LOST HEARTBEAT MUST NOT EVICT A HEALTHY MEMBER. ★ LINK_PROGRESS_TIMEOUT is {timeout_ns} ns \
         but HEARTBEAT_INTERVAL + the measured RTO floor is {} ns ({interval_ns} + {floor_ns}). A heartbeat \
         lost to a dropped segment is PROBED for at the TLP and GOVERNED by the RTO — and the probe can \
         itself be lost — so a timeout below their sum measures the NETWORK's packet loss and reports it as \
         the PEER's death. The two constants are a PAIR: neither may be edited alone",
        interval_ns + floor_ns
    );
}

/// PROVES (**AC5**, the one physics floor under `I`): the heartbeat interval exceeds the SENDER's own
/// duty-cycle resolution, so it is an interval rather than a description of the follower's park.
///
/// THE DERIVATION: `FollowerNode` runs a hard-wired `IdleStrategy::backoff()` whose park caps at 1 ms, so a
/// fully idle follower notices that `I` elapsed no sooner than its own current park. An `I` at or below
/// that cap is not a cadence the follower can hold — the ladder is, and the heartbeat rate becomes a
/// property of the sender's idle strategy rather than of the design.
///
/// ★ AND THE CEILING — L51-W1, THE PREMISE THE `T` BOUND SPENDS ITS WHOLE ARGUMENT ON. ★ `I` must be at or
/// below ONE refresh window. The follower can only act on its clock at a cadence sample, so the beat period
/// it actually HOLDS is `ceil(I / window) × window`: **an `I` above one window ALIASES to two.** That is not
/// a tuning preference, it is the premise under
/// `the_progress_timeout_clears_the_measured_rto_floor_and_the_detectors_own_cadence`'s `2 × window` term —
/// which is derived from *"a follower notices `I` at ITS sample and the leader evaluates at ITS OWN"*, true
/// only while a beat fits in one window. At `I = 1.5 s` the follower beats once per TWO windows, the healthy
/// idle gap becomes THREE (`3 × 1.32 = 3.96 s`), and `3.96 + 0.645 = 4.605 s` exceeds the shipped `T = 4 s`
/// — healthy peers falsely excluded, with the `T` clause itself still green because it never knew.
///
/// ★ **THE CEILING TAKES THE SHORTEST WINDOW WHERE THE `T` FLOOR TAKES THE LONGEST, AND THE ASYMMETRY IS
/// NOT AN INCONSISTENCY.** ★ Both take the value that makes the constraint TIGHTEST, which is what a bound
/// means: a FLOOR under `T` must survive the longest window a venue produces, and a CEILING over `I` must
/// survive the shortest, because a short window is what makes a given `I` alias. Using
/// [`WORST_REFRESH_WINDOW`] here would admit an `I` that aliases on every venue faster than the dev box.
///
/// ★ WHAT IS STILL DELIBERATELY NOT GATED. ★ SPEC §10 carries `I ≈ 100 ms` as **OPEN, not ratified**,
/// because it sits BELOW both measured network floors — the TLP (the earliest a loss can even be probed
/// for) and the RTO (the timeout that governs the repair) — so heartbeating faster than a loss can be
/// repaired may add traffic without adding detection speed. That is the rung's open QUESTION, so a guard
/// asserting `I >= either floor` would gate on the hypothesis and delete the finding (rule 6). Both bounds
/// below are physics — the sender's resolution and the sender's aliasing point; the question stays a
/// question in between them.
#[test]
fn the_heartbeat_interval_sits_between_the_senders_resolution_and_one_refresh_window() {
    let interval_ns = HEARTBEAT_INTERVAL.as_nanos() as u64;
    let park_cap_ns = SENDER_PARK_CAP.gated_ns();
    let shortest_window_ns = DETECTOR_CADENCE.gated_ns();

    assert!(
        interval_ns <= shortest_window_ns,
        "★ AN `I` ABOVE ONE REFRESH WINDOW ALIASES TO TWO (L51-W1). ★ HEARTBEAT_INTERVAL is {interval_ns} ns, \
         above one refresh window at its SHORTEST ({shortest_window_ns} ns). A follower acts on its clock \
         only at a cadence sample, so the beat period it can HOLD is `ceil(I / window) × window` — an `I` \
         between one and two windows produces a beat every TWO. That breaks the premise the `T` bound rests \
         on: its `2 × window` healthy-idle-gap term becomes `3 × window`, and `3 × 1.32 + 0.645 = 4.605 s` \
         exceeds the shipped `T = 4 s`, so healthy peers are falsely excluded while every OTHER clause in \
         this file stays green. The SHORTEST window is taken because a short window is what makes a given \
         `I` alias — the mirror of the `T` floor taking the LONGEST"
    );

    assert!(
        interval_ns > park_cap_ns,
        "HEARTBEAT_INTERVAL is {interval_ns} ns, at or below the follower's own maximum idle park \
         ({park_cap_ns} ns, {}). An idle follower cannot notice an interval shorter than its current park, \
         so the heartbeat rate would be set by the idle ladder rather than by this constant — the constant \
         would be describing the sender instead of governing it",
        SENDER_PARK_CAP.provenance
    );
}

/// PROVES (rule 7, the other direction — a ratified constant must stay inside the range its OWN oracle
/// covers): `T` is small enough that the behavioural arm in `l51_progress_timeout.rs` actually reaches it.
///
/// ANTI-FAKE — ★ THIS IS THE CLAUSE THAT STOPS A TIMEOUT FROM BEING TRUE BUT UNASSERTED. ★ Every other
/// bound in this file is a LOWER bound, so a `T` of an hour satisfies them all — and would satisfy them
/// while no executable oracle in the suite could ever observe it fire.
/// `a_link_whose_frames_stopped_leaves_the_quorum_bag_once_the_progress_timeout_elapses` drives
/// `SILENCE_STEPS x HEARTBEAT_STEP` of logical time, so a `T` at or above that span turns the rung's only
/// behavioural existence proof into a test that passes on a technicality. The two facts — *"the constant is
/// T"* and *"the behaviour is proven at T"* — are checked against each other here.
///
/// A `T` above this span is a FINDING, not a number to widen: a container liveness detector whose progress
/// timeout exceeds five minutes has abandoned the rolling-restart / reschedule / drain transients (measured
/// at 50–89 ms under a CFS quota, 167–224 ms under gVisor) the whole rung exists to survive.
#[test]
fn the_progress_timeout_stays_inside_the_span_its_behavioural_oracle_drives() {
    let timeout = LINK_PROGRESS_TIMEOUT;
    let oracle_span = HEARTBEAT_STEP * SILENCE_STEPS as u32;
    assert!(
        timeout < oracle_span,
        "LINK_PROGRESS_TIMEOUT is {timeout:?}, at or above the {oracle_span:?} of logical time \
         `l51_progress_timeout.rs` drives — so the rung's only behavioural existence proof can never watch \
         it fire, and `the timeout works` would rest on this arithmetic file alone. Either the constant is \
         wrong for a container detector, or the oracle's schedule must be extended deliberately (and paid \
         for in test time) rather than the constant accepted unasserted"
    );
}

/// PROVES (rule 6, as a MECHANISM rather than an exhortation): asking the derivation for a value it may not
/// gate on is refused by construction.
///
/// ANTI-FAKE: rule 1's own lesson is that a principle you must REMEMBER is not a control — rule 1 was
/// violated four more times by the author who wrote it down. So the refusal is executable. Without this
/// test the refusal itself would be untested code: a `gated_ns` whose assertion was accidentally inverted
/// (or deleted) would silently start admitting the UNVERIFIED row, and every bound above would quietly come
/// to rest on the unmeasured claim that the two network mechanisms coincide off loopback.
///
/// *(Its subject CHANGED when the kernel counters resolved the TLP-versus-RTO question: the mechanism is the
/// same, the open claim underneath it is not. That is the intended lifecycle of this gate — it needs a live
/// subject, and a rung that has run out of open claims should delete the gate deliberately rather than point
/// it at a resolved one.)*
#[test]
#[should_panic(expected = "RULE 6")]
fn gating_a_constant_on_an_unverified_input_is_refused_by_construction() {
    let _ = TLP_AND_RTO_COINCIDE_OFF_LOOPBACK.gated_ns();
}

/// PROVES (**AC5**, *"names each input's status"*): the derivation's input table is complete, every row
/// carries provenance, the two network mechanisms are carried SEPARATELY, and the open claim is still
/// carried as UNVERIFIED.
///
/// ANTI-FAKE: an input table nothing checks decays into prose. The `Unverified` assertion is a TRIPWIRE in
/// the same sense as a pinned baseline digest — if the venue-coincidence claim is genuinely measured, this
/// test reds and the resolution lands as a deliberate, reviewable status change carrying its transcript,
/// rather than as a row that quietly became `Measured` because someone was confident. **This tripwire has
/// already fired once and worked**: the row it replaced said *"the first recorded interval is a true RTO"*,
/// and the kernel counters answered it. Provenance is asserted non-empty on every row because a status
/// without a source is a label, not a fact (rule 8).
#[test]
fn every_input_to_the_l51_derivation_names_its_status_and_its_provenance() {
    let inputs = [
        &RTO_FLOOR,
        &TLP_FLOOR,
        &DETECTOR_CADENCE,
        &WORST_REFRESH_WINDOW,
        &SENDER_PARK_CAP,
        &TLP_AND_RTO_COINCIDE_OFF_LOOPBACK,
    ];
    for input in inputs {
        assert!(
            !input.provenance.is_empty(),
            "the input `{}` carries a status with no provenance — a status without a source is a label, \
             not a fact (rule 8)",
            input.name
        );
        assert!(input.nanos > 0, "the input `{}` has no value", input.name);
    }
    assert_eq!(
        TLP_AND_RTO_COINCIDE_OFF_LOOPBACK.status,
        InputStatus::Unverified,
        "both captures are LOOPBACK, so the two mechanisms coinciding there is a property of the venue and \
         not a measured fact about any other one. It must stay UNVERIFIED until a larger-SRTT venue is \
         probed. If that has been done, change this row deliberately, with the transcript — a row that \
         quietly becomes Measured because someone grew confident is exactly the unauthenticated premise \
         rule 8 exists to catch"
    );
    assert_eq!(
        RTO_FLOOR.status,
        InputStatus::Measured,
        "the RTO floor is MEASURED this rung, not imported — the documented RTO_MIN 200 ms it replaced was \
         an UNVERIFIED inference and the measurement disagrees with it by ~10-15 ms"
    );
    assert_eq!(
        TLP_FLOOR.status,
        InputStatus::Measured,
        "and the Tail Loss Probe floor is MEASURED and carried as its OWN row. Folding it into the RTO — \
         one 'retransmit floor' — is the conflation the kernel counters exist to prevent: they are two \
         mechanisms with different triggers that coincide only on this venue"
    );
    assert_ne!(
        RTO_FLOOR.name, TLP_FLOOR.name,
        "the two mechanisms must be NAMED apart, so no message, comment or failure output can report one \
         as the other ('first retransmit' is not 'RTO elapsed')"
    );
    // FIND-1-3's root shape — the `T` bound resting on the SHORTEST window instead of the LONGEST — is
    // guarded at COMPILE TIME by the `const _: () = assert!(…)` beside the two rows, for the same reason
    // the mechanism ordering is: a pure-constant ordering should refuse to BUILD, not wait to be run.
    assert!(
        HEARTBEAT_INTERVAL < LINK_PROGRESS_TIMEOUT,
        "and the two shipped constants must at minimum be ordered: a heartbeat interval at or above the \
         progress timeout evicts every peer before its first heartbeat is due. \
         HEARTBEAT_INTERVAL={HEARTBEAT_INTERVAL:?}, LINK_PROGRESS_TIMEOUT={LINK_PROGRESS_TIMEOUT:?}"
    );
}
