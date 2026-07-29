//! The majority-commit rule (SPEC §12 rung L5; §8 D8) — two pure functions, no clock, no allocation.
//!
//! This is the whole safety core of L5.0, and it is deliberately four lines of arithmetic:
//!
//! ```text
//! k               = quorum_threshold(configured_members) = (configured_members >> 1) + 1
//! positions       = { leader.append_position } ∪ { link.follower_durable : link NOT closed }
//! quorum_estimate = quorum_position(positions, k, ranked)   // the k-th largest; FEWER-THAN-k ⇒ 0
//! commit          = max(commit, quorum_estimate)            // monotone; a regression is REPORTED, never applied
//! ```
//!
//! # ★ `k` comes from the CONFIGURED cluster size, NEVER from the links currently open ★
//!
//! The caller owns that distinction and it is the rung's load-bearing defect. Worked at configured n=3
//! with both followers dead: a `k` recomputed from the OPEN members reads n=1 ⇒ k=1 ⇒ the 1st largest of
//! `{append_position}` IS the leader's own append cursor — **the cluster silently reverts to leader-local
//! commit while reporting a majority**, which is precisely the failure majority commit exists to prevent.
//! Fixed-`k` turns the same moment into `1 < k = 2` positions ⇒ estimate `0` ⇒ the monotone watermark
//! cannot rise ⇒ commit STALLS. [`crate::repl_node::LeaderNode`] fixes `k` at construction; the
//! executable oracle is `conclave-core/tests/l5_three_node_quorum.rs`.
//!
//! # Aeron's shape, kept (D9 — use the hardened standard, do not re-invent it)
//!
//! Both functions are the Aeron-Cluster originals, transliterated:
//! `ClusterMember.quorumThreshold` is `(memberCount >> 1) + 1`, and `ClusterMember.quorumPosition`
//! inserts each member's position into a DESCENDING ranked array — zeroed per call, allocated ONCE at
//! the configured threshold — and returns its LAST slot, so fewer than `k` insertions leave that slot `0`
//! (`../aeron/aeron-cluster/src/main/java/io/aeron/cluster/ClusterMember.java:853-856`, `:867-895`;
//! `ConsensusModuleAgent.java:241` allocates `rankedPositions` once). The insertion is O(k) with no
//! nested shift: a value that displaces a ranked slot carries the displaced value further down.
//!
//! Two deliberate differences from Aeron, both because L5.0 has no clock on this path: our member
//! liveness is "the link has not failed CLOSED" rather than Aeron's `isActive(nowNs, timeoutNs)` (per-link
//! progress timeouts are L5.1), and the ranked scratch is CALLER-owned rather than a field, so this module
//! holds no state at all and the allocation lives once at the composition root.

use crate::log::Position;

/// The number of cluster members that must hold a [`Position`] for it to be COMMITTED — a strict
/// majority of the CONFIGURED cluster size, `(configured_members >> 1) + 1` (Aeron
/// `ClusterMember.quorumThreshold`). `2k > n` for every `n`, so two disjoint "majorities" cannot exist.
///
/// The argument is the size the cluster was CONFIGURED with, never the number of links currently open —
/// see this module's header for the defect the distinction prevents.
pub fn quorum_threshold(configured_members: usize) -> usize {
    (configured_members >> 1) + 1
}

/// The `threshold`-th largest of `positions`, counting equal values by MULTIPLICITY — the position a
/// quorum of the cluster has reached. Fewer than `threshold` positions ⇒ **0**, the only answer that
/// cannot raise a monotone commit watermark, which is what makes a lost majority a STALL rather than a
/// silent downgrade to leader-local commit.
///
/// `ranked` is CALLER-owned scratch of at least `threshold` slots (Aeron's `rankedPositions`, allocated
/// ONCE at the composition root and zeroed per call), so this function performs **no allocation, reads no
/// clock and no RNG**, and holds no state between calls. `positions` is a BAG: the answer does not depend
/// on the order the positions are offered in, and no element is privileged (the leader's own append
/// cursor is just another number).
///
/// # Panics
/// Panics if `threshold` is 0 or `ranked` is shorter than `threshold` — documented preconditions, like
/// the other cursor/capacity invariants in this crate. [`quorum_threshold`] never returns 0, so the
/// production caller cannot reach either.
pub fn quorum_position(positions: &[Position], threshold: usize, ranked: &mut [Position]) -> Position {
    assert!(
        threshold > 0 && ranked.len() >= threshold,
        "quorum_position needs a non-zero threshold and at least that many ranked scratch slots: \
         threshold {threshold}, scratch {}",
        ranked.len()
    );
    let ranked = &mut ranked[..threshold];
    // Zeroed per call (Aeron): an untouched slot means "no member reached this rank", and slot k-1
    // staying 0 is exactly the fewer-than-k floor.
    ranked.fill(0);
    for &position in positions {
        // Descending insertion, O(k) with no nested shift: the value displaced from a slot keeps
        // travelling down the array, so the ranked array stays sorted with every offered position
        // counted individually (equal values occupy separate slots — a caught-up cluster commits at its
        // own frontier rather than at a laggard's).
        let mut carried = position;
        for slot in ranked.iter_mut() {
            if carried > *slot {
                carried = std::mem::replace(slot, carried);
            }
        }
    }
    ranked[threshold - 1]
}
