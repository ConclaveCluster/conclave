# Conclave — Specification

> Status: **FROZEN v1.5** · D1–D11 · 2026-07-10 (v1.5: D10 reproducibility bar refined — for a noisy storage floor the bar is the committed median-of-medians VALUE reproducing within D4's 2× across sessions, not the raw across-box spread; S0.3 fdatasync-EBS) · operator sign-off recorded
> Mantra: **get out the way.** The hardware's capability is the target; software's only job is to stay out of its way.

---

## 1. Objective

Conclave is a **deterministic, replicated, low-latency state-machine runtime in Rust** — the Aeron-Cluster problem domain (clients submit commands to a replicated cluster; every replica applies the same totally-ordered log and produces identical state) — **rebuilt ground-up under continuous measurement.**

**Spine invariants** (the two things that must never break):

- **Performance — "get out the way."** No layer may add latency/throughput overhead beyond its justified **drift budget** from the measured hardware floor. Overhead is a *defect*, not a tradeoff.
- **Correctness — determinism.** Identical, totally-ordered inputs produce byte-identical state on every replica, forever re-auditable. No side channels — if it affects state, it is a log entry.

**The discipline that enforces the performance spine:** *measure the floor, then defend it.* Every layer is benchmarked against the previous layer's baseline and gated on drift.

## 2. Architecture (the method, not the product)

- **Measure-first ladder.** Nothing is built without (a) the hardware floor it stands on being measured, and (b) a drift budget it must stay within. The product grows one measured layer at a time.
- **Mechanical sympathy, re-earned by measurement.** The split-path idea from the legacy system — a zero-allocation synchronous hot path (polling, single-writer SPSC rings) + an async management path — is carried forward as a **hypothesis validated per layer by the drift gate**, never as an assumption. A layer keeps a design only if the numbers justify it.
- **The drift gate.** Each layer's benchmark is a **tail-vs-offered-rate curve** (open-loop, coordinated-omission-corrected). A run is diffed against the prior layer's baseline; drift beyond budget is an automatic finding — *"this layer failed to get out of the way."*
- **Standards over reinvention (D9).** Where a proven, hardened standard (algorithm, format, library, methodology) meets a requirement, use it. Hand-roll ONLY when the drift gate *measures* the standard standing in the hardware's way — recorded per-case in §8. The gate arbitrates, so "don't reinvent the wheel" and "get out the way" never conflict: the number decides.

## 3. Commands (the gate ladder)

Three tiers (recipes pinned at Foundation):
- **frequent** — build + unit/fast tests. Seconds. Dev crutch, **not** a commit gate.
- **between-rounds** — fmt + `clippy -D warnings` + full test.
- **end-of-slice** (pre-commit only) — between-rounds + the **drift gate** (benchmark the slice, diff the baseline, assert within budget). **Green from every tier is required to commit.**

Task runner: `just` (legacy convention). Exact recipes are a Foundation task.

## 4. Project structure

Grows demand-gated. Foundation establishes only: a Rust workspace, a `bench/` harness crate (the ruler), and `docs/` (SPEC/PLAN/decisions). No crate exists before a slice needs it. `conclave.legacy/` is read-only reference.

## 5. Code style — hard invariants

- Standard Rust (`rustfmt`, `clippy -D warnings`), zero warnings — always.
- **Overhead forbidden-patterns (get-out-the-way).** On a measured hot path: no unjustified heap allocation; no syscall a batch/reuse avoids; no extra thread-hop or task boundary; no lock/CAS where single-writer ownership suffices; no copy a borrow avoids; no wall-clock/RNG on the apply path (determinism). Each is an automatic finding unless a §8 decision justifies it.
- **"Done" = works AND within drift budget.** Overhead is a defect, not a NOTE.

## 6. Testing strategy

- Every slice is built through the **adversarial inner loop** (test-writer → implementer → parallel reviewers → wiring audit), zero-tolerance exit.
- **The drift gate is a co-equal oracle** with the behavioral test: the Step-2 author writes BOTH the hard-to-fake correctness test AND the slice's drift-budget assertion; the implementer may weaken neither.
- **Benchmark contract (D3):** open-loop, CO-corrected, **tail percentiles only** — p99 / p99.9 / p99.99 / p99.999 (+ min/max/n). Never p50/mean as a headline. Every recorded number names its harness, environment, and run artifact — no fabricated figures.
- The Step-4.5 **Performance-architect** reviewer enforces the overhead forbidden-patterns even when a number happens to pass on a quiet box.

## 7. Boundaries

- Trust boundaries: the **client↔node** edge and the **inter-node** channel.
- Auth / encryption model: **OPEN** — raised as a §8 decision when the first transport slice arrives.
- **Determinism-as-security:** nondeterminism on the apply path is both a correctness and an integrity defect.

## 8. Decision log (the ADR record — never re-litigated)

| # | Decision | Resolution — dated · rationale · rejected alternatives | Status |
|---|---|---|---|
| **D1** | **Language** | **Rust — RESOLVED 2026-07-08.** Mechanical sympathy without a GC (the legacy lesson: GC-pause tail is the enemy of the whole endeavor); deterministic destruction; memory safety. Rejected: Go/Java (GC tail — the reason to leave the JVM model), C/C++ (no memory safety), Zig (ecosystem too thin for this). | RESOLVED |
| **D2** | **Measurement yardstick** | **Target-emergent drift budget — RESOLVED 2026-07-08.** The measured hardware floor + a per-layer drift budget is the ruler; no fixed external SLA. Rejected: a fixed µs/throughput SLA — it invites building to a fantasy floor, the exact failure the legacy system died of. | RESOLVED |
| **D3** | **Benchmark methodology** | **Open-loop, CO-corrected, tail-only — RESOLVED 2026-07-08.** Fixed-rate generator, coordinated-omission correction, p99/p99.9/p99.99/p99.999. Rejected: closed-loop / no-CO — it under-reports the tail (the legacy harness's core dishonesty). | RESOLVED |
| **D4** | **Drift-gate threshold (initial default)** | **p99.9 up >2× OR max sustainable throughput down >20% vs the prior layer's baseline = automatic finding — RESOLVED-as-default 2026-07-08, revisable pre-release.** Rejected: single-point (non-curve) comparison — hides queueing. | RESOLVED |
| **D5** | **Same-host transport** | **OPEN.** The floor probes measure in-process ring / IPC / UDP-loopback / fsync; which the product uses is decided BY those measurements, not before. | OPEN — first transport slice |
| **D6** | **Command / state-machine API shape** | **OPEN.** | OPEN — first single-node-log slice |
| **D7** | **Durability / fsync policy** | **OPEN.** | OPEN — durability slice |
| **D8** | **Consensus protocol** | **OPEN.** Raft is the presumptive algorithm; per **D9** a proven Raft *library* (`raft-rs`, `openraft`) is evaluated FIRST — hand-roll only if the drift gate measures it standing in the way. (Reverses the legacy hand-roll-Raft stance that produced holes like PR-7.) | OPEN — consensus slice |
| **D9** | **Standards over reinvention** | **Prefer a proven standard / library — RESOLVED 2026-07-08.** Where a hardened standard (algorithm, format, library, methodology) meets a requirement, use it; reinvent ONLY when the drift gate measures it exceeding budget, recorded per-case as its own §8 row with the numbers. Rationale: hardened wheels are usually more correct (esp. consensus, crypto), and reinventing burned enormous effort in the legacy (hand-rolled Raft → the PR-7 divergence hole). The drift gate arbitrates, so this never conflicts with the get-out-the-way spine. Rejected: hand-roll-first (the legacy stance). | RESOLVED |
| **D11** | **Cloud/container-native runtime** | **RESOLVED 2026-07-09 (v1.4).** Conclave's *product runtime* must run **unprivileged in a standard managed cloud container** (EKS / Cloud Run / GKE Autopilot / Fargate; default seccomp; gVisor / Firecracker microVMs) with no special host features. This is a first-class constraint on the OPEN decisions: it **rules out io_uring** and other syscalls the default container seccomp profile blocks or gVisor does not implement (→ **D7** durability uses the portable `write`+`fdatasync`, not io_uring); **kernel-bypass** (DPDK / SPDK / AF_XDP / userspace NVMe); **UDP multicast / broadcast** for discovery/membership/transport (AWS VPC has no native multicast → **D5** / **D8** are unicast-only); and any **bare-metal-only dependency** (mandatory hugepages, `SCHED_FIFO`/`SCHED_RR`, `CAP_SYS_*`, host network/PID namespace, or CPU pinning as a *correctness* requirement). *The D10 measurement rig MAY still `taskset`-pin — that tunes the ruler on a dedicated ephemeral box; it is not a product-runtime requirement.* The drift gate still arbitrates any within-constraint hand-roll (**D9**). Motivated by the operator directive: use the fastest available tech that is ALSO cloud-portable. Rejected: io_uring / kernel-bypass / multicast performance paths that do not survive a managed container. | RESOLVED |
| **D10** | **Authoritative measurement environment** | **RESOLVED 2026-07-09.** The dev laptop is NOT valid for authoritative *tail* measurement — OS preemption makes p99.9 non-reproducible beyond D4's 2× budget (measured: 3–8× run-to-run at n=10⁴ and n=10⁶). It remains the dev machine, valid for the reproducible **throughput** metric and rough local iteration. Authoritative baselines and per-layer drift runs are taken on an **ephemeral, single-tenant, pinned ARM Graviton** instance (measured: a `c7g.xlarge` with the benchmark pinned to isolated cores via `taskset` and warmed ⇒ p99.9 within D4's 2× at offered rates ≥500 kHz, 10/10 self-diffs), spun on-demand from a **frozen config** (fixed instance type + AMI + tuning), measured, and **destroyed after every run** (economy); the config is recorded in artifact provenance (D3) so an environment change is detectable. Harness consequences (measured): a **full-size warmup sweep** per box (each cold ephemeral boot fully settles before recording), the gated **offered-rate grid begins ≥500 kHz** (below that idle-spin warmup + residual preemption dominate) with a 2 MHz point added for throughput-gate resolution, and the committed baseline is a **two-stage per-rate median (AMENDED 2026-07-09, spec v1.3): N=7 independent ephemeral boxes each run M=3 recorded measurements reduced to a per-box median, then the N per-box medians are reduced to the committed per-rate median-of-medians** — median matches D4's "2× the *typical* floor" intent (a single lucky-low draw eats the D4 margin; worst-of-N over-desensitizes). Both a **within-box** p99.9 spread (per box, across its M runs) and the **across-box** p99.9 spread (of the per-box medians) are recorded, so the flake margin stays visible. Why two-stage: the pre-v1.3 method (one run per box) recorded only the **combined** spread of single-run boxes — measured **2–4× total at S0.1** — and could **not separate** between-box (placement-lottery) from within-box (run-to-run) variance; the two-stage method records both separately, and because a box's ~1–2 min provisioning dwarfs its ~seconds run, the M extra runs per box are **nearly-free** within-box denoising that sharpens each box's estimate before the across-box median. **N=7 and M=3 are a cost-aware STARTING POINT, not a measured optimum** (measure-first, D3/no-fabricated-numbers): the first two-stage recording yields the separated within-/between-box spreads, from which N and M are re-tuned — a future dated amendment if the data warrants. **(MEASURED 2026-07-09, S0.2's first two-stage recordings — DEBT-1 resolved):** the recorded spreads in the committed baselines retain N=7/M=3, on committed-traceable evidence only. **N:** the across-box spread of the per-box medians ranged 1.3× (UDP 50k) → 3.4× (ring 500k) → **15× (UDP 100k, dropped — see below)** — between-box variance is real, rate-dependent, and can far exceed D4's 2×, and it is re-rolled every ephemeral session (the boxes are destroyed, so it cannot be averaged across sessions), so N must *sample* it. **M:** retained as nearly-free within-box denoising — box-0's within-box spread (the one σ_within series persisted per baseline) reached 2.06× at ring-2M, showing a single run can sit at D4's budget, so M=3's median rejection earns its ~zero cost; a fuller σ_within decomposition across all N boxes awaits richer provenance. No re-tune is warranted on the evidence in hand. Separately the UDP grid's **100k-rt/s point was dropped**: its per-box medians spanned **15× (12.9–193.7 µs, in the pre-drop baseline committed at `10c168b`)**, failing this env's reproducibility bar (it would gate on placement noise, not real drift), so the reproducible UDP sustained band is ≤50k. The between-box axis is the one every fresh ephemeral drift run re-rolls, so N samples it and is the cost driver (~1–2 min/box). Candidate per-layer drift runs use the **same** two-stage N×M reduction, so baseline and candidate are methodologically matched. `c7g.metal` is the escalation path if a future layer's tail proves non-reproducible on the virtualized instance — **not needed as of L0** (D9/measure-first). Rejected: dev-laptop tail measurement (the non-reproducible finding that motivated this); a persistent always-on instance (economy); metal-by-default (unnecessary cost/boot-time as of L0); **N-boxes×1-run** (the pre-v1.3 method — conflates between- and within-box variance in one combined spread and applies no within-box denoising); **1-box×M-runs** (denoises one box precisely but is blind to the dominant between-box lottery every ephemeral drift run re-samples, and D10 destroys the box so it cannot be held fixed across sessions). **(MEASURED 2026-07-10, S0.3's fdatasync-EBS durability floor — the reproducibility bar REFINED, spec v1.5):** the reproducibility bar is the committed **median-of-medians VALUE reproducing within D4's 2× across independent sessions** (the quantity the drift gate actually compares), NOT the raw across-box per-box-median spread. On a **noisy STORAGE floor** the two diverge sharply, which the prior (in-process ring / UDP-loopback) floors were not noisy enough to expose: fdatasync on the frozen `c7g.xlarge` **EBS** root volume (`/var/tmp`, xfs on nvme — NOT `/tmp`, which is tmpfs on AL2023 where fdatasync is a `noop_fsync` no-op) has across-box p99.9 spreads of **2–4× (EBS placement/co-tenancy variance)** that exceed D4's 2× EVEN for sustained points, yet its committed median-of-medians REPRODUCES (25 ops/s: 1.51→1.42 ms = 1.06×; 100 ops/s: 1.14→1.58 ms = 1.39×, across two independent 7-box×3-run recordings — the session-1 pre-drop recording, run `median-src-1-r1`, is preserved for D3 re-verification at `bench/baselines/fdatasync-page-write.s0.3-session1-predrop.json`; the committed `[25,100]` baseline is session-2) — exactly what the two-stage median is designed to deliver (it rejects the outlier boxes). The raw within-/across-box spreads stay disclosed in provenance so the flake margin remains visible. A point is dropped ONLY when its spread is so extreme the MEDIAN itself is unstable (UDP-100k at 15×, DEBT-1); by contrast, applying a naïve "raw spread <2×" bar to a noisy storage floor would absurdly drop every point (25/100 ops/s both exceed 2× spread in one of the two sessions). **fdatasync's 500 ops/s was dropped CONSERVATIVELY (DEBT-2):** widest across-box spread **4.06× (966 µs–3.93 ms)**, within-box 3.4×, and no second-session value to confirm its median reproduces — so it is not committed, leaving the reproducible band **[25, 100]**. Escalation paths if a future layer's committed MEDIAN proves non-reproducible: `c7gd` instance-store NVMe (far lower variance, but not durable across instance termination → a D7 durability-policy question, not just a config swap) or `c7g.metal` (removes virtualization/co-tenancy noise, though EBS is network-attached so its variance likely persists). | RESOLVED |

## 9. Domain model (the destination, resolved incrementally)

The eventual core: a replicated log in total order; each node runs a single-threaded apply loop over the log producing identical state; all inputs (commands, timers, session lifecycle) are log entries. This is the **destination** — only the current slice's slice of it is built and specced at a time. Early slices (single-node log, no consensus) are honest way-stations, not the model yet.

## 10. Scope — current thin vertical slice

**Slice 0 — the ruler + the speed of light.** The drift-gated benchmark harness, proven against a trivial in-process echo, plus the hardware-floor probes.

Acceptance criteria:
- **AC1** — an open-loop, CO-corrected, tail-only benchmark harness emitting `{p99, p99.9, p99.99, p99.999, min, max, n}` + a machine-readable line + a `RUN VALID`/`RUN INVALID` validity gate.
- **AC2** — floor probe: **in-process SPSC ring** round-trip (latency tail + max throughput).
- **AC3** — floor probe: **UDP loopback** round-trip (latency tail + max pps).
- **AC4** — floor probe: **durable page-cache write** latency — one page-sized `write()` + **`fdatasync`** (`File::sync_data`; the fastest cloud/container-portable durability barrier for a fixed-size record — per **D11** io_uring is ruled out, per **D9** the std syscall is the standard with no new dependency). Metric `fdatasync-page-write`.
- **AC5** — floor probe: **same-host IPC / shared-memory** round-trip.
- **AC6** — the floors recorded as the committed **baseline artifact** the drift gate diffs against, each naming harness + environment + run.
- **AC7** — negative/validity test: a run that loses a sample or can't sustain the offered rate emits `RUN INVALID` and is unusable as a baseline.

## 11. Permanent non-goals (definitional — true NEVER)

- **Being "the fastest in the world" / sub-µs.** Conclave's lane is *within a small measured factor of the hardware floor, in pure GC-free Rust* — not beating a tuned C media driver.
- **Feature-completeness / an Aeron feature clone.**
- **Any layer built ahead of its measured floor + drift budget.** This is the definitional non-goal — it is what killed the legacy system.
- **Speculative generality** — "might need it later" is banned.

## 12. Milestone roadmap (ORDER, demand-gated — not commitment)

`L0` hardware floors (Slice 0) → `L1` framing/encode through one ring → `L2` single-node log append+apply+respond → `L3` client↔node over the chosen same-host transport → `L4` log replication to one follower (no election) → `L5` majority-commit consensus → `L6` durability/fsync policy.

Each rung: measured, drift-gated, and built **only when the prior rung is green.** Numbering is order, not commitment.

## 13. Cross-cutting / operational

- Institutional memory: §8 (the *why*), the `DEBT-N` ledger (deferrals), file-based memory (preferences/lessons).
- Every recorded latency figure names harness + environment + artifact (no fabricated numbers — D3 corollary).
- `conclave.legacy/` is reference-only: its lessons are extracted, its code is not carried.
