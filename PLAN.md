# Conclave — Plan

## ▶ Status & Next

- **Spec:** FROZEN v1.1 (D1–D9; spine = get-out-the-way drift budget + determinism; D9 = standards over reinvention).
- **Done:** SPEC v1.1 · genesis `baa9e2c` · **F1** (workspace+toolchain+skeleton) · **F2** (`just` gate) · **F3** (greenfield PROJECT_CONTEXT + AGENT_ASSIGNMENTS) · **F4** (`CLAUDE.md` constitution) · **F5** (agent crew re-pointed to the greenfield) · **F6** (`/next` resume-protocol command) · **F7** (drift-gate tooling) · **F8** (Section C spawn-templates → greenfield). **Foundation (M0) complete.**
- **Next:** `S0` — Slice 0: the ruler + the speed of light (SPEC §10, AC1–AC7): the open-loop, CO-corrected, tail-only harness + the four hardware-floor probes + the committed baseline artifact. **The first slice through the FULL adversarial loop** — the crew, gate, `/next`, and constitution are now greenfield-ready end to end. (Close the two carried F7-review items on the S0 task, below, in this slice.)
- **Loop:** Foundation tasks (`F*`) run the **lightweight** inner loop (Test Writer → Implementer → Process Reviewer + wiring audit) — the full crew doesn't exist until `F5`. From `S0` on, the **full** adversarial loop applies. Every task: build → gate green → atomic **signed** commit → update this block in the same commit.

---

## Milestone M0 — Foundation (the governing scaffold)

Built lightweight; each an atomic signed commit leaving the gate green. `F3`/`F5`/`F6` complete the Phase-0 bootstrap (methodology Steps 0.6–0.7).

- **F1 — Workspace & toolchain.** ✅ **Done.** Cargo workspace — a virtual manifest needs ≥1 member, so the `conclave-bench` skeleton crate (the ruler; `S0` fills it) lands here; `rust-toolchain.toml` pinned 1.96.1 (local ≡ CI); `rustfmt.toml` (edition 2024, width 120). **AC met:** `cargo build` + `cargo fmt -- --check` + `cargo clippy -- -D warnings` clean.
- **F2 — Gate ladder (`just`).** ✅ **Done.** Three tiers (SPEC §3): `just check` (fmt + clippy `-D warnings`), `just test` (+ `cargo test --all`), `just ci` (+ drift gate — documented placeholder until `F7` lands the baseline diff). **AC met:** all three green on the F1 workspace.
- **F3 — Workflow PROJECT_CONTEXT (greenfield).** ✅ **Done.** No clean `*-template.md` existed (vestry & legacy both filled), so Section A of the in-repo `adversarial-development-workflow.md` was rewritten for the greenfield: get-out-the-way spine + the method, standards-first (D9), the 13 overhead forbidden-patterns (incl. #12 no-reinvention), **drift as a co-equal Step-1.5 oracle**, WEAKENING-A-DRIFT-BUDGET as a sham-fix, emerging entry points. `rust-low-latency-expert` bound as the Step-4.5 drift reviewer. **AC met:** PROJECT_CONTEXT is greenfield-correct; the legacy ConclaveNode/15-crate specifics are gone.
- **F4 — `CLAUDE.md` constitution.** ✅ **Done.** Cold-start entry point, kept short enough to load every session: what Conclave is; document hierarchy + "SPEC wins"; the numbered resume protocol (→ PLAN ▶ block); the gate ladder + "green only by recipe"; the two spine invariants (get-out-the-way + determinism); architecture + hard-invariant lists; one-line workflow summary. Independently reviewed against SPEC/PLAN/`justfile`/methodology (no P0/P1; one P2 trim applied). **AC met:** a cold session can resume from it alone.
- **F5 — Agent crew (adapt, don't rebuild).** ✅ **Done.** All six `.claude/agents/` defs re-pointed off the legacy ConclaveNode/Raft/`ClusterMessage` surface to the greenfield: architecture-as-drift-gated-hypothesis (not assumed), the **drift budget as a co-equal Step-2 oracle**, OPEN decisions (D5–D9/§7) not-assumed, emergent entry points (today `bench/`), `just`-based gates (no `nextest`). Bound: test writer (Step 2), implementer (Step 3), process reviewer (Step 4), **`rust-low-latency-expert` as the Step-4.5 drift reviewer** (ground-up rewrite — legacy fabricated-latency block + OpenRaft refs deleted), security auditor (Step 4.6 — full greenfield threat model, auth/crypto framed as OPEN not-yet-existing controls), wiring auditor (Step 5.5). Each pins `model: opus` + a tracked per-agent memory dir (`.claude/agents/memory/<name>/`). Independently reviewed (no P0/P1; two P2 nits fixed + re-reviewed). **AC met:** each bound agent has a greenfield-correct definition + a first standing standard.
- **F6 — `/next` command.** ✅ **Done.** `.claude/commands/next.md` — a three-part command: (1) the trunk-green Resume Protocol, kept identical to `CLAUDE.md`'s (read CLAUDE.md → PLAN ▶ → SPEC §8 → `git log` + `just check`); (2) the per-task loop (context → adversarial inner loop → `just ci` green → atomic signed commit → update ▶ in the same commit) with the rules-that-bite (undefined behavior → §8 decision; green only by recipe; F* lightweight vs S0+ full loop); (3) `@adversarial-development-workflow.md` as Orchestrator with the zero-tolerance exit. Registered as `/next`. Independently reviewed (no P0/P1). **AC met:** `/next` runs the resume protocol and picks up this ▶ block.
- **F7 — Drift-gate tooling.** ✅ **Done.** `conclave-bench::drift` — the run-artifact schema (a tail-vs-offered-rate curve + provenance + AC7 validity), a total `diff` applying **D4** exactly with **integer arithmetic** (throughput `100·cand < 80·base`; p99.9 `cand > 2·base` at shared offered rates; precedence InvalidBaseline→MetricMismatch→InvalidCandidate→NoBaseline→D4), the `drift-gate` binary, and `just ci` wired to it (green today via the honest `NoBaseline` path, real from `S0`). 13 hard-to-fake tests incl. the mandatory negative (teeth) test. First full lightweight-crew run (test-writer → implementer → process review + wiring audit); no P0/P1 — 3 NOTEs: one f64-boundary fixed to integer-exact + re-reviewed, two carried to `S0` below. **AC met:** given two run artifacts it flags a regression past budget and passes within it.
- **F8 — Section C invocation-template greenfield pass.** ✅ **Done.** *(discovered in F5 review, OBS-2.)* The six Section C spawn templates were **slimmed to thin invocation scaffolds** that defer standing craft to each agent's definition (the single-source fix — a second copy is what drifted); legacy surface removed across Sections B/C/D–H (`ConclaveNode`/`ClusterMessage`, `wiring_verification.rs`/`e2e_smoke_test.rs`, `cargo nextest`, `check-*.sh`, `alloc_guard_ci`, `M14`/`docs/plans`, MPMC/idempotency framing, SEC-613/AES/PSK) and Step 3.5 aligned to the real `just` gate. Doc 1104→780 lines. Independently reviewed (all 6 checks pass, no P0/P1; one P2 output-dedup fixed + `REBUTTED` harmonized across the reviewer defs, re-reviewed). **AC met:** a dry-run render of every template carries zero legacy surface.

---

## Milestone M1 — The ruler & the floors

- **S0 — Slice 0: the ruler + the speed of light.** SPEC §10, AC1–AC7 — the open-loop, CO-corrected, tail-only harness + the four hardware-floor probes (in-process ring, UDP-loopback, fsync, IPC) + the committed baseline artifact. **First slice through the FULL adversarial loop.** Carried from the F7 review (must be closed here): (a) repoint `just ci`'s drift step at a committed **non-test** baseline artifact (not the `bench/tests/fixtures/` file F7 smoke-tests against) once a real baseline exists — F7 FIND-1-2; (b) the harness must emit a **consistent offered-rate grid** across baseline/candidate, or `diff` must treat two same-metric curves that share zero offered rates as a fail — otherwise a disjoint grid is a silent tail pass — F7 FIND-1-3.

---

## Ladder (demand-gated ORDER — not broken down until reached)

`L1` framing/encode through one ring → `L2` single-node log append+apply+respond → `L3` client↔node transport → `L4` replication to one follower → `L5` majority-commit consensus → `L6` durability. Each built **only** when the prior is green + drift-gated (SPEC §12). Numbering is order, not commitment.

---

## Carried debt ledger

*(empty — a `DEBT-N` handle is assigned on the first deferral; cite it by handle in commits / audits / decisions, never in prose.)*
