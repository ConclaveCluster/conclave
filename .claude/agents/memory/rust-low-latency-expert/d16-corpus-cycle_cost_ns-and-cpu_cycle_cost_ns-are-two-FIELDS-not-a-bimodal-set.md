# The D16 floorlog corpus has TWO cycle-cost FIELDS per execution — a naive `grep cycle_cost_ns` double-matches and manufactures a "bimodal set" that does not exist

Re-measuring the D16 cadence coefficient from `deploy/l3c/evidence/d16-floorlogs/*.floortxt`, the
`CADENCE` line carries **both** of:

```
cycle_cost_ns=627        # WALL time per duty-loop iteration (wall_ns / iterations)
cpu_cycle_cost_ns=314    # the KERNEL's CPU accounting  (Δusage_usec × 1000 / iterations)
```

`grep -o 'cycle_cost_ns=[0-9]*'` matches **inside** `cpu_cycle_cost_ns=`, so 9 files yield 18 values and
the two fields interleave. At `runc cpu:max` they are equal (no throttling ⇒ wall == cpu), so the double
count is invisible — it only inflates `n`. At `runc cpu:0.5` they differ by exactly the quota (627 vs 314),
so the merged list looks **bimodal**, and an author re-measuring "honestly" concludes the *quota'd cells
split bimodally*. They do not. Each arm is **9 executions** (N=3 × M=3) and each is **unimodal** in
`cycle_cost_ns`. Under gVisor `cpu_cycle_cost_ns` is `null` 9/9 (no cgroup under runsc — the M9 fact), so
that arm yields 9 values and the trap is silent there too.

**Which field a budget wants:** a CYCLE budget's wall-clock span is `budget × cycle_cost_ns` (WALL) —
throttled periods elapse in wall time while no cycles are spent, which is exactly what the wall figure
captures. `cpu_cycle_cost_ns` is the SECOND WITNESS for the conservation identity, never the denominator
of a reclaim time.

Correct per-arm reduction, `cadence-spin` (extract with `grep -oE '(^| )cycle_cost_ns=[0-9]*'` — the
leading-space anchor is the whole fix):

| arm | `cycle_cost_ns` (n=9) | `cpu_cycle_cost_ns` |
|---|---|---|
| runc cpu:max | 318–338, modal 320 | identical 318–338 |
| runc cpu:0.5 | 627–645 | 314–323 |
| gVisor cpu:max | 3518–3682 | `null` 9/9 |
| gVisor cpu:0.5 | 14956–15677 | `null` 9/9 |
| runc cpu:0.5 **backoff** | 1051524 (≈1.05 ms park) | 2755–2965 |

`ENVELOPE.md` §1d already states the honest counts ("absent 9/9", "runc emits it 9/9"), so a doc claiming
"18 executions" or a "bimodal set" is contradicted by the committed reduction — check §1d before
believing any re-measurement of this corpus. See
[[l5.0-commitbound-and-backpressured-are-csel-cinc-net-plus-one-instruction]] for the slice where this
figure became load-bearing (the `MAX_STALLED_ABORT_CYCLES` reclaim-span table).
