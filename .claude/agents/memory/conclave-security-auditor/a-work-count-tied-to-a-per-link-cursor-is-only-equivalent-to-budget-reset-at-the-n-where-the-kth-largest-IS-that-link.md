**A work-count fix that ties "work" to a PER-LINK cursor is equivalent to "work ⇒ budget reset" only at the
cluster size where the k-th largest IS that link's position. Re-derive the rationale at every configured `n`
the shipped API can COMPOSE — not just the one the production root composes today.**

The case (L5.0). A peer flooding accepted-but-non-advancing acks was holding the leader off its idle
strategy and owning the reclaim budget's denominator. The fix made the work count follow the STATE CHANGE
(`advanced as usize`) instead of the frame arrival, and it is **provably correct at n=2**: there
`commit = min(append, durable)`, so advancing the link's frontier IMPLIES an apply, which resets the
budget's numerator — the terms cancel. Re-observed: flood **~768 cycles/s** vs control **~768**, i.e. **1.00×**
against a pre-fix ~3 orders of magnitude.

**★ EVIDENTIARY LABEL, and it applies to EVERY figure in this file: these are UNARCHIVED IN-PROCESS
OBSERVATIONS on a dev box — MAGNITUDE ONLY. ★** No harness, environment or run artifact was kept, and none
exists in the repo, so under D3 / SPEC §5 FP-8 they are not measurements in this project's sense. The
shipped code sites carry the same label. **What survives the weaker label is everything the lesson actually
needs: the RATIOS' order of magnitude, the DIRECTION, and — decisively — the two-sided BOOLEAN bracket
described at the end, which is a state-change control and not a rate at all.** Quote the mechanism from this
file; re-derive any digit you intend to rely on.

**At n ≥ 3 the implication breaks and the written rationale is false.** `commit` is the **k-th largest**, so
a **laggard ratcheting strictly BELOW the watermark** advances its own frontier, reports work, and moves
commit not at all. Measured with one honest follower frozen at the watermark and one laggard ratcheting a
24-byte boundary at a time: **715 → 14,120 cycles/s (19.7×), commit UNCHANGED, both links open, nothing
malformed.** Yield ≈ **32.8 duty cycles per 24-byte ack** — exactly the backoff prefix, which confirms the
mechanism — i.e. ~1.37 cycles per byte of retained log. At a default 8 MiB capacity that is ~11.5 % of the
whole budget; at the CLI maximum, **29×** it. The arm was **supply-limited, not rate-limited**, so the
figure is a LOWER bound.

**THE INVARIANT TO WRITE INSTEAD: tie the work count to the quantity the budget's DENOMINATOR depends on —
`commit` — never to a per-link frontier.** The n ≥ 3 shape is `advanced && position > commit_before`.

**And the review rule this generalises to:** when a fix's correctness argument quantifies over cluster size,
queue depth, or member count, **enumerate the values the shipped PUBLIC API can construct**, not the one the
production composition root happens to use. Here `with_links` shipped public in the same slice while only
`with_link` (n=2) was reachable from a binary — so the hazard was a forward one, no code was owed, and the
qualification was.

★ **AUTHENTICATING A NULL WITH A STATE CHANGE, NOT A SECOND RATE.** ★ Proving "the flood bought nothing"
means believing a null, and a null from a probe that never produced a positive is the probe's silence. A
second rate measurement does not fix that — it is another null. **Use a state change the probe can read from
outside:** queue N valid, accepted, non-advancing frames followed by **ONE structurally invalid frame** that
must fail the link closed. `link_closed == true` proves the N frames were genuinely CONSUMED through the arm
under test; running it again at a much larger N and getting `false` proves the consumption rate is ~1 frame
per duty cycle. **A two-sided bracket that converts "nothing happened" into a boolean.**

Links [[a-work-budget-swapped-in-for-a-time-budget-is-only-rate-stable-if-no-untrusted-party-can-inject-work-into-the-same-loop]] —
that one asks *"who controls the RATE of the reclaimer?"*; this is the refinement: **the answer can differ
per configured cluster size, and the shipped API decides which sizes are reachable.**
