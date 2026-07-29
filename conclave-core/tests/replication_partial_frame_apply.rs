//! L4.1a-AC1 + AC2 — **the partial-frame apply trap (THE load-bearing correctness oracle)** and the
//! `limit: Position` parameter on `Log::poll_apply` that fixes it (SPEC §12 rung L4, §9; design §D21/§D22).
//!
//! VERIFIED real (design §3 claim 2): TCP delivers BYTES, the `len` word is a frame's FIRST 4 bytes
//! (`frame.rs:30-40`), and the L2 `decode_apply_one` bounds-checks against **`capacity`, not a received
//! frontier** — so a chunk boundary can leave the follower holding a positive length word whose payload
//! has NOT arrived (the pre-zeroed region reads as zeros), and `Command::decode` of zeros is a valid
//! `SET r0=0`. Applying it forks byte-identity SILENTLY. The fix: `poll_apply` gains an explicit `limit`
//! (the follower's received frontier), and a frame is applied ONLY when it is WHOLLY within `limit`.
//!
//! INTENDED RED at HEAD: `Log::poll_apply` has no `limit` parameter, `Log::committed_bytes` and the whole
//! `replication` module do not exist — this file does not compile against the committed tree.
//!
//! MUTATION-PROVEN (reported to the team-lead): reverting the frame-extent bound in `decode_apply_one`
//! from `limit` back to the L2 `capacity` (a zero-payload command applied) turns
//! `follower_never_applies_a_partially_received_frame_delivered_one_byte_at_a_time` RED; reverting the
//! `poll_apply` frontier check from `limit` to `append_position` turns `poll_apply_applies_only_frames_
//! strictly_below_the_limit` RED.

#[path = "replication_support/mod.rs"]
mod support;

use conclave_core::command::State;
use conclave_core::framing::FrameReader;
use conclave_core::log::{ApplyPoll, Log};
use conclave_core::replication::{Follower, ReplError};
use support::{COMMAND_FRAME_BYTES, Leader, add_cmd, response_ring, set_cmd};

/// Drain and DISCARD every response the apply path emitted (the L4 follower has no client — its response
/// stream is a determinism projection to a discard sink). Keeps a direct-`Log` apply loop unblocked.
fn drain(reader: &mut FrameReader) {
    while reader.poll(|_v, _t, _p| Ok(())) != conclave_core::framing::PollOutcome::Idle {}
}

// ─── AC2 — the `limit: Position` parameter on poll_apply ─────────────────────────────────────────────────

/// PROVES (**L4.1a-AC2**): `poll_apply(state, writer, limit)` applies ONLY frames in `[applied, limit)` —
/// a `limit` strictly below `append_position` withholds the tail, and `limit == append_position` matches
/// the L2 unbounded behavior. The subject is the LIMIT's control over the apply cursor, never which limit
/// a leader passes; L5.0 changed the latter (to the majority-acked watermark, `l5_commit_gate.rs`) and
/// nothing here.
///
/// ANTI-FAKE: three DIFFERENT `limit` values are driven against the SAME log of three appended frames, and
/// each must apply a DIFFERENT prefix — a `poll_apply` that ignored `limit` (the L2 code, whose frontier is
/// `append_position`) would apply all three under every `limit` and fail the first two assertions. The
/// state is the order-sensitive running value of a `SET` then two `ADD`s, so applying the wrong count
/// diverges observably (not a vacuous count check).
#[test]
fn poll_apply_applies_only_frames_strictly_below_the_limit() {
    // reg[0]: SET 100, ADD 5, ADD 7  ⇒  after 1 frame = 100, after 2 = 105, after 3 = 112.
    let commands = [set_cmd(0, 100), add_cmd(0, 5), add_cmd(0, 7)];
    let leader = Leader::driven_by(&commands);

    // Rebuild the same three frames in a fresh log we apply with an explicit `limit`.
    let build = || {
        let mut log = Log::with_capacity(support::LOG_CAPACITY);
        for c in &commands {
            log.append(c).expect("capacity");
        }
        log
    };

    // limit = boundary after frame 0 (24): only the SET applies ⇒ reg[0] == 100.
    let apply_to = |limit: u64| -> [u8; 64] {
        let mut log = build();
        let mut state = State::default();
        let (mut w, mut r) = response_ring();
        // Drive to the frontier: apply until Idle (nothing more within `limit`).
        loop {
            match log.poll_apply(&mut state, &mut w, limit) {
                ApplyPoll::Applied => drain(&mut r),
                ApplyPoll::Idle => break,
                other => panic!("unexpected apply outcome at limit={limit}: {other:?}"),
            }
        }
        state.serialize()
    };

    assert_eq!(
        apply_to(COMMAND_FRAME_BYTES),
        leader.state_at(COMMAND_FRAME_BYTES).unwrap(),
        "limit = boundary after frame 0 must apply ONLY the SET (reg[0]=100) — a poll_apply that ignored \
         `limit` (L2 frontier = append_position) would apply all three frames here"
    );
    assert_eq!(
        apply_to(2 * COMMAND_FRAME_BYTES),
        leader.state_at(2 * COMMAND_FRAME_BYTES).unwrap(),
        "limit = boundary after frame 1 must apply SET+ADD (reg[0]=105), withholding the tail ADD"
    );
    assert_eq!(
        apply_to(3 * COMMAND_FRAME_BYTES),
        leader.final_state(),
        "limit = append_position must match the L2 UNBOUNDED behavior (reg[0]=112): with every frame \
         inside the limit, the bounded apply and the unbounded one agree"
    );
}

/// PROVES (**L4.1a-AC2**, the withheld-tail sharpener): with `limit < append_position`, poll_apply reaches
/// the frontier and reports `Idle` (no work) WITHOUT applying the tail frame — the tail is present in the
/// log (append_position covers it) but below-`limit` bounded out. A poll_apply that applied to
/// `append_position` would return `Applied` here and mutate the withheld register.
#[test]
fn poll_apply_at_the_limit_is_idle_even_though_the_tail_frame_is_present() {
    let commands = [set_cmd(3, 42), set_cmd(3, 999)];
    let mut log = Log::with_capacity(support::LOG_CAPACITY);
    for c in &commands {
        log.append(c).expect("capacity");
    }
    let mut state = State::default();
    let (mut w, mut r) = response_ring();

    // Apply strictly below the second frame: exactly one frame (reg[3]=42), then Idle at the limit.
    let limit = COMMAND_FRAME_BYTES;
    assert_eq!(log.poll_apply(&mut state, &mut w, limit), ApplyPoll::Applied);
    drain(&mut r);
    assert_eq!(
        log.poll_apply(&mut state, &mut w, limit),
        ApplyPoll::Idle,
        "at limit == boundary-after-frame-0, the SECOND frame (present in the log) must be WITHHELD — \
         poll_apply is Idle, not Applied; a limit-ignoring apply would consume it"
    );
    assert_eq!(
        state.serialize(),
        Leader::driven_by(&commands[..1]).final_state(),
        "the withheld tail must NOT have mutated reg[3] — it must still read 42 (SET 999 is beyond `limit`)"
    );
}

// ─── AC1 — the partial-frame apply trap (the load-bearing correctness oracle) ────────────────────────────

/// Feed `bytes` to `follower` ONE BYTE AT A TIME; after EACH byte assert the follower's applied state is
/// byte-identical to the leader's state at the follower's ack boundary — i.e. the follower has applied
/// EXACTLY the frames wholly received, never a partial one, never lagging a complete one.
fn feed_one_byte_at_a_time_and_check(follower: &mut Follower, leader: &Leader, bytes: &[u8]) {
    for (i, byte) in bytes.iter().enumerate() {
        follower
            .feed(&[*byte])
            .unwrap_or_else(|e| panic!("a correct follower never fails on a valid stream (byte {i}): {e:?}"));

        let acked = follower.acked_position();
        let expected = leader.state_at(acked).unwrap_or_else(|| {
            panic!(
                "the follower acked position {acked}, which is NOT a frame boundary the leader produced — \
                 a mid-frame ack means the follower advanced its frontier into a partially-received frame"
            )
        });
        assert_eq!(
            follower.state_serialized(),
            expected,
            "after {} of {} bytes, the follower applied state diverges from the leader's state at its ack \
             boundary {acked} — a frame from a PARTIALLY-received chunk was applied (the trap: a positive \
             length word whose zero-payload tail decoded as `SET r0=0`)",
            i + 1,
            bytes.len()
        );
        // The follower must never claim to hold MORE than it has received.
        assert!(
            acked <= follower.received_position(),
            "acked {acked} exceeds the raw received frontier {} — impossible unless a partial frame \
             advanced the ack boundary",
            follower.received_position()
        );
    }
}

/// PROVES (**L4.1a-AC1**, the load-bearing partial-frame trap oracle): a follower fed the leader's log
/// stream ONE BYTE AT A TIME applies ONLY frames wholly within its received frontier — its state is
/// byte-identical to the leader's at every ack boundary, and it NEVER applies a not-yet-received (zero)
/// payload as a command. The final state converges to the leader's.
///
/// ANTI-FAKE (mutation-proven): the commands are `SET`s with DISTINCTIVE NON-ZERO operands on register 0,
/// so the trap's spurious `SET r0=0` (a zero payload) sets reg[0] to a value the real stream never
/// produces — the byte-identity assertion reds the instant a partial frame is applied. Reverting the
/// frame-extent bound in `decode_apply_one` from `limit` to the L2 `capacity` re-opens the trap and turns
/// this test RED at the byte where a payload has partially arrived. Feeding one byte at a time GUARANTEES
/// the boundary lands inside a frame's payload, exercising exactly the hazard; a stub that copied the
/// leader's whole state would report a full state before the bytes arrived and fail the per-byte boundary
/// check.
#[test]
fn follower_never_applies_a_partially_received_frame_delivered_one_byte_at_a_time() {
    // Register 0 is overwritten with distinctive non-zero values, so a partial `SET r0=0` is unmistakable;
    // interleaved other registers make the running state order-sensitive and non-vacuous.
    let commands = [
        set_cmd(0, 0xDEAD_BEEF),
        add_cmd(1, 7),
        set_cmd(0, 0x0102_0304_0506_0708),
        add_cmd(0, 0xFFFF),
        set_cmd(2, 12_345),
        set_cmd(0, 0xCAFE_F00D),
    ];
    let leader = Leader::driven_by(&commands);

    let mut follower = Follower::with_capacity(support::LOG_CAPACITY);
    feed_one_byte_at_a_time_and_check(&mut follower, &leader, &leader.committed);

    assert_eq!(
        follower.state_serialized(),
        leader.final_state(),
        "after the whole stream arrives the follower must converge to the leader's byte-identical state"
    );
    assert_eq!(
        follower.acked_position(),
        leader.boundary_states.last().unwrap().0,
        "the final ack position must be the leader's append_position (every frame wholly received)"
    );
}

/// PROVES (**L4.1a-AC1**, the every-frame-split-across-two-deliveries variant): splitting EACH frame so a
/// delivery boundary lands INSIDE its payload (header+2 payload bytes, then the rest) still yields
/// byte-identical convergence and never a partial apply. This isolates the exact hazard chunk shape the
/// one-byte feeder hits incidentally: a positive length word delivered WITH some but not all of its payload.
///
/// ANTI-FAKE: between the two deliveries of a frame the follower holds a positive `len` and a truncated
/// payload; a `capacity`-bounded apply would decode the zero tail as a command and diverge. The per-step
/// checks pin that the mid-payload split state equals the PRIOR boundary (nothing applied from the split
/// frame) and only the second delivery advances it.
#[test]
fn follower_holds_a_frame_split_with_the_boundary_inside_its_payload() {
    let commands = [
        set_cmd(0, 0x1111_2222_3333_4444),
        set_cmd(0, 0x5555_6666_7777_8888),
        add_cmd(0, 0x9999),
        set_cmd(4, 0xABCD),
    ];
    let leader = Leader::driven_by(&commands);
    let mut follower = Follower::with_capacity(support::LOG_CAPACITY);

    let frame = COMMAND_FRAME_BYTES as usize;
    // Split point INSIDE each frame's payload: header (8) + 2 payload bytes = 10 bytes, then the rest.
    let split_in_payload = 10usize;
    for i in 0..commands.len() {
        let base = i * frame;
        let prior_boundary = i as u64 * COMMAND_FRAME_BYTES;

        // Delivery 1: header + 2 payload bytes — a positive length word with an INCOMPLETE payload.
        follower
            .feed(&leader.committed[base..base + split_in_payload])
            .expect("valid partial delivery");
        assert_eq!(
            follower.acked_position(),
            prior_boundary,
            "a frame whose payload is only partially delivered must NOT advance the ack boundary"
        );
        assert_eq!(
            follower.state_serialized(),
            leader.state_at(prior_boundary).unwrap(),
            "the split frame must NOT have applied — state must equal the prior boundary (the trap would \
             apply the zero-tail payload here and diverge)"
        );

        // Delivery 2: the rest of the frame — now it is wholly received and applies.
        follower
            .feed(&leader.committed[base + split_in_payload..base + frame])
            .expect("valid completing delivery");
        assert_eq!(
            follower.acked_position(),
            prior_boundary + COMMAND_FRAME_BYTES,
            "once the payload completes, the ack boundary advances exactly one frame"
        );
        assert_eq!(
            follower.state_serialized(),
            leader.state_at(prior_boundary + COMMAND_FRAME_BYTES).unwrap(),
            "the completed frame applies to the leader's byte-identical state at its boundary"
        );
    }
    assert_eq!(follower.state_serialized(), leader.final_state());
}

/// PROVES (**L4.1a-AC1 / D21**, the mandatory fail-closed negative): a follower fed a wholly-received but
/// MALFORMED DATA frame (a corrupted `version` byte) fails CLOSED — `feed` returns an error and the
/// follower marks itself closed — it NEVER skips the poison frame (a skip silently forks byte-identity,
/// SPEC §9; the L2 decode-halt-recovery obligation lands here as close-and-rejoin).
///
/// ANTI-FAKE: the malformed frame is wholly received (not a partial), so an implementation that only
/// guarded partial frames would still admit it; only a follower that validates the received frame header
/// fail-closed rejects it. The prior good frame must have applied (the corruption is isolated to the
/// second frame), so this is not a follower that rejects everything.
#[test]
fn follower_fails_closed_on_a_wholly_received_malformed_frame_never_skips_it() {
    let good = set_cmd(0, 55);
    let leader = Leader::driven_by(&[good]);
    let mut follower = Follower::with_capacity(support::LOG_CAPACITY);
    follower.feed(&leader.committed).expect("the good frame applies");
    assert_eq!(follower.state_serialized(), leader.final_state());

    // Now hand-build a second frame with a CORRUPT version byte (=9) — wholly delivered.
    let mut poison = [0u8; 24];
    poison[0..4].copy_from_slice(&24i32.to_le_bytes()); // len = 24
    poison[4] = 9; // version — INVALID (FRAME_VERSION is 1)
    poison[5] = 1; // typ = DATA
    let poison_cmd = set_cmd(0, 77);
    poison[8..24].copy_from_slice(&poison_cmd);

    let outcome = follower.feed(&poison);
    assert_eq!(
        outcome,
        Err(ReplError::Malformed),
        "a wholly-received malformed frame must fail CLOSED (Err), never be skipped or applied"
    );
    assert!(
        follower.is_closed(),
        "after a malformed frame the follower must mark itself closed (the D21 close-and-rejoin posture)"
    );
    assert_eq!(
        follower.state_serialized(),
        leader.final_state(),
        "the poison frame must NOT have mutated state (reg[0] stays 55) — no skip-and-apply-next"
    );
}
