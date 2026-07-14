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
byte-identical baselines** — then, at L3.C-3, **~28 more in the fix for the first 35.** They were not random.
**Eight root causes; four are METHODOLOGY, not code.** Each rule below is the generalization of a real defect
that would have published a plausible number meaning nothing. **They bind every measurement slice, not just
L3.C.**

> **Rule 8 is the one that outranks the rest, and it was learned last.** Rules 1–7 all bind an artifact under
> test. Rule 8 binds *the operator*. Every one of the six errors that survived rules 1–7 at L3.C-3 was a
> **fact established by an unauthenticated instrument** — and two of them had already been written into a
> durable evidence document as premises before anyone caught them.

1. **WRITE THE RATIO. WHATEVER CANCELS IS WHAT THE CHECK IS BLIND TO.** Before believing any *"check X
   catches defect Y"* claim, write the derivation. Five claims died to this in one slice — including two
   where the two quantities shared a denominator, so the check was *mathematically invariant* to the very
   error it was said to catch. **A false rationale is WORSE than no check**: the team then trusts a number
   nothing is guarding. Same for *"AC7/the gate will catch it"* — **work the schedule, not the intent.**

   **★ THE MECHANISM (added at L3.C-3, because the rule alone DID NOT WORK — it was violated four more times
   AFTER being written): THE LOAD-BEARING CLAIM REGISTER. ★** Rule 1 was stated, and then broken again by the
   author who stated it. A principle you must *remember* is not a control. So every design doc now carries a
   table, and **an `inference` row whose ratio cell is empty is a HARD REVIEW FAILURE:**

   | # | claim | type | evidence |
   |---|---|---|---|
   | 1 | a pod slice's counters start at zero | `world-fact` | `[E:m9-02]` — 5 reads, both runtimes |
   | 2 | *therefore the absolute value IS the delta* | **`inference`** | **← EMPTY. This is the P0.** `U_pod/I = c_true + E/I`; pod creation ≠ measurement start. |

   `world-fact` ⇒ a transcript id (rule 8). `inference` ⇒ **the written derivation.** `mechanism` ⇒ the test
   that fails if it breaks. **`UNVERIFIED` is a legal entry; an EMPTY one is not.** The point is to make an
   unwritten ratio *visibly missing* instead of silently absent — the failure mode is that inferences travel
   as prose and are never audited, because nothing marks them as inferences.

   **1b. ★ MECHANISM DELETION REQUIRES A HAZARD PROOF. ★** *(The worst bug of L3.C-3 got in this way.)* The
   pre/post delta machinery was **deleted** in order to fix a *keying* bug **inside it** — and its own code
   comment said, in words, exactly what it was guarding against (*"the naive-cell trap would never fire, and
   the authenticity gate would become a rubber stamp while still looking green"*). **Before removing any
   guard, state what it guarded and PROVE that hazard is gone.** Deleting a mechanism is not fixing it;
   "the bug was inside the guard" is a reason to fix the guard, never to remove it. Nothing in rules 1–8
   forbade this, which is why it is here.
2. **NEVER WRITE AN INVOCATION YOU HAVE NOT EXECUTED against the binary.** A manifest that has never been
   run is not a manifest, it is a wish. (Six defects: flags that did not exist, a label vocabulary the gate
   rejects, a `set -u` crash on cell #1, a dependency the repo does not have.)
3. **A FAIL-CLOSED GATE VALIDATED ONLY AGAINST HAND-WRITTEN FIXTURES IS NOT VALIDATED.** The load-bearing
   test feeds the **REAL PRODUCER's output to the REAL CONSUMER.** Test both halves against each other's
   mirror and you have validated nothing. **Every measurement campaign carries a SMOKE TEST as a mandatory
   exit criterion** — one cell, end to end, through the gate, before the campaign.

   **★ 3b. THE FREE REPRODUCTION COMES FIRST. "IT NEEDS THE CLOUD" IS A CLAIM, AND IT NEEDS A TRANSCRIPT. ★**
   *(Operator-directed, L3.C-3.)* A 54-cell EKS campaign was designed, built, reviewed, and nearly paid for
   **before anyone checked whether it could run on the laptop it was written on.** It could: **`docker
   --cpus=0.5` imposes a real CFS quota**, and it reproduced the entire runc chain for **$0** — the quota
   read (`50000 100000`), **100/100 throttled periods**, `usage_usec` = exactly 0.5 × wall, the conservation
   identity closing to **0.018%**, and the gate PUBLISHING the pressure cell while REFUSING the same bytes
   relabelled as a control. Three reviewers had to say *"this campaign has no smoke test"* before that was
   tried. **Before any paid, remote, or slow venue: reproduce the full chain locally with what is already on
   the machine** (a container runtime, a synthetic fixture root, an injectable `--root`). Only the part that
   *provably* cannot run locally — and the transcript must show why — earns the cloud.
4. **THE INSTRUMENT LIVES OUTSIDE THE SUBJECT'S CGROUP, OR THE CELL DOES NOT RUN.** The pacer busy-spins a
   whole CPU by design. Sharing a cgroup with the subject means **the instrument manufactures the result** —
   and it fails *unsafe*: plausible curves, green gate, wrong answer, in both directions.
5. **`absent` ≠ `null` ≠ `0`.** On evidence, these are THREE DIFFERENT FACTS. Present-and-null is a fact;
   absent is a hole; zero is a measurement. **★ AN EVIDENCE FIELD MUST NOT BE AN `Option`. ★** It is a
   non-defaulting **tagged enum** that NAMES its states (`Present | AbsentByConstruction | LookupFailed`),
   so "the fact" and "the lookup failed" cannot collapse into one `None`.
   *Corrected at L3.C-3, and the correction matters:* the repo asserted in three places that removing
   `#[serde(default)]` makes a missing key a parse error. **Verified against serde: it does NOT, for any
   `Option<T>` — with or without the attribute. `#[serde(default)]` on an `Option` is a NO-OP.** The one
   time this rule appeared to hold, it held by accident (the field happened not to be an `Option`).
   **A mechanism that does not do what its comment says is worse than no mechanism** — see rule 1.

8. **★ RC8 — THE UNAUTHENTICATED INSTRUMENT. A NULL RESULT FROM A PROBE THAT HAS NEVER PRODUCED A POSITIVE
   IS NOT A FACT — IT IS THE PROBE'S SILENCE. ★** Rules 1–7 each bind an **artifact under test** (code, a
   gate, a manifest, a plan). **NOTHING bound the shell in which the FACTS THAT BECOME PREMISES are
   established.** We built a gate that authenticates *numbers* and nothing that authenticates *facts* — and
   the instrument that authenticates the instrument was itself unauthenticated. Three sub-mechanisms:
   **TOOL ABSENCE** (the binary isn't there; `127` + `2>/dev/null` ⇒ empty), **VISIBILITY ABSENCE** (the
   namespace/mount isn't there — no `hostPID`, and a `hostPath: /` mount does NOT include `/sys`), and
   **FIELD INFIDELITY** (the field read is not the field that identifies the thing — `comm` is a 15-char,
   process-controlled string that gVisor's sentry sets to literally `exe`; `/proc/<pid>/exe` is the
   kernel's).
   **The amplifier that makes it lethal: the failure is DIRECTIONAL.** An unauthenticated probe fails toward
   *"nothing is there"* / *"it's the default"* — and **a null is exactly the shape of a design conclusion.**
   *"No cgroup exists" ⇒ redesign the matrix. "It's runc" ⇒ the gVisor arm is fine. "crictl is absent" ⇒ drop
   crictl.* **RC8 does not produce a wrong number. It produces a wrong DECISION — which then rewrites the
   code the other seven rules guard.** That is why it outranks them.
   Therefore:
   - **A POSITIVE CONTROL IS PART OF THE PROBE.** Before any silence is believed, the same command, in the
     same context, must find something you KNOW exists. `2>/dev/null` and `|| true` are **FORBIDDEN on any
     command whose output becomes evidence.**
   - **ANY PROBE THAT ASSIGNS A LABEL NEEDS A DIFFERENTIAL CONTROL** — in the same run, it must return
     DIFFERENT answers on both arms of a known-different pair. No fixture can catch field infidelity; this
     does, in one second.
   - **A FACT ENTERS THE REPO AS (probe + transcript + positive control), OR IT IS NOT A FACT.** Ad-hoc
     operator shell ceases to exist as a producer of premises (workflow **Step 0.5 — FACT INTAKE**).
   - **A RETRACTION IN A DURABLE EVIDENCE DOC IS A TRIPPED WIRE**, not a correction — it means an
     unauthenticated instrument produced a premise. Stop and find the others.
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

### The bullshit guardrails — `just guardrails` (the executable half of these rules)

**The rules that HOLD are the ones a compiler or `cargo test` enforces; every rule that binds the operator
rather than the artifact stayed an exhortation and got violated again — rule 1 four more times by its own
author.** So the load-bearing ones are now MECHANISMS that fire by themselves. Run **`just guardrails`** (a
fast, repo-wide subset already inside `just test`/`just ci`) — it is the one-command *"find my bullshit"*:

- **`bench/tests/shell_invocations.rs`** (rule 2) — the flags a committed script (**the `justfile`,
  `scripts/`, `deploy/`**) passes a project binary are **executed against the real parser**; a flag that does
  not exist fails here, offline, not on a paid cluster or in a broken `just` recipe. Covers `drift-gate`,
  `l3c-verify`, `l3c-hostfacts`, and — via prefix normalization of the `printf '<bin> …'` / `./bin` / `VAR="bin`
  forms — `floor`, `conclave-node`, `tcp-echo` in the paid runner. *(Honest holes stated in the file:
  `assemble-baseline` treats unknown `--x` as a positional; `shm-echo` is never flag-invoked; a binary reached
  only through an unresolved `$VAR` is not extracted.)*
- **`bench/tests/evidence_transcripts.rs`** (rule 8 / FF3) — every `[E:…]` citation in the governance docs and
  `deploy/**` resolves to a real transcript in `deploy/l3c/evidence/`; every `[E-ABSENT:…]` cites a positive
  control; every transcript records its command **and exit status**; no `2>/dev/null`/`|| true` on an evidence
  line. *(This is what makes the FF3 rule TRUE — it was falsely claimed "enforced in `just test`" in three docs
  while nothing enforced it.)*
- **`bench/tests/guard_registry.rs`** (rule 1b) — every must-survive test named in `deploy/l3c/guard-registry.json`
  still exists; **deleting a safeguard now shows up as a deleted registry row**, a diff a reviewer sees.
- **M4 measured-demand** (rule 7, in `smoke.sh`/`run-matrix.sh`) — a ratified `demand_millicores` is checked
  against the LIVE pod-slice measurement before the paid run; the runner refuses if reality is >20% off.

**Deliberately NOT mechanized** (a fake mechanism is worse than an honest exhortation — it manufactures the
appearance of rigor): rule 1's **claim register** stays an *exhortation, labelled one* — a linter over it is one
`sed` from compliance. The register's value is that an unbacked `inference` row is *visibly* unbacked to a human
reviewer; keep it in every design doc, do not fake-automate it.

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
