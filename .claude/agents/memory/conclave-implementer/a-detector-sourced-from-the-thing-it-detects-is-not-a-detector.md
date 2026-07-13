Before believing "check X catches defect Y", WRITE THE RATIO — whatever cancels is what the check is
blind to. Two real L3.C examples, both of which shipped green:

1. **The sandbox cancels.** The cadence probe's kernel witness compares `cpu_cycle_cost = Δusage_usec ×
   1000 / iterations` against `cycle_cost = wall_ns / iterations`, and the docstring claimed it catches a
   lying/virtualized wall clock because "`usage_usec` comes from the host kernel". FALSE: `floor` reads
   `cpu.stat` from `/sys/fs/cgroup` INSIDE the container, which under gVisor is the sandbox's own
   virtualized cgroupfs. Both terms came from the sandbox, so
   `cpu_cycle_cost / cycle_cost == usage_usec(sandbox) / wall_ns(sandbox)` — **the sandbox cancels out of
   the ratio built to catch the sandbox.** The fix: re-derive the witness in the CONSUMER from the
   HOST-side facts (read outside the sandbox), keep the in-pod one as a disclosed cross-check. Note the
   `iterations` denominator cancels too, so this class of check can NEVER say anything about which loop
   ran or how many times — only about time accounting.
2. **`#[serde(default)]` on a load-bearing evidence field is a hole, not a convenience.** `absent`, `null`
   and `0` are THREE DIFFERENT FACTS. A defaulted `Option` turned a producer/consumer SCHEMA MISMATCH into
   a silent `None`, and because the field was only consulted on one branch, the most important refusal in
   the gate became structurally unable to fire on real data — while every test stayed green, because every
   test hand-built the input and the real producer was never once executed. A defaulted `u64` was worse: a
   missing `usage_usec` became `0`, which rendered as "100% of the window is UNACCOUNTED" — the exact
   signature the docs tell the operator to read as the campaign's headline finding. **A missing field
   fabricated the result.**

Corollary: a fail-closed gate validated only against hand-written fixtures is NOT validated. Feed the REAL
producer's output to the REAL consumer, and run the exploits against the BUILT BINARY, not the tests.
Seen at L3.C-1 (review board found ~35 defects in a slice that was `just ci` green with 47 tests passing).
