#![cfg(unix)]
//! L4.1b **FIND-0-4** — a `REPL_ACK` is validated on its SEMANTICS, not merely its STRUCTURE, on both
//! sides of the seam that now CONSUMES it.
//!
//! # The hole this closes
//!
//! `decode_repl_ack` checks a frame's SHAPE (length, `len` word, version, typ, zero pad). Until L4.1b
//! nothing checked what the decoded POSITION meant, because nothing consumed it —
//! `FollowerLink::follower_durable` was observed-not-consumed and its first real reader was L5's quorum.
//! L4.1b changed that in two places at once: the DEBT-16 rig completes samples on that frontier, and the
//! cell-2 leader child gates a paid cell on it.
//!
//! **The failure is directional and the gate cannot catch it.** A forward ack — a position past anything
//! the leader ever sent — completes every pending sample instantly, so the rig records latencies of
//! roughly zero and the drain finishes at once. `.max()` then makes the frontier permanent. The result is
//! a beautiful, fast, entirely fictional curve — and D4/D12 are ONE-SIDED: they fail a candidate whose
//! tail REGRESSED, never one that improved. Nothing downstream refuses it.
//!
//! # The two guards, and why both are exercised here
//!
//! * **`FollowerLink::ack_poll`** (`conclave-core`) — the leader's own fail-closed check, mirroring
//!   `validate_join`'s. It carried THREE clauses when this file was written — `term == 0`,
//!   `position <= follower_sent`, `position >= follower_durable` — each O(1) by construction, because
//!   re-walking the log for a frame boundary on every ack would be O(frames) on the single-writer duty
//!   cycle, a forbidden cost on a measured hot path. **L5.0 added a FOURTH** (DEBT-22): the position must
//!   be a frame BOUNDARY, walked forward from a per-link `validated_boundary` cursor seeded at the JOIN
//!   position — which is O(1) AMORTIZED (each frame is walked at most once per link over the run), so the
//!   cost objection above still holds and is why the cursor exists rather than a walk from zero.
//! * **`ReplAckProbe::poll_completions`** (the rig) — an independent clamp against the leader's own
//!   APPEND cursor. Defence in depth over a DIFFERENT bound (sent vs appended), so a regression that
//!   fails either one open still cannot publish.
//!
//! The observable is the same either way and it is the one the campaign reads: `RUN INVALID
//! reason=LostSample`, and NO curve point. That is what makes this test agnostic to which guard fires
//! first — and it is why it stays green if either is hardened further.

use std::io::{Read, Write};
use std::net::{SocketAddr, TcpListener};
use std::thread::JoinHandle;
use std::time::Duration;

use conclave_bench::harness::{InvalidReason, Validity};
use conclave_bench::pipelined::{DrainPolicy, measure_rate_pipelined};
use conclave_bench::probes::repl::{ReplAckProbe, render_capacity_preamble};
use conclave_bench::probes::tcp::{ImdsField, VenueIdentity, identity_preamble_line};
use conclave_core::replication::{encode_repl_ack, encode_repl_join};

/// One appended sample is a 24-byte DATA frame (8-byte header + 16-byte command record).
const FRAME_BYTES: u64 = 24;
/// A generous loopback log/region capacity.
const CAPACITY_BYTES: usize = 1 << 20;
/// Bound on the rig's connect to the scripted peer.
const CONNECT_TIMEOUT: Duration = Duration::from_secs(5);
/// A short drain policy: a forward ack completes everything instantly, and a REFUSED one never
/// completes anything, so neither arm needs to wait out the ratified 5 s.
const SHORT_DRAIN: DrainPolicy = DrainPolicy {
    stall_deadline: Duration::from_millis(300),
    absolute_cap: Duration::from_secs(30),
};

/// This end's identity for a LOOPBACK venue: absent BY CONSTRUCTION, never a failed read.
fn loopback_identity() -> VenueIdentity {
    VenueIdentity {
        instance_id: ImdsField::AbsentByConstruction,
        az: ImdsField::AbsentByConstruction,
    }
}

/// One scripted `REPL_ACK`: sent VERBATIM — including `(term, position)` pairs a real follower could
/// never produce — once the peer has received `after_bytes` of leader stream.
#[derive(Debug, Clone, Copy)]
struct ScriptedAck {
    term: u64,
    position: u64,
    after_bytes: u64,
}

/// Spawn a scripted box B that announces the real preamble, JOINs at `{0,0}`, and then plays `script`
/// IN ORDER: each entry's ack goes out verbatim as soon as the peer has received that entry's byte
/// threshold. Returns its address and a handle yielding the bytes it received.
///
/// A SEQUENCE rather than a single ack, because one of the three guard clauses is only reachable in
/// one: a rewind is defined relative to a frontier the peer must first have established truthfully.
fn spawn_scripted_follower(script: Vec<ScriptedAck>) -> (SocketAddr, JoinHandle<u64>) {
    let listener = TcpListener::bind("127.0.0.1:0").expect("the scripted follower must bind loopback");
    let addr = listener
        .local_addr()
        .expect("the scripted follower must report its address");
    let handle = std::thread::spawn(move || {
        let (mut stream, _peer) = listener.accept().expect("the rig must connect");
        stream
            .write_all(identity_preamble_line(&loopback_identity()).as_bytes())
            .expect("the identity preamble must be writable");
        stream
            .write_all(render_capacity_preamble(CAPACITY_BYTES).as_bytes())
            .expect("the capacity preamble must be writable");
        stream
            .write_all(&encode_repl_join(0, 0))
            .expect("the REPL_JOIN handshake must be writable");

        let mut received: u64 = 0;
        let mut next = 0usize; // the next unplayed script entry
        let mut buf = [0u8; 8192];
        loop {
            match stream.read(&mut buf) {
                Ok(0) => return received,
                Ok(read) => received += read as u64,
                Err(_) => return received,
            }
            // Ack only once the leader has streamed the entry's threshold, so the run is a real one that
            // the ack then corrupts — not a rig that never got started. A TRUTHFUL control waits for the
            // whole stream before acking it; a LYING arm acks a position it was never sent, or rewinds
            // one it already acked. Entries fire IN ORDER (`ack_poll` reads at most one control frame per
            // cycle, so the leader sees them in exactly this order).
            while next < script.len() && received >= script[next].after_bytes {
                let ack = script[next];
                if stream.write_all(&encode_repl_ack(ack.term, ack.position)).is_err() {
                    return received;
                }
                next += 1;
            }
        }
    });
    (addr, handle)
}

/// Drive one rate against a scripted follower that acks `(term, position)` once it has received
/// `ack_when` bytes, returning the verdict and the number of samples recorded.
fn run_against(term: u64, position: u64, ack_when: u64, n: u64) -> (Validity, u64) {
    run_script(
        vec![ScriptedAck {
            term,
            position,
            after_bytes: ack_when,
        }],
        n,
    )
}

/// Drive one rate against a scripted follower playing `script`, returning the verdict and the number of
/// samples recorded.
fn run_script(script: Vec<ScriptedAck>, n: u64) -> (Validity, u64) {
    let (addr, follower) = spawn_scripted_follower(script);
    let mut probe = ReplAckProbe::connect_to_peer(addr, CAPACITY_BYTES, CONNECT_TIMEOUT)
        .expect("the rig must connect to the scripted follower and consume its preamble");
    let run = measure_rate_pipelined(&mut probe, 1_000, n, 0, SHORT_DRAIN);
    drop(probe);
    let _ = follower.join().expect("the scripted follower thread must not panic");
    (run.verdict, run.point.n)
}

/// PROVES (**FIND-0-4**, the money case): a follower acking a position the leader NEVER SENT invalidates
/// the rate — it does not complete every pending sample and publish a fictional curve.
///
/// ANTI-FAKE: this is the exact shape the drift gate cannot catch. `u64::MAX` completes every pending
/// sample the instant it is admitted, so a rig without the guard records `n` samples of ~zero latency,
/// drains immediately, and reports a SUSTAINED rate — a curve that is fast, complete, plausible, and
/// entirely fictional, which D4/D12 (one-sided: they fail a regression, never an improvement) would pass
/// forever.
///
/// ★ WHICH MUTATION REDS THIS — read before calling it vacuous. ★ **BOTH** position guards must be
/// mutated fail-open; either alone leaves THIS test GREEN, and that green is CORRECT — the other guard
/// still refuses, so the run still fails closed, which IS the property being pinned.
///
/// The POSITION bound is DOUBLY-sourced over two DIFFERENT quantities (the link bounds by what was
/// SENT; the rig clamps by what was APPENDED), so it needs both mutations. The TERM check is
/// SINGLE-sourced in `replication.rs`, so removing the link checks reds the term test on its own. That
/// asymmetry is why the per-arm outcomes differ — a green arm below is defence in depth doing its job,
/// not a hole. MEASURED, not reasoned — and recorded as WHICH TESTS RED rather than as pass/fail counts,
/// because a count decays the moment an arm is added (it did: the FIND-5-3 rewind test arrived after this
/// table was first written, and the numbers silently stopped matching the file):
///
/// | mutation | THIS test | which tests in this file red |
/// |---|---|---|
/// | `replication.rs` position + term checks removed (rig clamp live) | **green** — the rig clamp refuses | the TERM arm (term is single-sourced here), and the REWIND arm (monotonicity is one of the removed checks) |
/// | `repl.rs` clamp removed (link checks live) | **green** — the link refuses | none — all arms pass |
/// | **BOTH removed** | **RED** | the FORWARD-ACK, TERM and REWIND arms; the truthful-ack control stays green |
/// | `\|\| position < self.follower_durable` alone removed | green | **NONE — see the L5.0 update below** |
///
/// ★ THE LAST ROW CHANGED AT L5.0, AND THE OLD ENTRY WAS THE KIND OF FALSE RATIONALE RULE 1 FORBIDS. ★ It
/// read *"the REWIND arm only"*, which was true when written and is now false. L5.0's DEBT-22 closure
/// added the fourth `ack_poll` clause — a forward-only boundary walk from a `validated_boundary` cursor
/// SEEDED at the JOIN position — and `validated_boundary >= follower_durable` always holds (both advance
/// together on every accepted ack; the cursor starts at the JOIN, the frontier at 0), so the walk refuses
/// every rewind BEFORE the monotonicity clause is reached. **MEASURED, not reasoned:** deleting
/// `|| position < self.follower_durable` and running both suites left THIS FILE 4/4 green and
/// `conclave-core/tests/l5_ack_contract.rs` 5/5 green; the clause was then restored. It is KEPT (rule 1b:
/// a guard that became redundant is not one you may delete) because it is O(1), because it keeps a rewind
/// attributable to MONOTONICITY rather than to cursor geometry, and because the subsumption is
/// CONDITIONAL on the cursor's JOIN seeding — change that seeding and the hole re-opens.
///
/// That is why this test asserts the COMPOSED property. The TERM half below is isolable and
/// mutation-proven on its own; the REWIND half is now covered by two independent mechanisms, and its
/// registry row (`deploy/l3c/guard-registry.json`) carries the same correction.
#[test]
fn a_follower_acking_a_position_the_leader_never_sent_invalidates_the_rate() {
    const N: u64 = 8;

    let (verdict, recorded) = run_against(0, u64::MAX, FRAME_BYTES, N);
    assert_eq!(
        verdict,
        Validity::Invalid(InvalidReason::LostSample),
        "a forward ack (u64::MAX — past anything the leader appended, let alone sent) must FAIL the rate \
         CLOSED. Admitting it completes every pending sample at once and publishes a fast, complete, \
         fictional curve that the ONE-SIDED D4/D12 gate can never refuse"
    );
    assert!(
        recorded < N,
        "no sample may be completed against a frontier the leader never sent; {recorded} of {N} were \
         recorded"
    );

    // A forward ack that is merely PLAUSIBLE — one frame past the whole run — must be refused too, so the
    // guard is a bound on what was SENT and not a filter on an absurd sentinel value.
    let (verdict, recorded) = run_against(0, (N + 1) * FRAME_BYTES, FRAME_BYTES, N);
    assert_eq!(
        verdict,
        Validity::Invalid(InvalidReason::LostSample),
        "an ack ONE FRAME past the whole run is still a position the leader never sent, and it still \
         completes samples that were never acked — the guard must bound by what was SENT, not reject a \
         magic value"
    );
    assert!(recorded < N, "got {recorded} of {N} recorded");
}

/// PROVES (**FIND-0-4**, the term half): a NON-ZERO term on an ack fails the link closed, exactly as
/// `validate_join` refuses a non-zero term on the handshake.
///
/// ANTI-FAKE: the module doc of `replication.rs` has always claimed `term` is validated `== 0`; until
/// this slice the ack path destructured it as `_term` and ignored it, so the claim was a
/// docstring–code divergence on a load-bearing path (SPEC §5 forbidden-pattern 10).
///
/// ★ This is a ONE-VARIABLE differential against
/// [`the_same_rig_against_a_truthful_ack_is_not_invalidated_by_the_guard`]: identical script, identical
/// position, identical timing — ONLY the term differs. ★ That matters, and an earlier draft of this test
/// got it wrong: acking a PARTIAL position (one frame of eight) made the run `LostSample` because seven
/// samples were never acked, so the test passed with the term check REMOVED. It now acks the WHOLE stream
/// truthfully, so without the term check every sample completes and the verdict is not `LostSample` —
/// mutation-proven: deleting the check reds this test alone.
#[test]
fn an_ack_carrying_a_non_zero_term_fails_the_link_closed() {
    const N: u64 = 8;

    let (verdict, _) = run_against(1, N * FRAME_BYTES, N * FRAME_BYTES, N);
    assert_eq!(
        verdict,
        Validity::Invalid(InvalidReason::LostSample),
        "L4 builds NO term logic — a non-zero term is the L5 seam and is refused at the JOIN, so it must \
         be refused on the ACK too. At L5 a stale pre-truncation ack is indistinguishable from corruption \
         unless the term is the ack's identity, which is the entire reason the field is carried"
    );
}

/// PROVES (**FIND-5-3**, the monotonicity half): a follower that acks truthfully and then REWINDS to a
/// lower boundary fails the link closed — the durable watermark is monotonic by definition, so a rewind
/// is corruption or a stale duplicate, never a fact.
///
/// ANTI-FAKE — and this arm's construction is the whole finding. ★ A bare rewind is INVISIBLE. ★ The
/// rig clamps its own frontier monotonic (`self.frontier.max(durable)`), so admitting a rewind changes
/// nothing observable on its own: the samples above the rewind stay pending either way and the rate is
/// `LostSample` with the clause present OR absent. That is exactly why an earlier three-arm file left
/// this clause untested while two documents called the guard mutation-proven.
///
/// So the script makes the rewind LOAD-BEARING by continuing past it:
///
///  1. ack `4 × FRAME_BYTES` — TRUTHFUL, and it establishes the frontier a rewind is measured against;
///  2. ack `2 × FRAME_BYTES` — the REWIND (still `<= follower_sent`, still `term == 0`, so ONLY the
///     monotonicity clause can refuse it — a one-variable differential against the truthful control);
///  3. ack `N × FRAME_BYTES` — TRUTHFUL again, and it would complete every remaining sample.
///
/// With the clause: step 2 closes the link, step 3 is never read, and the rate is `LostSample` with
/// strictly fewer than `N` recorded. Without it: step 2 is absorbed by the `.max()` and step 3 completes
/// the run normally. MEASURED, not reasoned — deleting `|| position < self.follower_durable` from
/// `conclave-core/src/replication.rs::FollowerLink::ack_poll` reds THIS arm and no other in this file —
/// recorded as WHICH arm rather than as a pass/fail count, which decays the moment another arm is added
/// (see the table above, where exactly that happened).
///
/// The DIFFERENTIAL CONTROL is arm (b) of
/// [`the_same_rig_against_a_truthful_ack_is_not_invalidated_by_the_guard`]: the identical three-ack
/// script with step 2 pointed FORWARD instead of backward, so the refusal here is attributable to the
/// rewind rather than to the mere fact of acking three times.
#[test]
fn an_ack_that_rewinds_below_the_observed_durable_frontier_fails_the_link_closed() {
    const N: u64 = 8;

    let (verdict, recorded) = run_script(
        vec![
            ScriptedAck {
                term: 0,
                position: 4 * FRAME_BYTES,
                after_bytes: 4 * FRAME_BYTES,
            },
            ScriptedAck {
                term: 0,
                position: 2 * FRAME_BYTES,
                after_bytes: N * FRAME_BYTES,
            },
            ScriptedAck {
                term: 0,
                position: N * FRAME_BYTES,
                after_bytes: N * FRAME_BYTES,
            },
        ],
        N,
    );

    assert_eq!(
        verdict,
        Validity::Invalid(InvalidReason::LostSample),
        "a durable frontier that went BACKWARDS is corruption or a stale duplicate, never a fact — the \
         link must fail CLOSED at the rewind rather than keep consuming a stream whose ack semantics it \
         can no longer trust. Admitting it lets the very next ack complete the run and publish the curve"
    );
    assert!(
        recorded < N,
        "the link must have closed AT the rewind, so the truthful ack that followed it can never have \
         been read; {recorded} of {N} were recorded"
    );
}

/// PROVES (the differential control): the SAME rig, against a follower acking a position it really was
/// sent, measures normally — so the refusals above are a guard that discriminates, not one that fires
/// unconditionally.
///
/// ANTI-FAKE: without this arm, a `poll_completions` that simply always errored would pass all three
/// refusal tests. The acks here are legitimate END boundaries, sent only after the follower has actually
/// received them — the honest sequencing a real `FollowerNode` produces. Two arms, because the refusals
/// above have two shapes: a SINGLE ack (the forward-ack and term arms) and a THREE-ack sequence (the
/// rewind arm), and a guard that refused every second ack would pass the rewind test for the wrong
/// reason.
#[test]
fn the_same_rig_against_a_truthful_ack_is_not_invalidated_by_the_guard() {
    const N: u64 = 8;

    // (a) The SINGLE-ack control waits for the WHOLE stream before acking it, which is what a real
    //     follower does: it can only ack bytes it has received, and the leader can only have SENT what
    //     the follower received. This is byte-for-byte the non-zero-term test's script with `term = 0` —
    //     the ONE variable.
    let (verdict, recorded) = run_against(0, N * FRAME_BYTES, N * FRAME_BYTES, N);
    assert_ne!(
        verdict,
        Validity::Invalid(InvalidReason::LostSample),
        "acking exactly what the leader streamed is what a REAL follower does — a guard that refused it \
         would make the tests above vacuous and would refuse every honest cell"
    );
    assert_eq!(
        recorded, N,
        "every sample the follower truthfully acked must be recorded"
    );

    // (b) The SEQUENCE control: the rewind arm's script with step 2's DIRECTION as the one variable
    //     (2 × FRAME_BYTES becomes 6 × FRAME_BYTES, i.e. forward instead of backward). Same three acks,
    //     same thresholds, same term, same rate — so the rewind arm's refusal is attributable to the
    //     rewind and to nothing else about acking three times.
    let (verdict, recorded) = run_script(
        vec![
            ScriptedAck {
                term: 0,
                position: 4 * FRAME_BYTES,
                after_bytes: 4 * FRAME_BYTES,
            },
            ScriptedAck {
                term: 0,
                position: 6 * FRAME_BYTES,
                after_bytes: N * FRAME_BYTES,
            },
            ScriptedAck {
                term: 0,
                position: N * FRAME_BYTES,
                after_bytes: N * FRAME_BYTES,
            },
        ],
        N,
    );
    assert_ne!(
        verdict,
        Validity::Invalid(InvalidReason::LostSample),
        "a MONOTONE sequence of truthful acks is the normal cadence of a real follower (it acks on \
         advance, repeatedly) — refusing it would make the rewind test pass for the wrong reason"
    );
    assert_eq!(
        recorded, N,
        "every sample covered by a monotone truthful ack sequence must be recorded"
    );
}
