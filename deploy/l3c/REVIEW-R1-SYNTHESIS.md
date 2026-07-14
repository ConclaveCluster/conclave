# L3.C-3 — review board R1. VERDICT: **REJECT.** The redesign is wrong at its core.

Four seats (cloud/D11, security, drift, process), each read the M9 evidence, the redesign, the gate, and the
manifests independently. **All four found the same P0, and it is the redesign's central claim.**

---

## ★ THE FATAL ERROR — and it was documented in the code I had just read ★

> **C1 claimed: "a pod slice is created fresh per pod and its counters start at zero ⇒ the absolute value IS
> the delta."**
>
> **Zero-start is TRUE. "Therefore absolute = delta" is FALSE.**
> **Pod creation is not measurement start.**

The pod slice's counters run from **pod creation**: pause setup, image start, dynamic linking, the 64 MiB log
allocation, `tcp-echo` spawn, the session cell's 30 s connect-retry — **and, under gVisor, the sentry + gofer
boot**, which burns well over 50 ms of CPU inside a 100 ms period. **Every gVisor cell at cpu=0.5 throttles
during boot, before the duty loop starts.**

`bench/src/env.rs:30-35` — a file I read **in full**, in this session, and quoted approvingly — says exactly this:

> *"if the artifact carried the LIFETIME counter, every cell would look like the quota bit it during the
> MEASUREMENT, **the naive-cell trap would never fire, and the authenticity gate would become a rubber stamp
> while still looking green**."*

I deleted the pre/post delta machinery **that exists precisely to prevent this**, to fix a *keying* bug in it
(P0-4's stale `.pre` file). That is mechanism-deletion dressed as root-cause analysis.

### What it would have published

| cell class | what boot-throttling does | outcome |
|---|---|---|
| `expect=yes` (tight-quota spin) | `nr_throttled > 0` guaranteed by boot alone | **the naive-cell trap becomes a rubber stamp** — it can no longer fire, whatever the loop did |
| `expect=no` (the 2.0/3.0 controls) | boot throttles ⇒ "CONTAMINATED CONTROL" | **the unthrottled reference is REFUSED** — the thing that separates venue cost from quota cost |
| `expect=open` (**every backoff cell — D13's question**) | boot throttles ≥1 period; the gate tests a *boolean* | **prints "★ D13 REFUTATION CANDIDATE ★" and PUBLISHES.** The campaign comes home having "refuted" a ratified §8 decision **using container start-up.** |
| the conservation identity | `wall_ns` = the 20 s window, `cpu_ns`/`throttled_ns` = the pod's whole life | residual goes **NEGATIVE** (≈ −1e9…−4e9 ns on M9's own numbers) — "we burned more CPU than wall time elapsed", which our own disclosure tells the operator to read as *the sentry burning CPU on our behalf*. **A fabricated finding, in the number DEBT-7 consumes.** |

The drift seat wrote the ratio: `host_cpu_cycle_cost = U_pod/I = c_true + E/I`. The error is an additive
ns/iteration offset **inversely proportional to iteration count** — and `I` is smallest **exactly on the backoff
arm, where D13's verdict is decided**:

| 20 s cadence cell | iterations | offset (runc, E≈0.1 CPU-s) | offset (gVisor, E≈1.0) |
|---|---|---|---|
| spin (c≈363 ns) | 5.5e7 | +0.5 % — noise | +5 % |
| **backoff** | 1.9e4 | **+206 %** | **+2 056 %** |

And the margin moves the **unsafe** way: sentry-inclusive pod CPU publishes **3.26×** where the truth is
**1.63×** — the *identical* 2× overstatement P1-A already caught, arriving through a **different term**, and
specifically through the field DEBT-7 nominates as its *safe* escape hatch ("the kernel-derived
`cpu_cycle_cost_ns`, which is quota-invariant"). C1 makes that sentence false for every gVisor cell.

**Fix (all four seats converge):** the delta must bracket the **measurement WINDOW**, not the pod. The collector
emits a **timestamped sample series**; the subject stamps window start/end (host-observed, never the sandbox's
clock — e.g. `touch /out/<cell>.sweep-{begin,end}` on the shared hostPath, whose mtime the host kernel sets); the
gate differences the **bracketing** samples and **REFUSES if no bracketing pair exists.** Poll at ≥10 Hz — at
1 Hz the quantization is ±5 % of a 20 s window, which is material for DEBT-7.

---

## ★ THE STRUCTURAL FIX — all four seats, independently ★

**The collector must be a RUST BINARY in the gate's own crate, sharing its structs.**

The producer is bash+jq hand-assembling JSON into a Rust serde struct. **In bash, `absent`, `null`, `""` and `0`
are the same thing — the rule `absent ≠ null ≠ 0` is not expressible in the language the producer is written
in.** That seam has now produced a P0 in **two consecutive rounds**. Every collector defect in this review is a
*shell* defect.

`Dockerfile` already ships `l3c-verify` into the cell image. Ship `l3c-hostfacts` beside it, `serde_json`-emitting
the **same type** `l3c-verify` deserializes, with an injectable `--host-root` (the `env::capture(root)` pattern,
already fixture-tested). Then schema drift is a **compile error**, and a unit test feeds the **real producer's
real bytes** to the **real consumer** — CLAUDE.md rule 3, satisfied *structurally* instead of by remembering to
pay for a cluster.

---

## ★ A REPO-WIDE DOCTRINE IS FALSE (security seat) ★

The repo states in three places (`drift.rs:117-139`, `l3c-verify.rs:742-752`, `env.rs`) that removing
`#[serde(default)]` makes a missing key a parse error. **Verified against serde: it does not, for any `Option<_>`.**

| field type | missing key | explicit `null` |
|---|---|---|
| `Option<T>`, **with or without** `#[serde(default)]` | **`Ok(None)` — SILENT** | `Ok(None)` — same value |
| `T` (non-Option) | `Err("missing field")` | `Err("invalid type: null")` |
| tagged enum | `Err("missing field")` | `Err` |

**`#[serde(default)]` on an `Option` is a NO-OP.** P0-4's earlier fix worked only because `cpu_stat_delta` is
*not* an `Option`. **CLAUDE.md rule 5 needs the addendum: *an evidence field must not be an `Option`.*** It must
be a non-`Option` **tagged enum** that names its states — `Present(..) | AbsentUnderRunsc | LookupFailed{..}` —
so "the fact" and "the lookup failed" cannot collapse. The redesign's `container_cgroup: null` collapses exactly
those two, and the gate would print *"NOT-APPLICABLE (no container cgroup under runsc)"* for a **runc** cell
whose lookup merely failed — deleting the runc half's only container-level cross-check **with a message that
blames gVisor.**

---

## The other convergent P0s

1. **`nr_periods` is never checked.** The gate's whole throttle logic is `delta.nr_throttled > 0`. A fully
   **zeroed** counter block — what *any* read failure produces — publishes as *"NOT throttled — the outcome D13
   predicts"* for every backoff cell and passes every control. **A window in which zero CFS periods elapsed is a
   window that was never measured.** Fix: quota attached + `nr_periods == 0` ⇒ REFUSE; and **write the ratio** —
   disclose `nr_periods × period` against the artifact's own measured window (this independently catches the
   lifetime-vs-window bug too).
2. **C3 is unimplementable with the shipped binary.** `session_tcp.rs:415` binds `Ipv4Addr::LOCALHOST`. A
   cross-pod driver cannot reach a loopback listener; all 12 session cells would die `ECONNREFUSED` **after the
   cluster is paid for.** Needs an additive `--listen-addr` (default `127.0.0.1`, so the committed baseline path
   is byte-identical) fed the pod IP via the downward API.
3. **C3 records a pod-to-pod path under the LOOPBACK metric id.** `SESSION_TCP_METRIC = "session-tcp-rt"` is a
   compile-time constant, and PLAN's ratified rule is explicit that the differ **keys on `metric`**. And *"it
   doubles as the ratified `tcp-pod2pod-rt` cell"* is **false** — that is a **floor**, this is a **layer**, and
   `TcpProbe` has no external-peer mode at all. **The pod2pod layer would have no same-geometry floor to stand
   on**, which is the L1/L2/L3.1a gating discipline.
4. **C3 deletes the geometry control.** Moving *every* session cell to two pods makes runc-vs-gVisor clean by
   making **pod-vs-ruler unattributable** (a CNI/veth hop worth ~10–30 µs, whose coefficient **does not transfer
   across sandboxes** — under gVisor the packet goes through the sentry's userspace netstack). The confound is
   *moved, not removed.* **Fix: keep one runc single-pod session cell per quota as the GEOMETRY CONTROL.** Then
   `(runc 2-pod) − (runc 1-pod)` **measures the CNI hop**, and `(gvisor 2-pod) − (runc 2-pod)` is a clean sandbox
   delta. Cost: 3 cells.
5. **"Cells run SERIALLY — the anti-affinity enforces it" is FALSE.** The anti-affinity's `topologyKey` is
   `kubernetes.io/hostname` — it forbids two cells **per node**, not per cluster. It serialized on the **one-node
   smoke cluster**; `cluster.yaml` provisions **three**. *I promoted a venue property into a design property* —
   RC8, in the redesign written to fix RC8.
6. **RC7 is still live and the redesign is silent.** `run-matrix.sh` runs each cell **exactly once**: the
   ratified **N=3×M=3** is unimplemented, the ratified **`tcp-pod2pod-rt`** cell does not exist, and the ratified
   **cpu=3 headroom tier** is never generated (the runner's own `case` already has a dead `3` branch that reads
   as coverage). **DEBT-7 cannot close on a single draw from a lottery S0.4 measured at 5.35× spread.**
7. **No unquota'd cell exists** (`run-matrix.sh` tiers are 2/1/0.5) — so **no cell supplies DEBT-7's
   coefficient**, which P1-A requires to be the **UNQUOTA'D, CPU-derived spin `cycle_cost_ns`**. Fix: add
   `<runtime>-cpumax-cadence-spin`. ~40 s of cluster time, zero code change.
8. **`smoke.sh` fails OPEN and would print a fabricated M9 verdict.** It reads `.cpu_stat_delta.nr_throttled`,
   which the new schema renames. `jq` returns the string `null`; `[ "null" -gt 0 ]` is a bash integer error;
   **`set -e` does not fire inside an `if` condition**; the else branch runs and it prints **"❌ M9 IS LIVE."**
   *A schema mismatch manufactures the design verdict this entire redesign rests on.* The mandatory exit
   criterion is itself an unauthenticated instrument.
9. **My identity rule shipped as the fail-open INVERSE of my own design.** The design says *"**every** exe
   resolves to runsc ⇒ runsc"*; the code checks **`any` exe matches the app ⇒ runc, FIRST**. A cgroup holding
   both a runsc proc and an app proc classifies as **runc** — mis-labelling a gVisor cell, the exact defect
   `comm` already caused once. Fix: **check `runsc` first.** (One line.)

---

## ★ RC8 — THE UNAUTHENTICATED INSTRUMENT (the root cause RC1–RC7 does not name) ★

> **A null result from a probe that has never produced a positive is not a fact — it is the probe's silence.**

RC1–RC7 each bind an **artifact under test** (code, a gate, a manifest, a plan). **Nothing binds the operator's
own investigation — the shell in which the facts that become premises are established.** The slice's founding
axiom is *"a measurement that cannot prove its environment is not evidence, it is a label."* **We never applied
it to the measurements we make about the environment itself.** `l3c-verify` authenticates numbers. **Nothing
authenticates facts.**

Three sub-mechanisms — and every one of my six errors this session is one of them:

1. **TOOL ABSENCE** — the binary isn't there; `127` + `2>/dev/null` ⇒ empty. → the `find` errors (3 false "no
   cgroup" verdicts), the false "crictl is absent" claim.
2. **VISIBILITY ABSENCE** — the namespace/mount isn't there (`hostPID`, `/sys` is not recursive) ⇒ empty. → the
   `/proc` reads that defaulted to `runc`.
3. **FIELD INFIDELITY** — the field read is not the field that identifies the thing. **`comm` is a 15-char,
   process-controlled string; gVisor's sentry sets it to literally `exe`.** → a real gVisor cell labelled `runc`.
   *This is not absence at all — it is misleading evidence, and no fixture can catch it.*

**The amplifier that makes it lethal: the failure is DIRECTIONAL.** An unauthenticated probe fails toward
*"nothing is there"* / *"it's the default"* — and **a null is exactly the shape of a design conclusion.** "No
cgroup exists" ⇒ *redesign the matrix.* "It's runc" ⇒ *the gVisor arm is fine.* "crictl is absent" ⇒ *drop
crictl.* **RC8 does not produce a wrong number. It produces a wrong DECISION — and the decision then rewrites
the code the other seven rules guard.** That is why it outranks them.

### The forcing functions (mechanisms, not exhortations)

* **FF1 — THE POSITIVE CONTROL IS PART OF THE PROBE.** A shared `probe.sh` preamble, sourced by the collector
  *and by every ad-hoc debug invocation*: `require_tool`, `require_host_pid` (`readlink /proc/1/exe` must be the
  **host's** init), `require_cgroupfs`. **`2>/dev/null` and `|| true` are FORBIDDEN on any command whose output
  becomes evidence — and that is a greppable lint.** Tested: run it with `find` off `PATH` ⇒ must exit non-zero
  naming the tool.
* **FF2 — THE DIFFERENTIAL CONTROL FOR ANY DISCRIMINATOR.** *(This is the one that kills `comm`, which no fixture
  can.)* A probe that **assigns a label** is trusted only if, **in the same run**, it returns **different answers
  on both arms of a known-different pair.** One runc pod + one gVisor pod ⇒ assert `identity(runc)=="runc" &&
  identity(gvisor)=="runsc"`. **The `comm`-grep probe returns "runc" for both and fails this in one second.** A
  hand-written fixture, a single-arm run, and a code review all missed it.
* **FF3 — THE EVIDENCE TRANSCRIPT.** No factual claim enters a durable artifact without a committed transcript
  of **the exact command, its EXIT STATUS, and its raw output.** A claim of **absence** additionally requires the
  **positive-control transcript from the same context.** Enforced **by review today; by `just test` once M1
  lands** (as of R2 nothing reads `evidence/` — corrected from a false "Enforced in `just test`"). *"crictl does not exist" could
  not have been written — its transcript would have shown `exit=127`.* **`/app/floor` would have failed this
  test today.**
* **FF4 — CLOSE THE WORKFLOW HOLE (the planning weakness).** The adversarial loop has steps for **code** (1 →
  4.7) and **no step for fact intake**. Add **Step 0.5 — FACT INTAKE**, reviewed by the same seats. **The
  category "ad-hoc operator shell" must cease to exist as a producer of facts.** Plus a tripwire: **a RETRACTION
  in a durable evidence doc is a TRIPPED WIRE** — it means an unauthenticated instrument produced a premise.
  *`M9-EVIDENCE.md` now carries two.*
* **FF5 — THE RECURSION CLOSER.** The smoke becomes the **instrument's own gate**: for each geometry, the
  collector's **real output** must PUBLISH the honest label **and** REFUSE a deliberately mislabelled copy of the
  same bytes, and the identity probe must **discriminate** the two runtimes. It emits `PREFLIGHT-OK` (git SHA +
  image digest + every verdict), and **`run-matrix.sh` refuses to start without it.** *The first mechanism in
  this slice that authenticates the authenticator.*

---

## What HELD (the seats were asked to say)

* **The M9 verdict itself is sound** — pod-level enforcement under runsc, unlimited sandbox scope inside a
  quota'd pod slice, measured not read. Consistent with cgroup-v2 hierarchical semantics on AL2023.
* **`/proc/<pid>/exe` over `comm` is the right field for the right reason.** The security seat tried to forge
  both directions and **could not**: a sandboxed process has no host exe, and `exe` is a kernel-maintained
  dentry link the target cannot set (unlike `comm`, settable via `prctl`). Harden with an inode compare; the
  direction is right.
* **The gate's `ExpectThrottle` asymmetry** (gate where the outcome is physics; disclose where it is the
  hypothesis) was attacked hard by two seats and **held**. Every defeat they found routes through the
  **counters**, never the logic — which is exactly why the counter bugs are P0.
* **The fail-closed posture holds everywhere it was probed** — unreadable artifact, unreadable facts, unparseable
  label, unrecognised handler, junk curve elements, a self-truncated cell: all REFUSE.
* **The positive-control preamble I added to the new collector** is *"the correct generalization of the find-127
  lesson"* — keep it, and make it FF1.
