//! L4.1a-AC6 — the D17 kill-follower resilience, LOCAL half (SPEC §12 rung L4, §8 D17-L4; design §D20 §2).
//!
//! D17-L4: a slow/dead/reconnecting follower must NOT stall the leader or consume extra leader resource.
//! The retained log IS the retransmit buffer and `follower_sent` is just a cursor into it, so "catch-up
//! via replicate-range" is the SAME code path with a bigger range (D17-L4 discharged structurally). This
//! file proves the DETERMINISTIC core of that at the byte surface: the leader keeps appending while a
//! follower is gone, the log retains every frame (bounded by capacity, never consumed by streaming), and a
//! reconnecting follower catches up from its boundary to byte-identical state via the ordinary stream.
//!
//! COORDINATION POINT (flagged to the team-lead): the leader's *composed two-connection duty loop* — the
//! client SessionNode path plus `replicate_poll`/`ack_poll` over a follower connection, and the follower
//! listener/reconnect — is left OPEN by the design ("the exact types are a coordination point"). The
//! socket half of AC6 (kill the follower's TCP connection ⇒ the leader keeps serving its CLIENT
//! unimpaired) is written against that composition once its shape is confirmed; the resource/convergence
//! core proven here is composition-independent.
//!
//! INTENDED RED at HEAD: `Log::committed_bytes` and the `replication` module do not exist.

#[path = "replication_support/mod.rs"]
mod support;

use conclave_core::command::State;
use conclave_core::log::Log;
use conclave_core::replication::Follower;
use support::{COMMAND_FRAME_BYTES, Leader, add_cmd, set_cmd};

/// A leader that keeps appending, exposing its retained committed byte range as the retransmit buffer.
struct StreamingLeader {
    log: Log,
    state: State,
    applied: Vec<[u8; 64]>, // serialized state after each appended+applied command (ground truth)
}

impl StreamingLeader {
    fn new() -> StreamingLeader {
        StreamingLeader {
            log: Log::with_capacity(support::LOG_CAPACITY),
            state: State::default(),
            applied: Vec::new(),
        }
    }

    /// The client path of this IN-PROCESS test double: append + apply one command, recording the
    /// resulting state. It is not a `LeaderNode` and has no commit rule of its own — the subject of these
    /// tests is the RETAINED LOG (does a laggard cost the leader anything, does a rejoin re-stream), which
    /// L5's quorum commit does not touch.
    fn submit(&mut self, cmd: &[u8; 16]) {
        self.log.append(cmd).expect("leader capacity");
        self.state
            .apply(conclave_core::command::Command::decode(cmd).expect("valid command"));
        self.applied.push(self.state.serialize());
    }

    fn append_position(&self) -> u64 {
        self.log.append_position()
    }

    /// The retransmit buffer: the retained committed bytes `[0, append_position)`.
    fn retained(&self) -> &[u8] {
        self.log.committed_bytes()
    }

    fn final_state(&self) -> [u8; 64] {
        self.applied
            .last()
            .copied()
            .unwrap_or_else(|| State::default().serialize())
    }
}

/// PROVES (**L4.1a-AC6 / D17**, the retained log is the retransmit buffer — a laggard holds NO extra
/// leader resource): the leader keeps APPENDING client commands while a follower is GONE; every frame
/// stays retained; the reconnecting follower catches up from its last boundary — via the SAME ordinary
/// stream, a bigger range — to byte-identical state. The subject is RETENTION, not the commit rule: this
/// rig is an in-process double with no quorum, so L5's change to WHEN a frame is answered leaves every
/// assertion here untouched (whether the leader may ANSWER during the outage is `l5_bend_not_break.rs`).
///
/// ANTI-FAKE: the follower is fed a PREFIX, then "dies" (stops being fed) while the leader appends MANY
/// more commands, then reconnects at its own boundary and is fed the retained tail. If the leader had
/// consumed/zeroed streamed bytes (a queue, not a retained log), the re-streamed `[boundary, end)` would be
/// corrupt and the follower would diverge or fail closed; if the leader had stalled its client path on the
/// dead follower, `submit` would not have advanced. Convergence to `leader.final_state()` proves both: the
/// client path ran unimpaired AND the log retained everything for catch-up. The catch-up uses no separate
/// machinery — the same `feed` over a larger byte range.
#[test]
fn a_reconnecting_follower_catches_up_from_the_retained_log_to_byte_identical_state() {
    let mut leader = StreamingLeader::new();
    // Phase 1: 8 commands; a follower joins and receives the first 5 frames, then DIES.
    for i in 0..8u64 {
        leader.submit(&add_cmd((i % 4) as u8, i + 1));
    }
    let mut follower = Follower::with_capacity(support::LOG_CAPACITY);
    let five = 5 * COMMAND_FRAME_BYTES as usize;
    follower.feed(&leader.retained()[..five]).expect("prefix delivery");
    let boundary = follower.acked_position();
    assert_eq!(
        boundary,
        5 * COMMAND_FRAME_BYTES,
        "the follower holds the first 5 frames"
    );

    // Phase 2: the follower is GONE. The leader keeps ACCEPTING and APPENDING its client's commands — 20
    // more. (In the product a lost majority would stop it ANSWERING them; this double has no quorum, and
    // retention is what is under test here either way.)
    for i in 0..20u64 {
        leader.submit(&set_cmd((i % 8) as u8, 0x100 + i));
    }
    // The retained log grew to hold all 28 frames — a laggard cost the leader nothing but retained bytes.
    assert_eq!(
        leader.append_position(),
        28 * COMMAND_FRAME_BYTES,
        "the leader kept committing while the follower was gone — the client path was NOT stalled"
    );

    // Phase 3: the follower RECONNECTS at its boundary and catches up over the retained tail (one range).
    follower.rejoin_at(boundary);
    follower
        .feed(&leader.retained()[boundary as usize..])
        .expect("catch-up over the retained range");
    assert_eq!(
        follower.state_serialized(),
        leader.final_state(),
        "the reconnecting follower catches up to the leader's BYTE-IDENTICAL state from the retained log — \
         catch-up is the ordinary stream over a bigger range, no separate machinery"
    );
    assert_eq!(
        follower.acked_position(),
        28 * COMMAND_FRAME_BYTES,
        "after catch-up the follower acks the full append_position"
    );
}

/// PROVES (**L4.1a-AC6 / D17-L4**, idempotence by restart-at-position — a range is never re-applied past
/// the follower's boundary): a follower that reconnects and is RE-SENT bytes it already holds (an overlap
/// the leader might re-stream) does not double-apply. Restart-at-JOIN-position means the follower resets to
/// its boundary and the resumed bytes overwrite in place.
///
/// ANTI-FAKE: after receiving 6 frames, the follower re-JOINs at frame 4's boundary (as if the last two
/// frames were tentative) and is re-sent `[frame4, end)` — the final state must equal the leader's, with NO
/// register double-counted (an ADD-heavy workload makes a double-apply diverge loudly). A follower that
/// appended the re-sent bytes past its frontier (instead of overwriting from the boundary) would double the
/// ADDs and red.
#[test]
fn reconnect_re_sending_an_already_held_range_does_not_double_apply() {
    // All ADDs on one register: a double-apply of any frame is immediately visible in the sum.
    let cmds: Vec<[u8; 16]> = (1..=6u64).map(|i| add_cmd(0, i)).collect();
    let leader = Leader::driven_by(&cmds);
    let mut follower = Follower::with_capacity(support::LOG_CAPACITY);

    // Receive all 6 frames.
    follower.feed(&leader.committed).expect("full stream");
    assert_eq!(follower.state_serialized(), leader.final_state());

    // Re-JOIN at frame 4's boundary and re-send [frame4, end) — the overlap must NOT double-apply.
    let rejoin = 4 * COMMAND_FRAME_BYTES;
    follower.rejoin_at(rejoin);
    follower
        .feed(&leader.committed[rejoin as usize..])
        .expect("re-sent overlap");
    assert_eq!(
        follower.state_serialized(),
        leader.final_state(),
        "re-sending an already-held range must converge to the SAME state (idempotence by \
         restart-at-position) — a double-applied ADD would inflate reg[0] and diverge"
    );
}

/// PROVES (**L4.1a-AC6 / D17-L4**, bounded memory — the log is pre-sized, never unbounded): the leader's
/// retained log is bounded by its construction capacity; appending past it is a terminal `LogFull`
/// (fail-closed), never an unbounded allocation or a silent overwrite that would fork a lagging follower.
///
/// ANTI-FAKE: this pins the bound is REAL — a small-capacity leader refuses the append that would exceed it
/// rather than growing without limit (the D17 "no unbounded memory" posture). A follower fed the retained
/// (bounded) range still converges to the bounded leader's state.
#[test]
fn the_leader_log_is_bounded_and_refuses_to_grow_past_capacity() {
    // Capacity for exactly 3 command frames (3 * 24 = 72 bytes).
    let mut log = Log::with_capacity(3 * COMMAND_FRAME_BYTES as usize);
    for i in 0..3u64 {
        log.append(&add_cmd(0, i + 1)).expect("the first three frames fit");
    }
    assert!(
        log.append(&add_cmd(0, 99)).is_err(),
        "a 4th frame past the bounded capacity must be a terminal LogFull — never unbounded growth or a \
         silent overwrite (the D17 bounded-memory posture)"
    );
    assert_eq!(
        log.append_position(),
        3 * COMMAND_FRAME_BYTES,
        "the refused append must not have advanced the log — the retained bytes are unchanged"
    );

    // A follower still converges over the bounded retained range.
    let mut follower = Follower::with_capacity(3 * COMMAND_FRAME_BYTES as usize);
    follower.feed(log.committed_bytes()).expect("bounded range");
    let mut expected = State::default();
    for i in 0..3u64 {
        expected.apply(conclave_core::command::Command::decode(&add_cmd(0, i + 1)).unwrap());
    }
    assert_eq!(follower.state_serialized(), expected.serialize());
}
