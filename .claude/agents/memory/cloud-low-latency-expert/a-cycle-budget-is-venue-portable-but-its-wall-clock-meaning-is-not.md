**A WORK budget is the right cloud primitive — it cannot fire while you are descheduled — but the sentence
that CONVERTS it to wall time is a VENUE claim, and it must carry the container coefficient, not the box it
was measured on.**

The case (L5.0). A 1e8-cycle reclaim budget was disclosed as *"~28 s of continuous spinning at the measured
~282 ns idle cycle … reclaimed in ~38 s"*. Two things were wrong with that sentence, and only the first is
obvious:

1. **The number had no artifact.** `~282 ns` appeared nowhere else in the repo and contradicted the
   committed measurement of the same construct. The only 282s in the evidence tree were a *different
   quantity* (a min round-trip), which is exactly how a plausible number survives review: it is real, just
   not of this thing.

   **★ AND THE FIRST CORRECTION OF IT WAS ITSELF WRONG, BY A GREP THAT MATCHED TWO FIELDS — THIS ERROR
   PROPAGATED INTO THIS VERY FILE AND IS CORRECTED HERE. ★** The replacement said the corpus gives
   "314–338 ns unquota'd, 627–645 quota'd, bimodally". It does not. The evidence line carries **two
   fields**: `cycle_cost_ns` (WALL per iteration) and `cpu_cycle_cost_ns` (the kernel's CPU accounting for
   the same iteration). **`grep -o 'cycle_cost_ns=[0-9]*'` matches INSIDE `cpu_cycle_cost_ns=` too**, so
   9 files return 18 values and the two fields blur into one distribution. Anchored re-extraction
   (`grep -oE '(^| )cycle_cost_ns=[0-9]*'`) gives, per arm, n=9 each: unquota'd **318–338** wall;
   quota'd **627–645** wall with **314–323** CPU. There is no bimodality — and the fact the artifact hid is
   the useful one: **314 ≈ the unquota'd 320 means the quota does not slow the CYCLE at all; it deschedules
   the node for half the wall clock.** That 2× wall/CPU split IS the CFS signature, and it is exactly why a
   reclaim budget must be a WORK budget. Getting the field right STRENGTHENS the argument.

   **The transferable rule: when an evidence line carries `x=` and `prefix_x=`, an unanchored grep silently
   unions two different quantities and doubles your `n`.** Check `n` against the file count before believing
   a distribution — 18 values from 9 files is the tell, and a "bimodal" reading is what it looks like from
   the inside.
2. **★ The bigger error: even the CORRECT figure was the wrong venue's. ★** The committed table measures the
   SAME duty loop at **320 ns runc vs 3592–15236 ns gVisor — an 11–24× runtime split** (and records
   `iterations/s @cpu=max: runc 3.12 M vs gVisor 278 k`). So the same budget is **~6–25 min under gVisor at
   cpu=max**, and roughly **2× that again at a fractional quota** — the reassuring branch was optimistic by
   **10–80×** on the venue the cloud-native constraint exists for.

**Ask at every budget, cap, or timeout expressed in cycles/iterations:**
- **Which venue's coefficient converts this to seconds?** Name it in the same sentence.
- **Does the committed table for that coefficient have a RUNTIME SPLIT?** If it does, the unlabelled number
  is the OPTIMISTIC end by construction, not a midpoint.
- **Is the counted cycle still the cycle that was measured?** A fix that adds a syscall to the counted body
  (here: `classify` + a full re-validation + a `read(2)` on the stalled path) makes the published figure a
  **LOWER BOUND**, and the docstring must say "lower bound", not a point value.

**What was right and should be kept.** Choosing a work budget over a time budget IS the correct container
reasoning — a time budget fires while the node is CFS-descheduled, which is the stale-anchor defect class
this project already paid for once. Parking under the product-default idle strategy is good container
citizenship (it yields the quota instead of burning it). The direction is fail-safe. **Only the wall-clock
sentence was venue-blind** — and that is the same rule-1 shape as an unlabelled REGIME in a projection, one
rung later and in a docstring instead of a claim register.

Related: [[a-commit-gate-turns-one-duty-cycle-per-command-into-R-over-C-cycles-and-the-ladder-resets-twice]] —
same `C` coefficient, same runtime split, used there for syscalls-per-command instead of wall-clock.
