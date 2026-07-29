# A counting-allocator oracle opened AFTER a warm-up is BLIND to the most likely mutant — measure a COLD window from construction as well

Earned at L5.0, and the only reason it did not ship as a hole is that the instruction said *"it must red if
`positions` is built with `Vec::new()` — verify that, don't assume it."* I verified. **It did not red.**

The rig: a `#[global_allocator]` counter, a warm-up to reach steady state, then `N` real
`LeaderNode::service_cycle` calls with nothing else touching the heap, asserting 0 allocations. Sound-looking,
and it caught nothing — because `Vec::new()` grows on its FIRST `push` and never again. The one allocation
happened during the warm-up, entirely outside the window, so the oracle reported a serene zero **on the exact
defect it was written to catch**. The warm-up is not wrong; it is what makes a steady-state count meaningful.
It is just blind to a whole mutant class, and that class is the one a refactor actually produces.

THE FIX IS TWO WINDOWS, and both must assert exactly 0 (never a threshold):

| window | opened | catches | `positions: Vec::new()` | `self.positions = Vec::new()` per cycle |
|---|---|---|---|---|
| **COLD** | at construction, no warm-up | a DEFERRED one-time allocation | **RED** (1) | **RED** |
| **STEADY** | after a warm-up | a genuinely PER-CYCLE allocation | green | **RED** |

The cold window only works if the shipped path genuinely allocates nothing on its first cycles — so MEASURE
that before designing around it (here: 0 across the first 64 cycles, printed from a throwaway probe, then the
probe deleted). If it is not 0 you have learned something more important than the test.

Two transferable rules:

1. **"Zero allocations in steady state" and "zero allocations, ever, on this path" are DIFFERENT CLAIMS, and a
   warm-up silently converts the second into the first.** Decide which one the doc claims. A field doc saying
   *"pre-allocated at construction, so the per-cycle refill is `clear` + `push` with no heap traffic"* is
   claiming BOTH — the construction-time reservation is half the claim — so both need a window.
2. **Point the oracle at the PRODUCTION function, not at the pure helper next to it.** The first version of
   this file measured `quorum_position` over stack arrays, which cannot allocate by construction and was never
   where the risk lived; the risk was `recompute_commit`'s `Vec` bag, one call up, on the duty cycle. A guard
   aimed at the safe half of a subsystem is worse than no guard: it reads as coverage.

And the meta-lesson, which is the durable one: **when a brief says "verify the mutant reds it, don't assume",
that instruction is load-bearing every single time.** Write the mutant, run it, and read the result before
believing your own oracle — including, especially, an oracle you just wrote to satisfy a finding about exactly
this failure mode.
