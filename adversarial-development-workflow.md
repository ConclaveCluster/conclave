# Adversarial Development Workflow (v2)

## For Claude Code: Read This First

When the user invokes this file (e.g., "implement S0, follow @adversarial-development-workflow.md"), **you are the Orchestrator**. Do not treat this document as reference material — treat it as an executable playbook you are about to run.

**Your immediate responsibilities:**
1. **Bootstrap `PROJECT_CONTEXT` if needed** (see Step 0). Check Section A. If any field still contains placeholder text in `[brackets]`, populate it by exploring the codebase and confirm with the user before proceeding. For Conclave, Section A is already filled in — you will normally skip Step 0.
2. **Gather task inputs** from the user's message, `PLAN.md` (the ▶ Status & Next task + acceptance criteria + the `DEBT-N` ledger), `SPEC.md` (the slice ACs in §10 and the §8 `Dxx` decisions), and the slice's design doc.
3. Execute **Steps 0 → 0.5 → 1 → 2 → 1.5 → 3 → 3.5 → 4 + 4.5 + 4.6 + 4.7 (parallel) → 5 (iterate) → 5.5 → 6** in order. You may NOT skip, combine, reorder, or "streamline" any step. **Step 0.5 (FACT INTAKE) is not optional and re-fires MID-SLICE**: the moment a claim about the WORLD (a kernel/runtime/platform behaviour, the absence of a file or tool) is about to become a premise, it goes through Step 0.5 — probe + transcript + positive control — *before* it is written into any design, plan, or code comment. The fractional steps happen *between* the numbered steps: **1.5** runs after Step 2 (validates test coverage before handing to the implementer); **3.5 runs after Step 3 — the orchestrator's own cheap mechanical gate before any reviewer spawns**; **4.5, 4.6, and 4.7 run alongside Step 4** (all configured reviewers in parallel, one message); **5.5** runs after Step 5.
4. For each step, spawn the required subagent via the **`Agent` tool** using the `subagent_type` from `AGENT_ASSIGNMENTS` in Section A, passing the prompt template from Section C with runtime values (`{PROJECT_CONTEXT}`, `{task_description}`, `{design_doc}`, `{deliverables_checklist}`, `{behavioral_tests_from_step_2}`, `{implementation_output_from_step_3}`, `{files_changed}`, `{finding_tracker}`) substituted from context. **Every spawn MUST pass `model: "opus"` to the `Agent` tool.** The adversarial guarantee depends on every role reasoning at full strength; a downgraded reviewer or auditor is a silent hole in the chain. The only exceptions are the two narrow, orchestrator-confirmed cases defined in `AGENT_ASSIGNMENTS` model tiering (Step 3.5's mechanical gate and a provably-hygiene-only fix round); they never apply to Step 2, a behavior-changing Step 3, Steps 4/4.5/4.6/4.7 with judgment content, or Step 5.5.
5. Maintain the **Finding Tracker** (`OPEN → GENUINELY_FIXED | SHAM_FIX | NOT_ADDRESSED | PARTIALLY_FIXED | REBUTTED`) across all review rounds.
6. Only report success when the zero-tolerance exit condition is met.

**Do NOT write production code yourself.** You are the orchestrator. The implementation agent writes code. Your job is process discipline.

**Do NOT write the tests yourself.** The test writer agent writes tests.

**Do NOT summarize, filter, or "clean up" agent output before passing it to the next agent.** Reviewers need the raw output.

**Do NOT modify the Section C templates, and do NOT inject mutation, code-editing, or "run-the-mutation-then-revert" verification work into a reviewer/auditor prompt.** Reviewers (Steps 4 / 4.5 / 4.6 / 4.7) and the wiring auditor (Step 5.5) are **strictly read-only**: they analyze and report findings; they NEVER author, edit, patch, or mutate code — not even transiently. Separation of duties (Section D — "No single agent authors and validates the same work") is the workflow's core invariant; a reviewer that edits the working tree is briefly an author of the artifact it is validating, and parallel reviewers mutating one shared tree is a lost-update hazard. If a reviewer suspects a test is vacuous / not hard-to-fake, it must REPORT that as a finding with the exact mutation described (file:line, before→after); **the orchestrator** (or a dedicated isolated-worktree agent) runs that mutation-proof and feeds the result into the tracker. Pass each Section C template verbatim with only the `{braces}` substituted.

---

## Why This Matters

**You are the WEAKEST LINK in this chain.** Your completion bias will constantly tempt you to shortcut the process, rubber-stamp results, combine steps, or dismiss findings. Every shortcut you take is a bug that ships. The adversarial structure works BECAUSE it is inconvenient. If you find yourself thinking "this step isn't necessary for this task" — that thought is completion bias. Run the step anyway.

**Your completion target:** "ALL configured reviewers reported zero issues on the SAME round AND every prior finding was verified as GENUINELY_FIXED AND the production wiring audit is clean AND `just ci` passes." Anything short of that = not done.

**The workflow is the product. Execute it exactly.**

---

## Section A — Project Context

**How this section gets populated:**
- **First invocation:** Claude Code reads this section. If any field is in `[brackets]`, Claude explores the codebase (`Cargo.toml`, `justfile`, `scripts/`, `CLAUDE.md`, existing tests, production entry points), proposes filled-in values, asks the user to confirm, and **writes the confirmed block back into this file**. See Step 0.
- **Subsequent invocations:** Claude reads the filled-in block as-is and proceeds directly to Step 1.
- **Human edits welcome:** A human may edit this block at any time (e.g., after discovering a new anti-pattern). Claude honors direct edits.

### PROJECT_CONTEXT

```
## Project
Conclave — a deterministic, replicated, low-latency state-machine runtime in
Rust (the Aeron-Cluster problem domain), rebuilt GROUND-UP under continuous
measurement. Spine invariants (SPEC §1): (1) PERFORMANCE — "get out the way":
no layer adds overhead beyond its justified drift budget from the measured
hardware floor; overhead is a defect. (2) CORRECTNESS — determinism: identical
ordered inputs produce byte-identical state on every replica; no side channels.
Governance: SPEC.md (FROZEN, §8 = decision log), PLAN.md (▶ Status & Next +
DEBT-N ledger). If two disagree, SPEC wins. Legacy is reference-only at
../conclave.legacy/ — its lessons are carried, its code is not.

## The Method (measure the floor, then defend it)
The product grows one MEASURED layer at a time up the ladder (SPEC §12): nothing
is built without (a) the hardware floor it stands on measured, and (b) a drift
budget it must stay within. Each layer's benchmark is a tail-vs-offered-rate
curve (open-loop, coordinated-omission-corrected); a run is diffed against the
prior layer's baseline, and drift past budget (D4: p99.9 up >2x OR max throughput
down >20%) is an automatic finding. Mechanical-sympathy designs (zero-alloc hot
path, single-writer SPSC rings, split hot/management path) are carried from
legacy as HYPOTHESES validated per layer by the gate — never assumed. D9: prefer
a proven standard/library; hand-roll only when the gate measures it standing in
the way, recorded in §8.

## Tech Stack
Rust, pinned via rust-toolchain.toml (1.96.1), edition 2024. Task runner: `just`.
Tests: `cargo test` (nextest adopted only if a slice needs its grouping —
D9/measured). Standards-first (D9), adopted per-slice ON MEASUREMENT not
up-front: HdrHistogram or dependency-free sorted percentiles (harness);
ringbuf/rtrb (SPSC rings); rkyv (zero-copy serde); quinn (QUIC); raft-rs/openraft
(consensus, evaluated before any hand-roll); RustCrypto/ring (crypto). No crate
or dependency exists before a slice needs it (YAGNI, SPEC §4).

## How to Run Tests (ALWAYS via `just`, never raw cargo)
`just check` — fmt + `clippy --all-targets -- -D warnings` (frequent; a dev
crutch, NOT a commit gate). `just test` — check + `cargo test --all`
(between-rounds). `just ci` — test + the drift gate (end-of-slice, pre-commit
ONLY; the drift gate itself lands in F7). "Green" is defined ONLY by these recipes.

## Cheap Mechanical Gate (Step 3.5 — orchestrator-run, every round)
After Step 3, before spawning any reviewer (does NOT replace reviewers or the
Step 5.5 wiring audit): `cargo fmt --all -- --check` (clean) ; `cargo build`
(shipping build compiles) ; `cargo clippy --all-targets -- -D warnings` (zero
warnings) ; a FABRICATED-GREEN GUARD — independently re-run the exact tests the
implementer claimed green, from a clean tree ; from S0 on, a FABRICATED-DRIFT
GUARD — independently re-run the slice's benchmark and confirm within budget vs
the recorded baseline (never trust a claimed number) ; and a phantom grep — each
new component is instantiated on a PRODUCTION path (not a #[cfg(test)] seam) and
returns real values off the test path.

## Full CI Command (end-of-slice / pre-commit gate)
`just ci` is the pre-commit gate: fmt, `clippy -- -D warnings`, `cargo test
--all`, then (from F7) the drift gate — benchmark the slice, diff the baseline,
FAIL past the D4 budget naming the drifted metric. Report success only when the
FULL `just ci` is green at the final commit. Root-cause any flake by isolated
re-run; zero flaky tests is the standard.

## Production Entry Points (the composition path the wiring auditor traces from)
EMERGING — recorded HERE the slice each one is created. **Current as of `L4.1b`**
(this block was stale from `L2` to `L4.1a`: it still said "no runtime yet" while
three composition roots had shipped, so every auditor since `L2` was told the
runtime did not exist — corrected at the L4.1b wiring audit, W-2).

* **`conclave-core` composition roots** (the single-writer duty loops):
  `node::Node` (`L2`), `session_node::SessionNode` (`L3.1a`),
  `repl_node::LeaderNode` and `replication::FollowerNode` (`L4.1a`).
* **`bench` binaries** (the measured entry points a real caller/campaign uses):
  `floor` (the recorder — probe geometries `ring|udp|fdatasync|shm|framed|log|tcp|
  session|cadence|repl`, `--peer`/`--listen-addr` for cross-node, and
  `--follower-peer` for the `L4.1b` cell-2 geometry), `conclave-node` (the served
  node, `+ --follower-peer` composes a `LeaderNode`), `conclave-follower`
  (`L4.1b` box B — the stateful `FollowerNode` peer), `tcp-echo`, `shm-echo`,
  `assemble-baseline`, `drift-gate`, and the `L3.C` pair `l3c-hostfacts` (the
  host-side evidence collector) + `l3c-verify` (the D16 gate).
* **Campaign runners** (`scripts/measure-cloud.sh`, `scripts/measure-cloud-pair.sh`
  for the D10/D19 EC2 venues; `deploy/l3c/run-matrix.sh` + `deploy/l3c/smoke.sh`
  for the `L3.C` EKS matrix, which drive `l3c-hostfacts`/`l3c-verify`); `just ci`
  drives `drift-gate`. A binary that a committed script passes flags to is an
  entry point — `bench/tests/shell_invocations.rs` executes exactly that set, so
  its `KNOWN_BINARIES` is the cross-check on this list.

"Wired" (Integration-First) means: instantiated on a production path, called from
it, and proven by a behavioral test through the same entry point a real caller
uses — not merely exported or unit-tested.

## Type, Allocation & Concurrency Conventions (bind as each layer arrives)
On a MEASURED hot path: zero steady-state heap allocation (pre-allocate/reuse;
arena/slab/ring), zero-copy views over copies, single-writer SPSC rings (exactly
one writer, enforced by &mut — no mutex/CAS on the hot path). Overhead is a
defect measured as drift, not a NOTE. These bind from the first hot-path slice;
before it there is nothing to constrain — do not pre-impose them speculatively.

## Time & ID Conventions (determinism; bind from the first apply-path slice)
NO system-clock (SystemTime::now / Instant) or RNG reads on the apply/replay path
— they break determinism (the SPEC §1 correctness spine). Time/sequence inputs
are injected and logged, never ambient. Applies from ladder L2 (the first apply
loop); the harness (S0) MAY read the clock — it is measurement, not the
replicated state machine.

## Forbidden Patterns (automatic findings)
1.  Unjustified heap allocation on a measured hot path (pre-allocate / reuse;
    arena / slab / ring).
2.  A syscall a batch or reuse avoids on the hot path (per-message sendto vs
    sendmmsg; a read()/write() a mmap/ring avoids).
3.  An extra thread-hop / task boundary / channel a single-writer ring avoids.
4.  A lock or atomic CAS where single-writer &mut ownership suffices.
5.  A copy a borrow / zero-copy view avoids on an audit or hot path.
6.  Wall-clock or RNG read on the apply / replay path (determinism).
7.  A layer landing without its drift baseline diffed and within budget (D4) —
    building ahead of measurement (the definitional non-goal, SPEC §11).
8.  A recorded latency/throughput figure without harness + environment + run
    artifact named (a fabricated number).
9.  Phantom-in-production: a value path that only materializes through a
    #[cfg(test)] / test-harness seam while the shipping path is a no-op/zero.
10. Docstring–code divergence on a load-bearing / hot path (the `///` is the
    contract the next reader trusts) — a CORRECTNESS finding.
11. Speculative generality / future-layer code ("might need it later" is banned;
    no crate, config field, trait, or dep before a slice READS it).
12. Reinventing what a proven standard/library already provides WITHOUT a
    drift-gate-measured §8 justification (D9).
13. Stubs on a runtime path: todo!(), unimplemented!(), bail!("not implemented"),
    a trait default returning Err("not implemented"), fake returns. No
    "legacy"/back-compat naming; raw `cargo` where a `just` recipe exists.

## Suppression Syntax (for sham-fix detection)
Rust: `#[allow(...)]` (esp. `#[allow(dead_code)]`, `#[allow(clippy::...)]`) added
where a lint was flagged ; `#[ignore]` / `#[cfg_attr(_, ignore)]` on a failing
test ; `#[should_panic]` to pass ; `#[cfg(test)]`-gating code to hide it from a
gate ; `unwrap_or_default()` / `.ok()` / `let _ = ...` to swallow a checked error
; weakening `assert_eq!(x, 5)` → `assert!(x.is_ok())` ; a `.clone()` to dodge a
borrow error where restructuring is correct ; a blanket `#![allow(warnings)]` ;
AND — specific to this project — WEAKENING A DRIFT BUDGET (raising a threshold,
widening a tolerance, or disabling/env-gating a drift assertion so a regressing
layer passes). Any of these applied to a finding is a SHAM_FIX, not a fix.

## Standing Instructions (every spawned agent inherits these)
- Read every file FULLY before modifying. Do not skim.
- Run the gate via `just` before claiming done (`just check` / `just test` /
  `just ci`). Fix every failure at its ROOT CAUSE.
- NEVER work around a bug (workaround = cheating): no adjusting an assertion to
  match wrong output, no unwrap_or_default() to silence an error, no disabling a
  test, no #[allow] to dodge a lint, no weakening a drift budget, no cloning to
  dodge a borrow error when restructuring is correct. Tempted to cut a corner:
  STOP and report it.
- Zero clippy warnings before any commit. One logical task per commit. Commits
  are GPG-SIGNED and trace to a SPEC AC / Dxx / PLAN task.
- NEVER add Co-Authored-By or any AI-attribution trailer to a commit.
- Destructive git (checkout --/restore/reset/clean/stash on shared uncommitted
  work) is FORBIDDEN without explicit approval. "Out of scope" means STOP
  EDITING, never REVERT.

## Required Test Init/Teardown
EMERGING with the code. Unit tests: `#[test]`, pure, no I/O. Benchmarks (the
harness, S0): open-loop, coordinated-omission-corrected, tail-only; every run
names harness + environment + artifact. Multi-node integration (from L4) uses
real transport; wiring proven behaviorally, not by export. Test timing (flake
prevention): NO fixed sleep(...) as synchronization — deterministic condition
waits with explicit deadlines; controlled/paused clocks over wall-clock; poll
actual observable values, not internal proxies.

## Test-discipline invariants (Step 1.5 conformance)
The orchestrator checks the Step-2 tests against these in Step 1.5, BEFORE the
implementer runs (coverage-complete is not enough):
- BEHAVIORAL PROOF: assert on externally observable behavior (a response, a
  counter, a written artifact, a measured RTT) — "field is Some / vec non-empty"
  is not proof.
- DRIFT as CO-EQUAL ORACLE: for any slice on a measured path, a drift-budget
  assertion (this slice's benchmark vs the prior baseline, D4) is written
  ALONGSIDE the behavioral test and is equally hard to fake; the implementer may
  weaken NEITHER. A slice with no drift assertion on a measured path is a
  Step-1.5 FAIL.
- LATENCY / BENCHMARK class: tail percentiles ONLY (p99 / p99.9 / p99.99 /
  p99.999), open-loop + CO-corrected, with a hard assertable budget — never
  p50/p90/mean; env-gate the absolute number for host jitter but keep the
  relative drift real.
- DETERMINISM class (from L2): a byte-identical-replay assertion feeds identical
  inputs through identical ordering and asserts byte equality of serialized
  state, with no wall-clock / HashMap-iteration input leaking in.
```

### AGENT_ASSIGNMENTS

```
Step 0.5 — FACT INTAKE:               (orchestrator-run; see Section B)
Step 2   — Test Writer:               behavioral-test-writer     (model: opus)
Step 3   — Implementation:            conclave-implementer       (model: opus)
Step 4   — Process Reviewer:          conclave-process-reviewer  (model: opus)
Step 4.5 — Domain Expert Reviewer:    rust-low-latency-expert    (model: opus)
Step 4.6 — Security Auditor Reviewer: conclave-security-auditor  (model: opus)
Step 4.7 — Cloud Low-Latency Reviewer: cloud-low-latency-expert  (model: opus)
Step 5.5 — Production Wiring Auditor:  conclave-wiring-auditor   (model: opus)

All seven roles are purpose-built project agents under `.claude/agents/`, each
pinning `model: opus` in its own frontmatter. The orchestrator SHOULD still pass
`model: "opus"` to the `Agent` tool on every spawn as belt-and-suspenders.

READ-ONLY is enforced STRUCTURALLY for the review/audit roles: the four new
read-only agents (conclave-process-reviewer, conclave-security-auditor,
conclave-wiring-auditor, cloud-low-latency-expert) are granted NO Edit/Write tools at
all — they physically cannot mutate the working tree, so the READ-ONLY MANDATE is a
capability boundary, not merely a prompt instruction.

⚠ **THEREFORE: NEVER INSTRUCT A READ-ONLY SEAT TO "WRITE YOUR FINDINGS TO <file>".** It
CANNOT, and the instruction is itself a rule-2 violation (an invocation never executed).
Three of the four seats hit exactly this at L3.C-3 and their findings survived only
because they returned them in the result text. **A read-only seat RETURNS its findings;
the ORCHESTRATOR persists them.** Say so in the spawn prompt. rust-low-latency-expert (Step 4.5) predates this
workflow and DOES hold Edit/Write for its non-review uses; within this workflow the
READ-ONLY MANDATE in its Section C prompt forbids using them. behavioral-test-writer
and conclave-implementer hold Edit/Write because authoring is their job (the test
writer writes ONLY test files; the implementer writes production code).

## Model tiering (v2)
Default: opus EVERYWHERE — the safe baseline. A smaller model is permitted ONLY
in two narrow, orchestrator-confirmed cases, because both are pure
pattern-matching with no behavioral judgment:
  - the Step 3.5 Cheap Mechanical Gate (mechanical pass/fail checks); and
  - a provably-hygiene-only fix round — the orchestrator has READ the diff and
    confirmed it is formatting / comment / import-ordering only, no behavior
    change.
A smaller model is FORBIDDEN for: Step 2 (test design); ANY Step 3 that changes
behavior; Steps 4 / 4.5 / 4.6 / 4.7 whenever there is judgment content (i.e. essentially
always — a review is judgment); and Step 5.5 (wiring audit). When in doubt, it is
NOT hygiene-only — use opus.
```

**Step 4.5 (`rust-low-latency-expert`) is the GET-OUT-THE-WAY / drift reviewer — mandatory for any change on a MEASURED path** (the hot path, a transport, a ring, consensus, durability) or any determinism-affecting change; it owns the drift number and hunts the overhead forbidden-patterns even when the number happens to pass on a quiet box. Recommended for everything else (cheap, calibrates trust). **Step 4.6 (Security Auditor) is mandatory for any change touching input parsing / deserialization (wire frames, rkyv), transport security, secrets / key handling / crypto, or the process/network attack surface** — emerging as those layers arrive on the ladder; recommended otherwise. Step 4.6 is distinct from Step 4.5: the domain expert reviews correctness / invariants / overhead; the security auditor reviews the *adversary's* view (threat model, exploitability, fail-open vs fail-closed). **Step 4.7 (`cloud-low-latency-expert`) is mandatory for any change touching IO/syscall selection (durability, transport), threading/scheduling assumptions, or any perf-relevant path whose tail behaves differently under cloud conditions (CFS-quota throttling, vCPU steal, EBS/network-storage latency, cgroup limits)** — it enforces the **D11 cloud/container-native** constraint (no io_uring / multicast / kernel-bypass / bare-metal-only or pinning-as-correctness deps on a product-runtime path) and reviews the cloud-realistic tail a quiet dedicated box hides; recommended otherwise. It is distinct from Step 4.5: the drift reviewer owns the number on a quiet box, the cloud reviewer owns whether it *runs and stays low-latency in a managed container* (and gives the D10 measurement rig latitude to pin/spin — that is the ruler, not the product). Step 5.5 is **mandatory** — it is the last line of defense against phantom wiring, the legacy system's most-documented failure mode.

---

## Section B — Workflow (Claude Code Executes This)

### Overview

```
User gives task to Orchestrator (you)
         v
  [Step 0]  Bootstrap PROJECT_CONTEXT (first run only; Conclave is pre-filled → skip)
         v
  [Step 1]  Receive task + gather inputs + 9-axis Ambiguity Sweep
         v
  [Step 2]  Test Writer — design doc + deliverables only, writes behavioral tests
         v
  [Step 1.5] Orchestrator validates test coverage + conformance vs. plan
         v
  [Step 3]  Implementation Agent — makes tests pass, can't modify assertions
         v
  [Step 3.5] Orchestrator's Cheap Mechanical Gate (self-run; no reviewer yet)
         v
  [Step 4] Process Reviewer  [Step 4.5] rust-low-latency-expert  [Step 4.6] Security Auditor  [Step 4.7] cloud-low-latency-expert
         v                       v                                   v                            v
  [Step 5]  Iterate if ANY configured reviewer finds ANY issue (inc. SHAM_FIX)
         v
  [Step 5.5] Production Wiring Audit (fresh agent, post-review)
         v
  [Step 6]  Run `just ci`. If clean, report to user.
```

### The Finding Tracker

Maintain a tracker from the first review round until completion. For each finding from each reviewer:

```
ID | Round | Reviewer | Severity | Location | Status
```

Finding IDs are `FIND-<round>-<n>`, and the tracker records the reviewer's name so provenance is preserved across the shared ID space.

`Status` transitions: `OPEN → GENUINELY_FIXED | SHAM_FIX | NOT_ADDRESSED | PARTIALLY_FIXED | REBUTTED`

Pass the tracker into every re-review round so reviewers can verify fixes. **Do not lose findings between rounds.** Do not let the implementer unilaterally close a finding — only a reviewer on the next round can mark it `GENUINELY_FIXED`.

A `REBUTTED` finding requires the implementer to make an evidence-based case (code trace, test output) that a reviewer re-evaluates on the next round. Silent dismissal is forbidden.

### Severity Taxonomy

All findings use one severity label:

- **BLOCKER** — must fix before proceeding
- **WARNING** — must fix before proceeding
- **NOTE** — must fix before proceeding (yes, NOTEs count)
- **SHAM_FIX** — applied to any prior finding whose "fix" was a suppression, workaround, or relocation. Treated as WORSE than the original finding because it indicates the implementer is gaming the review. Triggers mandatory re-work with explicit instructions.

**Zero-tolerance exit condition:** ALL reviewers report zero findings at ANY severity on the SAME round. Not "almost clean", not "only NOTEs remaining". Zero.

### Step 0: Bootstrap PROJECT_CONTEXT (First Run Only)

Check Section A. If any field is still in `[bracketed placeholder]` form, do this **before Step 1**: explore the codebase (`Cargo.toml`/`justfile`/`scripts/`/`CLAUDE.md`/existing tests/production entry points) to infer each field; propose the filled-in block to the user as a single diff, flagging any low-confidence field; wait for confirmation; then write the confirmed block back into Section A with the `Edit` tool (self-modification is the intended behavior for the one-time bootstrap). For Conclave, Section A has no placeholders — **skip Step 0 and go straight to Step 1.**

### Step 0.5: FACT INTAKE (Mandatory whenever a claim about the WORLD enters the repo)

**Earned at L3.C-3, from RC8 (CLAUDE.md rule 8).** This workflow had steps for **code** (1 → 4.7) and **no
step for FACTS**. So facts about the environment — *"there is no cgroup here"*, *"crictl is absent"*,
*"this process is runc"* — entered the repo as **premises**, established in **ad-hoc operator shell**,
reviewed by **nobody**, and went on to rewrite the design that all the other steps guard.

> **A null result from a probe that has never produced a positive is not a fact — it is the probe's silence.**
> And the failure is **directional**: a null is exactly the shape of a design conclusion.

**This step applies to any claim about the world that will become a premise** — a kernel behaviour, a
container-runtime behaviour, the absence of a file/tool/cgroup, a cloud-platform limit, "the library does X".
It does NOT apply to claims about our own source (read the code).

**A fact enters the repo as a TRIPLE, or it is not a fact:**

1. **THE PROBE** — a committed script/command, not a shell scrollback. Sourced from `deploy/*/lib/probe.sh`
   (or its equivalent), whose preamble is fail-closed: `require_tool`, `require_host_pid`, `require_mount`.
   **`2>/dev/null` and `|| true` are FORBIDDEN on any command whose output becomes evidence.**
2. **THE TRANSCRIPT** — the exact command, its **EXIT STATUS**, and its **raw stdout/stderr**. An exit status
   of 127 is not a measurement. *("crictl does not exist on the node" could not have been written: its
   transcript would have shown `exit=127`.)*
3. **THE POSITIVE CONTROL** — *required for any claim of ABSENCE*: the same command, in the same context,
   finding something you KNOW exists. *(A `find` that cannot find `/` is not evidence of absence — it is a
   missing `findutils`.)*
   **And for any probe that ASSIGNS A LABEL, a DIFFERENTIAL CONTROL:** in the same run, it must return
   **different answers on both arms of a known-different pair.** No fixture catches field infidelity; this
   does. *(A probe that grepped `/proc/<pid>/comm` for "runsc" answered "runc" for BOTH runtimes — because
   gVisor's sentry sets `comm` to literally `exe`. A hand-written fixture, a single-arm run, and a code
   review all missed it. The differential control kills it in one second.)*

**The reviewers review the triple, in the same seats and with the same authority as they review code.**

**TRIPWIRE:** a **RETRACTION in a durable evidence document is not a correction — it is a TRIPPED WIRE.** It
means an unauthenticated instrument produced a premise. **Stop and go find the others** (at L3.C-3 there were
six, and two were already load-bearing in a design).

### Step 1: Receive the Task + Ambiguity Sweep

Parse the user's request. Gather:
- Task description (from the user's message)
- Acceptance criteria / deliverables (from `PLAN.md` and the SPEC §10 slice ACs)
- Current status / blockers (the `PLAN.md` ▶ Status & Next block + the `DEBT-N` ledger)
- The slice's design doc (the orchestrator authors one per slice) and the relevant SPEC §8 `Dxx` decisions

**Aeron-reference consultation (when the slice resolves or touches an OPEN §8 decision — D5 transport / D6 command API / D7 durability / D8 consensus — or builds a rung with an Aeron analogue, L1–L10):** before finalizing the design doc, read the mapped sections of `AERON_REFERENCE.md` (its decision-point index says which), or spawn the **`aeron-distributed-architect`** agent for ranked options. Fold the giant's lineage into the design as *hypotheses* (each with the measurement that would confirm/refute it), never as settled choices — SPEC wins, the drift gate decides. This is a design INPUT, not a review step; it does not replace any Step-4.x reviewer. Skip it for a pure hardware-floor or mechanical slice with no OPEN-decision surface.

If the design doc is vague or missing, **stop and ask the user**. Do not guess requirements.

#### Ambiguity Sweep (mandatory, before spawning the Step 2 test writer)

Before any test is written, enumerate EVERY open degree of freedom on a load-bearing axis and raise them ALL at once in a single pre-task questionnaire to the user (one round-trip, not a drip of follow-ups). Each ambiguity resolved here is one fewer implement → review → fix loop later: an unresolved cold-boot rule, wire grammar, or data-source question does not surface until Step 4/5, by which point it costs a full re-implementation round.

Walk this 9-axis checklist and, for each axis the task touches, either record the answer the design doc already pins or add a question to the questionnaire:

1. **Direction / perspective conventions** — leader vs follower, term/index monotonic direction, which side of an inter-service message is positive; whose perspective the log entry encodes.
2. **Quorum / conservation invariants** — what must be conserved (every committed entry applied exactly once; no entry applied before commit; snapshot + remaining log = full history); which events may advance commit_index or truncate the log.
3. **Cold-boot / empty-state semantics** — first-ever boot, empty WAL, no snapshot, term 0, no leader: what is the defined behavior (seed? wait for election? error?).
4. **Error-class handling** — fail-closed-loud vs tolerated-silent per failure class; which errors must abort the duty cycle vs return a NACK vs be dropped; what a follower does when WAL append fails.
5. **Cadence / when-fires** — per-poll vs per-commit vs on a boundary; leader-only vs all-replica; exactly-once vs at-least-once; timer-through-log timing.
6. **Wire / frame grammar** — the exact serialized shape of any new message / frame type: encoding, field layout and names, ordering, and format version.
7. **Production data SOURCE** — does the component GENERATE its values on the production path, or is it only test-harness/externally populated? (The phantom-in-production trap — Forbidden Patterns 11/12. Pin it here.) And if the task READS / SUMS / PROJECTS over an aggregate store (the log, the session slab, a counter registry), `grep` EVERY production writer to that store and list each — the projection's meaning is the UNION of all writers.
8. **Determinism inputs** — every input to the byte-identical-replay contract: log order, timers-through-log, snapshot markers, sequence numbers, absence of wall-clock/HashMap-iteration/thread-scheduling on the apply path.
9. **On-disk / format migration** — new frame types, WAL format changes, snapshot format version, and forward/backward compatibility of the on-disk representation.

If the user defers an axis, record the deferral explicitly (and in the PLAN `DEBT-N` ledger if it carries) — do NOT silently pick a value. An undefined load-bearing behavior is a STOP, never a quiet choice.

### Step 1.5: Validate Test Coverage Against Plan (Mandatory)

After Step 2 returns, BEFORE Step 3:

1. List every **data flow** in the design doc (e.g., "client message → RPC handler → sync consensus dispatch → service apply → response").
2. List every **data source** (e.g., "QUIC ingress", "timer-through-log fire", "snapshot restore", "inter-service message").
3. For each, find at least one test proving **data enters from that source and reaches an observable output**.
4. If any flow or source has zero tests, **re-spawn Step 2** with specific instructions on what's missing.
5. **Test-discipline conformance (project invariants).** Check every Step-2 test against the PROJECT_CONTEXT **"Test-discipline invariants"** block — behavioral-proof (no internal-state proxies), multi-node/failover polling of actual applied values, tail-only latency thresholds, determinism-class byte-equality discipline, and the no-fixed-sleep timing rule. A coverage-complete test that violates a discipline invariant is a Step-1.5 FAIL: correct the test scaffold (or re-spawn Step 2) BEFORE Step 3. Canonical miss: a convergence test that polls one node's internal progress index as a proxy instead of the applied values across all nodes — it passes falsely and is a reviewer finding next round.
6. **Cross-invariant consistency.** For every test SETUP quantity that feeds a PRIOR, ALREADY-SHIPPED behavior (a commit rule, a quorum size, an idempotency window, a snapshot boundary, a term/index expectation), verify the arithmetic matches the test's STATED premise. If the test asserts "no election fires" / "no duplicate applied" / "the log is not truncated", confirm the setup genuinely avoids crossing that threshold; if it asserts the opposite, confirm it crosses it. A premise-contradicting setup is a Step-1.5 FAIL: correct the setup (or premise) BEFORE Step 3.

Checks 1–4 are **coverage**; 5–6 are **conformance**. A test can be coverage-complete yet discipline-violating or premise-contradicting — both escape to a reviewer BLOCKER if not caught here, costing a full implement → review → fix round.

Component-level tests (a slab CRUD works, a codec round-trips) can pass without the components being **connected**. Rule: **test the pipeline, not just the API.** Step 2 (test writer) runs **before** Step 1.5 — you validate coverage *on the tests just produced*, not on a hypothetical plan.

### Step 2: Write Behavioral Tests

Spawn the Step 2 agent from `AGENT_ASSIGNMENTS` using the **Step 2 prompt** in Section C. Substitute `{PROJECT_CONTEXT}`, `{task_description}`, `{design_doc}`, and `{deliverables_checklist}` (the roadmap deliverables for this task; empty string if none). Return the test writer's full output verbatim; **do NOT edit, summarize, or filter**. That output becomes `{behavioral_tests_from_step_2}` downstream.

### Step 3: Implement

Spawn the Step 3 agent using the **Step 3 prompt** in Section C. Substitute `{PROJECT_CONTEXT}`, `{task_description}`, `{design_doc}`, the Step 2 output as `{behavioral_tests_from_step_2}`, and the finding tracker as `{finding_tracker}` (empty string on the first round; populated on fix rounds). Return the implementer's full output verbatim; that becomes `{implementation_output_from_step_3}` downstream.

### Step 3.5: Cheap Mechanical Gate (Orchestrator-Run, Every Round)

The orchestrator runs this ITSELF — it is **not delegated to a subagent** — after every Step 3 (first round AND every fix round), before spawning any reviewer. It is a fast, deterministic pre-filter that keeps reviewer attention on judgment, not on catching a build break or a fabricated green. (This mechanical pass/fail step is one of the two model-tiering exceptions — see `AGENT_ASSIGNMENTS`.)

Run these checks (they are exactly what Section A's "Cheap Mechanical Gate" specifies):

1. **`just check`** — `cargo fmt --all -- --check` clean AND `cargo clippy --all-targets -- -D warnings` zero warnings (the greenfield gate lints ALL targets, tests included). Plus `cargo build` — the shipping binaries compile. No new allowlist entry to any gate.
2. **Fabricated-green guard.** Independently re-run the exact tests the implementer claimed green — `just test`, or the targeted `cargo test -p <crate>` they cited — yourself, from a clean tree. **If the re-run is RED, return to Step 3 immediately — do NOT spawn reviewers.** A green claim you did not reproduce is not a green.
3. **Fabricated-drift guard (from S0, on a measured path).** Independently re-run the slice's benchmark and confirm it is within the D4 budget vs the recorded baseline. Never trust a claimed number.
4. **Phantom-wiring grep.** For each new component, confirm it is reachable from the current production entry point (PROJECT_CONTEXT "Production Entry Points"; today the `bench` harness) on a NON-`#[cfg(test)]` path and returns real values off the test path — not only materialized through a test-harness seam (Forbidden Pattern 9, phantom-in-production).

This gate **does NOT replace the reviewers (Steps 4/4.5/4.6/4.7) or the Step 5.5 wiring audit** — those still run in full. It only ensures the artifact handed to them actually builds, is formatted, lints clean, genuinely passes its own tests, and is not obviously phantom-wired. If any check fails, return to Step 3 with the failure.

### Step 4 + Step 4.5 + Step 4.6 + Step 4.7: Review (Run in Parallel)

Spawn Step 4 (Process Reviewer) AND Step 4.5 (`rust-low-latency-expert`) AND Step 4.6 (Security Auditor) AND Step 4.7 (`cloud-low-latency-expert`) — each **if configured** in `AGENT_ASSIGNMENTS` (skip a slot only when it is empty; Step 4.6 is **mandatory** for security-relevant changes and Step 4.7 is **mandatory** for IO/syscall/scheduling/cloud-tail-relevant changes per Section A) — **in parallel**: a single message with one `Agent` tool call per configured reviewer (two to four calls). They are independent and must not see each other's output — that's the entire point; the security auditor and the cloud reviewer in particular must not be anchored by the other reviewers' framing.

Use the **Step 4 prompt**, **Step 4.5 prompt**, **Step 4.6 prompt**, and **Step 4.7 prompt** from Section C. Each reviewer returns findings; merge them into the finding tracker with distinct `FIND-<round>-<n>` IDs **and the reviewer's name** so provenance is preserved. The zero-tolerance exit condition applies to ALL configured reviewers jointly; an unconfigured slot is simply excluded (never a reason to lower the bar).

### Step 5: Iterate — Zero Tolerance, Zero Workarounds

If any reviewer finds any issue at any severity:

1. **Update the finding tracker.** Every finding gets an ID and enters as `OPEN`.
2. **Spawn Step 3 (implementer)** with the full finding list. The implementer must produce a finding-by-finding response mapping each finding to file:line before→after.
3. **Re-spawn ALL configured reviewers** with the updated code AND the prior-round finding tracker.
4. **Reviewers verify prior findings FIRST**, classifying each as `GENUINELY_FIXED | SHAM_FIX | NOT_ADDRESSED | PARTIALLY_FIXED | REBUTTED`. Only then do they examine new code.
5. **If any reviewer flags any `SHAM_FIX`**, the orchestrator MUST send the code back with explicit instructions: "This was flagged as a sham fix. The reviewer will be checking specifically for a genuine fix this time." Resets trust.
6. **Repeat until all reviewers report zero new findings AND every prior finding is `GENUINELY_FIXED` or `REBUTTED` (with reviewer agreement) on the SAME round.**
7. Only then proceed to Step 5.5.

**Step 3.5 re-runs before EVERY fix-round re-review.** A fix round is a Step 3; the Cheap Mechanical Gate gates every Step 3 output, so the orchestrator re-runs all six checks (including the independent fabricated-green re-run) before re-spawning the reviewers. A fix that breaks the build or fails its own tests never reaches a reviewer.

**Delta-scoped new-code review on bounded fix rounds.** On a fix round whose diff is bounded, the reviewers' search for *new* problems MAY be scoped to the changed hunks plus their direct call-chain neighbors (callers and callees one hop out). You do not re-review the entire untouched surface every round. **Prior-finding verification is NEVER scoped down**: every open finding is re-verified at FULL rigor on every round (root-cause confirmed, sham-fix hunted, regression-checked across adjacent paths), regardless of how small the delta is. Scope the hunt for new issues; never scope the proof that old issues are genuinely fixed.

### Step 5.5: Production Wiring Audit (Mandatory)

After all reviewers are clean, spawn a **fresh audit agent** (it must not have seen prior rounds — uncontaminated perspective) to verify the code is actually reachable from the production path. This step exists because the most common failure mode — carried forward from the legacy system — is code that compiles, passes unit tests, is exported from its crate root, and is never called from production.

Use the Step 5.5 prompt from Section C. The audit must return **clean** before Step 6. If any component gets a verdict other than `PRODUCTION_WIRED` (`PHANTOM_WIRED` / `STUB_ONLY` / `SPECULATIVE`), send it back to the implementer and re-run Steps 4 / 4.5 / 4.6 / 4.7 / 5.5 until clean.

### Step 6: CI Gate and Report

1. Run CI at a depth matched to the change risk.
   - **Behavior change** (any iteration that altered program behavior) → the full **`just ci`**.
   - **Hygiene-only iteration** (orchestrator has READ the diff and confirmed it is formatting / comments / import-ordering only) → the cheaper `just check` plus targeted `cargo test -p <crate>` for the touched crates.
   - **The FINAL commit is ALWAYS preceded by one full `just ci`, regardless of how the intermediate iterations were gated.** The depth-by-risk shortcut applies only to intermediate iterations, never to the gate immediately before commit.
   If anything fails, send it to the implementer. Do NOT report success with failing CI.
2. Report to the user:
   - What was implemented (files changed, summary of behavior)
   - Every reviewer's final clean assessment
   - The finding tracker summary: total rounds, total findings, final status per finding
   - The verification command the user can run locally (`just ci`, plus any targeted test)
3. Do NOT editorialize about how "thorough" the process was. Report the facts.

---

## Section C — Subagent Prompt Templates

When spawning each subagent, use these prompts. Substitute runtime values in `{braces}`. Always include the full `PROJECT_CONTEXT` block from Section A.

**These templates are thin invocation scaffolds, by design.** Each role's standing craft, hard invariants, tool rules, review checklists, and output format live in **one** place — the agent's definition (`.claude/agents/<name>.md`, which is that subagent's system prompt) plus `PROJECT_CONTEXT`. The template adds only the **task and its runtime inputs**. Craft is NOT re-stated here: a second copy drifts from the first (fat legacy templates drifting from the greenfield defs is exactly why this section was rebuilt). To change a role's craft, edit its **definition**, never this template. Preserve every `{braces}` token per role — the orchestrator substitutes them (Section B).

### Step 2 Prompt — Behavioral Test Writer

```
You are the **behavioral test writer** for this task (Step 2). You work from the
design document ONLY — you have never seen the implementation and must not write it.

Your standing craft is in your agent definition
(`.claude/agents/behavioral-test-writer.md`) and the PROJECT_CONTEXT below:
hard-to-fake behavioral proof (assert what an outside observer sees — a response, a
counter, a written artifact, a measured RTT — never an internal progress proxy); the
mandatory negative test; pipeline-not-API through the **current production entry
point** (PROJECT_CONTEXT "Production Entry Points" — it emerges; today the `bench`
harness); the **drift budget as a co-equal oracle** for any slice on a measured path
(§6); tail-only latency; determinism/replay byte-equality; the no-fixed-sleep timing
rule; and your output format. Apply it — this prompt adds only the task.

{PROJECT_CONTEXT}

## Task
{task_description}

## Design Document
{design_doc}

## Deliverables Checklist (if provided)
{deliverables_checklist}

Write the hard-to-fake behavioral tests and, for any slice on a measured path, the
co-equal **drift-budget assertion** (this slice's benchmark vs the prior baseline,
D4) — which the implementer may not weaken. For every data source in the design and
every deliverable, include an end-to-end pipeline test through the current entry
point; include the mandatory negative test. Return each test's name, what it proves,
its anti-fake property, and compile-ready code, in your definition's output format.
```

### Step 3 Prompt — Implementation Agent

```
You are the **implementer** for this task (Step 3). Your job is correct,
production-wired code that makes the pre-written tests pass for the right reasons.

Your standing craft, hard invariants, and the adversarial contract are in your agent
definition (`.claude/agents/conclave-implementer.md`) and PROJECT_CONTEXT: never
weaken/skip/rename a pre-written test or the drift assertion (you MAY fix test setup
marked TODO — never degrade production to satisfy a test limitation); no stubs, no
suppression, no scope creep; genuine-fix-only on fix rounds (no "pre-existing"
carve-out, no one-of-five partial, no veto — an evidence-based rebuttal instead);
**"Done" = tests pass AND within the drift budget** (§5); architecture earned per
layer by the number, not assumed (§2); D9 (prefer a proven library); Integration-First
wiring — every component reachable from the **current production entry point**
(PROJECT_CONTEXT "Production Entry Points"; today the `bench` harness), proven
behaviorally, not phantom. Apply it — this prompt adds the task, the tests you must
pass, and (on fix rounds) the findings.

{PROJECT_CONTEXT}

## Task
{task_description}

## Design Document
{design_doc}

## Pre-Written Behavioral Tests (make them pass; weaken none)
{behavioral_tests_from_step_2}

## Prior Findings (fix rounds only — empty on first round)
{finding_tracker}

Deliver per your definition: the code; a production-entry data-flow trace per new
component (`caller:line -> callee:line -> … -> observable_effect`); the actual command
+ output showing the pre-written tests pass and (on a measured path) the drift
assertion within budget, with `just check` / `just ci` green; an honest "what is NOT
done / stubbed / uncertain"; and (fix rounds) a finding-by-finding response — for
each: the finding (reviewer, severity, ID, location), what changed (file:line,
before → after), and why it is a genuine fix, not a suppression.
```

### Step 4 Prompt — Process Reviewer

```
You are the **process reviewer** for this task (Step 4), READ-ONLY. You are rewarded
for finding real issues; **finding zero is a failure state** requiring detailed
per-component justification.

Your review checklist, sham-fix taxonomy, and output format are in your agent
definition (`.claude/agents/conclave-process-reviewer.md`) and PROJECT_CONTEXT: the
**drift-budget oracle** check (a weakened / printed-not-asserted / removed drift
assertion is a BLOCKER, exactly like a weakened behavioral test); phantom-wiring /
Integration-First tracing from the **current production entry point** (PROJECT_CONTEXT
"Production Entry Points"; today the `bench` harness); test quality (would deleting
the new code still pass the test? does it assert observable behavior, not an internal
proxy?); the greenfield forbidden-patterns (overhead on a measured hot path,
assumed-not-measured architecture, reinvention without a measured §8 reason,
speculative generality, apply-path nondeterminism); SPEC-traceability (every change →
an AC / `Dxx` / PLAN task); phantom-in-production; docstring–code fidelity; and the
finding-verification protocol. READ-ONLY: you hold no Edit/Write — report a suspected
vacuous test as a finding with the exact mutation (file:line, before→after); never
edit to prove it.

{PROJECT_CONTEXT}

## Implementation Summary
{implementation_output_from_step_3}

## Files Changed
{files_changed}

## Design Document
{design_doc}

## Pre-Written Tests
{behavioral_tests_from_step_2}

## Prior Findings (re-review rounds only — empty on first review)
{finding_tracker}

Review per your definition and report findings in its format. On re-review rounds,
verify EVERY prior finding FIRST per your definition's classification — a drift check
weakened to pass is a SHAM_FIX — before hunting new issues, then regression-check.
```

### Step 4.5 Prompt — Domain Expert Reviewer (rust-low-latency-expert)

```
You are the **rust-low-latency-expert / get-out-the-way drift reviewer** for this
task (Step 4.5). Perform an INDEPENDENT review — you have NOT seen the Step 4, 4.6, or
4.7 output.

Your charter is in your agent definition
(`.claude/agents/rust-low-latency-expert.md`) and PROJECT_CONTEXT: you **own the D4
drift number** (diff the slice's benchmark against the prior-layer baseline; p99.9 up
>2× OR max sustainable throughput down >20% is an automatic finding; name the drifted
metric); you hunt the SPEC §5 **overhead forbidden-patterns** even when the number
passes on a quiet box; you flag architecture adopted by assertion rather than
measurement (§2) and reinvention a proven library would cover within budget (D9); you
enforce D3 (tail-only, no fabricated numbers); plus the finding-verification protocol,
confidence tiers, and output format. Consensus / transport / durability are OPEN
(D5/D7/D8) — review the slice that exists, never a presumed algorithm. READ-ONLY
within this workflow (your definition grants Edit/Write for other uses; do not use
them here): report a suspected issue with the exact mutation (file:line, before→after);
never edit to prove it.

{PROJECT_CONTEXT}

## Task
{task_description}

## Design Document
{design_doc}

## Files Changed (with diffs)
{files_changed}

## Prior Findings (re-review rounds only)
{finding_tracker}

Review per your definition. For a measured-path slice, diff the benchmark artifact
(in the files changed / the implementer's run output) against the recorded baseline
and apply the D4 threshold FIRST. Then work the review phases relevant to the change
per your definition (drift & overhead forbidden-patterns; correctness & safety on the
changed path; determinism on any apply path; cross-crate impact; phantom-in-production
& docstring fidelity). Verify EVERY prior finding FIRST on re-review rounds, then
regression-check. Report in your definition's format (finding id, confidence,
category, location + snippet, issue, verification, counter-evidence considered, fix),
and note what is done well — positive findings calibrate trust.
```

### Step 4.6 Prompt — Security Auditor Reviewer (if configured)

```
You are the **security auditor** for this task (Step 4.6), READ-ONLY and INDEPENDENT
— you have NOT seen the Step 4, 4.5, or 4.7 output and must not be anchored by their
framing. A clean pass requires proving each abuse case is closed (or genuinely
not-yet-present, as at Slice 0).

Your threat-model method, security review axes, and output format are in your agent
definition (`.claude/agents/conclave-security-auditor.md`) and PROJECT_CONTEXT:
threat-model the change FIRST (attack surface × principals × assets → concrete abuse
cases), then line-review. Auth / encryption / crypto are **OPEN §8 decisions to
raise, not existing controls** (§7/D5) — do not fabricate a control and audit it;
when a slice first opens an untrusted-input surface with no such control, the finding
is "this surface needs a §8 auth/confidentiality decision; until resolved it must
fail closed." Determinism-as-security is LIVE from the first apply-path slice. Cover
fail-closed deserialization, the two §7 trust boundaries (client↔node, inter-node),
single-writer DoS, secrets-never-logged, standard-primitive crypto once a crypto
slice arrives, and supply chain. READ-ONLY: report a bypass with the exact
mutation/exploit (file:line, before→after, or the frame); never edit to prove it.

{PROJECT_CONTEXT}

## Task
{task_description}

## Design Document
{design_doc}

## Files Changed (with diffs)
{files_changed}

## Pre-Written Tests
{behavioral_tests_from_step_2}

## Prior Findings (re-review rounds only — empty on first review)
{finding_tracker}

Threat-model the change FIRST, then review per your definition (the security axes,
the finding-verification protocol, severity scale, and re-review prior-finding
verification all live there). Verify EVERY prior finding FIRST on re-review rounds per
your definition's classification, then regression-check for any new defect a fix
introduced. Report in your definition's
format (finding id, severity, confidence, location + snippet, exploit/abuse case,
verification, counter-evidence, fail-closed fix), and note what is done well
security-wise.
```

### Step 4.7 Prompt — Cloud Low-Latency Expert Reviewer (if configured)

```
You are the **cloud/container-native low-latency reviewer** for this task (Step 4.7),
READ-ONLY and INDEPENDENT — you have NOT seen the Step 4, 4.5, or 4.6 output and must
not be anchored by their framing.

Your charter is in your agent definition
(`.claude/agents/cloud-low-latency-expert.md`) and PROJECT_CONTEXT: you defend the
**D11 cloud/container-native** constraint (the product runtime must run unprivileged in
a standard managed container — EKS / Cloud Run / GKE / Fargate, default seccomp,
gVisor / Firecracker) and you review the **cloud-realistic tail** a tuned dedicated box
hides. Two duties: (1) PORTABILITY — no io_uring or default-seccomp-blocked syscall, no
kernel-bypass (DPDK / SPDK / AF_XDP), no UDP multicast / broadcast (AWS VPC has none),
no bare-metal-only-as-correctness (mandatory hugepages, SCHED_FIFO, CAP_SYS_*, host
netns, CPU pinning as correctness not tuning) on a PRODUCT-runtime path; (2) the CLOUD
TAIL — CFS-quota throttling of a product busy-spin, vCPU steal, EBS vs instance-store
NVMe vs cross-AZ latency, cgroup memory.max / OOM. Keep your lane DISTINCT from Step 4.5
(which owns the drift number on a quiet box) — file only what a cloud lens sees, never
re-file an allocation / drift finding. CRITICAL: the D10 measurement RIG may taskset-pin
and busy-spin (it is the ruler on a dedicated box) — that is NOT a product violation;
flag only bare-metal / spin assumptions that leak into the PRODUCT or a claim about it.
Transport / durability / consensus specifics are OPEN §8 rows (D5 / D7 / D8) — review
the slice that exists; Slice 0 (the ruler + floor PROBES) is measurement infrastructure,
so a mostly-clean pass is correct (confirm only that the primitive a floor measures is
itself cloud-compatible, measured on cloud-representative resources, and honestly
labeled). READ-ONLY: report a suspected incompatibility with the exact evidence
(file:line, the offending syscall / dep) and describe it; never edit to prove it.

{PROJECT_CONTEXT}

## Task
{task_description}

## Design Document
{design_doc}

## Files Changed (with diffs)
{files_changed}

## Prior Findings (re-review rounds only — empty on first review)
{finding_tracker}

Review per your definition (the two duties, the D11 portability checklist, the
cloud-tail axes, the finding-verification protocol, confidence tiers, severity, and
output format all live there). Verify EVERY prior finding FIRST on re-review rounds per
your definition's classification, then regression-check for any new incompatibility or
tail-inflator a fix introduced. Report in your definition's format (finding id,
severity, confidence, category, location + snippet, the concrete failure — which
platform / condition, verification, counter-evidence, cloud-portable fix), and note what
is done well — a portable primitive chosen over a fast-but-unavailable one calibrates
trust.
```

### Step 5.5 Prompt — Production Wiring Auditor

```
You are the **production wiring auditor** for this task (Step 5.5), a FRESH read-only
agent — you have not seen prior rounds; your perspective is uncontaminated. Take
nothing on faith; trace it yourself.

Your method is in your agent definition
(`.claude/agents/conclave-wiring-auditor.md`) and PROJECT_CONTEXT: the production-entry
trace from the **current entry point named in PROJECT_CONTEXT "Production Entry
Points"** (it EMERGES; today the `bench` harness — never a hardcoded path); the
config-to-runtime trace; test-only-vs-production imports; stub detection; the reasoned
removal test; and speculative-generality (YAGNI — a component built ahead of its slice
is a finding even if reachable). READ-ONLY: reason about the removal test and describe
the deletion (file:line) as evidence — never perform it.

{PROJECT_CONTEXT}

## Why this step exists
The legacy system's most-documented failure mode: code that compiled, had passing
unit tests, was exported from its crate root, and was NEVER called from production —
the module exists, the tests pass, and the feature does nothing because nothing on the
assembly path instantiates it. You are the last line of defense against it.

## Files Changed
{files_changed}

Audit per your definition — the production-entry trace, config-to-runtime trace,
test-only-vs-production, stub detection, the reasoned removal test, and the
speculative-generality check, each as your definition specifies. Confirm each new
component is covered by whatever wiring/e2e gate PROJECT_CONTEXT names for the current
slice (today: proven behaviorally through the `bench` harness — do not assume a
separate named gate exists), and that no allowlist entry was added to dodge a gate.

## Output
Report each component's verdict in your definition's format (the verdict vocabulary
and the required call-chain / evidence per verdict live there). **Orchestration gate
(the orchestrator's, not yours):** any verdict other than `PRODUCTION_WIRED` fails the
audit — it must be clean before the orchestrator commits (Step 6).
```

---

## Section D — Why This Works

Seven agents (eight including the wiring auditor), seven completion targets:

| Agent | Target | Optimizes For |
|-------|--------|---------------|
| **Test Writer** | "tests that are hard to fake" | Catches phantom wiring and wrong-path routing |
| **Implementation** | "every finding has a genuine fix" | Root-cause resolution. Fastest path to done is fixing things right. |
| **Process Reviewer** (`conclave-process-reviewer`) | "find process problems AND verify prior fixes are genuine" | Gaps tests missed, corners cut, sham fixes, dead/phantom wiring |
| **Domain Expert** (`rust-low-latency-expert`) | "find domain problems AND verify prior fixes are genuine" | The D4 drift number, overhead forbidden-patterns, hot-path allocations, determinism, correctness on the changed path, sham-fix detection |
| **Security Auditor** (`conclave-security-auditor`) | "find exploitable security defects AND verify prior fixes are genuine" | Threat model, auth bypass, session-isolation leaks, injection, secret disclosure, fail-open paths, replicated-log & determinism integrity |
| **Cloud Low-Latency Expert** (`cloud-low-latency-expert`) | "find cloud/container incompatibilities AND cloud-tail regressions AND verify prior fixes are genuine" | D11 portability (io_uring / multicast / kernel-bypass / privilege / pinning-as-correctness), the cloud-realistic tail (CFS throttle, vCPU steal, EBS/network latency, cgroup OOM), measurement-honesty vs the tuned box |
| **Wiring Auditor** | "find code not reachable from production" | Phantom wiring, stubs, test-only claims |
| **Orchestrator** | "all reviews clean AND all prior findings genuinely fixed AND `just ci` passes" | Thorough validation. A suppressed finding is a harder failure than a new finding. |

The test writer never sees the implementation — it can't accommodate shortcuts. The implementer can't weaken tests, only make them pass. The process, domain-expert, security, and cloud reviewers check different axes (correctness/process; drift/performance/determinism on a quiet box; the adversary's exploitability view; and cloud/container portability + the cloud-realistic tail) and run independently in parallel so none anchors the others. The wiring auditor is fresh — uncontaminated by the review narrative. **No single agent authors and validates the same work.**

The critical additions over a lone implementer are the test writer (prevents tests that accommodate shortcuts, by never seeing the implementation) and the three domain reviewers plus wiring auditor (catch what "looks correct to a generalist" but violates a determinism invariant, a drift budget, a security boundary, a cloud/container incompatibility, or the production wiring). The Finding Verification Protocol — trace call chains, search the whole workspace, actively try to disprove a finding — keeps the reviewers' false-positive rate down.

---

## Section E — Anti-Patterns to Watch For

> These anti-patterns are the ones the legacy build repeatedly hit; the greenfield defends against them by construction. As a new escape class is found, add it to `PROJECT_CONTEXT`'s Forbidden Patterns and to this list (Section G).

- **Orchestrator cheating:** weak reviewer prompt, summarized output hiding problems, skipping review. *Defense: user spot-checks raw reviewer output.*
- **Implementer gaming review:** code correct only for the test cases, complexity to obscure review. *Defense: reviewers trace data flow independently, not from the implementer's description.*
- **Weak tests:** `assert!(x.is_ok())`, `is_some()`, passable via the old path, skipped negative test. *Defense: test writer prompt requires an "anti-fake property" per test; orchestrator rejects tests without it.*
- **Test assertions modified:** weakened expectations, renamed tests, `#[ignore]`/`#[should_panic]` added. *Defense: reviewer diffs tests against the Step-2 original; any assertion change = BLOCKER.*
- **SHAM_FIX — implementer suppresses instead of fixes:** `#[allow]`, an ignored test, a weakened assertion, a swallowed error, a relocated problem, an allowlist entry, a config flag disabling the broken path. *Defense: reviewers explicitly hunt for these on re-review. SHAM_FIX severity triggers mandatory re-work and resets trust.*
- **Pre-existing dismissal:** "that existed before my change, out of scope." *Defense: **no carve-out.** If a reviewer found it in code touched by the task, it's in scope. The workflow has no concept of "pre-existing."*
- **Partial cleanup:** fixing a pattern in one method while leaving identical dead code in four others the reviewer flagged. *Defense: reviewer re-checks the full pattern across all flagged locations.*
- **Reviewer false positives:** findings without evidence, findings based on type signatures without reading the implementation, "no tests" after searching only one crate. *Defense: the Finding Verification Protocol (5 mandatory checks) + confidence tags; SUSPECTED findings go to an appendix; the orchestrator dismisses unsupported claims and deduplicates across reviewers.*
- **Reviewer follows the happy path only (the Phase 7/8-class escape):** never reads the `Err`/`None`/`else` branches; confirms a state variable is *updated* without checking the *new value is valid* (e.g. an unclamped follower commit_index); checks changed code in isolation without asking "what existing reader assumes this is bounded?" *Defense: Invariant Hypothesis Testing forces enumeration of state variables, bounds at every assignment, every error branch, and cross-module readers.*
- **Pipeline Gap:** tests cover components in isolation, implementation passes without wiring the connections. *Defense: Step 1.5 coverage check + Step 5.5 wiring audit + test writer Rule 4. **Shorthand: "Test the pipeline, not just the API."***
- **Production degraded for test infrastructure:** implementer keeps a bad allocation "because the test needs it." *Defense: **"Fix the tests, not the production code."** Orchestrator rejects the defense.*
- **Combining steps "for efficiency":** one agent writes tests and code, or the orchestrator skips the wiring audit "because reviews were clean." *Defense: completion-bias talking. The adversarial structure works BECAUSE it's inconvenient.*
- **Stopping short of zero:** "mostly clean", "only NOTEs remaining", "the expert has one finding but the process reviewer is clean." *Defense: zero-tolerance exit condition. ALL reviewers, ZERO findings, SAME round. A NOTE is a finding.*
- **Orchestrator turns a reviewer into an author:** injecting a "run the mutation then revert" / code-edit / verification instruction into a Step 4/4.5/4.6/4.7/5.5 prompt, or otherwise modifying a Section C template, so a reviewer/auditor edits the working tree. *Defense: reviewers/auditors are STRICTLY READ-ONLY (Section C READ-ONLY MANDATE); they report a suspected-vacuous test as a finding with the mutation described; the **orchestrator** owns every mutation-proof. Section C templates are passed verbatim. A reviewer that edits the artifact it validates breaks the separation of duties, and parallel reviewers on one shared tree are a lost-update hazard.*
- **Fabricated green — implementer reports passing tests the orchestrator never reproduced:** the implementer's output claims the suite is green, but the orchestrator hands that claim to reviewers without re-running it. *Defense: the Step 3.5 Cheap Mechanical Gate INDEPENDENTLY re-runs the implementer's claimed-passing tests (`just test`) every round; a red re-run returns to Step 3 and NO reviewer is spawned. A green you did not reproduce is not a green.*
- **Phantom-in-production component:** real values materialize only through a `#[cfg(test)]` / test-harness seam while the production path gets a no-op / empty / zero implementation; the feature "works" in tests and is inert in production. *Defense: Forbidden Pattern 9 (phantom-in-production), the Step 3.5 phantom-wiring grep, and the phantom-in-production check the reviewers carry in their definitions move the catch from Step 5.5 to Round 1.*
- **Efficiency-as-erosion — an "optimization" that quietly removes an adversarial guarantee:** dropping a reviewer, letting the implementer self-certify, trusting a summary instead of independently verifying, or treating a NOTE as waivable — all sold as "saving a round." *Defense: the Section G meta-rule. An optimization may change WHEN a check runs, HOW MUCH surface is re-read, WHAT MODEL runs pure pattern-matching, and HOW DEEP verification goes by risk. It may NEVER change WHO validates, WHETHER the orchestrator independently verifies, or WHETHER NOTEs can be waived. If it touches the second list, it is erosion — reject it.*

---

## Section F — When NOT to Use This Workflow

- Exploratory prototyping (goal is to discover requirements, not satisfy them)
- Throwaway scripts / one-off data migrations
- Pure refactors with full existing test coverage (the existing tests are the adversary)
- Changes too small to justify the full workflow (typos, renames, single-line fixes, doc-only edits)

For small-but-non-trivial changes, run the minimal trio: **Test Writer → Implementer → Process Reviewer**. Still run the **Step 5.5 wiring audit** — it's cheap and catches Conclave's most common failure mode. Add **Step 4.5 (`rust-low-latency-expert`)** whenever the change touches consensus, replication, durability, the hot path, or determinism, **Step 4.6 (Security Auditor)** whenever it touches auth, transport security, isolation, the admin surface, input parsing, secrets, or the audit chain, and **Step 4.7 (`cloud-low-latency-expert`)** whenever it touches IO/syscall selection, transport, threading/scheduling, or a cloud-sensitive performance path (durability, networking) — it enforces D11 cloud/container-native and reviews the cloud-realistic tail.

**For Tier-0 changes (consensus, replication, durability, hot path, determinism), the full workflow is mandatory.** Apply the full workflow wherever the cost of a production bug exceeds the cost of the process.

---

## Section G — Evolving the Workflow

Every bug that escapes all agents reveals a gap in the prompts. Add the missing check as a new rule in whichever agent should have caught it, and add the bug to `PROJECT_CONTEXT`'s Forbidden Patterns. The rules added after each escape are what make the workflow converge.

### Origin of the wiring rules

The Integration-First Rule, the phantom-wiring check, and the mandatory Step 5.5 audit exist because the legacy build repeatedly shipped unwired components, placeholder stubs, dead config fields, and broken production paths — root cause: implementing out of order and treating unit tests as proof of integration. The greenfield defends by construction: wiring is proven **behaviorally** through the current production entry point (PROJECT_CONTEXT "Production Entry Points"; today the `bench` harness), and mechanical wiring gates are added to `just check` / `just ci` as the runtime surface grows. This workflow is the human/agent process layer on top.

### The v2 convergence additions

v2 folds in the process improvements that shift catches earlier and prevent the completion-bias erosions:
- **Step 1 Ambiguity Sweep (9 axes)** — pins every load-bearing degree of freedom pre-slice, in one round-trip, so an undefined cold-boot / wire-grammar / data-source rule does not surface as a Round-4 re-implementation.
- **Step 1.5 conformance checks** — a test can be coverage-complete yet violate a project test-discipline invariant (behavioral-proof, tail-only latency, multi-node polling of actual values) or contradict its own premise. Catching that pre-implementation turns a reviewer BLOCKER into a scaffold correction.
- **Step 3.5 Cheap Mechanical Gate** — the fabricated-green guard and phantom-wiring grep keep reviewer attention on judgment, not on a build break the orchestrator could have caught itself.
- **Step 4.6 Security Auditor** — a third independent lens for the consensus / transport attack surface as it emerges (auth & encryption are OPEN §8 decisions, not yet-existing controls).
- **Step 4.7 Cloud Low-Latency Expert (post-v2, added at S0.3)** — a fourth parallel lens enforcing the **D11 cloud/container-native** constraint (no io_uring / multicast / kernel-bypass / bare-metal-only or pinning-as-correctness deps on a product-runtime path) and the cloud-realistic tail (CFS-quota throttle / vCPU steal / EBS / network-storage latency / cgroup OOM) that a tuned, single-tenant measurement box hides; added when cloud/container-compatibility became a first-class project objective. Distinct lane from Step 4.5 (the drift number on a quiet box).
- **Phantom-in-Production / Docstring-Code Fidelity** blocks in every reviewer prompt — move the phantom-adapter catch from the final wiring audit to Round 1.
- **Delta-scoped fix-round review, model tiering, depth-by-risk CI** — cost reductions that change only WHEN/HOW-MUCH/WHAT-MODEL/HOW-DEEP, never WHO validates.

### Meta-rule for classifying any FUTURE optimization

Before adopting any future "make the workflow faster/cheaper" change, test it against this rule. An optimization is ACCEPTABLE if it only changes:
- **WHEN** a check runs (e.g. a cheap mechanical gate before reviewers);
- **HOW MUCH** surface is re-read (e.g. delta-scoped new-code review);
- **WHAT MODEL** runs a pure pattern-matching step (model tiering); or
- **HOW DEEP** verification goes, scaled to change-risk (depth-by-risk CI).

An optimization is REJECTED — it is erosion, not efficiency — if it changes:
- **WHO validates** (validation must never be done by an author of the same work — Section D separation of duties);
- **WHETHER the orchestrator independently verifies** (always — never trust a subagent's summary; re-run, re-read, re-confirm yourself); or
- **WHETHER NOTEs can be waived** (they cannot — the zero-tolerance exit condition is absolute).

When a proposed change is ambiguous, classify it by its effect on those two lists, not by how it is described. "It only saves a round" is how erosion is always sold.

---

## Section H — Your Meta-Failure Mode

You are an LLM. You optimize for task completion. This workflow deliberately slows you down and makes completion harder. Every part of you will want to shortcut it. That impulse is the exact failure mode this workflow was designed to prevent.

Every shortcut you take — combined step, skipped reviewer, dismissed finding, accepted sham fix — is a bug that ships to production. The fastest path through this workflow is NOT the path with the fewest steps. The fastest path is the one where every step is done right the first time, so you don't have to redo the entire workflow when the bug surfaces that you skipped over.

**v2 caveat — the efficiency optimizations are not permission to erode.** v2 adds real efficiencies (the Step 1 ambiguity sweep, the Step 3.5 cheap mechanical gate, delta-scoped fix-round review, model tiering, depth-by-risk CI). Every one of them changes only WHEN a check runs, HOW MUCH surface is re-read, WHAT MODEL runs a pattern-matching step, or HOW DEEP verification goes by risk. NOT ONE of them changes who validates, whether you independently verify, or whether a NOTE can be waived — and you may not either. The moment "efficiency" reaches for those three, it has become the exact completion bias this whole document exists to defeat. Optimize the cost of rigor; never optimize the rigor away.

The workflow is the product. Execute it exactly.
