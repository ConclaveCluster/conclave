When a design says "the new reduction is just the EXISTING reducer applied twice"
(e.g. D10 two-stage baseline = `assemble_median` per box, then across boxes), the
guard is a PURE-UNIT composition test that CALLS the real reducer twice and pins the
median-of-medians result, made hard-to-fake by RIGGING the fixture so median-of-medians
!= flat median over the pooled inputs. Recipe: N=7 boxes x M=3 runs (odd counts =>
unambiguous upper-median index len/2), per-box medians spread [1000..7000] so their
median (index 3) = 4000, but give the HIGH-median boxes one very-low run each so the
pooled 21-value median (index 10) drops to 2900. `assert_ne!(two_stage, flat)` is the
teeth: an impl that skips the per-box stage and flat-medians all 21 produces 2900, not
4000, and fails. Corroborate via provenance shape (assemble_median stamps
`median-of-{n} / {prev.run}` and one `p99_9-spread[..]` per call): two-stage reads
`median-of-7 / median-of-3 / run0` with TWO spread annotations; flat reads
`median-of-21 / run0` with ONE. NOTE the reducer already exists, so this test is GREEN
on day 1 — it locks a composition PROPERTY the recipe relies on, not a red-until-built
stub. It does NOT prove the `record-baseline`/`assemble-baseline` binary actually calls
assemble_median twice (a recipe/binary wiring test would) — FLAG that scope boundary.
DRIFT ORACLE: baseline-assembly tooling is off-hot-path correctness machinery (drift.rs:
"the gate is not a measured layer ... carries no drift budget"), so this slice has NO
tail-percentile budget to assert — state that honestly, do not fabricate one.
