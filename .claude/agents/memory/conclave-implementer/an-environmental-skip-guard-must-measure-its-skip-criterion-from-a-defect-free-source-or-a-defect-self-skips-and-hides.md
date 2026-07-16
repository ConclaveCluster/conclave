# An environmental-skip guard must compute its skip criterion from a DEFECT-FREE source — else a defect self-skips and hides

A test that may SKIP under adverse conditions (an AC7-style "RUN INVALID" exclusion, a fast-box canary, an
oversubscription bail-out) has a hidden hazard: **if the skip criterion is computed from a quantity a defect
can move, the defect can push the run into the skip and never face the strict assertion.** The skip then
HIDES the very defect the test exists to catch — silently, because a skip looks like a healthy environmental
exclusion.

Concrete (DEBT-7, `session_liveness_clock_drift.rs`): a fast-box canary needed the box's per-duty-cycle
`cycle_cost` to decide whether to skip (a too-fast box false-FAILs a correct node). The only signal is
`wall_time / (clock_reads × CLOCK_REFRESH_CYCLES)`. Computing it from the **command windows'** reads (form
"A") is DEFLATABLE: a per-command clock-read defect adds ~N reads → apparent cost drops below the threshold →
the defective run SELF-SKIPS the strict differential → the defect is caught only by luck. Computing it from a
**command-free idle calibration** (form "B") is defect-blind: no command is in flight during the settle, so a
per-command read adds ZERO. B was also strictly MORE ACCURATE — the false-FAIL residual accrues during
idle-spin skew, so the idle-spin cost is exactly the quantity the line is denominated in; A blends in
command-processing cycles that generate no skew reads.

This is the same discipline `admit_pair` in that file already lived by ("a skip can never hide a defect —
derive the guard from WALL-TIMES, never from `reads`"). When you add a NEW skip path to a file that has this
property, the new path must preserve it, or you've silently reopened the hole the existing docstring says is
closed — which also makes that docstring FALSE (rule 1 inverted). See
[[a-new-fail-closed-projection-gate-must-be-run-against-every-cell-it-judges-and-every-test-that-drives-the-function-not-just-the-target]].

**Mechanize it:** a single deterministic mutation-proof asserting BOTH halves — the defect (i) does NOT trip
the skip AND (ii) still FAILS the strict assertion — turns "the invariant" into what `cargo test` checks
forever. Reuse the existing defect's arithmetic effect (here `+N`/`+N/2` on the differential), don't build a
new mock. Two supporting reflexes that recurred: a rate/cost computed by division needs a **zero-denominator
guard** that fails toward "do not skip" (`Option::None` → no skip; slow is safe); and a shared physical
constant (`CLOCK_REFRESH_CYCLES`) is **imported from its owner**, never re-typed — the owner's own comment
said "must not diverge."
