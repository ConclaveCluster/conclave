//! L5.0 **AC2** — `quorum_position` / `quorum_threshold`, exhaustively (`deploy/l5/L5-LAYER-DESIGN.md`
//! §5, §2.2, claim-register rows 1 + 3).
//!
//! ★ THIS FILE WAS WRITTEN RED-BY-CONSTRUCTION, before `conclave_core::quorum` existed. ★ It was the
//! first of the three L5.0 files to name the new surface, and it did not compile against the tree it was
//! written against — which is what made it an existence proof rather than a re-description. That surface
//! SHIPPED at L5.0, so the statement is kept in the PAST TENSE rather than deleted: the provenance is
//! worth keeping, the present-tense claim would be false the moment the slice commits.
//!
//! The authoritative statement of that surface — every symbol Step 3 had to provide, and the semantics
//! each one owes — lives in the header of `l5_three_node_quorum.rs` and is deliberately NOT restated
//! here, so the two cannot drift.
//!
//! # Why the pure function gets its own exhaustive file
//!
//! The commit rule is four lines of arithmetic, and every safety property of the rung rests on them:
//!
//! ```text
//! k               = quorum_threshold(configured_members) = (configured_members >> 1) + 1
//! positions       = { leader.append_position } union { link.follower_durable : link NOT closed }
//! quorum_estimate = the k-th largest of `positions`, with FEWER-THAN-k positions => 0
//! commit          = max(commit, quorum_estimate)
//! ```
//!
//! Aeron's own shape: `ClusterMember.quorumThreshold` is `(memberCount >> 1) + 1` and
//! `ClusterMember.quorumPosition` inserts into a descending ranked array and returns its LAST slot, with
//! the array allocated once at the CONFIGURED size and zeroed per call — so fewer than `k` inserts leaves
//! that slot 0 (`../aeron/aeron-cluster/src/main/java/io/aeron/cluster/ClusterMember.java:853-856`,
//! `:867-895`; design claim-register row 1). This file pins the same input/output contract on our own
//! function, over every shape a live cluster can present it with.
//!
//! The BEHAVIORAL proofs that this arithmetic is actually the one on the client path live in
//! `l5_commit_gate.rs` and `l5_three_node_quorum.rs`; a pure function that is never wired is a component
//! test, which is exactly how a slice passes Step 2 without a pipeline.
//!
//! ★ The MEASURED mutation matrix for the whole L5.0 suite — including row **F**, where a fewer-than-k
//! rule that answers the largest offered position instead of 0 reds `fewer_than_k_positions_is_zero_…`
//! HERE and two behavioral arms elsewhere — lives in ONE place: the header of `l5_three_node_quorum.rs`.
//! Deliberately not restated here so the two cannot drift.

use conclave_core::log::Position;
use conclave_core::quorum::{quorum_position, quorum_threshold};

/// The largest configured cluster size these tests exercise (bounds the fixed scratch arrays).
const MAX_MEMBERS: usize = 9;

/// Compute the `threshold`-th largest of `positions` INDEPENDENTLY of the function under test: sort a
/// copy descending and index it. Allocating and O(n log n) — it is a reference, not the implementation.
/// Fewer than `threshold` positions has no k-th largest at all, which the contract defines as 0.
fn kth_largest_reference(positions: &[Position], threshold: usize) -> Position {
    if positions.len() < threshold || threshold == 0 {
        return 0;
    }
    let mut sorted = positions.to_vec();
    sorted.sort_unstable_by(|a, b| b.cmp(a));
    sorted[threshold - 1]
}

/// Every permutation of `values` (Heap's algorithm) — the input orders a live cluster can present, since
/// `positions` is built by walking the links in construction order and a closed link drops out anywhere.
fn permutations(values: &[Position]) -> Vec<Vec<Position>> {
    fn generate(working: &mut Vec<Position>, size: usize, out: &mut Vec<Vec<Position>>) {
        if size <= 1 {
            out.push(working.clone());
            return;
        }
        for index in 0..size {
            generate(working, size - 1, out);
            if size.is_multiple_of(2) {
                working.swap(index, size - 1);
            } else {
                working.swap(0, size - 1);
            }
        }
    }
    let mut working = values.to_vec();
    let mut out = Vec::new();
    let size = working.len();
    generate(&mut working, size, &mut out);
    out
}

/// Evaluate `quorum_position` with a caller-owned scratch sized exactly to the threshold (Aeron's shape:
/// the ranked array is allocated once at `quorumThreshold(configured_members)`).
fn quorum(positions: &[Position], threshold: usize) -> Position {
    let mut ranked = [0u64; MAX_MEMBERS];
    quorum_position(positions, threshold, &mut ranked[..threshold])
}

/// PROVES (**AC2**, the threshold): `quorum_threshold(n)` is `(n >> 1) + 1` for every configured cluster
/// size — and that value is a genuine MAJORITY of `n`, never a plurality.
///
/// ANTI-FAKE: the expected values are LITERALS, so a re-derivation from the formula cannot satisfy the
/// test with the same off-by-one it introduced; and the majority PROPERTY (`2k > n`) is asserted
/// separately, so a threshold that happened to match the literals for the tested sizes but was not a
/// majority for some other size would still be caught by the property. The two even sizes are the ones
/// that matter — `n = 2` must need BOTH members (`k = 2`, not 1) or a two-node cluster commits on the
/// leader alone, and that is precisely the failure `l5_commit_gate.rs`'s negative refuses.
#[test]
fn quorum_threshold_is_the_configured_majority_for_every_cluster_size() {
    let expected = [(1, 1), (2, 2), (3, 2), (4, 3), (5, 3), (6, 4), (7, 4), (8, 5), (9, 5)];
    for (members, threshold) in expected {
        assert_eq!(
            quorum_threshold(members),
            threshold,
            "a {members}-member cluster's quorum threshold is (n >> 1) + 1 = {threshold} (Aeron \
             `ClusterMember.quorumThreshold`)"
        );
        assert!(
            2 * threshold > members,
            "k = {threshold} must be a strict MAJORITY of {members} members — a plurality quorum admits \
             two disjoint 'majorities' and the whole safety argument collapses"
        );
    }
}

/// PROVES (**AC2**, the k-th largest + order independence): for configured sizes 1, 2, 3 and 5,
/// `quorum_position` returns the k-th largest of the offered positions — under EVERY input ordering.
///
/// ANTI-FAKE: the expected value is computed by an independent reference (sort-descending, index `k-1`)
/// rather than restated, and every permutation of every case must return the SAME answer. Order
/// independence is not decoration: `positions` is assembled by walking the leader plus its links, so a
/// closed link drops out of the middle and the leader's own position is not distinguished by index. An
/// implementation that peeked at `positions[0]` as "the leader" — or one that ranked ascending and
/// indexed from the wrong end — passes a single hand-ordered case and dies here.
///
/// The cases are chosen at the boundaries the rule turns on: the k-th and (k+1)-th largest ADJACENT
/// (so an off-by-one changes the answer), a strictly descending run, a strictly ascending run, and a
/// case where the leader's own position is the smallest (a leader whose followers have all outrun it is
/// impossible in practice, but the FUNCTION must not encode that assumption — it is given a bag of
/// numbers).
#[test]
fn quorum_position_is_the_kth_largest_of_the_offered_positions_under_every_ordering() {
    let cases: &[(usize, &[Position])] = &[
        // configured n=1: the degenerate single-node cluster (claim-register row 3).
        (1, &[4_800]),
        // configured n=2: leader + one follower; k=2 means the MINIMUM of the two.
        (2, &[4_800, 2_400]),
        (2, &[2_400, 4_800]),
        // configured n=3: k=2 — the second largest, with the k-th and (k+1)-th ADJACENT.
        (3, &[9_600, 4_824, 4_800]),
        (3, &[4_800, 4_824, 9_600]),
        // configured n=3 with only two positions offered (one link closed): still the 2nd largest.
        (3, &[9_600, 4_800]),
        // configured n=5: k=3 — the middle of five, with neighbours one frame apart.
        (5, &[240, 216, 192, 168, 144]),
        (5, &[144, 168, 192, 216, 240]),
        (5, &[192, 240, 144, 216, 168]),
        // the leader's own position smallest: the function is given a BAG, not a labelled tuple.
        (5, &[24, 240, 216, 192, 168]),
    ];

    for (members, positions) in cases {
        let threshold = quorum_threshold(*members);
        let expected = kth_largest_reference(positions, threshold);
        for permuted in permutations(positions) {
            assert_eq!(
                quorum(&permuted, threshold),
                expected,
                "configured n={members} (k={threshold}) over {permuted:?}: the quorum estimate is the \
                 k-th largest position, which is {expected} regardless of the order the positions are \
                 offered in"
            );
        }
    }
}

/// PROVES (**AC2**, duplicates + all-equal): equal positions count once EACH, by multiplicity — a
/// cluster where two members sit at the same position has a quorum AT that position.
///
/// ANTI-FAKE: this is the de-duplication trap, and it is a plausible implementation mistake rather than
/// a contrived one — ranking "distinct" positions is a natural reading of "the k-th largest". Work it:
/// `{100, 100, 50}` at k=2 has quorum **100** (two members hold 100, which IS a majority of three); a
/// de-duplicating implementation ranks `{100, 50}` and answers **50**, silently under-committing by a
/// whole member. The all-equal case is the steady state of a healthy caught-up cluster, so a defect here
/// would show up as a permanent commit lag in exactly the configuration that is supposed to be fastest.
#[test]
fn equal_positions_count_by_multiplicity_so_a_caught_up_cluster_commits_at_its_own_frontier() {
    // Two of three members at the same position: quorum is that position, NOT the laggard's.
    assert_eq!(
        quorum(&[100, 100, 50], quorum_threshold(3)),
        100,
        "two of three members hold position 100, which is a majority, so the quorum estimate is 100. A \
         de-duplicating rank would answer 50 and under-commit by a whole member"
    );
    // All equal: the steady state of a caught-up cluster.
    for members in [1usize, 2, 3, 5] {
        let positions = vec![7_200u64; members];
        assert_eq!(
            quorum(&positions, quorum_threshold(members)),
            7_200,
            "a caught-up {members}-member cluster (every position equal) commits at that position"
        );
    }
    // Duplicates BELOW the k-th largest must not promote the answer.
    assert_eq!(
        quorum(&[100, 50, 50, 50, 50], quorum_threshold(5)),
        50,
        "four of five members are at 50, so the 3rd largest is 50 — duplicates below the threshold \
         neither raise nor lower it"
    );
    // Duplicates ABOVE it must not demote it either.
    assert_eq!(
        quorum(&[100, 100, 100, 100, 50], quorum_threshold(5)),
        100,
        "four of five members are at 100, so the 3rd largest is 100"
    );
}

/// PROVES (**AC2**, the fewer-than-k rule — ★ the safety floor ★): when fewer than `k` positions are
/// offered, the quorum estimate is **0**, not the largest available position and not the smallest.
///
/// ANTI-FAKE: 0 is the ONLY answer that cannot raise a monotone watermark, which is what makes "the
/// majority is gone" a STALL rather than a silent downgrade. Every other candidate answer is a live
/// safety bug: returning the largest offered position is leader-local commit wearing a quorum's clothes
/// (the exact defect claim-register row 2 is about); returning the smallest is the same bug at a
/// different position; returning `u64::MAX` would commit everything forever. The empty slice is included
/// because it is reachable — a configured single-node cluster whose own position is somehow absent must
/// not commit anything at all.
#[test]
fn fewer_than_k_positions_is_zero_so_a_lost_majority_stalls_instead_of_downgrading() {
    let cases: &[(usize, &[Position])] = &[
        (2, &[9_600]),        // n=2, k=2, only the leader left
        (3, &[9_600]),        // n=3, k=2, both followers gone — the claim-register row 2 case
        (5, &[9_600, 4_800]), // n=5, k=3, only two positions
        (3, &[]),             // no positions at all
        (1, &[]),             // even the degenerate cluster commits nothing with no position
    ];
    for (members, positions) in cases {
        let threshold = quorum_threshold(*members);
        assert!(
            positions.len() < threshold,
            "the case must genuinely offer fewer than k positions ({} < {threshold})",
            positions.len()
        );
        assert_eq!(
            quorum(positions, threshold),
            0,
            "configured n={members} (k={threshold}) with only {} position(s) {positions:?}: the quorum \
             estimate MUST be 0. Anything else — the largest offered position above all — lets a cluster \
             with no live majority raise its commit watermark, which is leader-local commit reporting \
             itself as a majority (design §2.2, claim-register row 2)",
            positions.len()
        );
    }
}

/// PROVES (**AC2** / claim-register row 3 — ★ the executable form of the preservation argument ★): a
/// configured SINGLE-node cluster's quorum IS its own append position, through the same code path.
///
/// ANTI-FAKE: this is the arithmetic every committed single-node baseline rests on
/// (`bench/tests/l5_committed_baselines_untouched.rs` is the other half). `k = (1 >> 1) + 1 = 1` and
/// `positions = { append_position }`, so the 1st largest is `append_position` — identical to the shipped
/// `session_node.rs` bound, by ARITHMETIC and not by a special case. If this needed an `if members == 1`
/// branch the claim would be false and the reasoning behind leaving every baseline untouched would be
/// too; asserting it on the general function is what keeps the branch from being introduced.
#[test]
fn a_single_node_clusters_quorum_is_its_own_append_position_by_arithmetic() {
    assert_eq!(quorum_threshold(1), 1, "k = (1 >> 1) + 1 = 1");
    for append in [0u64, 24, 4_800, 1_048_560, u64::MAX] {
        assert_eq!(
            quorum(&[append], 1),
            append,
            "a single-node cluster's quorum estimate at append_position {append} is {append} — \
             quorum-of-one IS leader-local commit, so every committed single-node baseline stands \
             untouched (claim-register row 3)"
        );
    }
}
