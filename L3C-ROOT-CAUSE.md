# L3.C — Root-cause analysis of the review findings (operator-directed, 2026-07-13)

> **Why this file exists.** The L3.C review board (6 seats) plus the operator found **~35 defects** in a slice
> whose code was `just ci` GREEN with byte-identical baselines and 47 passing tests. Twelve were the team
> lead's. **The defects are not random — they cluster into seven root causes, and three of those are
> METHODOLOGY holes, not coding mistakes.** Fixing only the defects would guarantee their recurrence.
>
> This is the "find our weaknesses in implementation *or planning* as a result of our testing rigor" artifact.
> The rigor worked: **every defect was caught before a single number was published.** The point of this file is
> to make the *next* slice cheaper.

---

## RC1 — NARRATIVE OVER ALGEBRA (the lead's signature error; 5 instances)

**Shape:** a claim of the form *"check X catches defect Y"*, supported by a plausible causal story, which is
**falsifiable in ten seconds by writing the derivation** — and which nobody wrote.

| # | The claim | Why it was false |
|---|---|---|
| 1 | "The kernel CPU witness catches a probe timing the WRONG loop." | A socketless spin loop honestly burns the CPU it reports. The kernel agrees. The identity **closes perfectly**. |
| 2 | "…then it at least catches a FABRICATED ITERATION COUNT." | Both derivations share the `iterations` denominator ⇒ **it cancels**. The check is *invariant* to the error claimed. |
| 3 | "The tight-quota cells fail SAFE — AC7 gives an empty curve and the gate refuses." | The pacer is **open-loop**; stalls are period-bounded; the backlog drains in ms; AC7's sustain check is **aggregate** ⇒ **RUN VALID, plausible curve.** |
| 4 | "`usage_usec` comes from the HOST kernel, so it is an independent witness." | It is read from `--env-root` = `/` ⇒ **the container's own cgroupfs** ⇒ under gVisor the sandbox supplies **both** sides ⇒ **the sandbox cancels.** |
| 5 | "The joint-region margin is 2.1×." (DEBT-6) | Computed at the **nominal point**; the ceiling **grows with its own denominator** ⇒ true worst case 1.5× larger. |

**THE RULE (from the Step-2 seat; now mandatory):**
> **Before believing a cross-check, write down the RATIO of the two quantities it compares.
> WHATEVER CANCELS IS WHAT THE CHECK IS BLIND TO.**
> And for any "the gate/AC7 will catch it" claim: **work the actual schedule, not the intent.**

**Why it matters more than a bug:** *a false rationale is worse than no check*, because the team then trusts a
number that nothing is guarding.

---

## RC2 — SPECIFYING AGAINST AN IMAGINED SURFACE (6 instances)

Flags, probes and manifests written **without reading the parser or executing the binary**:
`l3c-verify --candidate` (does not exist — it is `--cell`); `--label-idle none` (rejected); `--log-capacity`
(specified as new — it already existed); `humantime` durations (`30s`) in a repo with **no such dependency**
(D9); `set -u` + an unset `${IDLE_ARG}` (the script **died on cell #1**).

**THE RULE:** **Never write an invocation you have not executed against the binary.**
A manifest that has never been run is not a manifest — it is a wish.

---

## RC3 — THE UNTESTED SEAM (the deepest technical hole; 3 seats found it independently)

`l3c-verify`'s tests all built its input **by hand**. The collector's output was built **by hand** to match.
**The two were tested against each other's mirror and never against the real seam.**

Result: the collector emitted `{pre, post}`; the gate read `cpu_stat_delta`; **nothing subtracted them**; and
`#[serde(default)]` turned the schema mismatch into a **silent `None`**. Every spin cell would have been
refused and **every backoff cell would have PUBLISHED with zero throttling evidence** — the naive-cell trap,
the refusal our own docs call the most important one, **could not fire on real data.**

**THE RULE (Step-4.6 seat):**
> **A fail-closed gate validated only against hand-written fixtures is NOT VALIDATED.
> The load-bearing test is the one that feeds the REAL PRODUCER'S OUTPUT to the REAL CONSUMER.**

**And the meta-fix: THE CAMPAIGN HAD NO SMOKE TEST.** One instance-hour running **one runc cell + one gVisor
cell end-to-end through the gate** would have caught M9, M10 and M13 *before* the matrix. **A pre-flight is now
a mandatory exit criterion for any measurement campaign.**

---

## RC4 — THE INSTRUMENT INSIDE THE SUBJECT'S CGROUP (4 instances, incl. the original M1)

The harness pacer **busy-spins a whole CPU** (deliberately — a sleep injects latency; Aeron's own drivers do
the same). Every time it shares a cgroup with the thing it measures, **the instrument manufactures the result**:
M1 (single-container pod), M20 (in-process probes at a tight quota), and — unfixably — **the gVisor Sentry**,
which burns CPU on the app's behalf *inside* the pod cgroup.

**THE RULE:** **The pacer lives OUTSIDE the subject's cgroup, or the cell does not run.**
(Aeron's discipline: they drive load from separate machines. It binds L4's two-box probe and every future
in-pod measurement.) The Sentry is the one spinner that cannot be evicted — that is the **product-faithful
venue**, and it must be DISCLOSED beside every gVisor number, never subtracted as an artifact.

---

## RC5 — ABSENT ≠ NULL ≠ ZERO (4 instances)

- `usage_usec` missing ⇒ defaulted to **`0`** ⇒ `cpu_cycle_cost_ns = 0` ⇒ *"100% of the window is
  UNACCOUNTED"* ⇒ **which our own docs instruct the operator to read as hypothesis-(b) evidence.
  A MISSING FIELD FABRICATES THE HEADLINE FINDING.** (D3 violation.)
- `#[serde(default)]` on `cpu_stat_delta` ⇒ a schema mismatch becomes a **silent `None`** (RC3).
- `serde_json::Value["missing_key"]` evaluates to `Null` ⇒ an `is_null()` assertion **passes vacuously**
  against an artifact that never emits the field (the Step-2 seat caught this in its *own* test).
- `#[serde(default)]` on an always-serialized field **broke artifact byte-stability** (the implementer's BUG-1).

**THE RULE:** **On any load-bearing evidence field, `absent`, `null` and `0` are THREE DIFFERENT FACTS.**
`#[serde(default)]` is FORBIDDEN on evidence. Present-and-null is a fact; absent is a hole.

---

## RC6 — THE GATE REFUSED ITS OWN CONTROL (1 instance, but it would have voided the matrix)

The naive-cell trap refuses any *spin* cell that never throttled. But the **cpu=2.0 tier exists precisely to be
unthrottled** — it is the control that separates *venue* cost from *quota* cost. **Every control cell would
have been refused.**

**THE RULE:** **A cell must PRE-REGISTER its expected outcome, and the gate refuses a CONTRADICTION in BOTH
directions.** An `expect-throttle` cell that never throttled is the naive-cell trap. A `no-throttle` control
that *did* throttle **is not a control** — and that is a finding, not a pass.

---

## RC7 — ★ THE PLANNING HOLE: NO ORACLE BINDS `PLAN.md` TO THE IMPLEMENTATION ★

**This is the deepest finding, and it is the direct answer to "find our weaknesses in planning."**

`PLAN.md` ratified a **two-stage N=3 pods × M=3 runs** reduction (the D10 discipline: the dev box's own spread
was measured at **5.35× across boxes**). **`run-matrix.sh` ran every cell exactly ONCE.** The ratified
`tcp-pod2pod-rt` cell was **silently omitted entirely**. Nobody noticed, because:

- the **drift gate** binds *performance* to the baselines;
- the **tests** bind *behaviour* to the code;
- **NOTHING binds a ratified PLAN decision to the artifact that is supposed to implement it.**

Every published number would have been a **single draw from a placement lottery with a 5.35× spread** —
i.e. **not deterministic, not reproducible, and not evidence.** Hypothesis (a)'s ≥10 ms effect would have
survived it; **hypothesis (b)'s small-multiple effect would have been undecidable — theatre, even after every
other fix.**

**THE RULE:** **A ratified PLAN parameter (N×M, a cell list, a rate grid, a matrix dimension) MUST be asserted
by an executable oracle** — a test, or a runner precondition that fails closed. *"The plan says N=3×M=3"* and
*"the runner does N=3×M=3"* are two different facts, and until something checks them against each other, only
one of them is true.

---

## What the rigor actually bought

**Every one of these was caught before a single number was published.** The instrument itself is sound: the
cadence probe measures `cycle_cost` at 355–373 ns across **three independent methods** (a direct probe, a
two-window solve, and a `ps`-based kernel-CPU check), and the six additivity locks held — **not one committed
number moved.** The Step-4 seat's audit was explicit: **no test in this slice is vacuous.**

The failure was never the tests. It was **twelve stories that nobody made me falsify**, three seams nobody
crossed, and one ratified plan that nothing enforced.
