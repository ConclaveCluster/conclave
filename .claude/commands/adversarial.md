# Adversarial Development Workflow

Run the full adversarial development workflow for a task. This command orchestrates test writing, implementation, dual independent review, and production wiring audit — ensuring no phantom wiring, sham fixes, or completion bias.

## Usage

```
/adversarial <task description>
```

The task description should specify what to build or fix. Example:
```
/adversarial implement mmap-based WAL for zero-syscall append per docs/design/mmap-wal.md
```

## Workflow

You are the orchestrator. Your completion target is: **both reviewers report zero issues at ANY severity on the SAME round AND every prior finding is genuinely fixed.**

Read the full process doc at `docs/plans/adversarial-development-workflow.md` before starting. Follow it EXACTLY — no shortcuts, no combined steps, no skipped reviews.

### Step 1: Internalize

- Read the task description and any referenced design docs
- Identify if this is a Tier-0 change (consensus, replication, durability) — if yes, the full workflow is mandatory
- Create tasks to track progress via TaskCreate

### Step 2: Test Writer

Spawn a test writer agent. It has NEVER seen the implementation. It works from the design doc only.

- Use `TeamCreate` if available to create a "test-writer" teammate, otherwise use `Agent` tool
- Feed it ONLY the task description + design doc + deliverables checklist
- Do NOT give it any implementation code, structure hints, or suggestions
- Wait for it to complete BEFORE starting Step 3

### Step 3: Implementation

Spawn an implementation agent with the design doc AND the test writer's VERBATIM output.

- Use `TeamCreate` if available, otherwise `Agent` tool with `rust-low-latency-expert` subagent type
- Pass the raw test code verbatim — do NOT summarize, edit, or filter
- The implementation agent makes ALL pre-written tests pass
- It may NOT modify test assertions

### Step 4 + 4.5: Dual Review (PARALLEL)

After implementation completes, spawn BOTH reviewers simultaneously:

**General Process Reviewer:**
- Checks phantom wiring, test quality, completeness vs design doc
- Verifies data flow end-to-end
- Detects sham fixes (allow, ignore, weakened assertions)

**Rust Low-Latency Expert Reviewer:**
- Checks consensus correctness, hot-path allocations, determinism
- Invariant hypothesis testing (bounds, error paths, cross-phase)
- Finding Verification Protocol (trace call chains, search workspace)

Use `TeamCreate` to create both as teammates running in parallel, OR spawn two `Agent` calls in a single message (parallel execution). Both receive the FULL implementation output — do NOT summarize.

### Step 5: Iterate

If EITHER reviewer finds ANY issue at ANY severity (BLOCKER, WARNING, or NOTE):

1. Send ALL findings back to the implementation agent
2. Implementation agent fixes everything with genuine code changes
3. Re-spawn BOTH reviewers on the FULL updated code
4. Repeat until BOTH report zero issues on the SAME round
5. Track every finding: OPEN → GENUINELY_FIXED | SHAM_FIX | NOT_ADDRESSED

### Step 5.5: Production Wiring Audit

After both reviews clean, spawn a fresh audit agent to verify all components are wired into `ConclaveNode::start()` production path. Must come back AUDIT_CLEAN.

### Step 6: Final CI + Report

Run the Definition of Done checklist:
```bash
cargo clippy --all -- -D warnings
cargo test -p conclave-node --test wiring_verification
cargo test -p conclave-node --test e2e_smoke_test
./scripts/check-unwired-exports.sh
```

Report to user: total rounds, findings addressed, verification commands.

## Rules

- NEVER skip, combine, reorder, or "streamline" any step
- NEVER summarize implementation output before passing to reviewers
- NEVER dismiss a finding as "pre-existing" or "out of scope"
- NEVER let the implementer weaken test assertions
- NEVER report success while ANY reviewer has ANY open finding
- A NOTE is an issue. An informational finding is an issue. ZERO means ZERO.
- The test writer MUST finish BEFORE the implementation agent starts
- Both reviewers are ALWAYS mandatory, even for "simple" tasks

## Standing Instructions

Every agent prompt MUST include these standing instructions:

```
STANDING INSTRUCTIONS (mandatory, no exceptions):

1. THOROUGHNESS: Read every file fully before modifying. Do not skim.

2. TESTING: Run the COMPLETE suite before considering work done:
   - cargo test --all
   - cargo clippy --all -- -D warnings
   Fix every failure at its root cause.

3. BUGS: When you find a bug:
   - Fix the root cause. Understand WHY. Eliminate the cause.
   - NEVER work around it. Forbidden: adjusting test assertions to match wrong output,
     unwrap_or_default() to silence errors, disabling tests, #[allow(...)] hacks,
     cloning to dodge borrow errors when restructuring is correct.

4. COMMITS:
   - NEVER add Co-Authored-By lines
   - Zero clippy warnings before committing
   - One logical task per commit
```
