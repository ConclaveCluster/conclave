# ENVELOPE — the cumulative tail budget & back-of-envelope projection (D12)

> **What this is.** The standing end-to-end projection the ladder is budgeted
> against (SPEC §8 **D12**): the composed hardware floor per tail percentile,
> the **≤3× / ≥½ cumulative envelope** on top of it, and the headline facts the
> floors already prove. **Updated at every rung** (projected vs measured).
> Every figure below traces to a committed baseline in this directory (D3 — no
> fabricated numbers); cells that cannot yet be honest say so (**TBM** = to be
> measured; **n-limited** = the sample count cannot support the percentile).
>
> Revision: v4 (L3.0 client↔node TCP-loopback transport floor, D5 = TCP; 2026-07-11).
> Source baselines: `inproc-ring-rt.json` · `udp-loopback-rt.json` ·
> `fdatasync-page-write.json` · `shm-ipc-rt.json` · **`framed-ring-rt.json` (L1)** ·
> **`log-apply-rt.json` (L2)** · **`tcp-loopback-rt.json` (L3.0 — TCP, D5)**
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

## 1d. The L3.C containerized characterization — RESERVED (SPEC §8 D16)

**STUB — not yet measured.** L3.0 records TCP's floor on a dedicated pinned box; the D14 low-ops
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

## 2. The composition model (3-node leader-based replicated commit)

Critical path of one client command → majority-committed → response:

```
T_client   client↔leader transport, one round trip     floor: **tcp-loopback-rt** (L3.0, D5 = TCP — the committed
           (same-host client↔node edge; L4 adds the       same-host transport floor, p99.9 ≈ 14–16 µs; supersedes the
           cross-node leg)                                udp-loopback-rt proxy. L3.1 measures the real framed client↔node
                                                          edge OVER it — the recomposed prior log-apply-rt ⊕ tcp-loopback-rt)
S_sw       leader software: decode → append → apply →  floor proxy: 2× inproc-ring-rt ROUND TRIPS (≈4 ring crossings —
           respond enqueue                              deliberately generous until L1/L2 measure the real path)
R_repl     replication majority: one cross-node RTT +  floor: **TBM-L4** — no committed cross-node floor exists;
           follower software (≈ S_sw, folded into the   a TWO-BOX RTT floor probe is REQUIRED before L4 can be gated
           TBM term until L4 measures the whole leg;
           the leader's own fsync runs in parallel
           with the send)
F_dur      durability barrier before ack — D7 fork:    floor: fdatasync-page-write (Branch A only)
           Branch A = fsync-before-ack (+1 barrier,
           the follower's, in series after the RTT)
           Branch B = replication-as-durability
           (no barrier on the ack path)
```

Back-of-envelope rule: composed floor(percentile) ≈ Σ segment floors(percentile)
— an engineering ceiling, typically conservative for stages shaped like these
(not a theorem: quantiles are not subadditive in general). `RTT_x` = the
R_repl leg's TBM term (the cross-node round trip, follower software folded in
until L4 measures the whole leg), **deliberately left symbolic** until L4's
two-box probe commits it (D3: we do not guess). *Context only, not citable by any gate: public same-AZ VPC round
trips are typically O(100 µs); the committed value may differ.*

## 3. The projection (composed floor + the ×3 envelope ceiling)

Committed terms only; `+ RTT_x` marks the one TBM term.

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

- **H1 — D7 is a ms-scale-vs-µs-scale latency fork AND a throughput cliff.**
  Branch A pins the ack tail to the EBS barrier — ~1.4–1.6 ms p99.9, **~99% of
  the composed committed floor** (still ≳90% even granting an O(100 µs) RTT_x)
  — and caps un-batched commits at **100/s** ⇒ under Branch A, **group commit
  is mandatory** (b commands/barrier ⇒ ~100·b cmds/s; ack latency still ≥ one
  barrier). The p99.9 fork vs Branch B is **~100× on the composed same-host
  floor, ~13× granting an O(100 µs) RTT_x — L4's probe decides the true
  ratio.** Branch B keeps the ack path at tens of µs + RTT_x but makes
  durability = replication (a real safety decision for D7, informed by the D10
  escalation paths: c7gd instance-store / c7g.metal).
- **H2 — p99.999 through kernel sockets is millisecond-scale.** The committed
  loopback floor already shows a 4.03 ms excursion at p99.999 (10k rt/s), and
  kernel-bypass is banned (D11). **No layer may promise a sub-ms p99.999**;
  consistent with SPEC §11 (never "fastest in the world").
- **H3 — cross-node RTT is the largest unmeasured term.** Every Branch B cell
  is dominated by `RTT_x`. The **two-box RTT floor probe is a hard prerequisite
  for gating L4** — same-host floors cannot gate a cross-host layer.
- **H4 — the durability extreme tail is unknown.** p99.99+ at n=5,000 is the
  max sample; longer-n recording required before Branch A p99.99 claims.

## 5. Update protocol (per rung)

At each ladder rung: re-emit this table with a **measured cumulative** column
beside the projection (the layer's D12 cumulative diff vs the composed floor),
fill TBM cells the moment their probe commits, and keep every superseded
revision in git history. Projection drift (measured cumulative approaching the
×3 ceiling) is raised at the rung it appears, not at release.
