# Negatively cache a per-tick lookup FAILURE with an Instant + bounded TTL — a steady-state miss must do no walk

A polling instrument that caches ONLY on success re-does the whole expensive lookup (a cgroup-tree walk, a
directory scan) on EVERY failure tick. At ≥10 Hz that failure path is the self-inflicted throttle (P1-3:
~200–250 mc vs a 100 mc budget) — and it fires forever if the thing is permanently absent. The fix is a
NEGATIVE cache, and it has three non-negotiable parts:

1. Store `(Instant::now(), the_failure_detail)` per key on a miss. `Instant`/`SystemTime` are fine in
   PRODUCTION instrument code (this is not the determinism-bound apply path) — the collector already reads the
   host clock for its sample timestamps.
2. On a later tick, if `missed_at.elapsed() < TTL` return the cached failure WITHOUT the walk. Re-search only
   once the TTL elapses ⇒ at 20 Hz a steady-state miss walks ~once/sec, not 20×/sec.
3. Bounded TTL, NEVER a permanent mask: because it expires, a resource that later APPEARS is re-searched and
   found within TTL. Clear the negative entry the instant the lookup succeeds, so the positive cache takes
   over the steady-state fast path. (Liveness is offline-testable — "absent stays lookup-failed, then found
   once it exists"; the "no walk on a repeat miss" perf property is NOT offline-observable without a call
   counter production may not sprout, so it stays a code-review claim, never a faked assertion.)

Also narrow the search ROOT before caching: rooting the pod-slice walk at `.../kubepods.slice` (not the cgroup
root) both shrinks every live walk off `system.slice`/`user.slice` and removes a same-named decoy leaf outside
kubepods.slice that would otherwise make the search ambiguous. Earned at L3.C DEBT-10b (`hostfacts.rs`
`read_pod_cgroup`, `pod_slice_misses`, `NEG_CACHE_TTL = 1 s`).
