# A FIXTURE WRITTEN FROM THE STRUCT CAN ONLY EVER CONFIRM THE STRUCT — the gVisor cgroup-v1 blocker (L3.C-1)

`l3c-verify` made IN-POD cgroup-v2 facts (`/sys/fs/cgroup/cpu.max`, root `cpu.stat`) MANDATORY for EVERY cell,
with a good-sounding rationale ("a cross-check that may be absent is not a cross-check; delete floor's capture
and NOTHING publishes"). **Inside gVisor those files DO NOT EXIST**: `/sys/fs/cgroup` is the Sentry's synthetic
**cgroup-v1-LAYOUT-ONLY** fs (google/gvisor#13007) — quota lives at `cpu/cpu.cfs_quota_us`, there is no root
`cpu.stat`, and v1 has no `usage_usec` at all (it is `cpuacct.usage`). ⇒ `env::capture` returns
`cpu_max: None, cpu_stat_delta: None` ⇒ **the gate REFUSED 100% of gVisor cells BY CONSTRUCTION** — half the
matrix, and the entire basis of hypothesis (b) — discoverable only AFTER the EKS spend.

**THE WHOLE SUITE WAS GREEN.** Every gVisor fixture (`l3c_cell_gvisor*.json`, `l3c_cell_cadence_*.json`) was
hand-written with `cpu_max: "50000 100000"` and a populated v2 `cpu_stat_delta` — an environment that CANNOT
EXIST. The fixture was the sandbox's alibi, written by us, from the Rust struct. A test whose fixture is derived
from the type it feeds can only ever prove the type is self-consistent. **Derive fixtures from the PRODUCER
(the real kernel/collector output), never from the consumer's struct definition.**

**HOW I PROVED IT (do this — it is cheap and it is decisive):** build a fixture root with the REAL v1 layout,
point the shipped binary at it with the injectable `--env-root`, and run the real gate:
  floor --probe cadence --env-root <v1-layout-root> ... ⇒ `cpu_max: null, cpu_stat_delta: null`,
      `cpu_cycle_cost_ns: null`, `identity_closes: null`  (the SECOND WITNESS evaporates on exactly the cells
      whose wall clock is suspect)
  l3c-verify --label-sandbox gvisor --host-facts <authentic runsc facts> ⇒ REFUSE ×2, EXIT=1
An injectable capture root is what makes a container-only failure REPRODUCIBLE on a macOS dev box in 60 seconds.
Insist on one in every environment-fact capture.

**FIX:** in-pod facts mandatory only where they are REAL (runc — which preserves the anti-phantom property,
since runc is half the matrix); DISCLOSED-if-present on gVisor. HOST facts mandatory for EVERY cell (that rule
was right: sandbox identity can only come from containerd's runtime handler). All accepted and fixed.

**THE SAME ROOT KILLED THE SECOND WITNESS:** `floor` derived `cpu_cycle_cost_ns` from the IN-POD `cpu.stat`
while its docstring claimed "`usage_usec` comes from the HOST kernel's cgroup accounting". Cancellation rule
applied to the AUTHORITY (not the arithmetic): sandbox-provided `Instant` vs sandbox-served `cpu.stat` ⇒ **the
AUTHORITY is common to both operands and CANCELS** ⇒ a consistently-lying sandbox closes the identity perfectly.
The witness was blind to the exact case it named. Fixed: re-derived from the HOST's `usage_usec` in `l3c-verify`.
GENERALISE: **the cancellation rule applies to the SOURCE of a number, not only to its algebra.** Two facts from
one authority are one fact.

**AND THE REPO ALREADY KNEW.** The v1-layout fact was sitting in
`.claude/agents/memory/aeron-distributed-architect/gvisor-in-pod-cgroupfs-is-v1-layout-v2-fact-capture-returns-none.md`,
written at the L3.C re-consult, and never reached the code or the fixtures. **ALWAYS grep the OTHER seats'
memory dirs for the venue you are reviewing before you trust a capture.**
