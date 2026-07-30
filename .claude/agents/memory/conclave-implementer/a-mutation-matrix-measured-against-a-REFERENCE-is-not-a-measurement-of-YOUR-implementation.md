# A Step-2 mutation matrix is measured against the test author's THROWAWAY reference, not against your implementation — re-run every arm and NAME each arm that stays green

At L5.1 the behavioural suite's header carried a MEASURED mutation matrix (which mutation reds which
test), produced by a throwaway reference implementation the implementer never sees. It is excellent
evidence that the suite is satisfiable and sensitive — and it is **not** evidence about the artifact you
ship. Re-run every arm against YOUR tree, in a scratch copy, before the report:

- **M1 (the arrival counter follows the ADVANCE) red 8 tests in the reference and 5 in mine.** The three
  that stayed green — a resumed throttled member at n=2 and both n=3 arms — did so because my exclusion
  is **REVOCABLE** (the link is not closed; a frame arriving re-anchors the deadline and the member is
  back in the bag at the next sample), where every exclusion in the reference was permanent. The suite
  had explicitly disclosed that revocability was unpinned, so both designs pass — but a reviewer
  re-running the matrix would have found the discrepancy and read it as tampering if the report had not
  named it first.
- **M4 (delete the v1.17 re-anchor) red 6 in the reference and 1 in mine, and the reason is that the
  hazard cannot exist in my construction.** The reference stamped each peer's deadline anchor AT ARRIVAL
  from the then-cached clock, so anchor and comparison could straddle a freeze — the epoch mismatch the
  rule exists to repair. Mine writes the anchor only at a window CLOSE, from the same cached reading the
  comparison reads, so there is no second epoch to be stale. "Delete the re-anchor" then degenerates into
  a different mutation ("never refresh the anchor") that reds something else.

**The rule:** a green arm under a mutation is either (a) your design not having that defect available, or
(b) a hole. You have to say which, with the structural reason — and if it is (a), find the hazard your
construction DOES have and prove THAT one instead
([[a-hazard-a-suite-can-only-see-at-1-in-1024-alignment-needs-a-deterministic-aligned-probe]]).

Seen at L5.1 (2026-07-29). Related: [[run-mutation-arms-in-a-SCRATCH-COPY-and-anchor-a-cycle-exact-oracle-on-a-NODE-side-fact]],
[[a-FLAKY-entry-in-a-mutation-matrix-looks-like-a-correct-entry-and-like-a-wrong-one-depending-on-the-sample]].
