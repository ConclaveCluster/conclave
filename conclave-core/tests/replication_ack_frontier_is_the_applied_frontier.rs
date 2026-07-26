//! L4.1b **AC8** — ★ THE RULE-7 ORACLE FOR SPEC **D21**'s CORRECTED WORDING. ★
//!
//! # Why this file exists (read before changing anything in it)
//!
//! The L4.1 parent design asserted, and the FROZEN SPEC **D21** row repeated, that *"follower-apply is
//! OFF the measured ack leg — the ack keys on the record/boundary frontier, upstream of apply."* That is
//! **FALSE of the shipped artifact** (`deploy/l4/L4.1b-RIG-DESIGN.md` §2/C1): `Follower::acked_position()`
//! IS `log.applied_position()`, apply runs SYNCHRONOUSLY inside every receive (`Follower::receive_from` →
//! `Follower::apply_to_frontier`), and `FollowerNode::ack_poll` frames an ack only when the APPLIED
//! frontier advances — all in `conclave-core/src/replication.rs`. **There is no separate record frontier
//! upstream of apply — the apply cursor IS the boundary walk.** (Cited BY NAME, not by line: this
//! docstring is the AC8 oracle's own statement of what it binds, and a line cite silently re-points under
//! any upstream insertion — FIND-5-2.)
//!
//! SPEC v1.20 corrects the row to: *"the ack keys on the APPLIED complete-frame frontier; follower apply
//! is synchronous with receive and its per-frame cost is INSIDE the measured `repl-ack-rt` leg, priced
//! entirely as layer overhead (conservative — the follower software has no separate floor)."*
//!
//! Both governance errors (D21 and D22) were the SAME mechanism: **a design-doc `inference` that
//! travelled into a frozen row as prose, with NO executable oracle binding it** (CLAUDE.md rule 7, one
//! level up from PLAN). `just ci`, the drift gate and 47 behavioural tests were all green while the row
//! said something the code did not do. **This file is the mechanism that stops it recurring.**
//!
//! ★ IF A TEST HERE FAILS, THE CORRECT RESPONSE IS TO REVISIT SPEC §8 D21 — not to relax the test. ★ A
//! failure means the follower's ack frontier and its APPLIED frontier have diverged (someone added a
//! separate record/boundary frontier, or made apply lazy/bounded per receive), which changes what the
//! measured `repl-ack-rt` leg CONTAINS and therefore what a reviewer may derive from the row.
//!
//! # Why the existing L4.1a suite does not already cover this
//!
//! `replication_convergence.rs::a_follower_acks_only_a_complete_frame_boundary` proves the acked position
//! is a frame BOUNDARY. A separate record frontier would ALSO be a frame boundary, so that test stays
//! green through exactly the divergence D21's wording forbids. The oracle here is stronger and different:
//! it entangles the acked position with the **APPLIED STATE**, so the ack can only ever be the frontier
//! whose commands have actually run.
//!
//! # The anti-fake construction
//!
//! Every command is `SET r0 = i+1`, so **`reg[0]` of the serialized state IS the number of commands
//! applied** — an independent, order-sensitive witness of the apply cursor that owes nothing to the
//! getter under test. The oracle is then `acked_position == reg0 * FRAME_BYTES`, asserted at EVERY byte
//! prefix of the stream (including the mid-frame prefixes where a record frontier and an applied frontier
//! would visibly differ), immediately after a single whole-stream `feed` (which catches a lazy/bounded
//! apply), and finally ON THE WIRE through the real `FollowerNode` — where what the LEADER decodes out of
//! a real `REPL_ACK` frame must be that same applied frontier.

use std::io::{ErrorKind, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::Path;
use std::time::{Duration, Instant};

use conclave_core::command::{Command, STATE_SERIALIZED_LEN, State};
use conclave_core::log::Log;
use conclave_core::replication::{Follower, FollowerNode, REPL_ACK_FRAME_LEN, decode_repl_ack, decode_repl_join};

/// A DATA frame carrying a 16-byte command record is 24 bytes (8-byte header + 16), already 8-aligned.
const FRAME_BYTES: u64 = 24;

/// A generous log/region capacity for these small workloads.
const CAPACITY: usize = 1 << 16;

/// The `SET` opcode on the public command wire (`command.rs`).
const OP_SET: u8 = 1;

/// Bound on every socket condition wait — turns a BUG into a loud failure, never a hang.
const WIRE_DEADLINE: Duration = Duration::from_secs(10);

/// Build a 16-byte `SET key=operand` command wire record (opcode @0, key @1, require-zero pad @2..8,
/// LE operand @8..16).
fn set_cmd(key: u8, operand: u64) -> [u8; 16] {
    let mut record = [0u8; 16];
    record[0] = OP_SET;
    record[1] = key;
    record[8..16].copy_from_slice(&operand.to_le_bytes());
    record
}

/// The COUNTING workload: command `i` is `SET r0 = i+1`, so after applying `k` of them `reg[0] == k`.
/// This is what makes the applied frontier readable off the STATE, independently of the cursor getter
/// this file exists to bind.
fn counting_workload(count: u64) -> Vec<[u8; 16]> {
    (0..count).map(|i| set_cmd(0, i + 1)).collect()
}

/// The leader's verbatim committed bytes for `commands` — the wire a follower receives (SPEC §9, "the log
/// IS the wire": zero re-encode).
fn leader_bytes(commands: &[[u8; 16]]) -> Vec<u8> {
    let mut log = Log::with_capacity(CAPACITY);
    for command in commands {
        log.append(command).expect("the leader log must hold the workload");
    }
    log.committed_bytes().to_vec()
}

/// `reg[0]` of a serialized state — with the counting workload, THE NUMBER OF COMMANDS APPLIED.
fn applied_count(state: &[u8; STATE_SERIALIZED_LEN]) -> u64 {
    u64::from_le_bytes(state[0..8].try_into().expect("reg[0] is the first 8 bytes"))
}

// ─── AC8 (1) — the invariant at EVERY byte prefix ────────────────────────────────────────────────────────

/// PROVES (**AC8**, the D21 rule-7 oracle): at EVERY byte prefix of the leader's stream, the follower's
/// ackable frontier equals its APPLIED frontier exactly — `acked_position == (commands applied) * 24`.
///
/// ANTI-FAKE: the applied count is read from the STATE (`reg[0]`, the counting workload), so the
/// assertion never compares the getter with itself. Feeding one byte at a time forces the mid-frame
/// prefixes where a separate RECORD frontier would sit AHEAD of the applied one — the exact divergence
/// D21's original (false) wording described — and the run asserts such a prefix genuinely occurred, so
/// the oracle cannot pass vacuously on a stream that was never partial.
#[test]
fn the_ack_frontier_equals_the_applied_frontier_at_every_byte_prefix() {
    let commands = counting_workload(6);
    let stream = leader_bytes(&commands);
    let mut follower = Follower::with_capacity(CAPACITY);

    let mut saw_partial_prefix = false;
    for (index, byte) in stream.iter().enumerate() {
        follower.feed(std::slice::from_ref(byte)).expect("a valid stream feeds");
        let acked = follower.acked_position();
        let received = follower.received_position();
        let applied = applied_count(&follower.state_serialized());

        assert_eq!(
            received,
            index as u64 + 1,
            "the RECEIVED frontier is the raw byte count spliced so far"
        );
        assert_eq!(
            acked,
            applied * FRAME_BYTES,
            "★ SPEC D21 (v1.20): the follower's ack keys on the APPLIED complete-frame frontier. ★ After \
             {} bytes the state shows {applied} command(s) applied, so the ackable frontier must be \
             {}; it is {acked}. A frontier AHEAD of the applied one means a separate record/boundary \
             cursor was introduced upstream of apply — which is precisely what D21's ORIGINAL (false) \
             wording claimed and what the v1.20 correction removed. Do not relax this test: revisit the \
             SPEC row",
            index + 1,
            applied * FRAME_BYTES
        );
        assert!(
            acked <= received,
            "the ackable frontier can never exceed the bytes actually received ({acked} > {received})"
        );
        if acked < received {
            saw_partial_prefix = true;
        }
    }

    assert!(
        saw_partial_prefix,
        "the byte-at-a-time feed must have produced at least one MID-FRAME prefix (acked < received) — \
         otherwise this oracle never visited the states where a record frontier and an applied frontier \
         would differ, and it would pass vacuously"
    );
    assert_eq!(
        follower.acked_position(),
        commands.len() as u64 * FRAME_BYTES,
        "the whole stream is eventually applied and ackable"
    );
    assert_eq!(
        applied_count(&follower.state_serialized()),
        commands.len() as u64,
        "every command in the counting workload ran, in order"
    );
}

/// PROVES (**AC8**, the SYNCHRONOUS-apply half of D21's corrected wording): a single `feed` of the whole
/// stream leaves EVERY wholly-received frame already applied — apply runs inside the receive, so its
/// per-frame cost is INSIDE the measured `repl-ack-rt` leg.
///
/// ANTI-FAKE: the state is read IMMEDIATELY after `feed` returns, with no intervening call, so a
/// deferred, lazy or per-cycle-BOUNDED apply is caught. That mutation is a live possibility — "bounded
/// apply" is D21's own language — and it is exactly the shape that would make the ack frontier and the
/// applied frontier diverge: an implementation that acked the received boundary while applying `N` frames
/// per cycle would report the full `acked` here with `applied` short of it, redding both assertions.
#[test]
fn a_single_feed_applies_every_wholly_received_frame_before_returning() {
    let commands = counting_workload(32);
    let stream = leader_bytes(&commands);
    let mut follower = Follower::with_capacity(CAPACITY);

    follower.feed(&stream).expect("a valid whole stream feeds");

    assert_eq!(
        applied_count(&follower.state_serialized()),
        commands.len() as u64,
        "★ SPEC D21 (v1.20): apply is SYNCHRONOUS with receive. ★ All {} frames were wholly received in \
         ONE feed, so all {} commands must already have run when it returned. A short count means apply \
         became deferred/bounded — the per-frame apply cost then leaves the measured `repl-ack-rt` leg \
         and the drift budget derived from D21 is wrong",
        commands.len(),
        commands.len()
    );
    assert_eq!(
        follower.acked_position(),
        commands.len() as u64 * FRAME_BYTES,
        "and the whole applied range is immediately ackable"
    );
    assert_eq!(
        follower.acked_position(),
        follower.received_position(),
        "with the whole stream received on frame boundaries, the applied frontier and the received \
         frontier coincide — there is NO third cursor between them"
    );
}

// ─── AC8 (2) — the same invariant ON THE WIRE, as the LEADER observes it ─────────────────────────────────

/// A connected loopback pair (both ends blocking on return; `FollowerNode` sets its own end non-blocking).
fn loopback_pair() -> (TcpStream, TcpStream) {
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind loopback");
    let addr = listener.local_addr().expect("local addr");
    let leader_end = TcpStream::connect(addr).expect("connect loopback");
    let (follower_end, _peer) = listener.accept().expect("accept loopback");
    (leader_end, follower_end)
}

/// Read exactly one 24-byte control frame from `stream`, pumping `follower` between polls so the
/// follower's duties keep running. A bounded condition wait, never a fixed sleep.
fn read_control_frame(stream: &mut TcpStream, follower: &mut FollowerNode) -> [u8; REPL_ACK_FRAME_LEN] {
    let mut frame = [0u8; REPL_ACK_FRAME_LEN];
    let mut filled = 0usize;
    let deadline = Instant::now() + WIRE_DEADLINE;
    while filled < REPL_ACK_FRAME_LEN {
        follower.receive_poll();
        follower.ack_poll();
        match stream.read(&mut frame[filled..]) {
            Ok(0) => panic!("the follower closed the control channel before sending a whole frame"),
            Ok(read) => filled += read,
            Err(ref error) if error.kind() == ErrorKind::WouldBlock => {}
            Err(error) => panic!("control-channel read failed: {error}"),
        }
        assert!(
            Instant::now() < deadline,
            "no complete control frame arrived within {WIRE_DEADLINE:?} ({filled} of \
             {REPL_ACK_FRAME_LEN} bytes)"
        );
    }
    frame
}

/// PROVES (**AC8**, the wire form — what the LEADER actually observes): the position inside the real
/// `REPL_ACK` frame the follower puts on the wire IS the follower's applied frontier, even when the
/// received frontier is strictly ahead of it (a partial tail).
///
/// ANTI-FAKE: the leader end is fed `K` whole frames PLUS a mid-frame fragment, so the received frontier
/// and the applied frontier are DIFFERENT NUMBERS in the same instant. The ack is then decoded with the
/// production `decode_repl_ack` and compared against the applied count read off the follower's STATE —
/// so an implementation that acked the received/record frontier would put `K*24 + 9` on the wire and red.
/// (`validate_join` would also refuse that non-boundary position, so the two rows reinforce each other.)
/// The JOIN handshake is decoded first with the production `decode_repl_join`, proving the frame that
/// follows really is the follower's ack rather than a leftover handshake byte.
#[test]
fn the_ack_frame_on_the_wire_carries_the_applied_frontier_not_the_received_one() {
    const WHOLE_FRAMES: u64 = 5;
    const PARTIAL_TAIL_BYTES: usize = 9;

    let commands = counting_workload(WHOLE_FRAMES + 2);
    let stream_bytes = leader_bytes(&commands);
    let cut = WHOLE_FRAMES as usize * FRAME_BYTES as usize + PARTIAL_TAIL_BYTES;

    let (mut leader_end, follower_end) = loopback_pair();
    let mut follower = FollowerNode::new(follower_end, CAPACITY).expect("the follower connects and JOINs");
    leader_end.set_nonblocking(true).expect("non-blocking leader end");

    // The handshake the follower's constructor sent, decoded with the PRODUCTION decoder.
    let join = read_control_frame(&mut leader_end, &mut follower);
    assert_eq!(
        decode_repl_join(&join).expect("the first control frame must be a valid REPL_JOIN"),
        (0, 0),
        "a fresh follower JOINs at term 0, position 0 (design §C4: production reconnect at L4 is a FRESH \
         FollowerNode joining at {{0,0}})"
    );

    // Deliver 5 whole frames plus a mid-frame fragment: received and applied are now different numbers.
    leader_end
        .write_all(&stream_bytes[..cut])
        .expect("the leader must be able to stream its log bytes");

    let ack = read_control_frame(&mut leader_end, &mut follower);
    let (term, position) = decode_repl_ack(&ack).expect("the follower's ack must decode with the real codec");

    assert_eq!(term, 0, "L4 builds no term logic; the ack carries term 0");
    assert_eq!(
        applied_count(&follower.state_serialized()),
        WHOLE_FRAMES,
        "exactly the {WHOLE_FRAMES} wholly-received frames may have been applied — the partial tail is a \
         WAIT, never a trap-applied zero-payload command"
    );
    assert_eq!(
        position,
        WHOLE_FRAMES * FRAME_BYTES,
        "★ SPEC D21 (v1.20): the ack on the wire carries the APPLIED complete-frame frontier. ★ The \
         follower holds {cut} received bytes but has applied {WHOLE_FRAMES} frames, so the leader must \
         see {}. Seeing {cut} (the RECEIVED frontier) means a record cursor is being acked upstream of \
         apply — the divergence the D21 correction forbids, and a mid-frame position `validate_join` \
         would itself refuse",
        WHOLE_FRAMES * FRAME_BYTES
    );

    // Reference: the same commands applied to a fresh state must produce the same register file — the
    // ack position and the state are two views of ONE cursor.
    let mut reference = State::default();
    for command in commands.iter().take(WHOLE_FRAMES as usize) {
        reference.apply(Command::decode(command).expect("a valid command"));
    }
    assert_eq!(
        follower.state_serialized(),
        reference.serialize(),
        "the follower's state at the acked frontier is byte-identical to applying exactly those frames \
         (the §9 cross-node spine)"
    );
}

// ─── AC8 (3) — rule 1b: this mechanism must be visibly deletable, never silently deletable ───────────────

/// PROVES (**CLAUDE.md rule 1b**, applied to the mechanism that exists to stop C1 recurring): the D21
/// oracle is registered in `deploy/l3c/guard-registry.json`, so deleting it shows up as a DELETED
/// REGISTRY ROW — a diff a reviewer sees.
///
/// ANTI-FAKE: rule 1b exists because *"the pre/post delta machinery was DELETED in order to fix a keying
/// bug INSIDE it"*. This oracle is the only executable thing binding a FROZEN SPEC row to shipped code;
/// if it can be removed silently, the row can go false again exactly as it did the first time — and the
/// next reviewer will again derive a wrong budget from prose nothing checks. Registering it is what makes
/// its removal a hazard-proof obligation rather than a one-line deletion.
#[test]
fn the_d21_oracle_is_registered_as_a_must_survive_guard() {
    let registry = Path::new(env!("CARGO_MANIFEST_DIR")).join("../deploy/l3c/guard-registry.json");
    let text = std::fs::read_to_string(&registry)
        .unwrap_or_else(|error| panic!("the guard registry {} must be readable: {error}", registry.display()));
    let name = "the_ack_frontier_equals_the_applied_frontier_at_every_byte_prefix";
    assert!(
        text.contains(name),
        "the D21 rule-7 oracle `{name}` must be registered as a must-survive guard in {} (rule 1b), with \
         a hazard statement naming what it guards: it is the ONLY executable mechanism binding SPEC §8 \
         D21's corrected wording to the shipped `conclave-core` code. Unregistered, it can be deleted in \
         one line and the frozen row silently goes false again — the exact failure the L4.1b tripwire \
         sweep found",
        registry.display()
    );
}
