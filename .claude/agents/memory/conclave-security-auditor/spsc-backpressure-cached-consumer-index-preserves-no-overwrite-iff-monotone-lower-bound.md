# A writer-local CACHED consumer index preserves the SPSC no-overwrite (fail-closed) invariant iff the cache is a monotone LOWER BOUND on the true consumer position and the admit test keeps `<= capacity` semantics

The FIND-1-9 fix added a writer-local `cached_read_position` to L1's `FrameWriter`
(`bench/src/framing.rs`) to avoid a per-claim cross-core `read_position.load(Acquire)` (a measured D4
tail defect). A cached consumer position is a security-relevant change to the back-pressure gate that
keeps the `unsafe` payload writes off the reader's unread cells — so the review question is precise
and reusable:

**Is the cache a lower bound, and is the admit test monotone in it?**
- The reader is the SOLE writer of `read_position` and stores strictly-increasing values ⇒ the
  atomic's modification order is monotonic ⇒ any Acquire-loaded value is `<= true read_position`
  forever ⇒ `cached_read_position` is a durable LOWER BOUND.
- The admit test `end_position - cached <= capacity` therefore only ever NARROWS admission: since
  `cached <= true`, `end_position - true <= end_position - cached <= capacity`, so a cache-HIT admit is
  a strict SUBSET of what a fresh-load admit would allow. The cache can only spuriously back-pressure
  (fail closed early, resolved by the caller's retry), NEVER over-admit into unread data. The MISS
  path reloads the true value and runs the exact original predicate.

The cross-thread happens-before for offset REUSE rides the same `Acquire` that populates the cache:
because the writer is single-threaded, that Acquire is program-order-before all later cache-HIT claims,
and happens-before is durable/transitive — so the reader's consume/zero of a reused cell is ordered
before the writer's new stores to it WITHOUT re-reading the atomic per claim. The commit-latch
Release/Acquire (unchanged) still carries payload visibility; the cache governs only WHEN the writer
reads `read_position`.

GENERAL (rtrb `cached_head` lineage, recurs at L2/L4): any writer-side cache of a reader-owned
progress counter is safe iff it is a monotone lower bound and the size/space predicate is monotone in
it. A cache that is NOT a lower bound (e.g. seeded from an unsynchronized read, or from the wrong
direction) can over-admit and alias unread data — a memory-safety BLOCKER. Verify the bound direction
and the predicate monotonicity, not just "it looks like rtrb".
