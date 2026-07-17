//! L4.1a — the FOLLOWER's bounded-region fail-closed guard (SPEC §12 rung L4, §9; design §D21, D17).
//!
//! The follower's log region IS its receive buffer, PRE-SIZED to the workload (bounded memory, D17). A
//! stream that OUTRUNS the region must fail CLOSED — never silently drop the overflowing bytes (that forks
//! byte-identity, §9) and never grow the region unbounded. This is the follower-side analogue of the
//! leader's `LogFull` (proven in `replication_resilience.rs`), on the path the implementer introduced
//! (`Follower::feed` → `Log::receive`), so it is proven here rather than left as an untested reachable path.

#[path = "replication_support/mod.rs"]
mod support;

use conclave_core::command::State;
use conclave_core::log::Log;
use conclave_core::replication::{Follower, ReplError};
use support::{COMMAND_FRAME_BYTES, set_cmd};

/// The verbatim committed bytes of a leader log driven by `commands` — the wire the follower receives.
fn leader_bytes(commands: &[[u8; 16]]) -> Vec<u8> {
    let mut log = Log::with_capacity(support::LOG_CAPACITY);
    for c in commands {
        log.append(c).expect("leader capacity");
    }
    log.committed_bytes().to_vec()
}

/// PROVES (**L4.1a / D21 / D17**, the follower's bounded region fails closed): a follower whose pre-sized
/// region cannot hold the stream fed to it fails CLOSED — `feed` returns [`ReplError::Overflow`] and the
/// follower marks itself closed — it NEVER silently drops the overflowing bytes and NEVER grows the region.
///
/// ANTI-FAKE: the follower is sized for EXACTLY two frames; a THREE-frame stream overruns it. A follower
/// that grew its region (unbounded) or spliced-and-dropped (silent loss) would NOT report `Overflow` and
/// would NOT close. The `is_closed` teeth distinguish fail-closed from a silent partial accept.
#[test]
fn a_follower_whose_bounded_region_overflows_fails_closed_never_silently_drops() {
    let commands = [set_cmd(0, 111), set_cmd(1, 222), set_cmd(2, 333)];
    let stream = leader_bytes(&commands);

    // A follower sized for EXACTLY two 24-byte frames — the third frame cannot fit.
    let mut follower = Follower::with_capacity(2 * COMMAND_FRAME_BYTES as usize);
    let outcome = follower.feed(&stream);
    assert_eq!(
        outcome,
        Err(ReplError::Overflow),
        "a stream that outruns the follower's pre-sized region must fail closed with Overflow — never a \
         silent drop (which would fork byte-identity, §9) or an unbounded grow (which would break D17)"
    );
    assert!(
        follower.is_closed(),
        "after a region overflow the follower must mark itself closed (the D17 bounded-memory posture)"
    );
    // The received frontier never exceeds the bounded region (the overflowing bytes were refused, not
    // stashed somewhere unbounded).
    assert!(
        follower.received_position() <= 2 * COMMAND_FRAME_BYTES,
        "the received frontier must stay within the bounded region"
    );
}

/// PROVES (**L4.1a / D21**, fail-closed is TERMINAL — a closed follower refuses further input): once the
/// follower has failed closed (here by overflow), a subsequent `feed` is refused, never silently accepted.
///
/// ANTI-FAKE: the second feed carries bytes that WOULD fit a fresh region; a follower that processed input
/// on a closed connection (instead of refusing) would return `Ok`. Only a fail-closed refusal reds an `Ok`.
#[test]
fn a_closed_follower_refuses_further_input() {
    let overflow_stream = leader_bytes(&[set_cmd(0, 1), set_cmd(1, 2), set_cmd(2, 3)]);
    let mut follower = Follower::with_capacity(2 * COMMAND_FRAME_BYTES as usize);
    assert_eq!(follower.feed(&overflow_stream), Err(ReplError::Overflow));
    assert!(follower.is_closed());

    // A follow-up feed of a single well-formed frame is REFUSED (the follower is closed), never accepted.
    let more = leader_bytes(&[set_cmd(3, 44)]);
    assert!(
        follower.feed(&more).is_err(),
        "a closed follower must refuse further input (fail-closed is terminal until a rejoin)"
    );
    assert_eq!(
        follower.state_serialized(),
        State::default().serialize(),
        "the refused input must not have mutated state"
    );
}
