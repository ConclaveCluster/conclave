# Cite `max_read_gap_ns`, never `cycle_cost_ns` — and a PARK-DOMINATED window is QUOTA-INVARIANT, with no stretching regime

**Earned at L5.1 answering "does the detector's cadence window survive a container?" — from artifacts already
committed at L3.C, for $0.**

## 1. The instrument correction

The L5.1 design cited the D16 `cadence-backoff` cells via **`cycle_cost_ns`**. That field is computed from the
**integer** `iterations_per_sec`, so it is **quantized** — all 18 runc records carry the byte-identical value
`1051524`. **A field that cannot vary confirms nothing**, which is the *"observed twice independently"* trap
one level up: two records agreeing on a derived, rounded quantity is the instrument's signature, not the
event's.

**The right field is `max_read_gap_ns`** — the largest observed gap between two consecutive clock samples,
i.e. **the worst cadence window actually observed**, which is exactly the quantity a peer-liveness timeout
rests on. Bracketing confirmed structurally: `clock_reads = 19` over `iterations = 19456` = 19456/1024, i.e.
one `CLOCK_REFRESH_CYCLES` window per read.

## 2. The measurement, with a differential control on the quota itself

Anchored extraction over `deploy/l3c/evidence/d16-floorlogs/*cadence-backoff*`, n = 9 per arm:

| arm | worst observed window (min–max) |
|---|---|
| runc `cpu: 1` | 1.0792 – 1.0805 s |
| **runc `cpu: 0.5`** | **1.0789 – 1.0809 s** |
| gVisor `cpu: 1` | 1.0955 – 1.0993 s |
| **gVisor `cpu: 0.5`** | **1.0944 – 1.1030 s** |

**A fractional CPU quota moves the worst window by <0.1% (runc) and <0.4% (gVisor).** runc `cpu: 0.5`'s
*minimum* is below `cpu: 1`'s — the arms are indistinguishable. **That table is a differential control on the
exact variable in question**, not a single-arm reassurance.

## 3. Why it is structural, not lucky — the third position of the iteration-vs-duration rule

The window is 1024 duty cycles of which ~984 are `thread::sleep(1 ms)` — a **wall-clock** wait. The same
artifacts carry `cpu_cycle_cost_ns = 2755` against `cycle_cost_ns = 1051524`: **the idle loop consumes 0.26%
of a CPU.** A cgroup at `cpu: 0.5` grants ~190× what it asks for, so **the loop cannot throttle itself**, and
a sleeping thread spends no quota while it waits.

> **An ITERATION bound whose iterations are DURATION-bound is quota-invariant when idle, and SHORTER when
> busy (1024 busy cycles at ~320 ns ≈ 328 µs). It has no stretching regime — it is bounded ABOVE by the
> fully-idle case on every venue.**

This is the companion to
[[an-iteration-bound-and-a-duration-bound-behave-OPPOSITELY-under-a-quota-ask-WHICH-KIND-before-the-magnitude]]
— ask which kind, *then* ask what dominates the iteration's own cost.

## 4. How to apply

1. **Before citing a field from a committed artifact, check it can VARY.** `sort -u` the field across the
   record set. If it is byte-identical everywhere, it is quantized or pinned, and it cannot support a
   comparison. Prefer a directly-observed extremum (`max_*`) over a derived average.
2. **A cadence/window claim needs its DUTY RATIO.** `cpu_cycle_cost_ns / cycle_cost_ns` tells you instantly
   whether a quota can bind: at 0.26% it cannot; near 100% it dominates. One division, and it converts a
   guess into a structural argument.
3. **A CFS throttle is PERIOD-BOUNDED** (default 100 ms; measured 50–89 ms), so it cannot accumulate into a
   long silence for a process that is not consuming its quota — a throttled single-threaded node has by
   definition stopped consuming, the next period refills, and it emits during the running fraction of every
   period. The residual risk is *external* deprivation (co-tenant saturation, vCPU steal, freezer /
   live-migration pause), not the quota.

Links [[a-cycle-budget-is-venue-portable-but-its-wall-clock-meaning-is-not]]
