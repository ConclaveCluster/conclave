---
description: Resume work — run CLAUDE.md's resume protocol, then drive the PLAN ▶ Next task through the adversarial development workflow to a signed commit.
category: project-task-management
---

Resume work exactly where the last session left off, then drive the next task to a signed commit. **The repo — not conversation memory — is the source of truth.** If any two documents disagree, **`SPEC.md` wins.**

## 1. Establish the trunk-green baseline (the Resume Protocol)

Run `CLAUDE.md`'s Resume Protocol verbatim — do not improvise it. In order, before acting:

1. Read `CLAUDE.md` (the constitution).
2. **`PLAN.md` → the ▶ Status & Next block** (top): current spec version, what's Done, the **exact Next task**, and which loop applies. This is the canonical resume pointer.
3. `SPEC.md` status header, then skim **§8** (the dated `Dxx` ADR log) for the *why*. **Do not re-derive frozen decisions.**
4. Run `git log --oneline -15`, then the **frequent gate** `just check`. Confirm the clean baseline matches "Done". **If it is not green, STOP and report — never start new work on a red baseline.** (This gate is kept identical to `CLAUDE.md`'s Resume Protocol step 4; the prior slice's end-of-slice gate already established the heavier suites green, so a pure resume needs only this.)

## 2. Continue the Next task via the per-task loop

**context → adversarial inner loop → full gate `just ci` green → atomic signed commit to trunk → update the `PLAN.md` ▶ block in the SAME commit.**

Rules that bite:
- **Undefined behavior → STOP and raise a §8 decision** (versioned `SPEC.md` revision + a dated `Dxx` row). Never a silent choice.
- Spec changes are versioned revisions, never silent mid-build patches.
- Every change traces to a **SPEC acceptance criterion / `Dxx` / PLAN task**. No scope creep; no orphan work.
- **"Green" is defined ONLY by the `just` recipes.** A functional pass that regresses the drift budget is NOT green (the drift gate wires into `just ci` at F7).
- **Which loop:** Foundation (`F*`) tasks run the **lightweight** inner loop (test writer → implementer → process reviewer + wiring audit); from slice `S0` on, the **full** adversarial loop applies.
- At every checkpoint (Foundation / risk-gated / slice-complete): an **independent reviewer-agent audit with no P0/P1 findings** before the commit lands.

## 3. Execute the task as Orchestrator under the adversarial workflow

You are the Orchestrator. Follow it exactly — every numbered and fractional step, in order, no skipping / combining / reordering:

@adversarial-development-workflow.md

Only report success when the **zero-tolerance exit** is met: every active reviewer reports zero findings on the SAME round, every prior finding is `GENUINELY_FIXED`, the wiring audit is clean, and the full gate (`just ci`) is green. The ▶ block is updated **in that commit** — so the *next* `/next` starts clean.
