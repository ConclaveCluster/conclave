//! L4.1a-AC4 + AC5 — **the §9 determinism spine's FIRST cross-node assertion** (byte-identical state) and
//! the apply-limit invariant (SPEC §12 rung L4, §1/§6/§9; design §D21).
//!
//! AC4: an in-process leader (the SOURCE) and a `replication::Follower` (fed the leader's own log bytes
//! via a direct byte-pipe — the composition the design allows) converge to BYTE-IDENTICAL serialized
//! state; the follower's own log replays to the same state; interleaved reconnects don't change the
//! projection; the follower is clock-free (its type takes no clock, and the applied state is invariant to
//! delivery timing).
//!
//! AC5 — ★ RE-SCOPED AT L5.0 (SPEC v1.21 §10). ★ It used to read *"the leader commits at
//! `append_position`; the client path never waits for a follower ack"*, which L5's quorum commit
//! supersedes and `l5_commit_gate.rs` now refuses. What these tests actually drive is `Log::poll_apply`
//! directly, and what they actually prove is that the apply LIMIT alone decides what is answered — the
//! property that lets L5 change the limit's VALUE without touching the apply path. See
//! `the_apply_limit_alone_decides_what_is_answered_and_streaming_never_perturbs_it` for the full
//! old-vs-new statement, including what it does NOT cover.
//!
//! INTENDED RED at HEAD: `Log::committed_bytes`, the `limit` parameter, and the `replication` module do
//! not exist.

#[path = "replication_support/mod.rs"]
mod support;

use conclave_core::command::{Command, STATE_SERIALIZED_LEN, State};
use conclave_core::framing::{FrameReader, PollOutcome};
use conclave_core::log::{ApplyPoll, Log};
use conclave_core::replication::Follower;
use support::{COMMAND_FRAME_BYTES, Leader, add_cmd, response_ring, set_cmd};

/// A varied, order-sensitive command mix: `SET`s and `ADD`s across several registers, so the serialized
/// state is a distinctive fingerprint only a correct in-order apply reproduces.
fn workload() -> Vec<[u8; 16]> {
    let mut cmds = Vec::new();
    for i in 1..=40u64 {
        if i % 3 == 0 {
            cmds.push(set_cmd((i % 8) as u8, i.wrapping_mul(0x1000_0001)));
        } else {
            cmds.push(add_cmd((i % 8) as u8, (i % 97) + 1));
        }
    }
    cmds
}

// ─── AC4 (i)+(ii) — byte-identical cross-node state, and own-log replay ───────────────────────────────────

/// PROVES (**L4.1a-AC4 (i)+(ii)**, the §9 first cross-node assertion): a follower fed the leader's log
/// bytes reaches serialized state BYTE-IDENTICAL to the leader's, AND the follower's OWN received log
/// replays 0→P to that same state.
///
/// ANTI-FAKE: the state is the fingerprint of 40 order-sensitive SET/ADD commands across 8 registers — a
/// follower that skipped, reordered, duplicated, or mis-decoded any frame diverges. Replay is a DIFFERENT
/// traversal than the live apply cursor (the L2 determinism-by-construction seam), so agreement between the
/// live-applied state and the replayed state rules out a live-apply that depended on transient cursor state.
#[test]
fn a_follower_fed_the_leader_log_reaches_byte_identical_state_and_replays_to_it() {
    let cmds = workload();
    let leader = Leader::driven_by(&cmds);
    let mut follower = Follower::with_capacity(support::LOG_CAPACITY);
    follower.feed(&leader.committed).expect("valid stream");

    assert_eq!(
        follower.state_serialized(),
        leader.final_state(),
        "the follower's applied state must be BYTE-IDENTICAL to the leader's (the §9 cross-node spine)"
    );
    assert_eq!(
        follower.replay_serialized(),
        leader.final_state(),
        "the follower's OWN received log must replay 0→P to the same byte-identical state (a distinct \
         traversal from the live apply — determinism by construction)"
    );
    assert_eq!(
        follower.acked_position(),
        leader.boundary_states.last().unwrap().0,
        "the follower acks the full append_position once every frame is received"
    );
}

// ─── AC4 (iv) — the follower is clock-free (determinism is invariant to delivery timing) ──────────────────

/// PROVES (**L4.1a-AC4 (iv)**, clock-free replication): the follower's applied state is a PURE function of
/// the received bytes — identical bytes delivered under RADICALLY different chunk schedules (all-at-once vs
/// one byte at a time vs random-sized chunks) produce byte-identical state. No wall-clock, scheduling, or
/// arrival-timing input leaks into the replication-applied state (SPEC §1/§6).
///
/// ANTI-FAKE: the three delivery schedules differ ONLY in timing/framing of arrival, never in the bytes; a
/// clock/RNG/arrival-order dependence on the apply path would make the three diverge. This is the structural
/// clock-free oracle for a component whose TYPE takes no clock (contrast the L3.1b `SessionNode`, which is
/// generic over a `Clock`): `Follower::with_capacity` has no clock seam to inject, and this proves the
/// consequence — determinism independent of when bytes arrive.
#[test]
fn follower_applied_state_is_invariant_to_delivery_timing_and_chunking() {
    let cmds = workload();
    let leader = Leader::driven_by(&cmds);

    // Schedule A: the whole stream in one delivery.
    let mut fa = Follower::with_capacity(support::LOG_CAPACITY);
    fa.feed(&leader.committed).expect("valid");

    // Schedule B: one byte at a time.
    let mut fb = Follower::with_capacity(support::LOG_CAPACITY);
    for b in &leader.committed {
        fb.feed(&[*b]).expect("valid");
    }

    // Schedule C: pseudo-random chunk sizes (a fixed deterministic pattern — not an RNG in the test).
    let mut fc = Follower::with_capacity(support::LOG_CAPACITY);
    let pattern = [1usize, 7, 3, 23, 2, 11, 5, 17];
    let mut off = 0usize;
    let mut k = 0usize;
    while off < leader.committed.len() {
        let take = pattern[k % pattern.len()].min(leader.committed.len() - off);
        fc.feed(&leader.committed[off..off + take]).expect("valid");
        off += take;
        k += 1;
    }

    let final_state = leader.final_state();
    assert_eq!(fa.state_serialized(), final_state, "all-at-once must match the leader");
    assert_eq!(
        fb.state_serialized(),
        final_state,
        "one-byte-at-a-time must produce the IDENTICAL state — timing of arrival must not leak in"
    );
    assert_eq!(
        fc.state_serialized(),
        final_state,
        "random-chunk delivery must produce the IDENTICAL state — the follower is a pure function of bytes"
    );
}

// ─── AC4 (iii) — interleaved reconnect at a boundary does not change the projection ───────────────────────

/// PROVES (**L4.1a-AC4 (iii)**, reconnect/converge): after a MID-FRAME drop the follower re-JOINs at its
/// complete-frame boundary and the resumed stream (re-sent from that boundary) converges to the SAME
/// byte-identical state — the partial tail is overwritten in place, never applied.
///
/// ANTI-FAKE: the drop lands INSIDE a frame's payload (received > acked), so a follower that had applied the
/// partial (the trap) or that double-applied the re-sent prefix would diverge. The final state must equal
/// the single-delivery leader state, and the boundary the follower re-joins at is its OWN acked position
/// (never past it — the idempotence-by-restart-at-position property).
#[test]
fn a_follower_reconnecting_at_its_boundary_after_a_mid_frame_drop_converges() {
    let cmds = workload();
    let leader = Leader::driven_by(&cmds);
    let mut follower = Follower::with_capacity(support::LOG_CAPACITY);

    // Deliver up to a point INSIDE the 5th frame's payload (a mid-frame drop).
    let drop_at = (4 * COMMAND_FRAME_BYTES + 12) as usize;
    follower.feed(&leader.committed[..drop_at]).expect("valid partial");
    let boundary = follower.acked_position();
    assert_eq!(
        boundary,
        4 * COMMAND_FRAME_BYTES,
        "the follower's complete-frame boundary after a mid-5th-frame drop is the end of frame 4"
    );

    // Reconnect: re-JOIN at the follower's OWN boundary; the leader re-streams [boundary, end).
    follower.rejoin_at(boundary);
    follower
        .feed(&leader.committed[boundary as usize..])
        .expect("valid resumed stream");

    assert_eq!(
        follower.state_serialized(),
        leader.final_state(),
        "reconnect-at-boundary must converge to the SAME byte-identical state — the partial tail was \
         overwritten, never applied, and the re-sent prefix was not double-applied"
    );
}

// ─── AC4 — the mandatory phantom-follower negatives (convergence REQUIRES the stream) ─────────────────────

/// PROVES (**L4.1a-AC4**, the mandatory negative — replication is load-bearing, not phantom): a follower
/// fed NOTHING stays at the zero state while the leader is non-trivial; a follower fed a TRUNCATED stream
/// matches the leader's state at the truncation BOUNDARY, not the final state; a follower fed WRONG bytes
/// diverges. Convergence is a genuine function of the ACTUAL received frames.
///
/// ANTI-FAKE: this is the "delete the feature" test. A phantom follower that fabricated the leader's state
/// (a copied snapshot, a constant) would match `leader.final_state()` even when fed nothing or a truncated
/// stream — and reds all three assertions here. Only a follower whose state is DERIVED from the received
/// frames passes: zero-in ⇒ zero-state, prefix-in ⇒ prefix-state, wrong-in ⇒ wrong-state.
#[test]
fn follower_convergence_requires_the_actual_received_stream() {
    let cmds = workload();
    let leader = Leader::driven_by(&cmds);
    let zero = State::default().serialize();
    assert_ne!(
        leader.final_state(),
        zero,
        "the workload must be non-trivial (else the negative is vacuous)"
    );

    // Fed nothing: stays zero, NOT the leader's state.
    let empty = Follower::with_capacity(support::LOG_CAPACITY);
    assert_eq!(
        empty.state_serialized(),
        zero,
        "a follower fed NOTHING must be the zero state — a follower matching the leader here would be a \
         phantom fabricating state it never received"
    );
    assert_eq!(empty.acked_position(), 0, "an unfed follower has acked nothing");

    // Fed only the first 10 frames: matches the leader's state at boundary 10, NOT the final state.
    let ten = 10 * COMMAND_FRAME_BYTES as usize;
    let mut prefix = Follower::with_capacity(support::LOG_CAPACITY);
    prefix.feed(&leader.committed[..ten]).expect("valid prefix");
    assert_eq!(
        prefix.state_serialized(),
        leader.state_at(10 * COMMAND_FRAME_BYTES).unwrap(),
        "a follower fed a 10-frame PREFIX must hold the leader's state at boundary 10 — exactly what it \
         received, not the final state"
    );
    assert_ne!(
        prefix.state_serialized(),
        leader.final_state(),
        "the prefix follower must NOT already hold the final state (it has not received the tail)"
    );

    // Fed the RIGHT frame count but WRONG bytes (a different workload): diverges.
    let other = Leader::driven_by(&{
        let mut c = workload();
        c.reverse(); // same length, different order ⇒ different state
        c
    });
    let mut wrong = Follower::with_capacity(support::LOG_CAPACITY);
    wrong.feed(&other.committed).expect("valid but different stream");
    assert_ne!(
        wrong.state_serialized(),
        leader.final_state(),
        "a follower fed a DIFFERENT stream must not match the original leader — the state tracks the bytes"
    );
    assert_eq!(
        wrong.state_serialized(),
        other.final_state(),
        "…and it must match the leader that PRODUCED those bytes (convergence is deterministic per-stream)"
    );
}

// ─── AC5 — the apply LIMIT alone decides what is answered, and streaming never perturbs it ───────────────

/// Apply every committed frame of `log` with the given `limit`, collecting the post-apply response values
/// (the 8-byte register the client would receive), and return them in order.
fn apply_collecting_responses(log: &mut Log, limit: u64) -> Vec<u64> {
    let mut state = State::default();
    let (mut w, mut r) = response_ring();
    let mut values = Vec::new();
    loop {
        match log.poll_apply(&mut state, &mut w, limit) {
            ApplyPoll::Applied => drain_values(&mut r, &mut values),
            ApplyPoll::Idle => break,
            other => panic!("unexpected apply outcome: {other:?}"),
        }
    }
    values
}

fn drain_values(reader: &mut FrameReader, out: &mut Vec<u64>) {
    loop {
        let mut got = None;
        let outcome = reader.poll(|_v, _t, payload| {
            got = Some(u64::from_le_bytes(payload.try_into().expect("8-byte response")));
            Ok(())
        });
        if let Some(v) = got {
            out.push(v);
        }
        if outcome == PollOutcome::Idle {
            break;
        }
    }
}

/// ★ UPDATED AT L5.0 — a RATIFIED SEMANTIC CHANGE, not an assertion bent to match new output. ★
///
/// Authority: **SPEC v1.21 §10 (rung L5)** and the operator-ratified fork *"`new` / `with_link` /
/// `with_links` ALL configure `n = links + 1`; a leader with one follower IS a 2-node cluster; do NOT
/// introduce a second commit mode."*
///
/// THE OLD NAME AND CLAIM, and why they had to go. This test was
/// `the_leader_commits_at_append_position_not_at_a_follower_ack`, and it claimed to prove *"the leader
/// responds by applying up to its OWN `append_position` — it does NOT wait for a follower ack"*. At L5
/// that is exactly what `l5_commit_gate.rs` REFUSES, so the tree carried two green tests with directly
/// contradictory names. It stayed green only because it drives [`Log::poll_apply`] DIRECTLY and never
/// constructs a `LeaderNode` — green for a reason unrelated to the contract it named. A test that passes
/// for a reason other than its own claim is worse than a failing one.
///
/// PROVES (what it actually and always did): the apply LIMIT alone decides what is answered. Driving the
/// same log at `limit == append_position` answers EVERY frame; at `limit == 0` it answers NONE; and the
/// replicate duty's read of `committed_bytes` perturbs neither. `Log::poll_apply` is therefore a pure
/// function of `(log bytes, limit)` — which is precisely what lets L5 change the VALUE of `limit` from the
/// append cursor to the majority-acked watermark without touching the apply path or the determinism
/// contract (design §2.8).
///
/// WHAT IT DELIBERATELY DOES NOT PROVE: **which** limit the leader passes. That is the whole L5 commit
/// gate, and its oracle is `conclave-core/tests/l5_commit_gate.rs` (a real `LeaderNode` over real sockets
/// with a follower that withholds its ack). Nothing here can substitute for it, and this docstring says so
/// rather than leaving the next reader to infer a coverage that does not exist.
///
/// ANTI-FAKE: the response values are the order-sensitive running register state (entangled with applied
/// state, not an echo), so a stub that returns the right COUNT of responses fails on the value.
#[test]
fn the_apply_limit_alone_decides_what_is_answered_and_streaming_never_perturbs_it() {
    let cmds = workload();
    let leader_ref = Leader::driven_by(&cmds);

    let build = || {
        let mut log = Log::with_capacity(support::LOG_CAPACITY);
        for c in &cmds {
            log.append(c).expect("capacity");
        }
        log
    };

    // Commit at append_position: EVERY command is answered, with the running-state values.
    let mut log = build();
    let append_position = log.append_position();
    let responses = apply_collecting_responses(&mut log, append_position);
    assert_eq!(
        responses.len(),
        cmds.len(),
        "at `limit == append_position` EVERY appended frame is within the limit, so every one must be \
         applied and answered — this is the upper half of the limit's control over the apply cursor"
    );
    // Entangle: the last response is the final register value the last command produced.
    let expected_last = {
        let last = *cmds.last().unwrap();
        let mut s = State::default();
        for c in &cmds {
            s.apply(Command::decode(c).unwrap());
        }
        let key = last[1] as usize;
        u64::from_le_bytes(s.serialize()[key * 8..key * 8 + 8].try_into().unwrap())
    };
    assert_eq!(
        *responses.last().unwrap(),
        expected_last,
        "the response value must be the POST-apply register (state-entangled), not an echo"
    );

    // The lower half: the SAME log at limit = 0 (a watermark that has not advanced — a cluster whose
    // members have acked nothing) applies NOTHING. Together the two halves show the limit is genuinely
    // load-bearing rather than advisory, which is what makes it a safe place for L5 to put the quorum
    // watermark.
    let mut log2 = build();
    let none = apply_collecting_responses(&mut log2, 0);
    assert!(
        none.is_empty(),
        "at `limit == 0` NO frame lies within the limit, so none may be applied and none answered. If \
         `poll_apply` answered anyway, the limit would not bound the apply cursor at all and the L5 commit \
         gate would have nothing to stand on"
    );

    // The apply-state projection is unchanged by streaming (reading committed_bytes cannot perturb it).
    let mut log3 = build();
    let _replicated_bytes = log3.committed_bytes().to_vec(); // the replicate duty's read
    let append_position3 = log3.append_position();
    let responses3 = apply_collecting_responses(&mut log3, append_position3);
    assert_eq!(
        responses3, responses,
        "streaming the log to a follower (reading committed_bytes) must not change the client's \
         applied-state projection — interleaved replication is invisible to the client path"
    );
    let _ = leader_ref;
}

/// PROVES (**L4.1a-AC5**, the ack position is a frame boundary, never mid-frame): a follower that has
/// received a partial tail acks only its last COMPLETE boundary — the position L5 quorum/truncation will
/// consume is always a valid frame boundary.
///
/// ANTI-FAKE: `acked_position` must be `<= received_position` AND a boundary the leader produced; a follower
/// that acked its raw received frontier (mid-frame) would return a non-boundary the leader's `validate_join`
/// (AC3) would refuse — the two ACs are mutually reinforcing.
#[test]
fn a_follower_acks_only_a_complete_frame_boundary() {
    let cmds = workload();
    let leader = Leader::driven_by(&cmds);
    let mut follower = Follower::with_capacity(support::LOG_CAPACITY);

    // Received frontier lands mid-frame (in frame 6's payload).
    let mid = (5 * COMMAND_FRAME_BYTES + 9) as usize;
    follower.feed(&leader.committed[..mid]).expect("valid");

    let acked = follower.acked_position();
    assert!(
        acked <= follower.received_position(),
        "ack must not exceed the raw received frontier"
    );
    assert!(
        leader.state_at(acked).is_some(),
        "the acked position {acked} must be a frame boundary the leader produced — never a mid-frame offset"
    );
    assert_eq!(
        acked,
        5 * COMMAND_FRAME_BYTES,
        "the ack is the last COMPLETE boundary (end of frame 5)"
    );
}

const _: () = assert!(STATE_SERIALIZED_LEN == 64);
