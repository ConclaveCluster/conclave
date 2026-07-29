//! L5.0 **AC5** — the ack contract, fail-closed and mutation-proven (`deploy/l5/L5-LAYER-DESIGN.md` §5,
//! §2.4, claim-register rows 5 + 7). The DEBT-22 closure: `follower_durable` gains a PRODUCT consumer at
//! L5, so the position an untrusted peer puts on the wire must be validated as a **frame BOUNDARY**, not
//! merely as a number in range.
//!
//! # What was RED against the L4.1b tip, and what is a REGRESSION GUARD
//!
//! This file compiles against the L4.1b tip — it names no new symbol — so every failure is an assertion
//! failure with a readable message. Two of its five tests were RED against that tip; three were GREEN
//! there and must STAY green (they are the shipped guards this slice TIGHTENS but must never remove —
//! rule 1b). The two RED ones ship GREEN from L5.0 on; the column below is the state AT THE L4.1b TIP.
//!
//! | test | at the L4.1b tip |
//! |---|---|
//! | `an_ack_landing_one_byte_off_a_frame_boundary_fails_the_link_closed` | **RED** — `ack_poll` has no boundary check, so `73` is accepted and the link stays open |
//! | `an_ack_below_the_position_the_follower_joined_at_is_refused` | **RED** — `follower_durable` starts at 0 regardless of the JOIN position, so an ack below it is accepted |
//! | `a_multi_frame_boundary_advance_is_accepted_and_a_repeat_of_it_is_too` | GREEN (the differential control) |
//! | `the_shipped_ack_guards_still_refuse_a_non_zero_term_a_beyond_sent_position_and_a_rewind` | GREEN (the three shipped clauses — must survive) |
//! | `a_long_run_of_boundary_acks_is_accepted_frame_by_frame_and_the_frontier_tracks_them` | GREEN (the cursor over many advances) |
//!
//! ★ The MEASURED mutation matrix for the whole L5.0 suite — including rows **D** (a walk-from-ZERO
//! validator reds the JOIN-position arm ALONE) and **E** (no boundary check at all — **the L4.1b tip**,
//! NOT the shipped tree; reds both boundary arms) — lives in ONE place: the header of
//! `l5_three_node_quorum.rs`. Deliberately not restated here so the two cannot drift.
//!
//! # ★ The honest scope of the boundary check (claim-register row 5 — do NOT over-claim this) ★
//!
//! A mid-frame ack is a **contract violation**, NOT a commit-safety hazard. Worked: if commit landed
//! mid-frame inside `[B_i, B_i+1)`, `poll_apply(limit = commit)` applies only frames WHOLLY within it —
//! i.e. up to `B_i` — and the follower demonstrably holds at least `B_i` bytes, so the committed prefix
//! IS replicated. The effect is **under**-commit (conservative), never over-commit. The check's value is
//! fail-closed peer discipline plus premise (i) of claim-register row 4 (acks are boundaries, which is
//! what makes majority-of-byte-positions equivalent to majority-of-entry-indices). It is stated this way
//! deliberately: the opposite rationale would be a FALSE one, and a false rationale is worse than no
//! check at all (CLAUDE.md rule 1).
//!
//! # ★ The cost claim this file does NOT assert (stated so nobody believes it does) ★
//!
//! Claim-register row 7 says the boundary check can be **O(1) amortized** via a per-link
//! `validated_boundary` cursor seeded at the JOIN position and walked forward. This file pins the
//! cursor's OBSERVABLE semantics — it accepts a legitimate multi-frame advance, accepts a repeat,
//! refuses a position one byte off a boundary, and refuses a position below the JOIN — and pins that it
//! stays correct across a long run of advances. It does **not** assert the amortization: distinguishing
//! an amortized cursor from a walk-from-zero validator behaviorally requires a wall-clock ratio, and a
//! timing assertion in a functional suite is a flake generator. The COST claim belongs to the Step-4.5
//! drift reviewer and the §5 forbidden-pattern trace (a re-walk on every ack is `O(frames)` on the
//! single-writer duty cycle). Recorded here as a known gap, not papered over.

mod l5_support;

use conclave_core::log::Log;
use conclave_core::replication::FollowerLink;

use l5_support::{COMMAND_FRAME_BYTES, LOG_CAPACITY, ScriptedFollower, loopback_pair, workload};

/// The BOUND on the condition wait that follows each scripted ack (see [`AckRig::await_reaction`]) —
/// an iteration count over single-threaded duty cycles, never a wall-clock wait, so nothing here can
/// flake on host speed. Generous: the wait normally exits within a handful of iterations, and the bound
/// only bites when the leader genuinely stopped consuming control frames.
const ACK_DRIVE_CYCLES: usize = 50_000;

/// Cycles driven to complete the JOIN handshake and stream the log — likewise a bounded iteration count
/// over single-threaded duty cycles, so a livelock is a loud failure and never a flake.
const STREAM_DRIVE_CYCLES: usize = 4_096;

/// A leader-side `FollowerLink` over a real loopback socket, its `Log`, and the scripted peer on the
/// other end. The peer speaks the production control codec but chooses what it acks.
struct AckRig {
    log: Log,
    link: FollowerLink,
    peer: ScriptedFollower,
}

impl AckRig {
    /// A rig whose leader log holds `frames` command frames, with the peer JOINed at
    /// `join_frames * 24` (a real frame boundary the leader validates) and the JOIN handshake consumed.
    fn new(frames: usize, join_frames: u64) -> AckRig {
        let mut log = Log::with_capacity(LOG_CAPACITY);
        for record in &workload(frames) {
            log.append(record).expect("the leader log must hold the workload");
        }
        let (leader_end, peer_end) = loopback_pair();
        let link = FollowerLink::new(leader_end);
        let peer = ScriptedFollower::join_at(peer_end, 0, join_frames * COMMAND_FRAME_BYTES);
        let mut rig = AckRig { log, link, peer };
        rig.drive(STREAM_DRIVE_CYCLES);
        assert!(
            rig.link.is_joined(),
            "the leader must have accepted the REPL_JOIN at frame {join_frames} — the rig's own setup"
        );
        rig
    }

    /// Append `frames` more command frames to the leader log WITHOUT streaming them (so
    /// `append_position` runs ahead of `follower_sent` — the one-variable seam for the beyond-sent arm).
    fn append_unstreamed(&mut self, frames: usize) {
        for record in &workload(frames) {
            self.log
                .append(record)
                .expect("the leader log must hold the extra frames");
        }
    }

    /// Drive `cycles` leader duty iterations (stream + consume control frames) and pump the peer.
    fn drive(&mut self, cycles: usize) {
        for _ in 0..cycles {
            self.link.replicate_poll(&self.log);
            self.link.ack_poll(&self.log);
            self.peer.pump();
        }
    }

    /// Assert the peer has received the whole streamed range (so a refusal below is attributable to the
    /// ack's CONTENT and not to a link that never streamed).
    fn assert_streamed_to(&self, position: u64) {
        assert_eq!(
            self.peer.received(),
            position,
            "the leader must have streamed the log to {position} before the ack under test — otherwise \
             a refusal is a link that never came up rather than a rejected ack"
        );
    }

    /// Drive leader duty cycles until the leader has VISIBLY reacted to the ack just sent — its
    /// observed durable frontier reached `position`, or the link failed closed — bounded by
    /// [`ACK_DRIVE_CYCLES`].
    ///
    /// ★ MEASURED, not assumed: a fixed-count drive RACES loopback delivery. ★ An earlier draft drove
    /// four cycles after each ack; the 512-ack run failed at frame 3 with the frontier exactly one
    /// boundary behind, because the bytes were not yet readable when those four `read`s ran. A fixed
    /// count is a flake generator; a CONDITION wait with a bound is not, and it keeps a leader that
    /// never consumes a control frame a LOUD failure rather than a hang. When neither condition is
    /// reached the wait simply returns — the CALLER's assertion is what reports it, and its message is
    /// the one a reader needs (an ack that neither advances the frontier nor closes the link has been
    /// silently SKIPPED, which §9 forbids outright).
    fn await_reaction(&mut self, position: u64, stream: bool) {
        for _ in 0..ACK_DRIVE_CYCLES {
            if stream {
                self.link.replicate_poll(&self.log);
            }
            self.link.ack_poll(&self.log);
            self.peer.pump();
            if self.link.is_closed() || self.link.follower_durable() == position {
                return;
            }
        }
    }

    /// Send `REPL_ACK{term, position}` verbatim and let the leader react to it.
    fn ack_raw(&mut self, term: u64, position: u64) {
        self.peer.ack_raw(term, position);
        self.await_reaction(position, true);
    }

    /// Send an honest-term `REPL_ACK{0, position}` and let the leader react to it.
    fn ack(&mut self, position: u64) {
        self.ack_raw(0, position);
    }

    /// Send `REPL_ACK{0, position}` and consume it WITHOUT running the send duty — so `follower_sent`
    /// stays where it was. Required by the beyond-sent arm: a single `replicate_poll` streams up to
    /// `MAX_REPL_BURST` (64 KiB) in one write, so driving the full cycle would ship the un-streamed
    /// frames first and the ack under test would no longer be beyond what was sent.
    fn ack_without_streaming(&mut self, position: u64) {
        self.peer.ack_raw(0, position);
        self.await_reaction(position, false);
    }
}

/// PROVES (**AC5**, the boundary half — RED against the L4.1b tip): an ack whose position lands ONE
/// BYTE off a frame boundary fails the link CLOSED, and never advances the durable frontier.
///
/// ANTI-FAKE — this is a ONE-VARIABLE differential against
/// [`a_multi_frame_boundary_advance_is_accepted_and_a_repeat_of_it_is_too`]. Both offsets under test
/// (`3 * 24 + 1` and `3 * 24 - 1`) satisfy every clause the SHIPPED `ack_poll` checks: `term == 0`,
/// `position <= follower_sent` (the whole 8-frame log was streamed first, and that is asserted), and
/// `position >= follower_durable` (which is 0). So the ONLY thing that can refuse them is the boundary
/// check this slice ADDED — and nothing at the L4.1b tip did, which is exactly why the test was RED
/// there and is an existence proof rather than a re-description.
///
/// ★ WHICH MUTANT EACH DIRECTION ACTUALLY KILLS — the ratio, written out, because the previous wording
/// here was a FALSE rationale (CLAUDE.md rule 1) and a false rationale is worse than no check. ★ It said
/// the two directions stop the check being satisfied by a `position % 24 != 0`-style rejection. **They do
/// not.** Worked: `71 % 24 = 23` and `73 % 24 = 1`, both non-zero, so a modulo-only implementation REFUSES
/// BOTH and this test stays green on it.
///
///  * **The modulo mutant is killed by the SIBLING arm**,
///    [`an_ack_below_the_position_the_follower_joined_at_is_refused`], which acks at `2 * 24 = 48` — a
///    modulo-CLEAN position that is nonetheless below the JOIN. A modulo check accepts it; the forward
///    walk from the JOIN cursor cannot reach backwards, so it refuses. That arm, not this one, is the
///    executable oracle for *"a real walk, not an arithmetic sniff"*.
///  * **What THIS pair uniquely adds is the alignment-ROUNDING mutant** (`pos == align_up(target, 8)`),
///    and only the `-1` direction kills it: at target `71` the walk lands on `72` and `align_up(71) = 72`
///    ⇒ the mutant ACCEPTS; at target `73` it lands on `96` while `align_up(73) = 80` ⇒ the mutant refuses
///    anyway. So the two directions are not redundant — but their discrimination is about rounding, not
///    about modulo.
///
/// The frontier is additionally asserted UNMOVED, so a leader that closed the link but still recorded the
/// bad position would fail.
#[test]
fn an_ack_landing_one_byte_off_a_frame_boundary_fails_the_link_closed() {
    const FRAMES: usize = 8;
    let whole = FRAMES as u64 * COMMAND_FRAME_BYTES;

    for offset in [1i64, -1i64] {
        let mut rig = AckRig::new(FRAMES, 0);
        rig.assert_streamed_to(whole);

        let boundary = 3 * COMMAND_FRAME_BYTES;
        let position = (boundary as i64 + offset) as u64;
        rig.ack(position);

        assert!(
            rig.link.is_closed(),
            "★ AC5 (DEBT-22). ★ An ack at {position} lands MID-FRAME (the boundaries are multiples of \
             {COMMAND_FRAME_BYTES}); it is in range, monotone and term-zero, so nothing but the boundary \
             check can refuse it. A mid-frame position is meaningless to quorum — it is the premise that \
             makes majority-of-byte-positions equal majority-of-entry-indices (claim-register row 4) — \
             and an untrusted peer that emits one must fail CLOSED, never be silently skipped (§9: a \
             skip forks byte-identity)"
        );
        assert_eq!(
            rig.link.follower_durable(),
            0,
            "a refused ack must never advance the observed durable frontier — the leader may not carry a \
             mid-frame position into the quorum computation on its way to closing the link"
        );
    }
}

/// PROVES (**AC5**, the differential control): the SAME rig accepts a legitimate MULTI-FRAME advance,
/// accepts an exact REPEAT of it, and accepts a further advance to the end of the stream — so the
/// refusals above are a check that discriminates, not one that fires unconditionally.
///
/// ANTI-FAKE: without this arm, an `ack_poll` that closed the link on EVERY ack would pass all four
/// refusal tests in this file. The three accepted positions are exactly what a real `FollowerNode`
/// produces — it acks the applied complete-frame frontier on advance, which coalesces into multi-frame
/// jumps under load and repeats when nothing advanced. The REPEAT is load-bearing for claim-register
/// row 7: a forward-only cursor must treat an ack AT its current boundary as a zero-frame walk that
/// lands exactly on the target, not as a rewind.
#[test]
fn a_multi_frame_boundary_advance_is_accepted_and_a_repeat_of_it_is_too() {
    const FRAMES: usize = 8;
    let whole = FRAMES as u64 * COMMAND_FRAME_BYTES;
    let mid = 5 * COMMAND_FRAME_BYTES;

    let mut rig = AckRig::new(FRAMES, 0);
    rig.assert_streamed_to(whole);

    rig.ack(mid);
    assert!(
        !rig.link.is_closed(),
        "a five-frame advance to the boundary at {mid} is the ordinary coalesced cadence of a real \
         follower — refusing it would make every refusal test in this file vacuous"
    );
    assert_eq!(
        rig.link.follower_durable(),
        mid,
        "and the observed durable frontier must be exactly the acked boundary"
    );

    rig.ack(mid);
    assert!(
        !rig.link.is_closed(),
        "a REPEAT of the current boundary is not a rewind: the durable watermark is monotone \
         NON-decreasing, and a forward walk from the cursor lands on the target in zero frames"
    );
    assert_eq!(
        rig.link.follower_durable(),
        mid,
        "a repeat leaves the frontier where it was"
    );

    rig.ack(whole);
    assert!(
        !rig.link.is_closed(),
        "a further advance to the end of the stream is accepted"
    );
    assert_eq!(
        rig.link.follower_durable(),
        whole,
        "the frontier tracks the last accepted boundary"
    );
}

/// PROVES (**AC5**, the cursor-seeding half — RED against the L4.1b tip): a follower that JOINed at
/// position `J` may not ack a position BELOW `J`, even when that position is a genuine frame boundary.
///
/// ANTI-FAKE, and this arm's construction is the point. `2 * 24` is a REAL frame boundary of the
/// leader's log, is well below `follower_sent`, and carries `term == 0` — so every shipped clause
/// accepted it at the L4.1b tip, where `follower_durable` started at 0 no matter where the link JOINed.
/// The link therefore stayed open there and this test was RED.
///
/// ★ It is a TIMING-FREE oracle for claim-register row 7's SEEDING, and its scope is stated honestly. ★
/// It refuses the position under either faithful reading of *"a per-link cursor seeded at the JOIN
/// position, walked forward"* — a `validated_boundary` cursor whose forward walk from `J` can never land
/// on a target below `J`, or a `follower_durable` seeded at `J` so the monotonicity clause refuses it.
/// It does NOT discriminate between those two; what it DOES discriminate is the mechanism this slice
/// must never ship: a validator that re-walks the log from position 0 on every ack would find `48` to be
/// a perfectly good boundary and accept it — which is both the `O(frames)`-per-ack cost row 7 rejects
/// and a peer contract with no floor.
#[test]
fn an_ack_below_the_position_the_follower_joined_at_is_refused() {
    const FRAMES: usize = 8;
    const JOIN_FRAMES: u64 = 5;
    let whole = FRAMES as u64 * COMMAND_FRAME_BYTES;
    let join = JOIN_FRAMES * COMMAND_FRAME_BYTES;

    let mut rig = AckRig::new(FRAMES, JOIN_FRAMES);
    rig.assert_streamed_to(whole);

    let below = 2 * COMMAND_FRAME_BYTES;
    assert!(below < join, "the position under test must be BELOW the JOIN position");
    rig.ack(below);

    assert!(
        rig.link.is_closed(),
        "★ AC5 / claim-register row 7. ★ The follower JOINed at {join} — it told the leader it already \
         holds those bytes — and then acked {below}. That is a frontier below its own stated starting \
         point: corruption or a stale duplicate, never a fact. It is a genuine frame boundary and passes \
         every shipped clause, so accepting it is precisely the walk-from-zero validator this slice must \
         not ship"
    );
    assert_eq!(
        rig.link.follower_durable(),
        0,
        "and the refused position must never be recorded as the durable frontier"
    );
}

/// PROVES (**AC5**, rule 1b — the shipped guards SURVIVE the new one): the three L4.1b ack clauses still
/// fail the link closed after the boundary check is added — a non-zero `term`, a position beyond what
/// the leader ever SENT, and a rewind below the observed frontier.
///
/// ANTI-FAKE: this slice TIGHTENS `ack_poll`; rule 1b says a mechanism may not be deleted while fixing
/// or extending the thing it guards, and the cheapest way to make a boundary check pass is to replace
/// the clause chain with it. Each arm is one-variable against the accepted control:
///
///  * **term** — position `5 * 24` is the SAME boundary the control accepts; only `term` differs. The
///    forged-term ack is what makes a positioned ack ambiguous across leader changes (L7's hazard,
///    which is exactly why the field is carried at L5 while term LOGIC is not).
///  * **beyond-sent** — the leader appends five more frames but does NOT stream them, so `5 * 24` is a
///    real boundary of the leader's log yet is past `follower_sent`. Only the beyond-sent clause can
///    refuse it. (Without the un-streamed append the position would ALSO be past `append_position`, and
///    the arm would stop being one-variable. The ack is delivered through `ack_without_streaming`,
///    because ONE `replicate_poll` ships up to 64 KiB — driving the full cycle would send the frames
///    first and dissolve the very condition under test.)
///  * **rewind** — an accepted advance to `5 * 24` followed by an ack at `2 * 24`. At L5 this is refused
///    by EITHER the monotonicity clause or the forward-only cursor; stated plainly rather than claimed
///    to isolate one of them, because both are live and either alone is sufficient. What is pinned is
///    the OBSERVABLE: the link fails closed and the frontier does not move.
#[test]
fn the_shipped_ack_guards_still_refuse_a_non_zero_term_a_beyond_sent_position_and_a_rewind() {
    const FRAMES: usize = 8;
    let whole = FRAMES as u64 * COMMAND_FRAME_BYTES;
    let mid = 5 * COMMAND_FRAME_BYTES;

    // (a) a non-zero term at an otherwise perfect boundary.
    let mut rig = AckRig::new(FRAMES, 0);
    rig.assert_streamed_to(whole);
    rig.ack_raw(1, mid);
    assert!(
        rig.link.is_closed(),
        "a non-zero term must fail the link closed exactly as `validate_join` refuses it on the \
         handshake — L5.0 carries the term on the wire and builds NO term logic (design §2.6)"
    );
    assert_eq!(
        rig.link.follower_durable(),
        0,
        "a refused term never advances the frontier"
    );

    // (b) a position beyond what the leader has SENT (but within what it has APPENDED).
    let mut rig = AckRig::new(3, 0);
    rig.assert_streamed_to(3 * COMMAND_FRAME_BYTES);
    rig.append_unstreamed(5);
    assert_eq!(
        rig.log.append_position(),
        whole,
        "the leader's log now holds {FRAMES} frames while only three were streamed — the one-variable seam"
    );
    rig.ack_without_streaming(mid);
    assert!(
        rig.link.is_closed(),
        "the follower cannot have recorded a byte the leader never wrote to it: an ack beyond \
         `follower_sent` must fail closed even when it is a valid boundary of the leader's own log"
    );

    // (c) a rewind below an accepted frontier.
    let mut rig = AckRig::new(FRAMES, 0);
    rig.assert_streamed_to(whole);
    rig.ack(mid);
    assert!(!rig.link.is_closed(), "the first advance is accepted (the control)");
    rig.ack(2 * COMMAND_FRAME_BYTES);
    assert!(
        rig.link.is_closed(),
        "a durable frontier that went BACKWARDS is corruption or a stale duplicate, never a fact — the \
         link must fail closed rather than keep consuming a stream whose ack semantics it can no longer \
         trust"
    );
    assert_eq!(
        rig.link.follower_durable(),
        mid,
        "and the frontier stays at the last ACCEPTED boundary — a rewind is reported by closing, never \
         applied"
    );
}

/// PROVES (**AC5**, the cursor across a long run): 512 consecutive frame-boundary acks are ALL accepted
/// and the observed durable frontier tracks each one exactly, ending at the whole stream.
///
/// ANTI-FAKE: the boundary check is per-link STATE (claim-register row 7's cursor), and state is where
/// an off-by-one hides: a cursor that advanced by one frame per ack while the peer advanced by one
/// frame per ack looks identical to a correct one for the first few acks and then either drifts behind
/// (and starts refusing honest acks) or runs ahead (and starts accepting mid-frame ones). Asserting the
/// frontier after EVERY one of 512 acks — not just at the end — is what catches drift at the ack where
/// it first appears. The workload is the order-sensitive one, so the frames are not uniform bytes.
///
/// SCOPE: this is a CORRECTNESS oracle for the cursor, not a cost oracle. See this file's module header
/// for what row 7's amortization claim is bound by and what it is not.
#[test]
fn a_long_run_of_boundary_acks_is_accepted_frame_by_frame_and_the_frontier_tracks_them() {
    const FRAMES: usize = 512;
    let whole = FRAMES as u64 * COMMAND_FRAME_BYTES;

    let mut rig = AckRig::new(FRAMES, 0);
    rig.assert_streamed_to(whole);

    for frame in 1..=FRAMES as u64 {
        let boundary = frame * COMMAND_FRAME_BYTES;
        rig.ack(boundary);
        assert!(
            !rig.link.is_closed(),
            "the link failed closed at the honest boundary ack {boundary} (frame {frame} of {FRAMES}) — \
             a per-link boundary cursor that drifts starts refusing acks a real follower genuinely emits"
        );
        assert_eq!(
            rig.link.follower_durable(),
            boundary,
            "after acking frame {frame} the observed durable frontier must be exactly {boundary}"
        );
    }
    assert_eq!(
        rig.link.follower_durable(),
        whole,
        "the frontier ends at the whole streamed log after {FRAMES} single-frame advances"
    );
}
