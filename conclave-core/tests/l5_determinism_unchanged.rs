//! L5.0 **AC6** — determinism, unchanged (`deploy/l5/L5-LAYER-DESIGN.md` §5, §2.8).
//!
//! L5 changes the VALUE of `Log::poll_apply`'s `limit` on the client path and nothing else. §2.8 argues
//! that this cannot touch determinism because **`limit` is a bound on WHEN a frame applies, never an
//! input to WHAT it applies or in what order** — the applied state stays a pure function of the log
//! bytes. That is an argument, and CLAUDE.md rule 1 says an argument on a load-bearing path needs an
//! executable oracle. This file is it.
//!
//! ★ EVERY TEST HERE IS GREEN AGAINST THE SHIPPED TREE AND MUST STILL BE GREEN AFTERWARDS. ★ It names no
//! new symbol, so it runs today; its value is as a BEFORE/AFTER invariant rather than as an existence
//! proof. If a test here goes red during the slice, the commit-position machinery has leaked into the
//! apply path, which is a determinism-spine break (SPEC §1) and not a tuning question.
//!
//! # What is deliberately proven here vs in `l5_three_node_quorum.rs`
//!
//! This file proves the invariant WITHOUT the new surface: the same log applied under wildly different
//! `limit` SCHEDULES — including mid-frame limits, which is exactly what a mid-frame commit watermark
//! would be — produces byte-identical state and an identical response sequence; and two followers fed
//! the same bytes under different chunk schedules converge byte-identically and reproduce themselves
//! under replay. `l5_three_node_quorum.rs` then proves the same byte-identity across a REAL three-member
//! cluster driven through sockets. Both are AC6; only the second needs the new composition root, so only
//! the second can fail to compile before Step 3.

mod l5_support;

use conclave_core::command::{STATE_SERIALIZED_LEN, State};
use conclave_core::framing::{FrameReader, FrameRing, PollOutcome};
use conclave_core::log::{ApplyPoll, Log};
use conclave_core::replication::Follower;

use l5_support::{COMMAND_FRAME_BYTES, LOG_CAPACITY, expected_state, workload};

/// The number of commands every schedule in this file applies.
const COMMANDS: usize = 24;

/// A response ring sized well above the workload so it never back-pressures (this file's subject is
/// STATE, not ring pressure).
const RESPONSE_RING_BYTES: usize = 1 << 16;

/// Drain every response the apply path has emitted into `out`, in ring order. Bounded so a ring that
/// stops advancing (a fail-closed decode halt) is a loud failure rather than an infinite loop.
fn drain_responses(reader: &mut FrameReader, out: &mut Vec<u64>) {
    for _ in 0..(RESPONSE_RING_BYTES / 8) {
        let mut value: Option<u64> = None;
        let outcome = reader.poll(|_version, _typ, payload| {
            value = Some(u64::from_le_bytes(
                payload.try_into().expect("an 8-byte response value"),
            ));
            Ok(())
        });
        if let Some(drained) = value {
            out.push(drained);
        }
        if outcome == PollOutcome::Idle {
            return;
        }
    }
    panic!("the response ring never went Idle — it is halted rather than draining");
}

/// Build a log of `COMMANDS` frames and apply it under the given monotone `limits` SCHEDULE — at each
/// limit, polling to `Idle` before the next one. Returns the serialized state and the ordered response
/// values. This is the shape a commit watermark drives the apply path in: the limit is raised in steps
/// the log has no say over.
fn apply_under_limit_schedule(commands: &[[u8; 16]], limits: &[u64]) -> ([u8; STATE_SERIALIZED_LEN], Vec<u64>) {
    let mut log = Log::with_capacity(LOG_CAPACITY);
    for record in commands {
        log.append(record).expect("the log must hold the workload");
    }
    let mut state = State::default();
    let (mut writer, mut reader) = FrameRing::with_capacity(RESPONSE_RING_BYTES);
    let mut responses = Vec::new();
    for &limit in limits {
        loop {
            match log.poll_apply(&mut state, &mut writer, limit) {
                ApplyPoll::Applied | ApplyPoll::Backpressured => drain_responses(&mut reader, &mut responses),
                ApplyPoll::Idle => break,
                ApplyPoll::DecodeError => panic!("the workload is a valid log; a decode error is a bug"),
            }
        }
        drain_responses(&mut reader, &mut responses);
    }
    (state.serialize(), responses)
}

/// PROVES (**AC6** / **§2.8**): the applied state and the response sequence are IDENTICAL under every
/// `limit` schedule — one frame at a time, all at once, and a schedule whose limits land MID-FRAME. The
/// commit watermark can therefore change WHEN a frame applies but never WHAT applies or in what order.
///
/// ANTI-FAKE: the comparison is byte-equality of the serialized register file plus equality of the whole
/// ordered response vector, against an order-sensitive workload — so a schedule that applied a frame
/// twice, skipped one, or reordered two would produce different bytes. The MID-FRAME schedule is the
/// load-bearing arm and it is the reason this test exists at L5 rather than L2: a quorum estimate is the
/// k-th largest of positions reported by peers, and claim-register row 5 states plainly that a mid-frame
/// commit is a contract violation but NOT a safety hazard — because `poll_apply` applies only frames
/// wholly within the limit, so the effect is under-commit. This arm is that claim, executed: interleaving
/// a mid-frame limit before every real boundary must change nothing observable at all.
///
/// The `one frame at a time` arm additionally pins that raising the limit in the smallest possible steps
/// is indistinguishable from raising it in one jump — the property that lets L5 reuse the L2/L3.1a
/// determinism oracles unchanged.
#[test]
fn the_applied_state_is_identical_under_every_commit_limit_schedule() {
    let commands = workload(COMMANDS);
    let total = COMMANDS as u64 * COMMAND_FRAME_BYTES;

    // (a) the leader-local schedule: one jump straight to the append frontier (the L4.1b shape; the
    //     SHIPPED shape from L5.0 is the quorum watermark, which is schedule (b)/(c)'s family).
    let all_at_once = apply_under_limit_schedule(&commands, &[total]);

    // (b) one frame at a time — the smallest steps a commit watermark can take.
    let per_frame: Vec<u64> = (1..=COMMANDS as u64).map(|frame| frame * COMMAND_FRAME_BYTES).collect();
    let stepped = apply_under_limit_schedule(&commands, &per_frame);

    // (c) a schedule that lands MID-FRAME before every boundary (13 bytes into each 24-byte frame), plus
    //     repeats of the same limit — the shape a mid-frame or repeated quorum estimate produces.
    let mut ragged: Vec<u64> = Vec::with_capacity(3 * COMMANDS);
    for frame in 0..COMMANDS as u64 {
        ragged.push(frame * COMMAND_FRAME_BYTES + 13);
        ragged.push((frame + 1) * COMMAND_FRAME_BYTES);
        ragged.push((frame + 1) * COMMAND_FRAME_BYTES);
    }
    let mid_frame = apply_under_limit_schedule(&commands, &ragged);

    let expected = expected_state(&commands);
    for (label, (state, responses)) in [
        ("all-at-once", &all_at_once),
        ("one-frame-at-a-time", &stepped),
        ("mid-frame-and-repeated", &mid_frame),
    ] {
        assert_eq!(
            *state, expected,
            "★ AC6 / §2.8. ★ Under the `{label}` commit-limit schedule the applied register file is NOT \
             byte-identical to applying the same commands in order. `limit` is a bound on WHEN a frame \
             applies — if it can change WHAT applies, the L5 watermark is an input to the state machine \
             and the determinism spine (SPEC §1) is broken"
        );
        assert_eq!(
            responses.len(),
            COMMANDS,
            "the `{label}` schedule must emit exactly one response per command — {} were emitted",
            responses.len()
        );
    }
    assert_eq!(
        all_at_once.1, stepped.1,
        "the ordered response values must be identical whether the limit jumps to the frontier or \
         advances one frame at a time"
    );
    assert_eq!(
        all_at_once.1, mid_frame.1,
        "★ claim-register row 5, executed. ★ A MID-FRAME limit must be indistinguishable from the \
         boundary below it: `poll_apply` applies only frames WHOLLY within the limit, so a mid-frame \
         commit UNDER-commits (conservative) and can never apply a partial frame"
    );
}

/// PROVES (**AC6**, the two-follower half without the new surface): two followers fed the SAME leader
/// bytes under DIFFERENT chunk schedules reach BYTE-IDENTICAL state at the SAME ack boundary, and each
/// one's independent replay traversal reproduces its own live state exactly.
///
/// ANTI-FAKE: the two followers share no state — each is fed only bytes, one byte at a time versus in a
/// single splice, so their delivery boundaries land in completely different places (including inside
/// frames). Byte-identity of the serialized register file is possible only if the apply path is a pure
/// function of the log bytes. The `replay_serialized` check is a DISTINCT traversal from the live apply
/// cursor, so it catches a live cursor that has drifted from what the retained bytes actually say — the
/// "forever re-auditable" half of SPEC §1. The stream is deliberately cut MID-FRAME so the followers'
/// received frontiers differ from their applied ones and the ack boundary is a genuinely separate
/// number.
#[test]
fn two_followers_fed_the_same_bytes_differently_reach_byte_identical_state_at_the_same_boundary() {
    const WHOLE_FRAMES: usize = 5;
    const PARTIAL_TAIL: usize = 11;

    let commands = workload(COMMANDS);
    let mut log = Log::with_capacity(LOG_CAPACITY);
    for record in &commands {
        log.append(record).expect("the leader log must hold the workload");
    }
    let stream = log.committed_bytes().to_vec();
    let cut = WHOLE_FRAMES * COMMAND_FRAME_BYTES as usize + PARTIAL_TAIL;
    let boundary = WHOLE_FRAMES as u64 * COMMAND_FRAME_BYTES;
    let at_boundary = expected_state(&commands[..WHOLE_FRAMES]);

    // Follower A: one byte at a time (every delivery boundary lands mid-frame at some point).
    let mut follower_a = Follower::with_capacity(LOG_CAPACITY);
    for byte in &stream[..cut] {
        follower_a
            .feed(std::slice::from_ref(byte))
            .expect("a valid stream feeds");
    }

    // Follower B: the identical prefix in ONE splice.
    let mut follower_b = Follower::with_capacity(LOG_CAPACITY);
    follower_b.feed(&stream[..cut]).expect("a valid stream feeds");

    // Follower C: seven bytes at a time — a third, differently-phased schedule.
    let mut follower_c = Follower::with_capacity(LOG_CAPACITY);
    for chunk in stream[..cut].chunks(7) {
        follower_c.feed(chunk).expect("a valid stream feeds");
    }

    for (label, follower) in [
        ("byte-at-a-time", &follower_a),
        ("single-splice", &follower_b),
        ("seven-byte-chunks", &follower_c),
    ] {
        assert_eq!(
            follower.acked_position(),
            boundary,
            "the `{label}` follower must have applied exactly the {WHOLE_FRAMES} wholly-received frames \
             (the {PARTIAL_TAIL}-byte tail is a WAIT, never a trap-applied partial)"
        );
        assert_eq!(
            follower.received_position(),
            cut as u64,
            "and its RECEIVED frontier is the raw byte count, which is strictly ahead of the applied one \
             here — so the ack boundary is a genuinely distinct number rather than a restatement"
        );
        assert_eq!(
            follower.state_serialized(),
            at_boundary,
            "★ AC6. ★ The `{label}` follower's register file must be BYTE-IDENTICAL to the leader's state \
             at the ack boundary {boundary} (the §9 cross-node determinism spine). Identical bytes under \
             any chunk schedule must yield identical state"
        );
        assert_eq!(
            follower.replay_serialized(),
            follower.state_serialized(),
            "the `{label}` follower's INDEPENDENT replay traversal of its own retained bytes must \
             reproduce its live state exactly — the forever-re-auditable half of the spine"
        );
    }

    // And the leader's own retained log replays to the same state at the same limit.
    let mut fresh = State::default();
    let (mut writer, _reader) = FrameRing::with_capacity(RESPONSE_RING_BYTES);
    let mut prefix_log = Log::with_capacity(LOG_CAPACITY);
    for record in &commands[..WHOLE_FRAMES] {
        prefix_log
            .append(record)
            .expect("the prefix log must hold the workload");
    }
    prefix_log.replay(&mut fresh, &mut writer);
    assert_eq!(
        fresh.serialize(),
        at_boundary,
        "the LEADER's own retained log replays to the same byte-identical state at the same boundary — \
         leader and follower are two traversals of one artifact (SPEC §9, the log IS everything)"
    );
}
