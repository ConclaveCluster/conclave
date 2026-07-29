# ENVELOPE — the cumulative tail budget & back-of-envelope projection (D12)

> **What this is.** The standing end-to-end projection the ladder is budgeted
> against (SPEC §8 **D12**): the composed hardware floor per tail percentile,
> the **≤3× / ≥½ cumulative envelope** on top of it, and the headline facts the
> floors already prove. **Updated at every rung** (projected vs measured).
> Every figure below traces to a committed baseline in this directory (D3 — no
> fabricated numbers); cells that cannot yet be honest say so (**TBM** = to be
> measured; **n-limited** = the sample count cannot support the percentile).
>
> Revision: v6 (L3.1b thin-client LIVENESS layer — keep-alives + cached-clock session-timeout, the
> committed `session-tcp-rt` baseline REUSED with NO re-record; 2026-07-12). (v5: L3.1a COMMAND layer +
> the recomposed-prior gate BUILT.)
> Source baselines: `inproc-ring-rt.json` · `udp-loopback-rt.json` ·
> `fdatasync-page-write.json` · `shm-ipc-rt.json` · **`framed-ring-rt.json` (L1)** ·
> **`log-apply-rt.json` (L2)** · **`tcp-loopback-rt.json` (L3.0 — TCP, D5)** ·
> **`session-tcp-rt.json` (L3.1a — the framed session LAYER over TCP)**
> (all D10 two-stage N×M median-of-medians, c7g.xlarge, linux/aarch64).

## 1. The committed floors (per-rate tail, D10 environment)

**In-process SPSC ring round-trip** (`inproc-ring-rt`, n=10⁶/point, max sustainable **2M ops/s**):

| offered ops/s | p99 | p99.9 | p99.99 | p99.999 |
|---|---|---|---|---|
| 500k | 425 ns | 911 ns | 3.49 µs | 12.3 µs |
| 1M | 428 ns | 1.24 µs | 3.38 µs | 5.40 µs |
| 2M | 476 ns | 2.29 µs | 4.24 µs | 7.38 µs |

**UDP loopback round-trip** (`udp-loopback-rt`, n=10⁶/point, max sustainable **50k rt/s** per socket pair):

| offered rt/s | p99 | p99.9 | p99.99 | p99.999 |
|---|---|---|---|---|
| 10k | 10.6 µs | 11.2 µs | 89.6 µs | **4.03 ms** |
| 50k | 9.87 µs | 13.4 µs | 18.1 µs | 116 µs |

**Durable page write, fdatasync on EBS** (`fdatasync-page-write`, `/var/tmp` xfs/nvme, n=5,000/point, max sustainable **100 barriers/s**):

| offered/s | p99 | p99.9 | p99.99 | p99.999 |
|---|---|---|---|---|
| 25 | 1.04 ms | 1.42 ms | *n-limited (=max 4.28 ms)* | *n-limited* |
| 100 | 1.06 ms | 1.58 ms | *n-limited (=max 4.58 ms)* | *n-limited* |

**Same-host shared-memory IPC round-trip** (`shm-ipc-rt`, cross-PROCESS MAP_SHARED mmap, n=10⁶/point, max sustainable **2M rt/s**):

| offered rt/s | p99 | p99.9 | p99.99 | p99.999 |
|---|---|---|---|---|
| 2k | 296 ns | 300 ns | 309 ns | 635 ns |
| 500k | 262 ns | 917 ns | 3.39 µs | 4.82 µs |
| 1M | 303 ns | 1.34 µs | 3.53 µs | 5.68 µs |
| 2M | 289 ns | 1.94 µs | 3.76 µs | 5.19 µs |

A latency-bound one-token-in-flight ping-pong, so its throughput ceiling (2M rt/s
= 4M one-way msg/s) IS `1/latency`, not a streaming figure — the batched log-buffer
throughput that compares to Aeron's pipelined IPC arrives at L1, not here. The 2k
point is a dev-box e2e safety anchor, not a capability limit. The mid-band across-box
spread was wide (500k: 5.35×, 1M: 3.90× — the shared-mask CFS placement lottery of two
busy-spinners on cores {2,3}) yet the committed median-of-medians VALUE reproduced
across two independent sessions within D4's 2× (2k 1.05× · 500k 1.54× · 1M 1.63× · 2M
1.20×), so no point was dropped and no per-entity pinning escalation was needed (the D10
v1.5 bar, exactly as at the fdatasync-EBS floor). Session-1 cross-session evidence:
`bench/baselines/shm-ipc-rt.s0.4-session1.json`.

*n-limited:* at n=5,000 the p99.99/p99.999 cells are literally the max sample —
statistically unsupported. If D7 chooses a sync-barrier-on-ack policy, a
longer-n recording is **required** before any p99.99 durability claim.

**Client↔node TCP-loopback transport** (`tcp-loopback-rt`, cross-PROCESS connected `127.0.0.1`
TCP, `TCP_NODELAY` on both ends, n=3×10⁵ (10k) / 10⁶ (50k) per point, max sustainable **50k rt/s**
per connection) — L3.0, **D5 RESOLVED = TCP** (the D14 thin-client divergence from Aeron's shm-CnC
media-driver path; connect-from-any-pod + a single bidirectional connection + TLS-readiness at the
recorded ~10 µs kernel-socket price vs shm's ~1 µs). Committed D10 two-stage N=7×M=3 median-of-medians
(`bench/baselines/tcp-loopback-rt.json`, c7g.xlarge, linux/aarch64; the grid `[10k, 50k, 400k, 800k]`
sustained `[10k, 50k]` reproducibly, 400k/800k unsustainable ⇒ dropped by the AC7 gate — exactly the
udp floor's committed shape):

| offered rt/s | p99 | p99.9 | p99.99 | p99.999 |
|---|---|---|---|---|
| 10k | 13.5 µs | 14.3 µs | 26.4 µs | 42.7 µs |
| 50k | 12.2 µs | 16.2 µs | 21.2 µs | 28.8 µs |

A latency-bound one-token-in-flight ping-pong (two syscalls per op — `write` + `read` — no framing;
framing is L3.1's layer cost, diffed against THIS floor), so its throughput ceiling IS `1/latency`,
not a streaming figure. Same ~10 µs syscall class as `udp-loopback-rt` (the anchor the grid mirrors),
but over a connected stream rather than a datagram: unlike the shm floor's busy-spinning child, the
`tcp-echo` child BLOCKS in `read_exact` (no CPU while idle, the UDP-echo lineage), so the low anchor
matches UDP's 10k, not shm's. The high band (400k/800k) is UNSUSTAINABLE (a two-syscall round-trip
cannot hold a ≤2.5 µs period) — it brackets the ceiling and exercises the AC7 `RUN INVALID` gate. It
is a **PEER floor** (`NoBaseline`); the real D4/D12 drift verdict belongs to the **L3.1 LAYER** (the
framed session round-trip over TCP, diffed against the recomposed prior `log-apply-rt` ⊕
`tcp-loopback-rt` — see §2), not to this floor.

**Reproducibility (D10 v1.5 — the committed median-of-medians VALUE across two independent sessions):**
the gated percentiles reproduce tightly — 10k p99.9 **13.72 → 14.27 µs = 1.04×**, 50k p99.9
**16.02 → 16.18 µs = 1.01×** (both far inside D4's 2×; p99 1.02–1.04×). The across-box spread of the
per-box medians is likewise tight (10k 1.25×, 50k 1.15×), so nothing was dropped and no per-entity
pinning was needed — TCP loopback is a well-behaved kernel-socket floor, tighter than the udp floor's
~1.3× and far tighter than the noisy shm mid-band / fdatasync-EBS floors (the "D10 amendment rate must
decay" tripwire held: the kernel-socket regime was already characterized at S0.2/udp, so this same-regime
floor needed no recalibration). Session-1 cross-session evidence: `bench/baselines/tcp-loopback-rt.L3.0-session1.json`.
The extreme tails (p99.99+) are DISCLOSED, not gated — noisier across sessions (10k p99.99 14.2 → 26.4 µs;
a lone 148 µs 10k max in session-2) exactly as expected for a kernel socket (headline H2).

**Cross-node TCP RTT — the FIRST real cross-node measurement** (L4.0; **D18** inter-node TCP + **D19** the
box→pair venue; two bare `c7g.xlarge`, N=7 **pairs** × M=3 two-stage median-of-medians; the venue
authenticated PHYSICALLY via IMDS instance-id/AZ, same-instance ⇒ REFUSE = the positive control). A
single-in-flight ping-pong, so the throughput ceiling is `1/min-RTT` (~28k rt/s same-AZ, ~2850 cross-AZ).

`tcp-crossnode-rt` — the **GATING** floor (same-AZ **cluster placement group**, the tightest network ruler):

| offered rt/s | min | p99 | p99.9 | p99.99 | p99.999 |
|---|---|---|---|---|---|
| 1,000 | 38 µs | 49 µs | 70 µs | 124 µs | 677 µs |
| 3,000 | 34 µs | 50 µs | 73 µs | 133 µs | 265 µs |
| 6,000 | 35 µs | 48 µs | 68 µs | 134 µs | 292 µs |
| 10,000 | 36 µs | 53 µs | 86 µs | 1.70 ms | 1.98 ms |

`tcp-crossaz-rt` — the **DISCLOSED** arm (cross-AZ `us-east-1a`/`1b`, no CPG; the D7/L6 correlated-failure cost):

| offered rt/s | min | p99 | p99.9 | p99.99 | p99.999 |
|---|---|---|---|---|---|
| 500 | 401 µs | 417 µs | 433 µs | 454 µs | 503 µs |
| 1,000 | 389 µs | 411 µs | 427 µs | 836 µs | 1.51 ms |

Same-AZ min RTT ~35 µs (the CPG cross-node speed-of-light); the gated p99/p99.9 are FLAT (~48–53 / ~68–86 µs)
across the sustained band — no saturation contamination (the 20k-rt/s **knee** at ~70% of ceiling was DROPPED
per D10 v1.5, and the cross-AZ 2000 point likewise). Cross-AZ is ~11× same-AZ, physical-distance-dominated and
so nearly flat (queueing is invisible against a 400 µs base). The disclosed p99.99+ ms-excursions
(same-AZ 10k 1.70 ms, cross-AZ 1k 1.51 ms) are headline **H2** — no sub-ms p99.999 through kernel sockets.
Both are **NoBaseline PEER floors** in `just ci` — the real D4 drift verdict belongs to the L4.1 replication
LAYER (the L3.0 precedent). Provenance (both boxes' IMDS identity, placement, the announced-vs-ground-truth AZ
cross-check, ENA moderation) is embedded per box in the baseline `BOX-SPREAD` / `env-note` lines.

## 1b. The L1 framing layer — first PRODUCT code, first REAL drift verdict (D4 + D12)

**Framed round-trip through the commit-latch ring** (`framed-ring-rt`, the Aeron-lineage
frame + length-word commit latch, n=10⁶/point, max sustainable **2M rt/s**):

| offered rt/s | p99 | p99.9 | p99.99 | p99.999 |
|---|---|---|---|---|
| 500k | 383 ns | 841 ns | 3.71 µs | 18.6 µs |
| 1M | 370 ns | 1.53 µs | 3.94 µs | 7.22 µs |
| 1.6M | 381 ns | 1.58 µs | 3.83 µs | 7.39 µs |
| 1.8M | 377 ns | 1.93 µs | 4.09 µs | 6.63 µs |
| 2M | 397 ns | 2.16 µs | 3.66 µs | 4.85 µs |

**The first real cross-layer verdict (D4, GATING) — `framed-ring-rt` vs the `inproc-ring-rt`
prior layer:** `PASS WithinBudget`. p99.9 ratios 500k **0.92×** · 1M **1.23×** · 2M **0.94×**
(all ≤ D4's 2×); throughput **100%** of the ring's 2M (≥ 80%). Framing gets out of the ring's
way — *faster* than the bare ring at 500k/2M (the commit release-store IS the store the ring
needed; the two extra header stores + the memcpy are sub-noise), +290 ns at 1M, well within budget.

**Cumulative disclosure (D12, DISCLOSED at L1 / gating from L2)** — the composed L0 floor on L1's
critical path IS the ring (one layer), so the cumulative factor == the D4 ratio here:
`p99_9_factor` 500k 0.92× · 1M 1.23× · 2M 0.94× (all ≤ the ≤3× envelope); `p99_factor` 0.90/0.86/0.83;
throughput 100% (≥ ½). L1 is comfortably inside the cumulative envelope; the compounding budget has
ample headroom entering L2 (where D12 begins GATING).

**Measure-first note (the drift gate earned its keep):** the session-1 recording BREACHED D4 at 1M
(p99.9 2615 ns = **2.11×**, on a 30× across-box spread) — framing's writer paid a per-claim cross-core
`read_position` read + false-shared the immutable-field cache line, coherence traffic the bare rtrb
floor avoids. The root-cause fix (a writer-local cached consumer index + a 128-byte `CachePadded`
isolation, the rtrb `cached_head` design) collapsed the 1M **across-box** spread **30× → 3.1×**
(1644–49183 → 716–2217 ns; the within-box-0 spread likewise fell to 2.3×) and brought 1M to
1.23× — proving the breach was the removable cross-core traffic, not irreducible CFS-lottery noise.
Session-1 pre-fix evidence: `bench/baselines/framed-ring-rt.L1-session1-prefind19-breach.json`.

## 1c. The L2 log/apply layer — the FIRST D12-GATING cumulative verdict (MEASURED)

**Log/apply/respond round-trip through the node composition root** (`log-apply-rt`: framing ring +
append-only position-indexed log + register-file apply; n=10⁶/point, BusySpin, max sustainable
**2M rt/s**). Committed D10 two-stage N=7×M=3 median-of-medians
(`bench/baselines/log-apply-rt.json`, c7g.xlarge, linux/aarch64):

| offered rt/s | p99 | p99.9 | p99.99 | p99.999 |
|---|---|---|---|---|
| 500k | 587 ns | 682 ns | 2.88 µs | 8.30 µs |
| 1M | 504 ns | 1.38 µs | 3.52 µs | 10.2 µs |
| 1.6M | 493 ns | 1.65 µs | 4.10 µs | 9.95 µs |
| 1.8M | 512 ns | 2.03 µs | 28.3 µs † | 46.3 µs † |
| 2M | 488 ns | 2.49 µs | 5.91 µs | 8.82 µs |

**D4 (GATING, vs the `framed-ring-rt` prior layer): `PASS WithinBudget`.** p99.9 ratios (log/framed):
500k **0.81×** · 1M **0.90×** · 1.6M **1.04×** · 1.8M **1.05×** · 2M **1.15×** (all ≤ 2×); throughput
**100%** of framed's 2M (≥ 80%). The log/apply layer gets out of the framed ring's way — *faster* than
framed at 500k/1M (the 16-byte append memcpy + decode + register apply is sub-noise; the median landed
log below framed there), a small +cost at 2M where the append shows, well within budget. (These D4
per-rate ratios are recorded here because at L2 the `--composed-floor` path prints the D12-vs-ring
factors, not the D4-vs-framed ratios — drift NOTE-3.)

**D12 (NOW GATING, vs the composed L0 `inproc-ring-rt` floor): `PASS D12WithinEnvelope` — the FIRST
GATING cumulative verdict** (disclosed at L1, gates from L2). Shared rates 500k/1M/2M (the ring grid):

| axis | envelope | 500k | 1M | 2M | verdict |
|---|---|---|---|---|---|
| p99 (cumulative vs ring) | ≤ 3× | 1.38× | 1.18× | 1.03× | ✅ within |
| p99.9 (cumulative vs ring) | ≤ 3× | 0.75× | 1.11× | 1.09× | ✅ within |
| throughput | ≥ ½ | — | — | 100% | ✅ within |

Wired into `just ci`: `drift-gate --prior-layer framed-ring-rt --composed-floor inproc-ring-rt
--candidate log-apply-rt` → exit 0 (both diffs pass). Worst cumulative factor 1.38× vs the ≤3×
ceiling — ample compounding headroom entering L3.

**† Extreme-tail note (drift NOTE-1; p99.99+ is DISCLOSED, not gated).** The 1.8M p99.99/p99.999
(28.3/46.3 µs) sit above their 1.6M/2M neighbours. This is the **retained-log streaming signature** the
drift review pre-registered: the floor streams forward through the ~168 MB non-wrapping retained log
(≈1 TLB miss per new 4 KB page, ~every 170 round-trips; a cold-line RFO per new cache line) where
framed reuses a hot 1 KB wrapping ring — plus residual D10 placement noise at that rate (box-0's 1.8M
run drew a 3.77 ms p99.9 outlier the two-stage median correctly rejected). It is *essential*, not a
regression (inherent to "retained log + no truncation"); the production answer is **L8 snapshot +
truncation** (a written forward obligation). The gated p99/p99.9 are unaffected.

**Measure-first note:** the drift review PREDICTED a comfortable pass (unlike L1's predicted 1M breach),
because the log is node-thread-local (a plain `Vec<u8>`, no atomics) so L2 adds **zero new cross-core
cache lines** over L1 — the FIND-1-9 lesson generalized. The D10 recording confirmed the prediction.

**Disclosed (non-gating) Backoff sweep** — the D13 spin-vs-park delta (`floor --probe log --idle
backoff`; product default = Backoff, committed gated baseline = BusySpin, regime-matched to framed's
spinning echo). Single D10 box, median-of-3, disclosed; informational (no tail budget). On the quiet
pinned box the node is rarely idle during a sustained one-in-flight round-trip, so this discloses only
the small **park-wake** cost — the CFS-quota *throttle* delta that is D13's real point is the **L3
containerized characterization** (a written PLAN obligation), not measurable on a dedicated box.

| offered rt/s | BusySpin p99.9 (committed) | Backoff p99.9 (disclosed) | park-wake delta |
|---|---|---|---|
| 500k | 682 ns | 1.95 µs | +1.27 µs |
| 1M | 1.38 µs | 2.69 µs | +1.31 µs |
| 2M | 2.49 µs | 4.87 µs | +2.38 µs |

Backoff sustains the full band (2M rt/s, valid) but carries a **+1.3–2.4 µs p99.9 park-wake cost**: even
a one-in-flight round-trip leaves the node briefly idle between the driver's receive and its next send,
so the ladder occasionally parks and the next op pays the `nanosleep` wake — a cost BusySpin (pure
`spin_loop`) never incurs. This is precisely why the *committed gated* baseline is BusySpin (regime-
matched to framed, no park contamination in the D4/D12 diff), while the *product default* stays Backoff
(a quiet-box +µs is a good trade against a busy-spin being CFS-throttled into ms-stalls under a
container quota — the inverse tradeoff L3's containerized characterization measures). Disclosed
evidence: `bench/baselines/log-apply-rt.L2-backoff-disclosed.json` (single D10 box, median-of-3).

## 1d. The L3.C containerized characterization — MEASURED (SPEC §8 D16, L3.C-4)

**★ MEASURED — L3.C-4 paid run, 2026-07-16 · 34/34 cells · N=3×M=3 on 3× c7g.xlarge EKS · image digest
`c0da700` · DISCLOSED, NON-GATING** (the D10 pinned Graviton stays the FROZEN ruler; `just ci` gains no line; no
committed baseline re-recorded). Results in the **MEASURED RESULTS** block below the pre-registered read-out; all
four pre-registered signatures resolve. **STUB context (retained):** L3.0 records TCP's floor on a dedicated pinned box; the D14 low-ops
objective and the D13 spin-vs-park trade both hinge on how a **cloud container's CFS quota** reshapes
that floor (the throttle delta a dedicated box cannot show — see §1c's disclosed Backoff sweep). L3.C
(SPEC §8 **D16**, RAISED at L3, run after the L3.1 layer) characterizes the `tcp-loopback-rt` transport
AND the `log-apply-rt` node under a container quota (spin-throttled-into-ms vs park-wake), on an EKS/
containerized runner. **The matrix names a sandbox-runtime dimension** (runc baseline + ≥1 gVisor
`RuntimeClass` pod for the syscall-bound `tcp`/`log` probes — gVisor's userspace netstack is a material
TCP-tail inflator D11 names as a target, potentially larger than the CFS throttle for a syscall-per-op
transport; Firecracker a further variant), with `--idle {spin, backoff}` varied for the `log` probe ONLY
(the transport/ring probes ignore `--idle`). This heading is a written forward obligation (no forward
obligation lives only in conversation): the numbers land here when L3.C runs.

**L3.1b adds a liveness FREEZE-RECOVERY hypothesis to this obligation (Step-4.7 FIND-4.7-2).** The
L3.1b cached-clock session-timeout samples the real clock on a **cycle-count** cadence
(`CLOCK_REFRESH_CYCLES` duty cycles), NOT a wall-time interval, so under a **CFS quota** a throttled
node samples the clock less often in wall-time and its timeout DETECTION slack grows with the throttle.

> **⚠️ SPLIT + CORRECTED (SPEC v1.17, 2026-07-12).** The hypothesis as originally written had two halves,
> and the FIRST half turned out to be **a REAL DEFECT in shipped code, not a pod-venue question.**
>
> **(1) The false-eviction half — FIXED IN CODE, no longer characterized here.** The original note guessed
> that a ~10 s *continuous* off-CPU freeze "means an effectively-dead node where timing out is arguably
> correct". That framing was **wrong**, and it hid a bug: the cadence installed a fresh cache reading
> WITHOUT re-anchoring the deadline, so a COMMAND drained *after* a freeze kept an anchor in the
> **pre-freeze epoch** and the next sample evicted a client **whose commands the node had just served,
> post-recovery** — the node measuring its OWN unavailability as the CLIENT's silence. Reproduced
> deterministically with an injected clock (no EKS needed), fixed at zero added clock reads on the command
> path (SPEC v1.17). **It is NOT characterized on the pod** — characterizing a known defect would bake it
> into a committed artifact. *Method lesson (recorded):* the L3.1b oracles tested clock-read COUNT and
> timeout THRESHOLD but never a clock **EPOCH LEAP**; a cached-clock design must be tested against a freeze.
>
> **(2) The detection-slack half — REMAINS L3.C's, with a CORRECTED prediction.** The old
> "predicted sub-second under the product Backoff idle" is **almost certainly wrong**, and arithmetic
> settles it without a cluster: under Backoff the max park is **1 ms**, so `CLOCK_REFRESH_CYCLES = 1024`
> cycles ≈ **~1.0 s between fresh samples on an IDLE node** — i.e. **~1 s of detection slack ALREADY on a
> quiet box, before any quota exists.** Since the v1.17 fix re-bases a rescued-then-silent client's deadline
> to the window that closed its LAST frame, the total worst-case idle detection slack is up to **~2 windows
> (~2 s)** under Backoff — the bound L3.C should measure the pod against. Under a quota a *parked* node
> barely burns quota (sleep yields the CPU), so the quota's **marginal** addition to slack is predicted
> **small**; a LARGE quota-induced slack would be a genuine surprise worth chasing. A CFS-throttle stall is
> **period-bounded and never cumulative** (quota refills each period; every completed sample resets the
> staleness) — ~100 ms with the default `cfs_period`, at most ~1 s with a maximally adversarial 1 s period
> — so it cannot false-fire a 10 s timeout and a live-but-throttled session stays safe (that part of the
> original prediction stands). The genuine trigger is a single continuous **off-CPU freeze** exceeding the
> timeout — SIGSTOP, a KVM pause / live-migration, the **k8s freezer cgroup** (`cgroup.freeze`, the most
> cloud-native trigger: pod checkpoint-restore, in-place pause, eviction), or heavy swap.

These land here with the L3.C run; they do NOT gate L3.1b (the D10 pinned rig stays the frozen ruler).

**★ Pre-registered READ-OUT for the D16 campaign (guidance placed 2026-07-15; the NUMBERS land here after the paid run). ★**
- **The backoff SESSION arm is anchored at a DERIVED 500 ops/s** (2 ms RTT budget = park_max 1 ms + ~50 µs timer slack + netstack). The low-anchor RTT tail IS the D13 latency headline. Two pre-registered signatures, disclosed-not-errors: **(i) UNVERIFIED deep-park hypothesis** — a backoff cell's p99 may FALL from the 500 anchor toward mid rates by ≲1 ms (bounded by park_max + slack), resolvable only where ambient tails ≪ 1 ms; the $0 local run could NOT isolate it (the CO-corrected noise tail grows with offered rate and swamped — locally inverted — the sub-ms park term); a quiet-venue curve that still RISES from 500 REFUTES it, one that falls ≲1 ms confirms it and cross-checks the `cadence`-backoff cells' iterations/s park+slack. **(ii)** a backoff cell may LEGITIMATELY `RUN INVALID` at the TOP anchors (ladder resets under load ⇒ spin-equivalent) — never a fault (`expect_throttle:open`).
- **★ SUSTAIN-VALIDITY IS NOT A THROTTLE DETECTOR ★** (measured, $0 runc): spin@0.5 throttled **1145/1146** periods yet SUSTAINED 500–50k — the blocking pacer's catch-up absorbs the frozen windows; the damage is ALL in the tail (p99 27 ms, max 51 ms ≈ one 50 ms CFS window). Read throttle from `nr_throttled` + the tail, **NEVER** from a green sustain verdict. Conversely backoff's `nr_throttled=0` at ~5 % CPU over 115 s is the D13 "bend" in the flesh; even the throttled spin cell BENT (degraded tail) rather than broke — D17's first direct measurement.
- **NEVER quote a backoff cell's `achieved` from a `RUN INVALID` line as node CAPACITY** — it is a property of THAT run at THAT offered rate against a concurrency-1 blocking pacer; a 2nd in-flight command ~doubles it (the "park ceiling" is a pacer fixed point, not a node property — why the gate publishes a CURVE anchored at 500, not a mean-in-disguise; DEBT-15).
- **`runc-cpu1-session1pod-backoff` (single-pod) CANNOT answer D13** — the busy-spin pacer sits INSIDE the subject's quota (rule 4), so the pod `nr_throttled` attributes to the pacer, not the idle strategy. Only the TWO-pod backoff cells discriminate. Keep it for the pressure datum; EXCLUDE from D13 conclusions.
- **The 4 cpu:max ring/log cells carry a 500 000 overlap anchor** so the delta-vs-the-frozen-ruler is computable (their campaign grid otherwise has EMPTY intersection with their committed D10 grids); the cpu=0.5 cells do NOT get it (500k under a 0.5 quota is unsustainable by construction — the M2 defect).
- The smoke gates ONLY on SUSTAIN + two RC8 physics verdicts (`spin_throttles` positive control; `idle_axis_differential` = backoff throttle-fraction strictly < spin's, window-bracketed); everything latency-shaped is DISCLOSED (rule 6).

**★ MEASURED RESULTS — the D16 differential (34/34; reduced D10 two-stage median-of-medians over N=3×M=3; every figure traced to `deploy/l3c/results/<cell>-nX-rY.floor.log`, headline numbers spot-verified against raw; 9/9 replica agreement on every sustained-rate set). ★**

The matrix is TWO probe families: **25 latency cells** (a p99 curve) + **9 `cadence` cells** (metric `node-cadence-idle` — clock-read cadence + park-ladder, NO latency curve; reducing them as tails would fabricate a p99 — rule 8). The four pre-registered signatures resolve **CONFIRMED / CONFIRMED / CONFIRMED-runc (INCONCLUSIVE-gVisor by construction) / CONFIRMED**.

**THE HEADLINE — three findings:**
1. **gVisor's overhead is syscall-confined in every MEASURED path.** The two in-process floors (ring, log) show gVisor p99 ≈ **0.79–1.05× runc** — NO penalty on pure compute (the load-bearing control: gVisor is if anything faster, e.g. ring p99 @100k gv 373 ns vs runc 443 ns — median-of-medians; the 434 ns single-file value is NOT the reduction, per the recompute guard `l3c_d16_reduction.rs`). Every gVisor hit lands on the syscall paths: **TCP p99 inflated 16–67×**, cross-pod TCP throughput ceiling cut **5–10×**, clock-read cadence cost inflated **11–24×** (`iterations/s` @cpu=max: runc 3.12M vs gVisor 278k). D11 named the userspace netstack as the target; it is the dominant gVisor cost — larger than the CFS throttle for a syscall-per-op transport.
2. **A fractional CPU quota converts tail latency into CFS-throttle stalls.** At cpu=0.5 every busy path pins p99 at **~50–89 ms** (the throttle timescale) while `min` stays sub-µs — runc ring p99 is **~178,000× higher at cpu=0.5 than cpu=max with an IDENTICAL `min`** (265 vs 280 ns). The quota does not slow the op; it periodically parks the whole process for a throttle window. Physics, not a defect.
3. **Under a quota, Backoff bends GENTLY and spin bends HARD — NEITHER breaks (D13/D17).** At cpu=0.5 session2pod, spin's p99 is **45–726× worse than Backoff's** at matched rates — spin burns the slice into a ~48 ms throttle stall while Backoff yields and rides the true ~68 µs processing cost. But spin SUSTAINED (it did not break — it degraded its tail), so this is the STRONGER D17 result: both idle strategies BEND under the quota, spin far harder, neither breaks — the first direct D17 "bend-not-break" measurement. Backoff's `nr_throttled=0` at ~5 % CPU is the D13/D14 case for the Backoff default.

**PRE-REGISTERED SIGNATURE RESOLUTION:**
- **(a) gVisor deep-park ceiling — CONFIRMED.** `gvisor-cpu05-session2pod-backoff` pins at median **1109** ops/s (9/9 ∈ [1078…1115]; predicted 1072–1109) ≈ 1/park_max; matched runc twin `runc-cpu05-session2pod-backoff` = **40,037** (shallow). **Ceiling ratio 36.1× — the pin is gVisor-DRIVEN, NOT runtime-invariant** (the L3.C-4 headline, now at N=3×M=3, not N=1 smokes); the sentry park-wake path remains the LEADING HYPOTHESIS (unproven) for the mechanism, per the FIND-2-1 retraction. Both ceilings (1109, 40,037) are single-in-flight (concurrency-1) blocking-pacer FIXED POINTS (DEBT-15), matched across arms — so the 36.1× RATIO stands as a fair comparison, but neither ABSOLUTE is node capacity.
- **(b) idle-axis differential — CONFIRMED.** gVisor session2pod spin ceiling **551** (CPU-bound busy-loop) vs backoff **1109** (deep-park) — spin caps at ~half the backoff ceiling; spin tails 167–224 ms vs backoff 1.2 ms.
- **(c) deep-park p99 signature — CONFIRMED (runc); INCONCLUSIVE (gVisor, by construction).** The runc backoff twins' p99 FALLS from the anchor toward mid rates by ≲1 ms (`runc-cpu05-session2pod-backoff` 1.06 ms@250 → 67.7 µs@10k; `runc-cpu1` 1.02 ms@500 → 16.3 µs@50k) — the parked loop waits out a ~1 ms park at low rate, stays warm at high rate. The gVisor twins hit their 1109/2281 ceiling before any mid rate, so only the anchor exists.
- **(d) gVisor userspace-netstack TCP inflation — CONFIRMED (strong).** cpu=max p99 ratio gv/runc **15.8× (tcp@5k), 67× (tcp@10k), 22.7× (tcp-pod2pod@5k)**; even `min` RTT 46 µs vs 10 µs (4.5× — the netstack floor). At cpu=0.5 the tail ratio is masked by the shared ~50 ms throttle (1.1–1.3×) and re-surfaces as a **12–25× throughput-ceiling gap**.

**THE gVISOR/runc DIFFERENTIAL — the NAMED coefficients (cpu=max; DEBT-7):**
| path | gv/runc p99 ratio | gv/runc throughput-ceiling ratio |
|---|---|---|
| ring (in-process control) | 0.79–0.88× | 1× (both 500k) |
| log (in-process control) | 0.96–1.05× | 1× (both 500k) |
| tcp (syscall/op) | 15.8× @5k, 67× @10k | 5.2× |
| tcp-pod2pod (syscall + CNI hop) | 22.7× @5k | 7.6× |
| clock-read cadence | 11–24× (cycle-cost 320 ns runc vs 3592–15236 ns gVisor) | iterations/s 11–24× |

**INTEGRITY NOTES (rule 5/8):**
- gVisor's per-thread CPU-time clock is **absent 9/9** in the cadence cells (`cpu_cycle_cost_ns=null`, no `IDENTITY-RESIDUAL` emitted) — the sandbox does not expose it; **kept absent, NOT coerced to 0** (runc emits it 9/9: `closes=true` on spin cpu=max, `closes=false` on backoff = the intended deep-park residual).
- `runc-cpu1-session1pod-backoff` (single-pod) does NOT answer D13 — the busy pacer sits INSIDE the subject's 1-core quota (RC4), so its ~25–50 ms tails are shared-quota contention, not the node's intrinsic tail. Only the TWO-pod backoff cells discriminate (DEBT-15's exclusion, confirmed in the data).
- Dispersion is confined to the deep tail (≥p99.9) AT the throughput ceiling (e.g. `runc-cpumax-session2pod-spin`@50k p99.9 spans 168 µs–1.82 ms across 9 runs — reported as a range, not smoothed); p99 is tight everywhere. The median-of-medians absorbs it; no cell required an outlier to be averaged in.

**This is D16's DELIVERABLE (the L3.C containerized characterization):** the differential's coefficients are NAMED (the gVisor-vs-runc table above), the four pre-registered signatures resolve, and the D13/D14/D17 hypotheses (spin-vs-park under quota, safe-defaults, bend-not-break) are measured at N=3×M=3. **DEBT-7 (a DISTINCT obligation — the cadence-differential oracle's two ceilings, `session_liveness_clock_drift.rs`) is RESOLVED by this data:** both the STARVATION (1.8×) and COMPARABILITY (2.5×) ceilings are RATIFIED UNCHANGED — the fastest LEGITIMATE container box, the unquota'd `runc-cpumax` cadence-spin at 320 ns (the §1d differential table above; the quota-safe figure), sits 1.43× above the derived 223 ns false-FAIL line, so the deferred constants SURVIVED contact with the container data (they were never set on the dev box). Guarded forward by a sub-250 ns fast-box CANARY + an executable derivation test. See the DEBT-7 ledger row. NON-GATING — the D10 pinned rig stays the frozen ruler; no committed baseline re-recorded. The **FULL 306-execution `floor.log` dataset** (every cell × N=3 × M=3) is COMMITTED under `deploy/l3c/evidence/d16-floorlogs/` (`.floortxt` rename escapes the `*.log` ignore), so every §1d figure is reproducible from the reduction; the huge per-execution `hostfacts.jsonl` stay ephemeral (gitignored `results/`).

## 1e. The L3.1a thin-client command LAYER over TCP — gated vs the RECOMPOSED PRIOR (D5)

**Framed-session round-trip over TCP through the real `SessionNode`** (`session-tcp-rt`: a client↔node
SESSION_CONNECT handshake with the node token → SESSION_COMMAND{session_id, seq, ADD} → SESSION_RESPONSE
over a single bidirectional connected `127.0.0.1` stream, `TCP_NODELAY` both ends, to a separate
`conclave-node` child running the real one-thread composed-duty `SessionNode`; BusySpin; the grid mirrors
tcp's `[10k, 50k, 400k, 800k]`, sustaining `[10k, 50k]`). Committed D10 two-stage N=7×M=3 median-of-medians
(`bench/baselines/session-tcp-rt.json`, c7g.xlarge, linux/aarch64):

| offered rt/s | p99 | p99.9 | p99.99 | p99.999 |
|---|---|---|---|---|
| 10k | 10.07 µs | 10.46 µs | 13.04 µs | 18.85 µs |
| 50k | 9.56 µs | 12.34 µs | 14.79 µs | 24.29 µs |

**Why the RECOMPOSED PRIOR (SPEC §8 D5).** A raw diff of this ~14 µs TCP-dominated layer against the sub-µs
`log-apply-rt` would gate on the socket's HARDWARE floor, not the LAYER's overhead. So the candidate is
diffed against `drift::compose_prior(transport, software)`: the transport floor per offered rate PLUS the
software floor's **rate-independent lowest-rate point** (the honest, conservative Σ term — the transport
`[10k,50k]` and software `[500k,2M]` grids share no rates, and the append+decode+apply+encode software cost
is ~rate-independent in its band; `max_throughput` = the transport bottleneck). Gates (both, GATING):
- **D4 (2× / 80%)** vs `compose_prior(tcp-loopback-rt, log-apply-rt)`: **PASS WithinBudget** — p99.9 ratios
  10k **0.70×** / 50k **0.73×** (the candidate landed BELOW the recomposed prior: the framing/auth/log
  overhead is ~0.7 µs of software, buried in the ±4 µs socket session-to-session noise — the recording drew
  quieter boxes than the tcp-floor recording); throughput **100%** of the 50k bottleneck.
- **D12 (3× / ½)** vs `compose_prior(inproc-ring-rt, tcp-loopback-rt)`: **PASS D12WithinEnvelope** — p99
  ratios 10k 0.72× / 50k 0.76×, p99.9 10k 0.69× / 50k 0.72×; throughput 100%.
Wired into `just ci`: `drift-gate --recomposed-transport tcp --recomposed-software log --recomposed-floor
ring --candidate session` → exit 0 (both diffs pass) + a `DISCLOSE D12` line.

**Reproducibility (D10 v1.5 — the committed median-of-medians VALUE across two independent sessions):** the
GATED percentiles reproduce tightly — 10k p99 **1.03×** / p99.9 **1.02×**, 50k p99 **1.02×** / p99.9 **1.24×**
(all inside D4's 2×; committed = session-2, session-1 preserved at
`bench/baselines/session-tcp-rt.L3.1a-session1.json`). Nothing dropped. **The 50k EXTREME tails are noisy
across sessions and DISCLOSED-not-gated** (session-1 50k p99.99 = **5.30 ms**, session-2 = **14.79 µs**): the
`conclave-node` child runs the `SessionNode` under BusySpin, so the recording has TWO busy-spinners (driver +
node) on the shared-mask cores {2,3} — the shm-floor CFS-placement lottery, which the two-stage median
reliably rejects at the gated p99/p99.9 but which surfaces at the extreme tails when a session draws a
majority of unlucky boxes. That the SAME committed grid gives a clean µs-scale 50k extreme tail in session-2
confirms the ms-scale draw is placement noise, not a layer pathology (headline H2 — kernel-socket extreme
tails are ms-scale, no sub-ms p99.999 promise). The PRODUCT default idle is Backoff (yields), so a real
deployment does not carry the two-busy-spinner contention; the CFS-quota'd verdict is the L3.C/D16
characterization.

**The load-bearing-review note (Step 4.5).** On a ~14 µs kernel-socket floor, D4's *multiplicative* 2× leaves
~14 µs of absolute overhead headroom, so the drift NUMBER is a **weak oracle** at this layer — an extra
syscall/copy/lock would still pass 2×. The load-bearing review is therefore the SPEC §5 **forbidden-pattern
trace** (verified clean: 2 syscalls/round-trip, zero steady-state heap alloc, single-writer `&mut`, no
lock/CAS/clock/RNG; the reused L2 response ring is single-thread here — a few-ns same-core store/load, not
FIND-1-9 cross-core traffic).

**Two honesty notes (Step 4.5 calibration, both err CONSERVATIVE — the gate is if anything slightly tight):**
- **Command pad-check skew.** L3.1a added a require-zero-pad check to `Command::decode`, which runs on the
  L2 apply path; the committed `log-apply-rt` software term predates it. The LE-operand pin is a byte-no-op on
  the LE targets; the pad check adds a few ns of NEW work the software floor does not include, so
  `compose_prior` slightly UNDER-states software cost ⇒ the recomposed prior is slightly LOW ⇒ the gate is
  slightly TIGHTER (never looser). Sub-noise; no re-record warranted (disclosed here per D3).
- **D12 ring-term shape.** The D12 composed floor's software term is `inproc-ring-rt`, a full ring
  ROUND-TRIP floor, while the L3.1a candidate's response ring is a ONE-WAY same-thread hand-off. So the D12
  floor slightly OVER-states the candidate's real ring cost ⇒ D12 is slightly FLATTERED. Immaterial: the
  ring term is ~2–3 % of the composed floor, D12 is the looser 3× envelope, and D4 (2×, vs `log-apply-rt`)
  is the binding gate.

## 1f. The L3.1b thin-client LIVENESS layer — baseline REUSED, no re-record (structural drift oracle)

**No new committed baseline.** L3.1b (keep-alives + a cached-clock session-timeout, all UNLOGGED, SPEC
§9) was operator-sub-sliced OFF the measured hot path: the `SESSION_KEEPALIVE` typ and the timeout close
run on the management/liveness duty, never on the command round-trip. So L3.1b **REUSES the committed
`session-tcp-rt` baseline** (§1e) with **NO new D10 recording** — `just ci`'s recomposed-prior line is
byte-for-byte the §1e verdict (PASS WithinBudget D4 + PASS D12WithinEnvelope at 10k/50k), unchanged.

**Why the reuse is HONEST (the co-equal drift oracle is STRUCTURAL, not a re-record).** The only new
per-cycle work a COMMAND incurs vs the recorded L3.1a node is a handful of integer ops (a cadence
counter inc, a match, a conditional `last_activity` store, a `saturating_sub`+compare) — and, load-
bearing, **NO per-command clock read**: the real clock is read only on the `CLOCK_REFRESH_CYCLES=1024`
cadence (amortized ~1/1024 vDSO reads per command) and on a valid KEEPALIVE (off the measured path — the
probe sends none). This is proven by TWO counting-clock oracles (`session_liveness_clock_drift.rs`),
co-equal with the behavioral tests: (1) a saturated pipelined burst (backoff) — ~49–101 clock reads for
50k commands; (2) **the MEASURED regime** — a synchronous ping-pong under BusySpin with a ~100 µs
inter-command gap (the 10k open-loop rate the baseline was recorded in), proving no per-command read with
a **BOX-INDEPENDENT DIFFERENTIAL** (DEBT-5 resolved, 2026-07-13). The correct-code read count in this
regime is cadence/spin-driven and therefore LOAD- and BOX-sensitive (≈ window ÷ (duty-cycle-cost × 1024)),
so a *fixed* command-denominated budget (the original `reads < N/2`) could false-FAIL a correct run on a
faster-per-cycle box. The differential CANCELS that box term: run TWO windows over the **same paced
wall-duration T** — window A = N (=4000) commands one ~100 µs gap apart, window B = N/2 commands at
DOUBLE the gap — and assert `reads_A − reads_B < N/4`. The **DOMINANT** box-dependent term (the cadence
reads driven by the fixed ~100 µs pacing, `≈ N·gap/(c_idle·1024)` — the unbounded `1/c_idle` quantity that
was DEBT-5's fragility) is equal in both windows and **cancels exactly** in the subtraction. What survives
is the per-command term PLUS a small box-STABLE residual `≈ (N/2)·ρ/1024` where `ρ = RTT/c_idle` (window A
runs 2× the round-trips, so its wall-time `T_A` exceeds `T_B` by `≈ (N/2)·RTT`, and the cadence over that
extra span does not cancel). `ρ` is a ratio of two same-box syscall-dominated quantities, so it is
box-stable — unlike the old budget's absolute `1/c_idle`. A per-command clock read adds ~N to A and ~N/2 to
B ⇒ `reads_A − reads_B ≈ +N/2` (≈2000) ⇒ **RED against the exact round-1 defect** (measured ~1.0
reads/command ≈ 4000, caught by the Step-4.5 drift reviewer and fixed); correct code gives the box-stable
residual ≪ N/4 (measured **≈ +100–260 across isolated and lightly-loaded runs**, vs the 1000 ceiling —
a ~4–7× margin; the drift reviewer derived the false-FAIL corner as `ρ > 512`, i.e. `c_idle < ~156 ns`
AND loopback `RTT` in a ~51–80 µs band simultaneously — atypical, safe-direction, and backstopped.
**SUPERSEDED at DEBT-6:** that corner assumes a CLEAN pair, whose skew is the systematic one. The BINDING
route is now a maximally-admitted DISTURBED pair — `c_idle < ~223 ns` at **ANY** ρ, since its skew is
jitter-driven, not RTT-driven. See §1f "the operative false-FAIL corner has MOVED" and DEBT-7). The
`session-tcp-rt.json` baseline artifact is byte-identical
(absent from the diff), so the REUSE is honest. On a ~14 µs socket floor D4's multiplicative 2× is a weak
oracle, so this forbidden-pattern trace + the structural oracles ARE the load-bearing proof (the §1e note
generalizes to L3.1b).

**The first clock read.** L3.1b is where the node first reads a clock — a monotonic `Instant`
(`SystemClock`, vDSO `clock_gettime(CLOCK_MONOTONIC)`, D11-clean under default seccomp / gVisor), read
ONLY by the liveness duty. The apply path (`log.poll_apply`) is byte-for-byte UNCHANGED — the clock
NEVER enters the log, a response, or the serialized state (determinism spine intact; byte-identical
replay unchanged). The container-quota behavior of the cadence + timeout is the L3.C/D16 obligation
(§1d).

**CORRECTED (SPEC v1.17, 2026-07-12) — the STALE-ANCHOR eviction.** The cached clock shipped here
carried a correctness defect: the cadence installed a **fresh** reading without **re-anchoring** the
deadline, so a COMMAND drained after a node freeze kept its anchor in the **pre-freeze epoch** and the
next cadence sample evicted a **live, actively-served** client (`cached − last_activity` measured the
NODE's freeze, not the CLIENT's silence). Fixed by re-anchoring on the sample that closes any window in
which a client frame was DISPATCHED — **one plain `bool` store, zero added clock reads on the command
path** — so **the structural oracle and this REUSED baseline both stand and NO re-record was required**
(`just ci` after the fix: `session-tcp-rt` D4 **PASS WithinBudget** + D12 **PASS WithinEnvelope**,
unchanged). This is the strongest evidence yet for the §1e/§1f thesis that *the forbidden-pattern trace +
the structural oracle*, not D4's weak 2× on a fat socket floor, is what actually defends this layer: a
real correctness bug was fixed with a diff the drift number could not even see.

**Which oracle carries the load-bearing proof (Step-4.5 clarification, v1.17; DEBT-5 update, 2026-07-13).** The reuse-honesty proof rests on the **forbidden-pattern trace** (the asm-confirmed command
path: one `bool` `strb`, and the sole `bl now_nanos` sits only in the cadence/keepalive branches,
byte-identical pre/post fix) plus the **DETERMINISTIC single-thread structural oracle**
(`liveness_stale_anchor.rs` — a `Cell`-clock saturated single-thread command loop, no
sockets/threads/wall-clock pacing, ≤ `CYCLES/256` reads over 100k command cycles; box-independent, it
cannot flake). The **paced measured-regime arm** (`session_liveness_clock_drift.rs`, the ~100 µs-gap
wire-level ping-pong) is now a genuine **SECOND box-independent proof** — no longer merely a box-conditional
confirmation — because DEBT-5's fixed, command-denominated budget was replaced by the **box-independent A/B
differential** above (`reads_A − reads_B < N/4`): the **dominant** cadence term that scaled *unbounded* with
the box's per-cycle speed appears in BOTH windows and cancels in the subtraction, changing the residual
box-sensitivity from an **absolute** (`1/c_idle`, the old budget's fragility) to a **bounded box-stable
ratio** (`ρ = RTT/c_idle`, ~5.6× from the false-FAIL corner **for a CLEAN pair** — that 5.6× is NOT this
oracle's headroom; post-DEBT-6 the BINDING route is a maximally-admitted DISTURBED pair, `c_idle < ~223 ns` at
ANY ρ ⇒ **~1.63× on this box**, see "the operative false-FAIL corner has MOVED" below and DEBT-7). It retains
the **AC7-style
environmental-validity guard**, which since **DEBT-6 (RESOLVED 2026-07-13)** is a pure function of WALL-TIMES
(`admit_pair`) with **two complementary conditions** — a pair feeds the strict differential only if BOTH hold:

- **SUSTAINED** — each window ≤ 1.8× its intended pacing time (720 ms). The **absolute-slowness cap**: it
  bounds each window's stretch and with it `ρ = RTT/c_idle` (`T_A ≤ 720 ms` ⇒ `RTT ≤ 80 µs`, exactly the upper
  edge of the `ρ > 512` corner above). Blind to A/B *asymmetry*. It also doubles as **slow-RTT coverage** (a
  clean pair skips once `4000·RTT` eats its headroom), which is why it is not tightened — see DEBT-7.
- **COMPARABLE** — `0 ≤ T_A − T_B ≤ 2.5 × [(T_B − paced_B) + PACING_GAP]`. The residual is driven by the A/B
  wall-time **skew** and by nothing else (`≈ (T_A − T_B)/(c_idle·1024)`), and the two windows are NOT equal in
  wall-time: window A runs **2× the round-trips**, so it is systematically **~50–60 ms longer**. This bounds
  that skew against window B's OWN measured round-trip time (self-calibrating ⇒ the multiple stays a
  dimensionless ratio, no new box-dependent absolute). Blind to a *symmetric* stretch.

Neither subsumes the other — the ledger's first-pass sketch of "replace the per-window ceilings with a skew
bound" would have been **WRONG**: the comparability ceiling is proportional to `round_trip_b`, so on its own
it admits an unbounded skew (a long `T_B` licenses a long `T_A`); the per-window ceiling is what makes the
admitted region finite at all. A pair failing either condition is retried, then **RUN INVALID**-disclosed —
the same "a measurement taken under placement noise is not a measurement" discipline D10 applies to the
floors. Because every input is a wall-time, a per-command clock read (~25 ns vDSO vs a ~27 µs round-trip)
cannot move the guard: **a skip can never hide a defect of this class** — the defect always lands in the
admitted region and always FAILs the strict differential (mutation-verified: injecting the round-1 per-command
read yields `reads_A − reads_B` = 2000 = exactly `N/2`, the pair is still ADMITTED, and the oracle goes RED).

**DEBT-5 is RESOLVED** (the dominant fast-box scaling term is cancelled, not merely backstopped — the residual
is a box-stable ratio, not an unbounded absolute). **DEBT-6 is RESOLVED** (the guard now bounds the
differential's actual driver). Verified on the dev box across **38 samples, isolated and under 6-spinner
load**: **strict path taken every time (20/20 in the Step-4 seat's run, zero exclusions)**, with
`reads_A − reads_B` ≈ **+29–213** vs the 1000 ceiling.

**The residual, stated honestly (→ DEBT-7).** The guard's worst-case margin is now governed by the
**STARVATION CEILING**, not by the comparability multiple. Optimising over the *joint* admissible region (not
at a nominal point — that error is what DEBT-6 was) puts the widest admitted skew at **`T_A` = 720 ms /
`T_B` = 491 ms ⇒ 228.8 ms**, a worst-admitted residual of **~550–710 vs the 1000 ceiling ⇒ a ≈1.4–1.8×
margin** (the spread is the box's cadence coefficient, 2.6–3.1 reads/ms). That is a genuine improvement — the
old independent-ceiling guard admitted a **320 ms** skew, whose residual lands *at* the ceiling (a REACHABLE
false FAIL) — but it is **not** a wide margin. Tightening the comparability multiple does narrow it (K = 1.5 ⇒
228.8 ms → 192.2 ms, margin 1.41× → 1.67×), but is rejected on the SKIP side: K = 1.5 leaves only **1.03×**
headroom over the 1.45 worst ratio actually observed, so representative pairs would start being excluded and
the oracle would stop asserting. The bulk of the remaining margin is the **starvation ceiling's** to give — but
that ceiling ALSO carries slow-RTT coverage (1.8× ⇒ `RTT ≤ 80 µs`; 1.6× ⇒ only 60 µs), and **gVisor's
userspace netstack is pre-registered in L3.C hypothesis (b) to inflate exactly that RTT**, so tightening it on
dev-box data risks a PERMANENT skip in the very venue L3.C is about to measure. Deferred to **DEBT-7** / L3.C
accordingly — and note the dev box's own jitter data provably fails the D10 bar for this purpose (two clean
6-spinner runs gave non-overlapping `T_A` ranges, 492–540 ms vs 562–656 ms), which is itself a reason not to
set a constant from it.

**Post-DEBT-6 the operative false-FAIL corner has MOVED.** `ρ > 512` was derived for a pair whose skew is the
SYSTEMATIC one. A maximally-admitted DISTURBED pair carries the 228.8 ms worst skew, whose residual is
`skew/(c_idle·1024)` ⇒ it false-FAILs whenever **`c_idle < ~223 ns`, at ANY `ρ`** (~1.6× faster per duty cycle
than this box's measured ~363 ns). That skew is JITTER-driven, not RTT-driven, so a fast box with a *fast* RTT
(a LOW ρ) is equally exposed: the binding corner is now an absolute cycle-cost threshold, not a ρ band. The
deterministic single-thread oracle remains the always-on backstop.

## 1g. The L4.1 replication LAYER — MEASURED (L4.1b Commit B, D19 pair, N=7 pairs × M=3)

Two paid cells on the D19 venue (two bare `c7g.xlarge`, same-AZ CPG), reduced by the D10 two-stage
median-of-medians. 28 pairs launched and destroyed, 42 artifacts, zero leaks; both venues authenticated
PHYSICALLY via IMDS (same-instance ⇒ REFUSE) and both metric ids DERIVED, never operator-set.

**Cell 1 — `repl-ack-rt`** (the replication leg: `append → D18 stream → follower splice+apply → ack →
leader consume`), D4 vs the committed `tcp-crossnode-rt`: **PASS WithinBudget**, D12 within envelope.

| offered/s | min | p99 | p99.9 | p99.9 ÷ floor |
|---|---|---|---|---|
| 1 000 | 27.54 µs | 40.93 µs | 60.06 µs | 0.85× |
| 3 000 | 26.22 µs | 38.66 µs | 58.11 µs | 0.79× |
| 6 000 | 26.26 µs | 39.26 µs | 60.06 µs | 0.87× |
| 10 000 | 32.19 µs | 44.13 µs | 64.89 µs | 0.75× |

**★ READ THIS BEFORE THE NUMBER. ★** The layer measures **BELOW its own floor** (0.75–0.87× on the gated
tails; min 26 µs against the floor's 34–38 µs). A layer cannot beat the wire it runs on. This is claim-
register **row 4b's wait-regime residual, now MEASURED**: the layer SPINS at both ends (box B's
`FollowerNode::service_cycle` under an injected `BusySpin`; box A's `pump_until` on non-blocking polls)
while the basis BLOCKS at both ends (`echo_listen`'s `read_exact`; `TcpProbe::round_trip` under
`SO_RCVTIMEO`) and pays a **kernel wake each way**. Row 4b wrote the decomposition
`D4 = (A + e + s − t) + [(d_A + d_B) − (k_A + k_B)]` and marked the bracketed residual's SIGN
**UNMEASURED**; this campaign measures it **NEGATIVE and larger than everything replication adds**.
**Do not read `repl-ack-rt` as "replication is free."** The honest statement: *replication machinery ± one
wait-regime residual, where the residual currently dominates.* Blocking is infeasible under the D20
one-thread duty model, so this is disclosed, not designed away.

**Cell 2 — `session-tcp-repl-rt`** (the CLIENT edge re-gated while the leader actively replicates), D4 vs
the committed `session-tcp-rt`: **PASS WithinBudget**, D12 within envelope. Both sides of this diff are the
same loopback client path, so it carries **no wait-regime confound** — what moves is the added duty cycle.

| offered/s | p99 | vs basis | p99.9 | vs basis |
|---|---|---|---|---|
| 10 000 | 9.91 µs | 0.98× | 10.41 µs | 0.99× |
| 50 000 | 10.04 µs | **1.05×** | 13.94 µs | 1.13× |

**Claim 8 resolved.** The design refused baseline-reuse (contrast L3.1b, which reused) on the grounds that
`replicate_poll` + `ack_poll` on the leader's cycle *might* move the client tail. It moves **~5% at p99**
under a live 1.2 MB/s replication stream — `MAX_REPL_BURST` bounding replication's cycle share is doing its
job. A 1.05× that is measured is worth more than a 1.00× that is assumed.

**Disclosures carried with these numbers (each a written obligation, discharged here):**
1. **The wait-regime residual** (row 4b) — above; the dominant term in cell 1.
2. **Product-regime gap** — both baselines were recorded with box B under `--idle spin` (stamped
   `peer-idle=spin` in each artifact's `provenance.environment`). `FollowerNode::run` ships
   `IdleStrategy::backoff()`, so **no configuration a product deployment can run reproduces this regime**,
   and a spinning follower under a CFS quota converts that tail into §1d's 50–89 ms throttle stalls. The
   product-regime delta is **UNMEASURED** (DEBT-17 names the `--idle` injection point).
3. **Neither cell measures the ack leg under concurrent client load** — that composition arrives at L5,
   where quorum first consumes `follower_durable`.
4. **Instrument delta** — the L4.0 bases were recorded before the launcher gained
   `ServerAliveInterval`/`ServerAliveCountMax`; these candidates after. Comment-and-two-ssh-options only,
   bounded to the p99.999 tier D12 treats as disclosed-only, but it is a second variable in the diff.
5. **NOT measured here:** the grid brackets the floor's committed rates and does **not** push past the
   ceiling, so the **D17 at/beyond-saturation characterisation and claim 7's pipelined stream ceiling are
   ABSENT from this data.** Claim 7 remains a `hypothesis` with no number (D3).
6. **★ `session-tcp-repl-rt`'s HARNESS CHANGED AT L5.0 — the cell is no longer re-runnable as recorded.
   The recorded NUMBERS are untouched and remain valid. ★** D3 requires every recorded figure to name its
   harness, and cell 2's harness stopped existing when the quorum-commit core landed. `conclave-node
   --follower-peer` composes a `LeaderNode`, and from L5.0 that is a **configured TWO-member cluster**
   (`k = quorum_threshold(2) = 2`): the client's response now waits for the follower's `REPL_ACK` instead
   of being emitted at the leader's own `append_position`. Re-running the cell today therefore measures the
   **commit-gated** client edge — which is precisely what **L5.2's `session-tcp-commit-rt`** exists to
   measure — and not the quantity the committed curve holds.
   * **The committed bytes are UNTOUCHED**, and that is executable rather than asserted:
     `bench/tests/l5_committed_baselines_untouched.rs` pins a whole-file digest of every baseline and
     re-runs every `drift-gate` invocation the `ci:` recipe names, including this one, plus a
     doctored-candidate arm proving the gate still has teeth.
   * **It remains valid as L5.2's D4 basis.** A D4 basis is a *historical measurement of the prior layer*,
     and the prior layer genuinely had leader-local commit; that is exactly the thing L5.2's candidate must
     be diffed against (with `repl-ack-rt`, per the L5 design's claim-register row 8 — the commit gate puts
     a full replication leg inside the client round trip, so the raw `session-tcp-rt` basis would fail on
     physics the prior layer already priced).
   * **Cell 1 (`repl-ack-rt`) — the COMMIT BOUND does not touch it, but something else in this slice DOES,
     and the honest statement is a RATIO, not "not affected."** Its rig is deliberately not a `LeaderNode`,
     has no client stream and runs no `poll_apply` (`bench/src/probes/repl.rs`), so no commit bound reaches
     it and its geometry is re-runnable unchanged — **but that ground is ORTHOGONAL to the change that
     actually landed inside its measured window.** `FollowerLink::ack_poll` gained the DEBT-22
     `walks_to_boundary` call, and `ReplAckProbe::poll_completions` calls `ack_poll`, so the walk sits
     INSIDE the append→ack completion path this cell measures. **Writing the ratio (rule 1), rather than
     asserting non-affectedness on a ground that does not cover it:** the rig acks ON-ADVANCE, so the walk
     covers ~1 frame per ack; at the Step-4.6-measured ~3 ns/frame that is ~3 ns against this cell's
     committed p99 of 40,927 ns ⇒ **≈7 × 10⁻⁵ (0.007%)**. The conclusion survives — but *"NOT affected"* and
     *"affected by 0.007%"* are different facts and only the second is checkable. Same class and equally
     sub-noise: `FollowerLink` grew 8 bytes (`validated_boundary`), i.e. the DEBT-23 struct-relayout
     residual applied to this cell. **The drift gate is the arbiter on any future re-run** — these are
     disclosed as sub-noise BY INSPECTION, not measured. *(Corrected at the Step-4.5 round-2 review, which
     caught that the original clause was right for the wrong reason.)*
   * **What this does NOT mean:** it is not a re-record obligation. A re-record is a paid, two-stage
     N=7×M=3 event with its own provenance, never a side effect of a code change — and there is nothing to
     re-record, because the *new* geometry gets its own metric id at L5.2 rather than overwriting this one.

## 2. The composition model (3-node leader-based replicated commit)

Critical path of one client command → majority-committed → response:

```
T_client   client↔leader transport, one round trip     floor: **tcp-loopback-rt** (L3.0, D5 = TCP — the committed
           (same-host client↔node edge; L4 adds the       same-host transport floor, p99.9 ≈ 14–16 µs; supersedes the
           cross-node leg)                                udp-loopback-rt proxy. L3.1a MEASURED the real framed client↔node
                                                          edge OVER it (`session-tcp-rt`), gated vs the recomposed prior
                                                          log-apply-rt ⊕ tcp-loopback-rt — the gate is BUILT (compose_prior; §1e))
S_sw       leader software: decode → append → apply →  floor proxy: 2× inproc-ring-rt ROUND TRIPS (≈4 ring crossings —
           respond enqueue                              deliberately generous until L1/L2 measure the real path)
R_repl     replication majority: one cross-node RTT +  floor: **tcp-crossnode-rt (L4.0, MEASURED, D19 gating same-AZ CPG)**
           follower software (≈ S_sw, folded into the   p99.9 ≈ 68–86 µs / p99 ≈ 48–53 µs / min ≈ 35 µs (2× the raw RTT,
           TBM term until L4 measures the whole leg;     since a commit is one ack round trip); the DISCLOSED cross-AZ
           the leader's own fsync runs in parallel       arm **tcp-crossaz-rt** p99.9 ≈ 427–433 µs (physical inter-AZ
           with the send)                                distance; ~11× the same-AZ floor — the D7/L6 correlated-failure cost)
W_wait     ★ ADDED AT L5.0 (Step-4.7 round 2) — the    NO FLOOR EXISTS AND NONE IS SCHEDULED. Inputs are both already
           DUTY-CYCLE TRAVERSAL of the zero-work        measured: C = duty-cycle cost (§1d cadence: **320 ns runc vs
           window the commit gate opens INSIDE every    3592–15236 ns gVisor**, an 11–24× runtime split) and R = the
           client round trip, at BOTH ends. Until       R_repl leg above. Under `--idle spin` the window is crossed
           L5.0 this term was ZERO and the model        one duty cycle at a time: **cycles ≈ R/C ≈ 109–269 (runc,
                                                       C = 320 ns); ≈ 2–24 under gVisor, where each cycle costs 11–24×
                                                       more — the row offers TWO values of C, so the arm must be named
                                                       or a reader checking the ratio gets a different answer half the
                                                       time.** Note the gVisor arm is the one where the CPU consequence
                                                       is LARGEST despite the smaller cycle count, since each cycle is
                                                       far more expensive. i.e.
           was a pure sum of NETWORK floors — which     ~218–538 extra non-blocking `read`s per command at N=1 (vs ~4
           is exactly why it had no row. It is NOT      total at L4). Under `backoff` the leader's own arrival-blind
           the park's latency alone: `IdleStrategy`     park adds granularity of up to its 1 ms cap, IN SERIES with the
           RESETS on reported work, and L5.0 splits     follower's. **DERIVED, NOT MEASURED — no number here is a
           one command's work into TWO reporting        measurement (D3); it is arithmetic over two committed inputs.**
           events either side of the window, so the     ★ THE REASON THIS TERM IS DANGEROUS TO OMIT: on the dedicated
           ladder's 10-spin + 20-`sched_yield`          D10 box SPIN IS THE FASTEST ARM, so baselines get recorded
           prefix is paid ONCE MORE PER COMMAND.        under it; in a container it is the MOST EXPENSIVE one (§1d:
                                                       gVisor's cost is syscall-CONFINED at 0.79–1.05× on pure
                                                       compute, and spin's p99 is 45–726× Backoff's under a quota).
                                                       A gated spin-vs-spin diff is therefore not merely BLIND to the
                                                       product regime — it is ANTI-CORRELATED with it on the axis a
                                                       container meters. **Owed at L5.2: record CPU-per-command
                                                       (cgroup `usage_usec`/wall — the L3.C rig already reads it) on
                                                       the DISCLOSED product-default arm, varying the two ends
                                                       INDEPENDENTLY ({spin,spin} gated + {backoff,backoff},
                                                       {spin,backoff}, {backoff,spin} disclosed), since two parks in
                                                       series with different remedies cannot be attributed by an arm
                                                       that moves both together.** The structural remedy is one
                                                       `poll(2)`/`epoll_wait` over {client fd} ∪ {link fds}, which
                                                       collapses the window into ONE blocking syscall and yields the
                                                       quota — the same remedy DEBT-17's arrival-aware wait names, so
                                                       the two are ONE obligation and one cell answers both.
F_dur      durability barrier before ack — D7 fork:    floor: fdatasync-page-write (Branch A only)
           Branch A = fsync-before-ack (+1 barrier,
           the follower's, in series after the RTT)
           Branch B = replication-as-durability
           (no barrier on the ack path)
```

Back-of-envelope rule: composed floor(percentile) ≈ Σ segment floors(percentile)
— an engineering ceiling, typically conservative for stages shaped like these
(not a theorem: quantiles are not subadditive in general). `RTT_x` = the
R_repl leg's cross-node round trip — **MEASURED at L4.0** (was symbolic; D3 held — we did
not guess): the committed **`tcp-crossnode-rt`** gating floor (same-AZ CPG, N=7 pairs × M=3,
D19) is **min ≈ 35 µs / p99 ≈ 48–53 µs / p99.9 ≈ 68–86 µs** across a 1k–10k rt/s sustained
band (single-in-flight ceiling ~28k rt/s = 1/min-RTT), well UNDER the public "O(100 µs)"
folklore. The DISCLOSED **`tcp-crossaz-rt`** arm is min ≈ 390–400 µs / p99.9 ≈ 427–433 µs
(flat, physical-distance-dominated; ceiling ~2850 rt/s). RTT_x below therefore takes the
same-AZ value for a co-located quorum and the cross-AZ value for a failure-independent one.

## 3. The projection (composed floor + the ×3 envelope ceiling)

Committed terms only; `+ RTT_x` marks the one TBM term.

> **★ THIS TABLE IS A SUM OF HARDWARE FLOORS AND IS NOT THE WHOLE STORY FROM L5.0. ★** Quorum commit adds
> `W_wait` (§2) — the duty-cycle traversal of the zero-work window a peer's ack opens inside the client's
> round trip, at BOTH ends. It is layer OVERHEAD rather than a floor, so it correctly does **not** appear in
> this composed-floor sum — but under the product-default idle strategy it is a real term in the measured
> client tail, and the arm the drift gate consumes (`--idle spin`) is structurally blind to it. **See §4 H5
> before reading these figures as "what to expect" from a product deployment.**

| percentile | composed floor — **Branch B** (replication-durable) | composed floor — **Branch A** (fsync-before-ack) | envelope ceiling (≤3× floor, gated) |
|---|---|---|---|
| p99 | ~11–12 µs + RTT_x | ~1.05–1.07 ms + RTT_x | 3× the composed floor |
| p99.9 | ~13–18 µs + RTT_x | ~1.43–1.60 ms + RTT_x | 3× the composed floor |
| p99.99 | ~25–98 µs + RTT_x | ≥4.3 ms + RTT_x *(n-limited)* | disclosed, not gated |
| p99.999 | ~0.13–4 ms + RTT_x *(socket excursions)* | *n-unsupported* | disclosed, not gated |

**Throughput:** end-to-end sustainable ≥ **½ the governing committed floor** on
the path. Today's committed governors: ring 2M ops/s · UDP 50k rt/s per socket
pair (a per-connection proxy, not a NIC/pps limit) · **fdatasync 100 barriers/s**
(Branch A's per-command governor — see headline H1).

## 4. Standing headlines (surprises pre-registered, not discovered)

- **H5 — ★ THE PRODUCT-DEFAULT WAIT MACHINERY IS A REAL TERM IN THE CLIENT'S ROUND TRIP FROM L5.0, IT IS UNMODELLED IN §3, AND THE ARM THE GATE CONSUMES IS STRUCTURALLY BLIND TO IT. ★** *(Added at L5.0; §5's update protocol says projection drift is raised at the rung it appears, and this is that rung.)* Quorum commit puts a peer's ack inside the client's round trip, which opens a ZERO-WORK window at BOTH ends — and the cost is not only the park's latency: `IdleStrategy` **resets on reported work**, and L5.0 splits one command's work into TWO reporting events either side of that window, so the ladder's 10-spin + 20-`sched_yield` prefix is paid **once more per command**. Under `--idle spin` the window is crossed one duty cycle at a time (`W_wait`, §2): ≈109–269 cycles at the runc coefficient ⇒ **~218–538 extra non-blocking `read`s per command**, against ~4 total at L4. **The trap that makes this a headline rather than a footnote: on the dedicated D10 box SPIN IS THE FASTEST ARM — which is why both replication baselines and L5.2's GATED arm use it — while in a container it is the MOST EXPENSIVE one** (§1d: gVisor's overhead is syscall-CONFINED at 0.79–1.05× on pure compute, and spin's p99 is 45–726× Backoff's under a quota). So the gated arm is not merely blind to the product regime, it is **ANTI-CORRELATED** with it on the axis a container meters. **`W_wait` is layer OVERHEAD, not a hardware floor, so it deliberately does NOT enter §3's composed-floor sum** — §3 stays a sum of floors, and this headline is where a §3 reader is told a product-default term exists outside it. **Owed at L5.2:** the four independent arms (`{spin,spin}` gated + `{backoff,backoff}`/`{spin,backoff}`/`{backoff,spin}` disclosed — two parks in series with different remedies cannot be attributed by an arm that moves both) and CPU-per-command from cgroup `usage_usec`, **and peak `pending` depth on the `{backoff,backoff}` arm** — the in-flight cap (`MAX_IN_FLIGHT` 256) binds at **3 of the 4** pre-registered anchors on a quota'd or sandboxed venue (time-to-cap `256/R` = 256 ms @1k · 85 ms @3k · 43 ms @6k · 26 ms @10k, against a measured 50–89 ms CFS-throttle window and 167–224 ms gVisor spin tails; §1d), so the ABORT/redeliver path is a routine container operating mode rather than an overload-only regime. Worst case is the **heterogeneous fast-leader/slow-follower pair** — the leader's own throttle largely cancels, a follower-side stall does not. Zero extra fleet: it rides the arm this list already owes. *(Added at Step-4.7 round 5. It had lived only in `deploy/l5/L5-LAYER-DESIGN.md` row 9 — a claim-register cell, which is none of the three homes CLAUDE.md names for a forward obligation, and row 8c's sibling obligations from round 2 WERE mirrored here while row 9's were not.)* **DERIVED, NOT MEASURED (D3)** — see §2's `W_wait` row for the inputs and their committed sources.

- **H1 — D7 is a ms-scale-vs-µs-scale latency fork AND a throughput cliff.**
  Branch A pins the ack tail to the EBS barrier — ~1.4–1.6 ms p99.9, **~99% of
  the composed committed floor** (still ≳90% even granting an O(100 µs) RTT_x)
  — and caps un-batched commits at **100/s** ⇒ under Branch A, **group commit
  is mandatory** (b commands/barrier ⇒ ~100·b cmds/s; ack latency still ≥ one
  barrier). The p99.9 fork vs Branch B is **~100× on the composed same-host
  floor**, and **L4.0's probe now DECIDES the true cross-node ratio**: with the
  MEASURED `RTT_x` (same-AZ p99.9 ≈ 68–86 µs, cross-AZ ≈ 427–433 µs), Branch B's
  composed ack p99.9 is ≈ 90–110 µs (co-located quorum) or ≈ 440–470 µs (cross-AZ),
  so the Branch-A-vs-B fork is **≈ 14–16× same-AZ / ≈ 4× cross-AZ** (Branch A's
  ~1.5 ms fsync barrier vs Branch B's tens-of-µs + RTT_x). Branch B keeps the ack path at tens of µs + RTT_x but makes
  durability = replication (a real safety decision for D7, informed by the D10
  escalation paths: c7gd instance-store / c7g.metal).
- **H2 — p99.999 through kernel sockets is millisecond-scale.** The committed
  loopback floor already shows a 4.03 ms excursion at p99.999 (10k rt/s), and
  kernel-bypass is banned (D11). **No layer may promise a sub-ms p99.999**;
  consistent with SPEC §11 (never "fastest in the world").
- **H3 — cross-node RTT: RESOLVED at L4.0 (was "the largest unmeasured term").**
  The two-box RTT floor probe — the hard prerequisite for gating L4 — is
  **MEASURED and committed**: `tcp-crossnode-rt` (gating, same-AZ CPG) p99.9 ≈
  68–86 µs and `tcp-crossaz-rt` (disclosed) p99.9 ≈ 427–433 µs, each a two-stage
  N=7-pairs × M=3 median-of-medians on a physically IMDS-authenticated venue
  (D18 TCP + D19 box→pair). Every Branch B cell is still dominated by `RTT_x`,
  but `RTT_x` is now a number, not a hole. The L4.1 replication LAYER is diffed
  D4 vs `tcp-crossnode-rt` (the real drift verdict for the replication leg).
- **H4 — the durability extreme tail is unknown.** p99.99+ at n=5,000 is the
  max sample; longer-n recording required before Branch A p99.99 claims.

## 5. Update protocol (per rung)

At each ladder rung: re-emit this table with a **measured cumulative** column
beside the projection (the layer's D12 cumulative diff vs the composed floor),
fill TBM cells the moment their probe commits, and keep every superseded
revision in git history. Projection drift (measured cumulative approaching the
×3 ceiling) is raised at the rung it appears, not at release.
