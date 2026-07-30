**"THE DEFECT IS NOW IMPOSSIBLE" AND "THE SUITE CANNOT SEE IT" PRODUCE THE SAME ZERO. Separate them by
writing a probe that the mutation FAILS and the SHIPPED code PASSES — and never report the probe's red
before running the shipped-code control, because the first version of it will red for the wrong reason.**

The case (L5.1). An implementer defended a design with *"deleting the re-anchor degenerates into never
refreshing it, so the v1.17 epoch-straddle is designed out"*, evidenced by a mutation (**M4b**: anchor
stamped from the window-OPEN reading) that **red 0 of 159 tests**.

**Both halves needed separate treatment, and they got opposite verdicts:**
* The STRUCTURAL claim was TRUE and I verified it **by reading**: the anchor is written only from the value
  passed into the same call that compares it, and the link owns no clock. Expressing the straddle needs NEW
  STATE (+1 field), so it is excluded by the current *shape*.
* The EVIDENCE was worthless. A 30-line probe on the committed harness (freeze → heartbeating resume for one
  window → a single QUIET window under `T`) **FAILED under M4b and PASSED on shipped (160/160)**. The zero
  was the suite's blindness: every committed schedule puts an arrival in every window, so the branch the
  defect lives in is never reached. **A shape-only exclusion is worth nothing the day the shape changes —
  and this suite's own header blessed the shape that reintroduces it** (*"an implementation that keeps the
  clock inside the link satisfies every test here unchanged"*).

**★ AND THE FALSE BLOCKER I ALMOST FILED. ★** A second probe (cadence-aligned freeze) red the **SHIPPED**
code. Read naively: a live defect in the reviewed tree. The trace said otherwise — `ack_poll` returned
`WouldBlock` on the sampling cycle and the peer's frame landed one cycle later. The bytes were written
microseconds earlier by the test; a REAL 30-minute freeze delivers them long before. Adding a delivery wait
flipped shipped to PASS and kept the mutant at FAIL. **The failure was directional toward "the shipped code
is broken" — the shape that wastes a round and burns credibility.** Four cells, not one:

| ordering | phase | verdict |
|---|---|---|
| shipped | aligned / mid-window | PASS / PASS |
| mutant | aligned / mid-window | **FAIL** / PASS |

**The rules:** (1) a mutation that reds nothing is a question, not an answer; (2) the probe that answers it
must be run against the SHIPPED code first — its green is what licenses the mutant's red; (3) when a probe
needs a PRECONDITION the real scenario supplies for free (bytes already delivered, a long off-CPU span),
establishing it is part of the probe, and a probe missing it measures the harness.

Related: [[an-ANTI-FAKE-counterfactual-is-a-claim-mutate-the-contract-it-names]],
[[a-liveness-fix-that-adds-an-activity-signal-must-be-checked-against-the-syscall-that-detects-death]],
[[a-registry-hazard-row-can-name-a-guard-that-is-BLIND-to-the-mutation-it-describes-re-run-both-the-count-and-the-ATTRIBUTION]].
