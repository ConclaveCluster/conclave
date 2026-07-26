# Conclave

**A deterministic, replicated, low-latency state-machine runtime in Rust — rebuilt ground-up under
continuous measurement.**

Clients submit commands to a replicated cluster; every replica applies the same totally-ordered log
and produces byte-identical state. That is the Aeron-Cluster problem domain. Conclave rebuilds it
one *measured* layer at a time, where each layer must prove it stayed out of the hardware's way
before the next one is allowed to exist.

> **Mantra: get out the way.** The hardware's capability is the target; software's only job is to
> stay out of its way.

> [!WARNING]
> **Status: mid-build, research-grade. Not production software, not a released library.**
> There is no consensus, no durability barrier, no snapshots, and no multi-follower replication yet
> — those are later rungs of the ladder. Both crates are `publish = false`.

---

## Read this first

The repo — not any summary of it — is the source of truth. Documents are ranked; **if any two
disagree, `SPEC.md` wins.**

| # | Document | Role |
|---|---|---|
| 0 | **[`CLAUDE.md`](CLAUDE.md)** | The constitution and cold-start entry point. Read it before anything else. |
| 1 | **[`SPEC.md`](SPEC.md)** | The authoritative, frozen, versioned contract. **§8 is the ADR log** (dated decision rows with rationale *and* rejected alternatives). The current version and decision count live **only** in its status header — never trust a copy elsewhere, including this file. |
| 2 | **[`PLAN.md`](PLAN.md)** | Task breakdown for the current milestone. Carries the **▶ Status & Next** resume pointer at the top and the **`DEBT-N` ledger** at the bottom. This is the live status. |
| 3 | **[`adversarial-development-workflow.md`](adversarial-development-workflow.md)** | The per-slice inner loop every change goes through. |
| 4 | **[`build-methodology.md`](build-methodology.md)** | The outer-loop genesis and governance methodology. |

Subordinate reference (informs, never overrides): **[`AERON_REFERENCE.md`](AERON_REFERENCE.md)** — a
cited study of Aeron, the reference implementation of this problem domain, mapped onto Conclave's
open decisions and rungs. It is the strongest prior available, never an authority: a borrowed
pattern is a hypothesis the drift gate must re-earn.

**This README is a front door, not an authority.** It carries only stable facts; anything that
moves (spec version, current rung, open debt) is linked, not copied.

---

## The two spine invariants

1. **Performance — "get out the way."** No layer may add latency or throughput overhead beyond its
   justified **drift budget** from the measured hardware floor. **Overhead is a defect, not a
   tradeoff.**
2. **Correctness — determinism.** Identical, totally-ordered inputs produce byte-identical state on
   every replica, forever re-auditable. **No side channels — if it affects state, it is a log
   entry.** No wall-clock or RNG on the apply path.

Two further first-class objectives constrain every open decision: **cloud/container-native** (the
runtime must run unprivileged in a standard managed container — which rules out io_uring, kernel
bypass, and UDP multicast) and **operational simplicity** (materially less ops burden than
Aeron-Cluster: safe zero-config defaults, self-managing snapshots and log files).

## How the repo is built: the measure-first ladder

Nothing is built without (a) the hardware floor beneath it being **measured** and (b) a **drift
budget** it must stay within. The product grows one rung at a time, and no crate exists before a
slice needs it.

The consequence is that **the benchmark is a co-equal test oracle, not a report.** A slice ships two
oracles written *before* the implementation: a hard-to-fake behavioural test *and* a drift-budget
assertion. A functionally-correct slice that regresses the tail is not green.

- Every layer's benchmark is a **tail-vs-offered-rate curve** — open-loop, coordinated-omission
  corrected, **tail percentiles only** (p99 / p99.9 / p99.99 / p99.999). Never p50 or mean as a
  headline.
- A run is diffed against the **prior layer's** baseline. Drift past budget — p99.9 up **>2×** or
  max sustainable throughput down **>20%** — is an automatic finding.
- Because per-layer budgets are compounding-blind (six layers each inside a 2× tripwire compound to
  ~34–64×), every run is **also** diffed cumulatively against the composed hardware floor within an
  envelope of **≤3× tail / ≥½ throughput**. The standing projection lives at
  [`bench/baselines/ENVELOPE.md`](bench/baselines/ENVELOPE.md).
- **Every recorded number names its harness, environment, and run artifact.** No fabricated figures.

The rung order (`SPEC.md` §12 — order, not commitment; each rung is built only when the prior one is
green):

```
L0 hardware floors → L1 framing through one ring → L2 single-node log append+apply+respond
   → L3 client↔node over TCP → L4 log replication to one follower → L5 majority-commit consensus
   → L6 durability/fsync policy → (demand-gated: snapshots/recovery, auth depth, container sizing)
```

## Where it is now

**Snapshot as of `1141c9b`. [`PLAN.md` ▶ Status & Next](PLAN.md) is the authoritative pointer** — if
this section and that block disagree, that block is right.

| Rung | State |
|---|---|
| L0 / S0 | **Done** — four measured hardware floors (in-process ring, UDP loopback, `fdatasync` on EBS, shared-memory IPC) |
| L1 | **Done** — commit-latch framing ring; first real cross-layer drift verdict |
| L2 | **Done** — single-node log + apply + respond; `conclave-core` created by demand; first cumulative-envelope gating verdict |
| L3.0–L3.1b | **Done** — TCP transport floor, thin-client command layer, fail-closed auth seam, cached-clock liveness |
| L3.C | **Done** — containerized characterization (EKS, gVisor vs runc, under CFS quotas) |
| L4.0 | **Done** — the two-box cross-node RTT floor; the first real cross-node measurement |
| L4.1a | **Done** — the replication core: leader streams its own log bytes to one follower, which applies to byte-identical state |
| L4.1b | **In progress** — the pipelined throughput rig (offline, built) plus a paid two-cell measurement campaign (pending) |
| L5+ | Not started — consensus, durability policy, snapshots |

## Measured floors

Recorded per **D10**: on ephemeral, single-tenant, pinned ARM Graviton `c7g.xlarge` instances,
reduced by a two-stage **N=7 boxes × M=3 runs** median-of-medians, and destroyed after each run. The
dev laptop is *not* a valid venue for tail measurement (measured: 3–8× run-to-run at p99.9). Full
tables, provenance, and per-layer verdicts: [`bench/baselines/ENVELOPE.md`](bench/baselines/ENVELOPE.md);
raw artifacts: [`bench/baselines/*.json`](bench/baselines).

| Floor | What it measures | p99.9 across its sustained band | Max sustainable |
|---|---|---|---|
| `inproc-ring-rt` | in-process SPSC ring round-trip | 0.91 µs → 2.29 µs (500k → 2M) | 2M ops/s |
| `shm-ipc-rt` | cross-process shared-memory round-trip | 0.30 µs → 1.94 µs (2k → 2M) | 2M rt/s |
| `udp-loopback-rt` | UDP loopback round-trip | 11.2 µs → 13.4 µs (10k → 50k) | 50k rt/s |
| `tcp-loopback-rt` | TCP loopback round-trip (the client↔node floor) | 14.3 µs → 16.2 µs (10k → 50k) | 50k rt/s |
| `tcp-crossnode-rt` | cross-node TCP round-trip, same-AZ cluster placement group | 68–86 µs across 1k–10k (flat); min RTT ~35 µs | ≈28k rt/s (= 1/min-RTT) |
| `tcp-crossaz-rt` | cross-node TCP round-trip, cross-AZ (disclosed, not gating) | 427–433 µs across 500–1k | ≈2.85k rt/s |
| `fdatasync-page-write` | durable page write, `fdatasync` on EBS | 1.42 ms → 1.58 ms (25 → 100) | 100 barriers/s |

And the product layers measured against them:

| Layer | Gated against | Verdict |
|---|---|---|
| `framed-ring-rt` (L1) | the ring floor | **PASS** — p99.9 0.92×–1.23×, throughput 100% |
| `log-apply-rt` (L2) | the framed layer + the composed ring floor | **PASS** — p99.9 0.81×–1.15×; cumulative p99 ≤1.38× |
| `session-tcp-rt` (L3.1a) | a *recomposed* prior (transport floor ⊕ software floor) | **PASS** — p99.9 0.70×–0.73×; cumulative p99 ≤0.76× |
| `repl-ack-rt`, `session-tcp-repl-rt` (L4.1b) | the cross-node floor / the session layer | **not yet recorded** — the campaign is the current task |

Two standing headlines worth knowing before reading any number here: **extreme tails through kernel
sockets are millisecond-scale** (there is no sub-ms p99.999 promise), and **the durability fork is
millisecond-scale vs microsecond-scale** — `fdatasync`-before-ack is ~1.5 ms and caps at ~100
barriers/s, which is why replication-as-durability is the presumptive default and group commit is
structural under the other branch.

---

## Quick start

**Prerequisites:** [`just`](https://github.com/casey/just) and a Rust toolchain — the pinned
`1.96.1` is installed automatically by [`rust-toolchain.toml`](rust-toolchain.toml) (edition 2024).
Nothing else; there is no Docker or cloud requirement for the normal loop.

```sh
git clone <this repo> && cd conclave
just --list      # the recipes ARE the gate ladder
just test        # fmt + clippy + the full suite — the between-rounds gate
```

### The gate ladder — "green" is defined ONLY by these recipes

| Recipe | Tier | What it does | Role |
|---|---|---|---|
| `just check` | frequent | `cargo fmt --check` + `clippy --all-targets -D warnings` | dev crutch, seconds — **not** a commit gate |
| `just test` | between-rounds | `check` + `cargo test --all` | the integration gate, run between review rounds |
| `just guardrails` | any time | the measurement-integrity mechanisms (a fast subset of `just test`) | the one-command *"find my bullshit"* |
| `just ci` | end-of-slice | `test` + **the drift gate on every committed baseline** | **pre-commit only** — the commit gate |

**Green from every tier is required to commit.** Zero clippy warnings, always. Zero flaky tests —
flakes are blockers, root-caused by construction, never suppressed.

### Run a measurement locally

The floor probes run anywhere. Their *numbers* only mean something on the D10 rig, but the mechanism
is identical, which makes this the fastest way to see what the project actually does:

```sh
cargo build --release -p conclave-bench --bin floor --bin drift-gate

# probes: ring | framed | log | tcp | session | repl | udp | fdatasync | shm | cadence
./target/release/floor --probe ring --rates 100000 --n 200000 \
    --out /tmp/ring-local.json --env-note "laptop, NOT D10-authoritative" --run local-smoke
```

```
RUN VALID metric=inproc-ring-rt offered_ops_per_sec=100000 n=200000 min=83 p99=1000 p99_9=32639 …
SUMMARY metric=inproc-ring-rt valid=true points=1 max_throughput_ops_per_sec=100000
```

That laptop p99.9 (**32.6 µs** at 100k ops/s) sits an order of magnitude above the committed floor
for the same probe (**911 ns**, at 500k) — but note that those are *different offered rates*, so the
ratio between them is not a measurement of anything. It is an illustration of why D10 exists: a
laptop tail is not reproducible within the drift budget, so it cannot gate anything, and the
committed grid starts at 500k for reasons of its own. Run it twice and watch the tail move.

(The machine-readable `RUN VALID` / `SUMMARY` lines above are the parsed contract; the
human-readable curve the probe also prints is display only.)

Then diff an artifact through the real gate:

```sh
# a peer floor — nothing above it to diff against yet
./target/release/drift-gate --candidate bench/baselines/inproc-ring-rt.json
#> PASS NoBaseline: no baseline recorded — nothing to diff

# a product layer — D4 vs the prior layer AND D12 vs the composed floor, both gating
./target/release/drift-gate \
    --prior-layer bench/baselines/framed-ring-rt.json \
    --composed-floor bench/baselines/inproc-ring-rt.json \
    --candidate bench/baselines/log-apply-rt.json
#> PASS WithinBudget: candidate within the D4 cross-layer drift budget of the prior layer
#> PASS D12WithinEnvelope: candidate within the D12 cumulative envelope of the composed floor
```

### Recording an authoritative baseline

> [!CAUTION]
> These recipes **spin real EC2 instances and cost real money.** They are the only way to produce a
> committable number, and they are not part of the normal development loop.

```sh
# the committed baseline for one floor: N=7 ephemeral boxes × M=3 runs, reduced to a
# two-stage median-of-medians. `just --list` documents the probe→path pairing for each floor.
just record-baseline log bench/baselines/log-apply-rt.json

# the launchers underneath (synopsis from each script's own usage block):
#   scripts/measure-cloud.sh      --out <path> [--probe ring] [--n N] [--run ID] [--runs M] [--keep]
#   scripts/measure-cloud-pair.sh --out <dir> --rates <csv> [--cell tcp-floor|repl-ack|session-repl]
#                                 [--arm same-az|cross-az] [--n N] [--runs M] [--validate-only]
```

The two-box pair launcher will dry-run a campaign's arguments for **$0** — every local check
(shape, cell/arm legality, the grid intersection, the projected wall-clock), building and launching
nothing:

```sh
./scripts/measure-cloud-pair.sh --out /tmp/dry --rates 1000,3000,6000,10000 \
    --cell tcp-floor --arm same-az --validate-only
#> [0/8] wall-clock projection: 134s per sweep x 2 = 268s (budget 1800s)
#> validate-only: arguments accepted (…); NOTHING built, NOTHING launched
```

Each box gets a full-size warmup sweep, is measured, and is **destroyed** — teardown is guaranteed
(every resource is registered for reaping the instant its create-call returns, and a `shutdown -h`
self-destruct is baked in as a backstop), and the launcher is verified to leak nothing. A probe is
pinned to its own baseline path by a clobber guard, so a mistyped invocation fails loudly instead of
silently overwriting a different floor's committed number.

---

## Repo layout

| Path | What lives there |
|---|---|
| [`conclave-core/`](conclave-core) | **The product.** The deterministic runtime: frame format, commit-latch framing ring, append-only position-indexed log, register-file state machine, injected idle strategy, duty-cycle runners, the client↔node session layer, and replication. **Pure `std` — zero dependencies**, by construction. |
| [`bench/`](bench) | **The ruler.** The measurement harness, the floor probes, the drift gate, the baseline assembler, and the executable measurement-integrity guardrails. Deps are deliberate and few: `hdrhistogram`, `rtrb`, `memmap2`, `serde`, `libc`. |
| [`bench/baselines/`](bench/baselines) | Committed baseline artifacts + `ENVELOPE.md`, the cumulative tail budget. Superseded recordings are kept, suffixed, for re-verification. |
| [`scripts/`](scripts) | The cloud measurement launchers (single-box and two-box pair). |
| [`deploy/`](deploy) | Per-campaign design docs, manifests, and the evidence transcripts they cite. |
| [`.claude/agents/`](.claude/agents) | The review-board agent definitions and their durable per-agent lessons. |

The size ratio is the thesis, not an accident: the runtime core is a fraction of the harness that
measures it. If the instrument is not more trustworthy than the thing measured, every number is
decoration.

## Measurement integrity

A review board once found ~35 defects in a slice that was **`just ci`-green, with 47 passing tests
and byte-identical baselines** — and then ~28 more in the fix for the first 35. Eight root causes;
four were methodology, not code. The generalizations are written up in
[`L3C-ROOT-CAUSE.md`](L3C-ROOT-CAUSE.md) and bind every measurement slice
(see `CLAUDE.md` for the full statements). The load-bearing ones:

- **Write the ratio.** Before believing any *"check X catches defect Y"* claim, write the derivation.
  Several such claims turned out to be mathematically invariant to the very error they were said to
  catch. **A false rationale is worse than no check** — the team then trusts a number nothing guards.
- **Never write an invocation you have not executed** against the binary. A manifest that has never
  been run is a wish.
- **A fail-closed gate validated only against hand-written fixtures is not validated.** The
  load-bearing test feeds the *real producer's* output to the *real consumer*.
- **The free reproduction comes first.** *"It needs the cloud"* is a claim, and it needs a
  transcript. A 54-cell paid campaign was designed and nearly paid for before anyone checked it
  reproduced locally under `docker --cpus=0.5` — it did, for $0.
- **`absent` ≠ `null` ≠ `0`.** An evidence field is never an `Option`; it is a tagged enum naming its
  states (`Present | AbsentByConstruction | LookupFailed`).
- **A null result from a probe that has never produced a positive is not a fact — it is the probe's
  silence.** And that silence fails *directionally*, toward "nothing is there" — which is exactly
  the shape of a design conclusion. So a positive control is part of the probe, any probe that
  assigns a label needs a differential control, and a fact enters the repo as (probe + transcript +
  positive control) or not at all.

**Rules that bind the operator rather than the artifact get violated again** — one of them by the
author who wrote it, four more times. So the load-bearing ones are mechanisms that fire by
themselves, wired into `just test` and runnable directly as **`just guardrails`**:

| Mechanism | Enforces |
|---|---|
| `bench/tests/shell_invocations.rs` | every flag a committed script passes a project binary is **executed against the real parser** — a flag that does not exist fails offline, not on a paid cluster |
| `bench/tests/evidence_transcripts.rs` | every `[E:…]` citation resolves to a real transcript recording its command **and exit status**; every absence claim cites a positive control; no swallowed stderr on an evidence line |
| `bench/tests/guard_registry.rs` | every must-survive safeguard still exists — **deleting a guard shows up as a deleted registry row**, a diff a reviewer sees |

Deliberately *not* mechanized: the per-design-doc claim register stays an exhortation, labelled as
one. A fake mechanism is worse than an honest exhortation — it manufactures the appearance of rigor.

## How this is built

Conclave is **agentically engineered**: AI coding agents do the implementation, inside the
adversarial review loop below, against architecture that is authored rather than generated — the
spine invariants, the drift budgets, the §8 decisions, and the measurement epistemology are mine.

That is stated up front because it explains the shape of this repo. When you direct rather than
type, verification stops being hygiene and becomes the load-bearing wall — which is precisely why
the ruler is larger than the product, why a fact needs a positive control before it counts, and why
the load-bearing rules had to become mechanisms instead of exhortations.

Nobody is asked to trust agent-written code here. That is what the harness is for.

The generalized methodology is published separately as
[**Adversarial Development**](https://github.com/andmer/adversarial-development) — a process
framework countering *completion bias*, the tendency of coding agents to optimize for looking done.

## Contributing

Every change traces to a `SPEC.md` acceptance criterion, a §8 decision, or a `PLAN.md` task. **No
orphan work.** Undefined behaviour means *stop and raise a decision*, never a silent choice.

The per-slice loop is adversarial by construction: a test author writes both oracles from the design
document **without ever seeing the implementation**; an implementer makes them pass without
weakening either; then independent reviewers — process, drift, security, cloud-tail — and a fresh
production-wiring audit go looking for phantom wiring, stubs, and assumed-not-measured architecture.
Zero findings from a reviewer is a failure state, not a pass. See
[`adversarial-development-workflow.md`](adversarial-development-workflow.md).

Commits are atomic, signed, one logical task, land on trunk, and update the `PLAN.md` ▶ block in the
same commit. Green from every gate tier is required.
