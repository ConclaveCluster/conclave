# Conclave — Constitution

> The entry point a cold session reads **before anything else.** One line:
> read this → **`PLAN.md` ▶ Status & Next** → resume. **`SPEC.md` wins** over
> everything. **"Green" is defined ONLY by the `just` recipes.**

## What Conclave is

A **deterministic, replicated, low-latency state-machine runtime in Rust** — the
Aeron-Cluster problem domain (clients submit commands to a replicated cluster;
every replica applies the same totally-ordered log and produces byte-identical
state) — **rebuilt ground-up under continuous measurement.** The legacy system
is reference-only, outside this repo at `../conclave.legacy/`; its lessons are
extracted, its code is not carried.

## The two spine invariants (never break)

1. **Performance — "get out the way."** No layer may add latency/throughput
   overhead beyond its justified **drift budget** from the measured hardware
   floor. **Overhead is a defect, not a tradeoff.**
2. **Correctness — determinism.** Identical, totally-ordered inputs produce
   byte-identical state on every replica, forever re-auditable. **No side
   channels — if it affects state, it is a log entry.** No wall-clock/RNG on the
   apply path.

The discipline that enforces the performance spine: **measure the floor, then
defend it.** Every layer is benchmarked against the prior layer's baseline and
gated on drift.

## Document hierarchy — if any two disagree, SPEC wins

1. **`SPEC.md`** — the authoritative contract. **FROZEN, versioned** (the current
   version + decision count live ONLY in its status header — never trust a copy
   elsewhere). Numbered sections; **§8 is the ADR log** (dated `Dxx` rows: rationale +
   rejected alternatives). Scope/decision changes are a **versioned revision + a
   new dated row**, never a silent mid-build patch.
2. **`PLAN.md`** — task breakdown for the current milestone. Holds the **▶ Status
   & Next** resume pointer (top) and the **`DEBT-N` ledger** (bottom). Later
   milestones are demand-gated, not pre-committed.
3. **`adversarial-development-workflow.md`** — the per-slice inner loop; Section A
   is the filled `PROJECT_CONTEXT` / `AGENT_ASSIGNMENTS` every subagent receives.
4. **`build-methodology.md`** — the outer-loop genesis & governance methodology.

**Reference (subordinate to SPEC — informs, never overrides):** `AERON_REFERENCE.md`
(repo root) — the cited architectural study of Aeron (our problem domain's reference
implementation) mapped onto Conclave's OPEN decisions (D5–D8) and rungs (L1–L10), with a
**decision-point index** (open-at-these-anchors table). Consult it — or spawn the
**`aeron-distributed-architect`** agent (Fable; a decision-point advisor, not a loop
reviewer) — when raising or resolving a §8 decision in the Aeron-Cluster domain
(framing/transport/consensus/durability/log). It brings the giant's lineage reconciled
through D1 (Rust/no-GC) / D11 (cloud-native) / measure-first; **SPEC still wins, the gate
still decides** — Aeron is the strongest prior, never an authority.

Every code change traces to a SPEC acceptance criterion / `Dxx`, or a PLAN task.
No orphan work. Undefined behavior → **STOP and raise a §8 decision**, never a
silent choice — and in the Aeron-Cluster domain, **consult `AERON_REFERENCE.md` /
the `aeron-distributed-architect` FIRST** so the decision stands on the giant's
shoulders (a borrowed pattern is a hypothesis the drift gate must re-earn, never assumed).

## Resume protocol (fresh session: do this FIRST)

Conversation memory is **not** the source of truth — the repo is.

1. Read this file (`CLAUDE.md`).
2. **`PLAN.md` → the ▶ Status & Next block** at the very top: current spec
   version, what's Done, the **exact Next task**, and which loop applies. This is
   the canonical resume pointer.
3. **`SPEC.md`** status header + skim **§8** (the `Dxx` ADR log) for the *why*.
   **Do not re-derive frozen decisions.**
4. `git log --oneline -15`, then run the **frequent gate** (`just check`) — confirm
   the clean baseline matches "Done". **If it is not green, STOP and report — never
   start new work on a red baseline.** (The prior slice's end-of-slice gate already
   established the heavier suites green; don't re-run them just to resume.)
5. Execute the Next task via the per-task loop below; end by updating the ▶ block.

## The gate ladder — green ONLY by these recipes

Task runner is `just`. A passing functional gate that **regresses the drift
budget is NOT green** (the drift gate wires into `just ci` at task F7).

| Recipe | Tier | Does | Role |
|---|---|---|---|
| `just check` | **frequent** | `fmt --check` + `clippy --all-targets -D warnings` | dev crutch, seconds — **NOT a commit gate** |
| `just test`  | **between-rounds** | `check` + `cargo test --all` | integration gate, between adversarial rounds |
| `just ci`    | **end-of-slice** | `test` + the **drift gate** | **pre-commit ONLY** — the commit gate |

**Commit rule:** green from **every** tier is required to commit. Commits are
**atomic, signed, one logical task**, land on trunk, and **update the `PLAN.md` ▶
block in the same commit.**

**Flake triage:** **zero flaky tests** is the standard — flakes are blockers,
root-caused by construction, never suppressed. Triage by **isolated re-run** (the
suspect test alone, serially): a real defect reproduces an assertion/output diff
*in isolation*; an environmental/parallel-starvation flake passes isolated.

## Architecture invariants (the big picture — takes several files to see)

- **Measure-first ladder.** Nothing is built without (a) the hardware floor it
  stands on being measured and (b) a drift budget it must stay within. The
  product grows **one measured layer at a time**; no crate exists before a slice
  needs it (SPEC §4).
- **The drift gate is a co-equal oracle** with the behavioral test. Each layer's
  benchmark is a **tail-vs-offered-rate curve** (open-loop, coordinated-omission-
  corrected); a run is diffed against the prior layer's baseline and drift past
  budget (D4: p99.9 >2× **or** max throughput down >20%) is an automatic finding.
  From `L1` each run is **also diffed cumulatively against the composed L0 floor**
  within the **D12 envelope** (≤3× gated tail, ≥½ throughput; disclosed at L1,
  gating from L2; the standing projection is `bench/baselines/ENVELOPE.md`) —
  per-layer budgets alone are compounding-blind.
- **Benchmarks are tail-only** (D3): p99 / p99.9 / p99.99 / p99.999 (+ min/max/n).
  **Never p50/mean as a headline.** Every recorded number names its harness,
  environment, and run artifact — **no fabricated figures.**
- **Standards over reinvention (D9).** Where a hardened standard (algorithm,
  format, library, methodology) meets a requirement, **use it.** Hand-roll ONLY
  when the drift gate *measures* it standing in the way — recorded as its own §8
  row with the numbers. The gate arbitrates, so D9 never conflicts with the spine.
- **Split-path is a hypothesis, not an assumption.** The legacy zero-alloc
  synchronous hot path (polling, single-writer SPSC rings) + async management
  path is carried forward **only if the drift gate justifies it per layer.**

## The measurement-integrity rules (earned at L3.C — `L3C-ROOT-CAUSE.md`)

The L3.C review board found **~35 defects in a slice that was `just ci` GREEN with 47 passing tests and
byte-identical baselines.** They were not random. **Seven root causes; three are METHODOLOGY, not code.**
Each rule below is the generalization of a real defect that would have published a plausible number
meaning nothing. **They bind every measurement slice, not just L3.C.**

1. **WRITE THE RATIO. WHATEVER CANCELS IS WHAT THE CHECK IS BLIND TO.** Before believing any *"check X
   catches defect Y"* claim, write the derivation. Five claims died to this in one slice — including two
   where the two quantities shared a denominator, so the check was *mathematically invariant* to the very
   error it was said to catch. **A false rationale is WORSE than no check**: the team then trusts a number
   nothing is guarding. Same for *"AC7/the gate will catch it"* — **work the schedule, not the intent.**
2. **NEVER WRITE AN INVOCATION YOU HAVE NOT EXECUTED against the binary.** A manifest that has never been
   run is not a manifest, it is a wish. (Six defects: flags that did not exist, a label vocabulary the gate
   rejects, a `set -u` crash on cell #1, a dependency the repo does not have.)
3. **A FAIL-CLOSED GATE VALIDATED ONLY AGAINST HAND-WRITTEN FIXTURES IS NOT VALIDATED.** The load-bearing
   test feeds the **REAL PRODUCER's output to the REAL CONSUMER.** Test both halves against each other's
   mirror and you have validated nothing. **Every measurement campaign carries a SMOKE TEST as a mandatory
   exit criterion** — one cell, end to end, through the gate, before the campaign.
4. **THE INSTRUMENT LIVES OUTSIDE THE SUBJECT'S CGROUP, OR THE CELL DOES NOT RUN.** The pacer busy-spins a
   whole CPU by design. Sharing a cgroup with the subject means **the instrument manufactures the result** —
   and it fails *unsafe*: plausible curves, green gate, wrong answer, in both directions.
5. **`absent` ≠ `null` ≠ `0`.** On evidence, these are THREE DIFFERENT FACTS. **`#[serde(default)]` is
   FORBIDDEN on a load-bearing evidence field** — it turns a schema mismatch into a silent `None`, and a
   missing counter into a fabricated finding. Present-and-null is a fact; absent is a hole.
6. **A CELL PRE-REGISTERS ITS EXPECTED OUTCOME — but you may only GATE on it where the outcome is
   PHYSICS, NEVER where it is the HYPOTHESIS.** A control that behaved like a treatment cell **is not a
   control** — refuse it; that is a finding, not a pass. **But a cell whose surprising result IS the
   experiment must be DISCLOSED, never gated.** Gating on the hypothesis **deletes the refutation** — the
   single most valuable result an experiment can produce.
   *Earned twice, hard:* the gate refused its own unthrottled control (too strict); and its symmetric
   contradiction-refusal would have **thrown away a D13 REFUTATION** — a parked loop that throttled — as a
   "fault". Throttling under a tight quota is **physics for a spin cell** (a busy-spin loop wants a whole
   core) and **the hypothesis for a backoff cell** (D13 predicts a parked loop does not exhaust its quota).
   Same guard, same wording, opposite epistemic status. **Always ask: WHICH LEGITIMATE EXPERIMENT DOES THIS
   GUARD FORBID?**
7. **★ A RATIFIED `PLAN.md` PARAMETER MUST BE ASSERTED BY AN EXECUTABLE ORACLE. ★** The drift gate binds
   performance; the tests bind behaviour; **NOTHING bound a ratified PLAN decision to the artifact meant to
   implement it.** PLAN ratified an N=3×M=3 reduction; the runner did N=1, and silently dropped a whole
   ratified cell. *"The plan says X"* and *"the code does X"* are **two different facts** — until something
   checks them against each other, only one of them is true.

## Hard, easy-to-violate invariants

- Standard Rust, `rustfmt`, `clippy -D warnings`, **zero warnings — always.**
- **Overhead forbidden-patterns on a measured hot path** (each an automatic
  finding unless a §8 decision justifies it): no unjustified heap allocation; no
  syscall a batch/reuse avoids; no extra thread-hop/task boundary; no lock/CAS
  where single-writer ownership suffices; no copy a borrow avoids; **no
  wall-clock/RNG on the apply path** (determinism).
- **"Done" = works AND within drift budget.** Overhead is a defect, not a NOTE.
- **Speculative generality is banned** — "might need it later" is not a reason.
- **No forward obligation lives only in conversation.** The moment a "must do X
  at rung Y" is identified, it lands in the repo the same session: a §8 OPEN row
  (decision), a `PLAN.md` ladder-rung annotation (task obligation), or a
  `DEBT-N` entry (deferral). Unwritten obligations are invisible to the
  adversarial review; written ones get every reviewer's eyes.

## Workflow (one line)

Per task: **context → adversarial inner loop → full gate (`just ci`) green →
atomic signed commit to trunk → update the `PLAN.md` ▶ block, same commit.**
Foundation (`F*`) tasks run the *lightweight* inner loop (test writer →
implementer → process reviewer + wiring audit); from slice `S0` on, the **full**
adversarial loop applies (see `adversarial-development-workflow.md`).
