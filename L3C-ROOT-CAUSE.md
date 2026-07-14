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

## ★ RC8 — THE UNAUTHENTICATED INSTRUMENT ★  *(added at L3.C-3; it outranks RC1–RC7)*

> **A null result from a probe that has never produced a positive is not a fact — it is the probe's silence.**

**RC1–RC7 each bind an ARTIFACT UNDER TEST** — code, a gate, a manifest, a plan. **Nothing binds the operator's
own investigation: the shell in which the FACTS THAT BECOME PREMISES are established.** The slice's founding
axiom is *"a measurement that cannot prove its environment is not evidence, it is a label."* **We never applied
it to the measurements we make ABOUT the environment.** `l3c-verify` authenticates *numbers*. **Nothing
authenticated *facts*** — and the instrument that authenticates the instrument was itself unauthenticated.

RC3 is the closest relative and **explicitly did not prevent this**: RC3 binds a *fail-closed gate* (a code
artifact, with tests). RC8's errors happened in **ad-hoc operator shell**, which produces no artifact any gate
consumes. **It produces PREMISES.** RC2 is its inverse: RC2 is *"you wrote an invocation you never executed"*;
RC8 is *"you EXECUTED it, it FAILED SILENTLY, and you believed its SILENCE."*

### Three sub-mechanisms — all six L3.C-3 errors are one of them

1. **TOOL ABSENCE.** The binary isn't there; exit `127` + `2>/dev/null` ⇒ empty output ⇒ read as a measurement.
   → `find` is **not in `amazonlinux:2023`**. It produced **three false "no cgroup exists" verdicts** and one
   false *"crictl is absent from the node"* — the latter **written into a durable evidence document as a
   premise**, and it was used to justify dropping a dependency.
2. **VISIBILITY ABSENCE.** The namespace/mount isn't there ⇒ empty. → a debug pod without `hostPID`, so host
   `/proc/<pid>` reads returned nothing — **and the code defaulted that absence to `runc`.** (Also: a
   `hostPath: /` mount does **NOT** include `/sys` — submounts are not recursive.)
3. **FIELD INFIDELITY.** *The field read is not the field that identifies the thing.* → `/proc/<pid>/comm` was
   grepped for "runsc". **gVisor's sentry re-execs itself and sets `comm` to literally `exe`**, so a real gVisor
   cell was labelled **`runc`**. `comm` is a 15-char, **process-controlled** string; `/proc/<pid>/exe` is a
   kernel-maintained symlink. **This is not absence at all — it is MISLEADING evidence, and no fixture can
   catch it.**

### The amplifier: THE FAILURE IS DIRECTIONAL

An unauthenticated probe fails toward *"nothing is there"* / *"it's the default"* — and **a null is exactly the
shape of a design conclusion.** *"No cgroup exists"* ⇒ **redesign the matrix**. *"It's runc"* ⇒ **the gVisor arm
is fine**. *"crictl is absent"* ⇒ **drop crictl**.

> **RC8 does not produce a wrong NUMBER. It produces a wrong DECISION — and the decision then rewrites the code
> that RC1–RC7 guard.** That is why it outranks them. Two of the six errors were **already load-bearing in a
> design document** before the board caught them.

### The forcing functions (mechanisms, not exhortations)

* **FF1 — THE POSITIVE CONTROL IS PART OF THE PROBE.** Before any silence is believed, the same command, in the
  same context, must find something you KNOW exists. `2>/dev/null` / `|| true` **FORBIDDEN** on any command whose
  output becomes evidence — **a greppable lint**.
* **FF2 — THE DIFFERENTIAL CONTROL FOR ANY DISCRIMINATOR.** A probe that **assigns a label** is trusted only if,
  in the same run, it returns **different answers on both arms of a known-different pair.** *The `comm` probe
  answers "runc" for both runtimes and fails this in one second.* **This is the only mechanism that catches field
  infidelity.**
* **FF3 — THE EVIDENCE TRANSCRIPT.** No factual claim enters a durable artifact without the **exact command, its
  EXIT STATUS, and its raw output** — and a claim of **absence** additionally requires its **positive-control
  transcript**. Enforced **by review today; by `just test` once M1 (`evidence_transcripts.rs`) lands** — as of
  L3.C-3 R2 nothing in `bench/tests/` reads `deploy/l3c/evidence/`, so this was corrected from a false
  "Enforced in `just test`" claim. *(A false claim about a rule is the very thing the rule exists to prevent.)*
* **FF4 — WORKFLOW STEP 0.5, FACT INTAKE.** The adversarial loop had steps for **code** and **none for facts**.
  Facts now enter as *(probe + transcript + positive control)*, **reviewed by the same seats as code**. *"Ad-hoc
  operator shell" ceases to exist as a producer of premises.*
* **FF5 — THE RECURSION CLOSER.** The smoke test becomes **the instrument's own gate**: the real collector's real
  output must PUBLISH the honest label **and** REFUSE a mislabelled copy of the same bytes, and the identity probe
  must **discriminate** the runtimes. `run-matrix.sh` refuses to start without its `PREFLIGHT-OK`.

### The tripwire

**A RETRACTION in a durable evidence document is not a correction — it is a TRIPPED WIRE.** It means an
unauthenticated instrument produced a premise. **Stop and go find the others.** *(`M9-EVIDENCE.md` accumulated
**two** — `crictl is absent` and a fabricated `exe=/app/floor` — and the second was already load-bearing in the
identity rule.)*

---

## What the rigor actually bought

**Every one of these was caught before a single number was published.** The instrument itself is sound: the
cadence probe measures `cycle_cost` at 355–373 ns across **three independent methods** (a direct probe, a
two-window solve, and a `ps`-based kernel-CPU check), and the six additivity locks held — **not one committed
number moved.** The Step-4 seat's audit was explicit: **no test in this slice is vacuous.**

The failure was never the tests. It was **twelve stories that nobody made me falsify**, three seams nobody
crossed, and one ratified plan that nothing enforced.

---

## Postscript — L3.C-3: the fix for these 35 defects contained ~28 more

The redesign written to close RC1–RC7 was **REJECTED by a four-seat board**, and **all four seats independently
found the same P0**: *"the pod slice's counters start at zero, therefore the absolute value IS the delta."*
Zero-start is true; **pod creation is not measurement start.** The lifetime counter would have made the
naive-cell trap a rubber stamp, falsely refused every unthrottled control, and — worst — made **every backoff
cell print "★ D13 REFUTATION CANDIDATE ★" from container start-up.** The campaign would have come home having
"refuted" a ratified §8 decision using sandbox boot.

**`bench/src/env.rs:30-35` says this will happen, in those words.** The lead had read that file, in full, in the
same session, and quoted it approvingly — then deleted the pre/post delta machinery that exists to prevent it, in
order to fix a *keying* bug inside it. **Mechanism-deletion dressed as root-cause analysis.**

Two findings outlived the bug:
* **A repo-wide doctrine was FALSE.** Three files asserted that removing `#[serde(default)]` makes a missing key
  a parse error. **It does not, for any `Option<T>` — with or without the attribute.** The one time the rule
  appeared to hold, it held by accident. ⇒ **rule 5 now reads: an evidence field must not be an `Option`;** it is
  a non-defaulting tagged enum that names its states.
* **RC8** (above) — named by the Step-4 seat, and it is the answer to the operator's question *"find our
  weaknesses in implementation **or planning**."* It is a planning hole, not a coding one.
