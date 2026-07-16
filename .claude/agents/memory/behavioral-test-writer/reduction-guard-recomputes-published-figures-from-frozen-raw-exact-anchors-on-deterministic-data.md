---
name: reduction-guard-recomputes-published-figures-from-frozen-raw-exact-anchors-on-deterministic-data
description: Guarding a doc's headline figures by recomputing them from committed raw evidence; why frozen deterministic data justifies (and a single-file mutation-proof REQUIRES) exact anchors, not bands
metadata:
  type: project
---

L3C-4 D16 §1d guard (`bench/tests/l3c_d16_reduction.rs`): the ENVELOPE §1d characterization headline figures
were "spot-verified against raw" (an exhortation). Made them a CHECKED artifact — the test IS the reducer:
parses the committed `deploy/l3c/evidence/d16-floorlogs/*.floortxt` (306 files) inline, reduces via the same
D10 two-stage median-of-medians (per-replica median over r1-3, then median over n1-3), and asserts each §1d
headline. Keyed per-cell + offered-rate from THAT cell's own nine files, so a number copied from the wrong cell
(the "misattributed curve" class) or a hand-typed digit reds. Lessons:

**★ FROZEN COMMITTED DATA ⇒ THE REDUCTION IS DETERMINISTIC ⇒ EXACT ANCHORS ARE CORRECT (and the "use bands,
median wobbles" caution DOES NOT APPLY). ★** The instinct "median-of-medians, so assert a tolerance band, not
an exact ns" is about run-to-run variance when you RE-RUN the benchmark. Re-REDUCING a fixed committed dataset
has ZERO wobble — it is a pure function of bytes on disk. So you can and should pin the slip-prone published
figures EXACTLY (the deep-park ceilings 1109 / 40037; the control p99 373 ns; the mins 265 / 280). A band would
NOT catch a 1071-vs-1072 single-digit slip — which is the exact transcription class the guard exists for; an
`assert_eq!` does. Keep the ratio/band assertions too, for the robust SCIENCE claim (36×, 67×, ≈1×, ≥10⁴×), but
add exact anchors for every figure the doc publishes as an exact number.

**★ A MEDIAN-OF-N RESISTS A SINGLE-FILE MUTATION — SO ONLY AN EXACT ANCHOR IS SINGLE-FILE MUTATION-PROVABLE. ★**
The robustness that makes median-of-medians a good reducer makes it BAD to mutation-prove against a wide band:
doctoring ONE of nine files moves the reduced value only to an adjacent order statistic in the pivot replica (a
few units), never across a wide band. So "doctor one file, confirm the assertion reds" (the review's standard
mutation-proof) BITES ONLY an exact anchor. Concretely: gVisor ring p99@100k reduces to 373 (pivot = the n1-r1
file, whose value 373 IS its replica median AND the overall median); doctoring that file's p99 373→999999 moved
the reduction 373→417, reddening the `==373` anchor. Pick the pivot file (the one whose value is the median of
the overall-median replica) so a single edit actually shifts the reduction.

**★ THE GUARD CAUGHT A REAL SLIP BEFORE COMMIT (its whole point). ★** §1d prose said "runc ring p99@100k 434
ns"; the D10 reduction gives **443**. 434 is the n1-r1 SINGLE-FILE value — the author transcribed one replica
instead of the median-of-medians. Flagged for a doc fix; asserted the robust ratio + the gVisor-exact side, did
NOT anchor the runc side to my recomputed 443 until the operator ratifies the §1d correction (the doc is theirs).
A recompute-from-raw guard that reproduces the OTHER figures exactly is trustworthy enough that a lone mismatch
is a doc-slip finding, not a test bug.

**Parser fidelity (rule 5, absent ≠ value):** some `RUN INVALID` lines are `reason=LostSample` with NO
`achieved_ops_per_sec` (a dropped sample, not a sustain ceiling). The ceiling is the achieved at the first
UNSUSTAINABLE invalid; skip LostSample lines (`Vec::extend(field_opt(...))`, an `Option` as IntoIterator —
also dodges clippy `collapsible_if` vs a nested `if let`). My first parser panicked on them; the test caught my
own bug. Extract fields by EXACT token match (`split_whitespace().find_map(strip_prefix("p99="))`) so `p99`
never matches `p99_9`/`p99_99`.

**★ FIELD INFIDELITY when a reducer extends to a NEW machine line: a LONGER key can CONTAIN the shorter as a
substring, and reading the wrong one silently mis-anchors a load-bearing figure (rule 5 / RC8 field-infidelity).
★** Adding fig5 (DEBT-7 cadence 320 ns) meant reading `cycle_cost_ns=` from a `CADENCE …` line that ALSO carries
`cpu_cycle_cost_ns=` on the SAME line. These are DIFFERENT physical facts — `cycle_cost_ns` is the WALL-derived
quota-safe figure DEBT-7 anchors on; `cpu_cycle_cost_ns` is the KERNEL per-thread one (absent under gVisor). A
naive `line.find("cycle_cost_ns=")` matches INSIDE `cpu_cycle_cost_ns=` and reads the wrong number — green, but
mis-anchored. The `split_whitespace().find_map(strip_prefix("cycle_cost_ns="))` form is immune (the token
`cpu_cycle_cost_ns=320` does not START with `cycle_cost_ns=`). And PROVE the parser's selectivity in the
mutation-proof: anchor the doctored Edit on the FOLLOWING token (`cycle_cost_ns=320 max_read_gap_ns=…`) so ONLY
the standalone field changes and `cpu_cycle_cost_ns` is untouched — a red then proves the reducer read the RIGHT
field, not just that the assertion fires.

**Untracked evidence ⇒ NO git revert (worse than uncommitted-tracked).** The floortxt were UNTRACKED (`??`) —
the operator's staged-but-uncommitted D16 dataset. A `git checkout`/`clean` would DELETE them (not in HEAD, no
reflog). Mutation-prove via byte-backup → single-line Edit → test → Edit-revert → `diff` against the backup, no
git. See [[offline-cli-filter-anti-fake-is-partition-reconstruction-plus-failclosed-on-unknown]] (the shared-file
mutation-safety rule) and [[float-mirror-of-an-integer-production-tooth-must-prove-its-divergence-direction]].
