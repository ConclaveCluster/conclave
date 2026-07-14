# L3.C-3 REDESIGN — Step-4.5 review (get-out-the-way / drift seat, I OWN THE DRIFT NUMBER)

Reviewed: `deploy/l3c/L3C-3-REDESIGN.md` (the proposal) against `deploy/l3c/M9-EVIDENCE.md`, `PLAN.md`
(L3.C M1–M20 + the DEBT-7 ledger row), `CLAUDE.md` §"measurement-integrity rules",
`bench/src/probes/cadence.rs`, `bench/src/bin/l3c-verify.rs`, `bench/src/env.rs`, `bench/src/bin/floor.rs`,
`deploy/l3c/{run-matrix.sh,pod-single.yaml,pod-session.yaml,hostfacts-collector.yaml}`,
`bench/baselines/ENVELOPE.md` §1d.

**Verdict: 6 × P0, 7 × P1, 3 × P2.** The redesign is right about the physics it measured (M9 is solid work)
and wrong about one unexamined step, from which four of the six P0s fall out: **"the pod slice's counters
start at zero" is TRUE; "therefore the absolute value IS the measurement window's delta" is FALSE.** Pod
creation is not measurement start. Nothing in the gate compares the window the numerator covers with the
window the denominator covers — so the error is invisible to every check in the slice.

I ran the ratios first, per CLAUDE.md rule 1. They are in §0 below; every finding cites one.

---

## 0. THE RATIOS I WROTE (whatever cancels is what the check is blind to)

Notation for one cadence cell: `I` = duty-loop iterations (`clock_reads × CLOCK_REFRESH_CYCLES`, the
SUBJECT's own count); `W` = `wall_ns` (the SUBJECT's `Instant`, spanning **only** the duty-loop run,
`cadence.rs:304,336`); `U_x` = `usage_usec × 1000` from cgroup `x`; `c_true` = the loop's real ns/iteration.

### RATIO A — what C1 does to `cpu_cycle_cost_ns` (the second witness)

```
host_cpu_cycle_cost_ns = U_pod / I                      (l3c-verify.rs:648-650)
U_pod(C1, absolute over POD LIFETIME) = U_loop + E ,    E = pod-start CPU not in the window
                                                          (pause + app exec + socket setup +
                                                           gVisor sentry/gofer BOOT + post-run write)
⇒ host_cpu_cycle_cost_ns = c_true + (E / I)             ← an ADDITIVE ns/iteration offset,
                                                           inversely proportional to I
```

`I` is set by the idle strategy, and it is smallest **exactly on the arm where D13's verdict is decided**:

| cell (20 s window) | I | offset, runc (E≈0.1 CPU-s) | offset, gVisor (E≈1.0 CPU-s) |
|---|---|---|---|
| spin, generous (c≈363 ns) | 5.51e7 | +1.8 ns = **+0.5 %** (noise) | +18 ns = **+5 %** |
| spin @0.5 (wall c≈726 ns) | 2.76e7 | +3.6 ns = **+0.5 %** (noise) | +36 ns = **+5 %** |
| **backoff** (≈19 reads ⇒ I = 19,456; PLAN M16) | 1.9e4 | **+5,140 ns = +206 %** | **+51,398 ns = +2,056 %** |

**The backoff arm's kernel witness becomes 2×–20× fiction under C1.** Not noise: a category error.

### RATIO B — the DEBT-7 margin (why the error is in the UNSAFE direction)

```
margin = c_meas / c_crit ,  c_crit = 223 ns   (PLAN DEBT-7(c))
```

| `c_meas` source | margin published | status |
|---|---|---|
| unquota'd spin `cycle_cost_ns` = 363 ns | **1.63×** | ✅ DEBT-7's true coefficient (P1-A) |
| quota'd WALL-derived = 726 ns | 3.26× | ❌ the trap P1-A already named |
| **pod-cgroup CPU-derived under gVisor**, if sentry ≈ app (363+363) | **3.26×** | ❌ **NEW trap, created by C1** |

C1 reproduces P1-A's exact 2× overstatement **through a different term** — and it does so via the very field
DEBT-7 nominates as the *safe* escape hatch: *"or, equivalently, the quota'd cell's KERNEL-derived
`cpu_cycle_cost_ns`, which is quota-invariant."* Under C1 that field is no longer the loop's cost.

### RATIO C — the runc PAUSE container, quantified (the question the redesign asked)

`/pause` execs, calls `pause(2)`, blocks forever: **1–5 ms of CPU, once**, then never scheduled again.

| cell | numerator `U_loop` | pause share |
|---|---|---|
| spin | ≈10 CPU-s | **0.05 % — NOISE** |
| backoff | ≈0.1 CPU-s | **5 % — BIAS, at the identity tolerance** (`IDENTITY_TOLERANCE_PERCENT = 5`) |
| `nr_throttled` | 5 ms ≪ the 50 ms budget of one 100 ms period | cannot throttle: **NOISE** |

**Answer: the pause container is noise. The redesign asked about the wrong container.** The bias is the
app's own startup and — dominantly — **the gVisor sandbox BOOT** (10 runsc procs, Go runtime + netstack +
gofer, per M9-EVIDENCE:26/92), which C1 folds into the numerator with no way to see it.

### RATIO D — does the host witness identity still close?

```
in_pod_cpu_cycle_cost / cycle_cost  =  (U_in/I) / (W/I)  =  U_in / W          ← I CANCELS
host_cpu_cycle_cost   / cycle_cost  =  U_pod / W
```

**It "closes" — because it is a TAUTOLOGY, not a check.** `I` cancels (cadence.rs:182-183 says so, and is
right). What the algebra also shows, and nobody wrote: after C1 the numerator is *pod-scoped, lifetime-long*
and the denominator is *container-scoped, window-long*. **The identity is mathematically invariant to both
substitutions C1 makes.** A check sourced from two different intervals cannot see that they are two
different intervals. That is CLAUDE.md rule 1, one level down from where it was earned.

---

## P0-1 — C1 does not delete the pre/post machinery; it deletes the measurement WINDOW

**Confidence: CONFIRMED.**
**Location:** `L3C-3-REDESIGN.md:29` — *"**deleted.** A pod slice is created fresh per pod and its counters
start at zero ⇒ **the absolute value IS the delta.**"*; `M9-EVIDENCE.md:82-84` (same claim).
**Category:** Measurement / Drift.

**Root cause.** Two different propositions, silently merged:
1. *"The pod slice's counters start at zero at pod creation."* — **TRUE** (a fresh slice per pod UID).
2. *"Therefore the absolute value is the delta across the measurement window."* — **FALSE.** The window
   begins when `measure_idle_cadence` takes `started = Instant::now()` (`cadence.rs:304`) or when the sweep
   starts, both of which are **after** sandbox boot, pause exec, image entrypoint, process exec, log
   allocation, and socket setup. The in-pod capture gets this right by construction (`floor.rs:106` takes
   `pre` at process start; `env::facts` differences `post - pre`, `env.rs:127-138`). The host capture, post-C1,
   does not.

**Trace.** `hostfacts-collector.yaml:122-140` currently writes `nr_periods/nr_throttled/throttled_usec/usage_usec`
as `post − pre`, keyed by container id, with the rationale stated at line 114-121 and again in
`l3c-verify.rs:760-763`: *"a container that throttled during start-up must not look like the quota bit it
during the MEASUREMENT."* C1 removes that scoping and keeps the consumers unchanged
(`l3c-verify.rs:422-423` `let delta = host.cpu_stat_delta; let throttled = delta.nr_throttled > 0;`).

**Concrete failure scenario, with the arithmetic — a FABRICATED D13 REFUTATION.**
Cell `gvisor-cpu0.5-cadence-backoff`. The parked duty loop never exhausts its quota — D13's prediction, and
the cell exists to test it. But the pod's *boot* runs 10 runsc processes (sentry + gofer + Go runtime +
netstack init, M9-EVIDENCE:26/92) inside a slice budgeted **50 ms of CPU per 100 ms period**. Boot demands
far more than 50 ms in at least one period ⇒ `nr_throttled ≥ 1`. The gate tests a boolean, not a rate
(`l3c-verify.rs:423`), so **one** boot period is enough. `ExpectThrottle::Open` then prints:

> `NOTE throttling: ★ D13 REFUTATION CANDIDATE ★ — this BACKOFF cell was throttled by the HOST` (l3c-verify.rs:467-474)

**D13 — the product's default idle strategy — "refuted" by container startup**, published green, on an
authentic, gate-approved artifact. And the refusal path cannot save us: `open` never refuses, correctly
(CLAUDE.md rule 6 — gating there would delete a real refutation). The gate is not the defence here; the
window is.
Symmetrically, at the generous tier `ExpectThrottle::No` refuses on the same boot period —
`"A CONTAMINATED CONTROL … something else was running in it"` (l3c-verify.rs:454-464) — killing the very
control that separates venue cost from quota cost. **The same root cause fabricates a refutation in one arm
and destroys the control in the other.**

Plus RATIO A: the backoff arm's `cpu_cycle_cost_ns` is inflated **+206 % (runc) / +2,056 % (gVisor)**, and
the conservation identity (`residual = W − U − Th`, `cadence.rs:231`) goes negative by `−(E + Th_boot)`,
which for gVisor exceeds the 5 % tolerance ⇒ `identity_closes = false` on a perfectly clean loop. Our own
docs instruct the reader to interpret that as *"a sandbox burning CPU on our behalf"* — **hypothesis-(b)
evidence manufactured by container boot** (cadence.rs:216-219, PLAN M8(iv)).

**Counter-evidence considered.** *Is the window ≈ the pod lifetime, so the error is small?* Only for the
SPIN arm (RATIO A: +0.5 % runc). It is false by 2–20× exactly where it matters. *Does the polling
granularity save it?* No — it makes it worse at the other end: the last poll can be up to 1 s before the app
exits, so the final ~5 % of a 20 s window's CPU is also missing (P2-1). *Does `valid`/`--expect-cell` catch
it?* No: both files are authentic, from the same run, and the cell measured what it was asked to.

**Fix.** Scope the host counters to the measurement window, and keep the boot cost as its own (genuinely
interesting) D16 number:
1. The cell writes two markers on the shared hostPath — `/out/<cell>.window.begin` immediately before the
   sweep/loop, `/out/<cell>.window.end` immediately after (one `touch` each; the hostPath is already mounted
   and the collector already reads `/out`, `hostfacts-collector.yaml:152-154`).
2. The collector (already a 1 Hz poller) snapshots the **pod slice** at the first poll after each marker and
   emits `pod_cgroup.cpu_stat_window` = post − pre, **plus** `pod_cgroup.cpu_stat_lifetime` (absolute) and
   `pod_cgroup.cpu_stat_boot` = pre (the sandbox's cost to exist — a D16 headline in its own right).
3. The gate's throttle evidence and `host_witness` consume **`cpu_stat_window`**. A missing marker ⇒
   **REFUSE** (fail-closed; never silently fall back to the absolute).
4. Poll at 10 Hz so the window edges quantize to ±0.1 s (±0.5 % of a 20 s cadence window) and DISCLOSE that
   quantization next to the number.
**Confirming measurement:** on the smoke box, a `runc-cpumax-cadence-spin` cell must satisfy
`|cpu_stat_window.usage_usec × 1000 / I − in_pod cpu_cycle_cost_ns| / c < 1 %` — the host and the container
must agree on the loop's cost to within the polling quantization. If they do not, the window is still wrong.

---

## P0-2 — the pod cgroup's `usage_usec` is NOT the loop's CPU under gVisor; one field, two consumers, opposite requirements

**Confidence: CONFIRMED.**
**Location:** `L3C-3-REDESIGN.md:64-66` — *"the **host witness** (`usage_usec/wall_ns`) uses the POD cgroup.
Under gVisor that includes the sentry's syscall-interposition CPU — which is **correct**: that CPU *is* part
of what a duty cycle costs under gVisor, and characterizing it is the entire point of D16."*
**Category:** Drift / Measurement.

**The claim is TRUE for D16 and FALSE for DEBT-7 — and they read the same field.**

* **D16 asks:** *what does a duty cycle cost in this venue?* Sentry CPU is part of the answer. The redesign
  is right.
* **DEBT-7 asks:** *how often does the node's duty loop read the clock?* Its coefficient is `cycle_cost` =
  the **loop's** iteration cost, and the margin is `c_meas / 223 ns`. Sentry CPU **does not slow the loop's
  iteration rate in proportion to the CPU it burns** — it is charged to the same cgroup but is partly
  concurrent (the sentry's task goroutines run on other cores when the quota allows). So adding it to the
  numerator inflates `c_meas` **without** the loop actually having become that slow.

RATIO B: if the sentry costs about what the app costs on a recv-dominated loop (the entire premise of
hypothesis (b)), `c_meas` = 726 ns ⇒ a reader computes **3.26×** where the truth is **1.63×** — the *exact*
2× overstatement, in the *exact* unsafe direction, that PLAN's DEBT-7 row (P1-A) was written to prevent.
**C1 re-opens P1-A through the escape hatch P1-A itself prescribes:** *"USE the unquota'd spin figure — or,
equivalently, the quota'd cell's KERNEL-derived `cpu_cycle_cost_ns`, which is quota-invariant."* Post-C1
that sentence is false for every gVisor cell, and the redesign does not retract it.

**Trace (the gVisor half has NO app-attributable CPU figure at all, anywhere).**
- in-pod: gVisor's cgroupfs is v1-only ⇒ `env::capture` finds nothing ⇒ `EnvFacts::default()` ⇒
  `cpu_stat_delta = None` ⇒ `kernel_witness` returns `ABSENT` (`cadence.rs:220-222`) ⇒ the artifact's
  `cpu_cycle_cost_ns` is `null` on **every gVisor cadence cell**. (l3c-verify.rs:358-366 documents the
  absence and notes it, correctly.)
- host, post-C1: pod-scoped ⇒ sentry-inclusive.
⇒ **There is no gVisor number that means "the loop's ns/iteration".** That is fine — it may be genuinely
unobservable from the host (the app is invisible: M9-EVIDENCE:92) — but it must be SAID, not left for a
reader to divide.

**Counter-evidence considered.** *Is the sentry's CPU per-iteration attributable, so `c_app + s` is a
legitimate "cost of a duty cycle under gVisor"?* Yes — for D16's venue characterization. It is still the
wrong number for DEBT-7's margin, and nothing in the artifact or the gate distinguishes them.

**Fix.**
1. **Name the two numbers apart in the schema** so a reader cannot take the wrong one:
   `pod_cpu_cycle_cost_ns` (venue-inclusive; D16's number) and `app_cpu_cycle_cost_ns` (the loop's; from the
   **container** cgroup, window-scoped). Under gVisor `app_cpu_cycle_cost_ns` is **`null` — a FACT, not a
   zero** (CLAUDE.md rule 5), and the gate must print *"no app-attributable CPU exists under runsc: the app
   is invisible to the host kernel (M9). DEBT-7's coefficient CANNOT come from this cell."*
2. **DEBT-7's coefficient is declared, in the artifact and in ENVELOPE §1d, to come from the runc,
   un-throttled, SPIN cadence cell** — the only cell where wall ≈ CPU ≈ the loop.
3. Add the sharp free prediction DEBT-7 already asks for, as an executable disclosure: under runc @0.5,
   `app_cpu_cycle_cost_ns` must land back on the un-throttled ≈363 ns. M9 already saw this shape
   (646 wall / 323 cpu). If it does not, something is wrong that no other check catches.

---

## P0-3 — there is NO unquota'd cell in the matrix, and after the redesign no cell is NAMED as DEBT-7's coefficient

**Confidence: CONFIRMED.**
**Location:** `run-matrix.sh:145` — `for CPU in 2 1 0.5; do`. There is no `max` tier anywhere in
`deploy/l3c/`. `L3C-3-REDESIGN.md` names no cell as DEBT-7's source.
**Category:** Measurement / Drift. **This is the P0 my brief pre-registered:** *"Which cell, exactly,
supplies DEBT-7's coefficient after this redesign… If the redesign makes that cell ambiguous or removes it,
that is a P0."*

**Root cause.** P1-A binds DEBT-7 to the **UNQUOTA'D, isolated, SPIN** `cycle_cost_ns`. The matrix's most
generous tier is `cpu=2` — a *quota* that a single spin thread happens not to exhaust **under runc**. That
is an *inference from physics*, not a measurement, and under gVisor it is **not even true** (P0-5). So:
- The closest cell is `runc-cpu2-cadence-spin`, and it is fit for purpose **only if** it in fact never
  throttled — which the gate does check (`ExpectThrottle::No`) — **and** only after P0-1's window fix.
- No document says so. A reader closing DEBT-7 six months from now sees 12 published `cadence` cells, each
  with a `valid:true`, gate-PUBLISHED `cycle_cost_ns`, **none of them marked** as *the* one.
  `gvisor-cpu0.5-cadence-spin`'s figure is equally authentic and yields **3.26×** (RATIO B).

**Fix — one cell, ~40 s, and it discharges three problems at once.**
Add `<runtime>-cpumax-cadence-spin` (2 cells: runc + gVisor; single-container; no pacer):
* it is **DEBT-7's coefficient**, literally UNQUOTA'D and SPIN, with no quota-inflation ambiguity and no
  reliance on the CPU-derived fallback C1 breaks;
* its `usage_usec / wall_ns` is **the sentry's true CPU demand per duty cycle** — the number that should set
  the "generous" tier by MEASUREMENT instead of by assumption (P0-5), and a first-class hypothesis-(b) result;
* **zero code change**: `label_millicpu("max") → Ok(None)` (`env.rs:227-230`) and
  `quota_millicpu("max …") → None` (`env.rs:207-212`) already agree ⇒ the `(None, None)` arm at
  `l3c-verify.rs:405` passes; `--label-expect-throttle no` is correct **physics for any runtime** (an
  unquota'd cgroup cannot throttle: `nr_throttled` MUST be 0).
* ⚠ it is **Burstable**, not Guaranteed ⇒ its cgroup path is `kubepods-burstable-pod<uid>.slice` — see P1-2.
**Confirming measurement:** `runc-cpumax-cadence-spin.cycle_cost_ns` must land within D4's 2× of the dev
box's 355–373 ns. If it does, the instrument is sound in the venue and DEBT-7 closes on it. If it does not,
**that is the finding**, and it is exactly the in-venue control PLAN M8 says resolves the
"instrument broken vs gVisor slow" ambiguity.

---

## P0-4 — C3 changes the measured PATH but not the METRIC NAME: a pod2pod curve published as `session-tcp-rt`

**Confidence: CONFIRMED.**
**Location:** `L3C-3-REDESIGN.md:75-77` — *"Every session cell becomes TWO PODS … connected by pod IP …
it doubles as the ratified `tcp-pod2pod-rt` cell."*
**Category:** Measurement (D3: every figure names its harness / no mislabelled numbers).

**Root cause — three defects in one sentence.**

**(a) The metric name is a lie after C3.** The `session` probe stamps `metric: "session-tcp-rt"` — the same
id as the **committed loopback baseline** `bench/baselines/session-tcp-rt.json`. After C3 the measured path
is driver-pod → veth → host root netns → veth → node-pod. PLAN's own ratification says this explicitly:
*"one **same-node pod-to-pod** variant under a **NEW metric name `tcp-pod2pod-rt`** (it is NOT loopback —
never record it under `tcp-loopback-rt`, the differ keys on `metric`)"* (PLAN:8). C3 applies the CNI hop to
the session cells and **leaves the metric id alone**, defeating that guard for the one metric that carries
the product's client edge. This is the S0.3 failure class verbatim: *a RAM number labelled EBS.*

**(b) Hypothesis (b) stops being attributable — with numbers.** The committed `tcp-loopback-rt` p99.9 at
10k is **13.72 → 14.27 µs** (PLAN L3.0). A same-node CNI/veth hop adds a full device-layer traversal each
way (two veths + host routing + netfilter hooks), landing pod2pod plausibly in the **25–45 µs** band — a
**2–3× shift on the transport term**. Hypothesis (b)'s predicted gVisor-netstack effect is itself *"a small
multiple"* on the same term (PLAN M14). **Two same-order terms, one measurement, no floor at the new
geometry ⇒ not attributable.** Meanwhile the `tcp` cell stays single-pod loopback, so `session − tcp` is no
longer layer-minus-floor: it now contains an unmeasured network hop. `drift::compose_prior` (the L3.1a
recomposed-prior basis, SPEC D5) would Σ-compose a **loopback** floor under a **pod2pod** layer.

**(c) "It doubles as the `tcp-pod2pod-rt` cell" is FALSE.** `tcp-pod2pod-rt` is a **transport FLOOR**
(the `tcp` probe: an 8-byte token against `tcp-echo`). A `session` cell measures the **full command layer**
(framing + auth + log + apply + egress) and emits `session-tcp-rt`. One cannot be the other. The redesign
"delivers" a ratified cell by relabelling a different measurement.

**Counter-evidence considered.** *L3.C is non-gating, so no `just ci` line breaks.* Correct — and
irrelevant. §1d's entire deliverable IS a container-vs-D10-rig delta on these metrics; publishing it with a
silent extra network hop is a fabricated attribution, and the artifact would sit in the repo under a metric
id the differ keys on. *Is pod2pod more product-faithful?* **Yes — and that is a real argument for the
geometry.** It is not an argument for keeping the loopback metric's name.

**Fix.**
1. A `floor --geometry {loopback|pod2pod}` flag (validated enum, never free text) that (i) stamps the
   geometry into provenance and (ii) selects the metric id: `session-tcp-rt` | **`session-pod2pod-rt`**.
2. **Run the `tcp` probe two-pod as well** — that IS the ratified `tcp-pod2pod-rt` floor — so the new
   geometry has a floor to attribute against, on both runtimes.
3. Keep ONE single-pod `session` cell per runtime at the generous tier as the **geometry control**
   (loopback vs pod2pod, sandbox held fixed). Without it the CNI term is never isolated and C3 has traded a
   sandbox/geometry confound for a venue/geometry confound.
**Confirming measurement:** `session-pod2pod-rt − tcp-pod2pod-rt` (runc) must reproduce the loopback
`session-tcp-rt − tcp-loopback-rt` layer cost within D4's 2×. If it does, the layer is attributable and the
delta is the CNI hop. That is the number ENVELOPE §1d should publish.

---

## P0-5 — `ExpectThrottle::No` is "PHYSICS" only under runc: C1 makes the gVisor control cells refusable by hypothesis (b) itself

**Confidence: CONFIRMED (mechanism); LIKELY (that it fires at cpu=2).**
**Location:** `l3c-verify.rs:242-246` — *"NOT throttling is expected PHYSICS: a 2.0 quota cannot throttle one
spinning thread"*; `l3c-verify.rs:454-464` (the refusal); `run-matrix.sh:79-87` (`generous ⇒ expect=no`,
applied identically to both runtimes).
**Category:** Measurement / Drift. **This is the answer to the redesign's own standing question:
"WHICH LEGITIMATE EXPERIMENT DOES THIS DESIGN FORBID?"**

**Root cause.** The physics claim is *"one thread cannot exhaust two CPUs."* Under C1 the accounting subject
is the **pod** cgroup, which under gVisor contains **the app thread + the sentry + the gofer** (M9-EVIDENCE:26
— ten runsc processes in one sandbox scope inside the pod slice). PLAN M20 says it outright:
*"The one spinner that can NEVER be evicted: the gVisor SENTRY, which burns CPU on the app's behalf INSIDE
the pod cgroup."* A recv-dominated duty loop (the cadence probe IS one non-blocking recv, `cadence.rs:24-25`)
drives one sentry syscall per iteration. If the sentry costs ~what the app costs — **the premise of
hypothesis (b)** — demand is ~2.0 CPU at a 2.0 quota, i.e. **at quota, not under it.**

**Failure scenario.** `gvisor-cpu2-cadence-spin` throttles for a few periods. Pre-registered `expect=no` ⇒
`l3c-verify` REFUSES with *"A CONTAMINATED CONTROL … something else was running in it."* **Something else
WAS running in it: the Sentry — which is the finding, not a fault.** The gate deletes hypothesis (b)'s
CPU-side evidence and takes the gVisor reference tier with it (the tier that separates venue cost from quota
cost for the whole gVisor half). Same guard, same wording, **opposite epistemic status by runtime** — the
exact asymmetry CLAUDE.md rule 6 was earned on, recurring one dimension over (runtime instead of idle).

**Counter-evidence considered.** *Was this already live pre-C1?* No — pre-C1 the collector looked for the
*container's* cgroup, which does not exist under gVisor (M9-EVIDENCE:17), so the gVisor cells never reached
this check at all. **C1 is what makes it live**, and it does so without re-deriving the pre-registration.

**Fix.**
1. **Measure the sentry's demand, do not assume it away**: the `gvisor-cpumax-cadence-spin` cell from P0-3
   gives `usage_usec / wall_ns` = the CPU a gVisor duty loop actually wants. Set the gVisor "generous" tier
   from that number (ceil to the next 0.5 with headroom), in the SMOKE run, before the matrix.
2. Make the physics claim runtime-aware where it is not physics: for a **runsc** spin cell, "did not
   throttle" is physics only if the quota exceeds the *measured* sandbox+app demand. Until that is measured,
   the honest pre-registration for `gvisor-cpu2-*-spin` is not `no`. Since `open` is (correctly) refused for
   spin cells (`l3c-verify.rs:870-877`), the clean route is (1) — **raise the tier on the measurement**, so
   `no` becomes true physics again. Do not relax the guard.

---

## P0-6 — M20's ratified fix is NOT in `run-matrix.sh`, and C4 rewrites that script without restoring it

**Confidence: CONFIRMED.**
**Location:** `run-matrix.sh:145` (`for CPU in 2 1 0.5`) with `ring`/`framed`/`tcp` at :199-206 and `log` at
:177-183 **inside that loop**. PLAN M20 (ratified): *"**FIX: in-process sweep probes (ring/framed/log/tcp)
run ONLY at the generous tier — and that tier is 3.0, NOT 2.0**"* and the durable ladder rule
*"**THE PACER LIVES OUTSIDE THE SUBJECT'S CGROUP, OR THE CELL DOES NOT RUN**"* (= CLAUDE.md rule 4).
`L3C-3-REDESIGN.md` C4 rewrites `run-matrix.sh` and does not mention M20. There is **no 3.0 tier anywhere**
(the `case` at run-matrix.sh:80 anticipates `3|3.0` — a tier the script never generates: a dead branch is
the tell).
**Category:** Drift / Measurement. **CLAUDE.md rule 7 verbatim** — a ratified PLAN parameter with no
executable oracle asserting it.

**Failure scenario (M20's own, still live).** `runc-cpu0.5-log-backoff`: the node parks (≈1 % CPU of real
work) but the harness pacer **busy-spins** (`harness.rs:159-164`) in the **same cgroup**, exhausting the 0.5
quota. The cell reports *"backoff p99.9 ≈ 50 ms under quota"* ⇒ **a FALSE REFUTATION of D13's product
default, published with a green gate** — because `expect=open` for backoff never refuses (correctly), and
AC7's sustain check is aggregate (`n / last_completion`, harness.rs:289-303), so an open-loop pacer that
fires its backlog after each ~100 ms stall still achieves ~99.5 % of offered ⇒ **RUN VALID with a plausible
curve.** This is the *second* independent route to a fabricated D13 refutation in this design (P0-1 is the
first, via boot throttling). Both land on the same arm.

**Counter-evidence considered.** *Does the pod-level accounting change this?* No — it makes it worse: the
pacer and the node were always in one cgroup for the in-process probes; C1 merely makes the shared usage the
authoritative number. *Is it out of scope for the redesign?* The redesign rewrites the matrix script and is
the last document before the spend. A ratified BLOCKER-class fix that the rewrite does not carry will not be
carried by anything.

**Fix.** In the rewritten `run-matrix.sh`: `ring`/`framed`/`log`/`tcp` run **only** at the generous tier
(sized by measurement per P0-5, ≥3.0 on the 4-vCPU box), pre-registered `--label-expect-throttle no`; the
tight-quota D13 evidence comes **only** from the two-pod `session` cells (pacer in a different pod ⇒ a
different cgroup ⇒ the ladder rule satisfied by construction) and the pacer-free `cadence` cells. Assert it
executably: the script must fail if any in-process probe is emitted at a tier below the measured generous
one.

---

## P0-7 — N=1: the redesign leaves the ratified N=3 × M=3 reduction unimplemented, and DEBT-7 cannot close on a single draw

**Confidence: CONFIRMED.**
**Location:** `run-matrix.sh:143-209` — each cell runs exactly once. PLAN M14: *"the operator-ratified
N=3×M=3 reduction AND the pod2pod cell are SILENTLY MISSING — every number would be a SINGLE DRAW from a
placement lottery S0.4 measured at up to **5.35× across boxes**."* `L3C-3-REDESIGN.md` does not mention it.
**Category:** Measurement. **CLAUDE.md rule 7's founding example, still open.**

**Why it is a P0 for *this* seat.** DEBT-7's coefficient is L3.C's **one hard deliverable**. Every other
committed number in this project must reproduce under the D10 v1.5 bar (median-of-medians VALUE within D4's
2× across sessions). DEBT-7's own row disqualifies the dev box's data precisely *because* it fails that bar
(*"two non-overlapping ranges for the same box under the same nominal load … the jitter data itself fails the
D10 reproducibility bar and **must not** be used to set a constant"*). **A single-draw container number is
not better evidence than the single-draw dev-box number it is meant to replace.** Closing DEBT-7 on N=1
would set a permanent oracle constant from one roll of the placement lottery.

**Fix.** At minimum, N=3 × M=3 for the cells that carry the two deliverables — the `cadence-spin` cells
(DEBT-7's coefficient) and the `session` cells (hypothesis (b) + the RTT that sets the starvation ceiling's
slow-RTT coverage) — with the within-/across-pod spreads DISCLOSED, exactly as the D10 rig does. The
cadence cells are 20 s each; N=3×M=3 over the spin arms is minutes, not dollars. If the full 54-cell matrix
cannot afford N=3, **the matrix shrinks, the reduction does not.**

---

## P1-1 — C2 applies the like-with-like rule to `cross_check()` and forgets `host_witness()`, one function away

**Confidence: CONFIRMED.** **Category:** Measurement.
**Location:** `L3C-3-REDESIGN.md:59-63` states the rule correctly. `l3c-verify.rs:661-669` violates it:

```rust
if let (Some(in_pod), Some(in_pod_delta)) = (cell.cpu_cycle_cost_ns, facts.cpu_stat_delta)
    && in_pod != host_cpu_cycle_cost_ns
{
    lines.push(format!(
        "CROSS-CHECK fact=cpu_cycle_cost_ns host={host_cpu_cycle_cost_ns} in_pod={in_pod} DIVERGES \
         (host usage_usec={usage_usec} vs in-pod usage_usec={:?}) — the sandbox's account of its own \
         CPU disagrees with the kernel's. The HOST figure is the evidence; the in-pod one is the alibi.",
```

Post-C1 `in_pod` is **container-scoped, window-scoped**; `host_cpu_cycle_cost_ns` is **pod-scoped,
lifetime-scoped**. The comparison is an exact integer `!=` on nanoseconds, so it fires on **every runc cell,
always**, with a **false explanation**: nothing is lying — they are two different cgroups over two different
intervals. C2's own words for the other check apply here verbatim: *"turning the check into noise operators
learn to ignore, which is worse than no check."*
And note the asymmetry: under gVisor `facts.cpu_stat_delta` is `None`, so the `if let` short-circuits and
**the line never prints where the clock is actually suspect.** The check is loud where it is wrong and
silent where it matters.

**Fix.** Cross-check `in_pod` against `container_cgroup` (runc) — the same source C2 already prescribes for
`cpu_stat_delta`. Under runsc emit the explicit
`CROSS-CHECK cpu_cycle_cost_ns NOT-APPLICABLE (no container cgroup under runsc — see M9)`. Compare the
**pod** figure only against the **pod** figure. Also: a *"host wins"* blanket rule is wrong for this fact —
on a runc cell the in-pod cgroupfs is the **real kernel's**, not a sandbox's, and it is the *only* source
whose scope matches the question. Authority follows SCOPE, not location.

---

## P1-2 — the pod-slice path template is QoS-class dependent, and the redesign proposes a Burstable pod in the same breath

**Confidence: CONFIRMED.** **Category:** Measurement (fail-closed correctness).
**Location:** `L3C-3-REDESIGN.md:28` — *"the **pod slice**, `kubepods-pod<uid with - → _>.slice`"*;
`:75` — *"driver pod (runc, **generous, unquota'd**)"*.

With the systemd cgroup driver (EKS AL2023), the pod slice path encodes the **QoS class**:
`kubepods.slice/kubepods-pod<UID>.slice` (**Guaranteed** — what M9 observed, M9-EVIDENCE:25),
`kubepods.slice/kubepods-burstable.slice/kubepods-burstable-pod<UID>.slice` (**Burstable**),
`…-besteffort-…` (BestEffort). A pod with **no CPU limit is Burstable by definition** ⇒ the template misses
it ⇒ the collector finds nothing ⇒ fail-closed REFUSE, after the cell is paid for. This bites (a) C3's
proposed unquota'd driver pod and (b) P0-3's `cpumax` cadence cell.

**Fix.** **Discover, do not template**: glob `/sys/fs/cgroup/kubepods.slice/*/kubepods-*pod<uid>*.slice` and
`/sys/fs/cgroup/kubepods.slice/*/*/kubepods-*pod<uid>*.slice` in the shell (a `for d in …; do [ -d "$d" ]`
loop — **not** `find`, per M9's own lesson that `find` is absent from `amazonlinux:2023`), take the unique
match, and **REFUSE on zero or multiple matches**. Then either QoS class works and the failure mode is loud.
(Or: give the driver `requests == limits` so it stays Guaranteed — but then it has a quota and P1-3 applies
with teeth.)

---

## P1-3 — C3 gives the instrument its own host-visible cgroup and the gate still only *prints* it: a throttled PACER must REFUSE

**Confidence: CONFIRMED.** **Category:** Measurement.
**Location:** `l3c-verify.rs:164-170` — the `INSTRUMENT-ENV … disclosed, never cross-checked` print.

An **open-loop** pacer (`harness.rs:159-164`) that is itself throttled misses its send windows and then
fires the backlog: at the 100k anchor a 100 ms CFS stall queues **10,000 sends**, every one of which then
records a latency containing **the instrument's own stall**, indistinguishable from the subject's. That is
coordinated omission injected directly into the instrument — the failure D3 exists to prevent and the one
CLAUDE.md rule 4 was earned on. Today it is a `println!`.

C3 makes the fix nearly free: the driver becomes its **own pod**, so it has its **own pod slice on the host**,
which the collector enumerates anyway.
**Fix.** Collect the driver pod's `cpu_stat` as `instrument_pod_cgroup`, and **REFUSE any cell whose
INSTRUMENT throttled** (`nr_throttled > 0`), with the message naming coordinated omission. An instrument
that stalled is not an instrument. (This is a *strictly* new tooth C3 enables; do not ship C3 without it.)

---

## P1-4 — the four changes are NOT independent: C1 without C3 refuses every session cell, and C4's smoke list omits the cadence geometry

**Confidence: CONFIRMED.** **Category:** Process / Measurement.

**(a) Coupling.** With C1 the authoritative `cpu_max` is the **pod slice's**. Today's session pod is
two-containers-one-pod with node=0.5 + driver=1.5 ⇒ the pod slice's quota is **2.0**. The gate compares it
against `--label-cpu-limit 0.5` (`l3c-verify.rs:379-387`) ⇒ *"the label claims cpu=0.5 (500m) but the HOST
measured cpu.max "200000 100000" (2000m)"* ⇒ **every session cell REFUSED.** C1 and C3 must land together;
the redesign never says so, and a partial rollout looks like a gate malfunction rather than a design error.

**(b) The smoke list has a hole.** C4 requires *"one cell of every geometry (single-pod runc, single-pod
gVisor, two-pod runc, two-pod gVisor)"*. **The DEBT-7 deliverable's cell type — `cadence` — is not named.**
The smoke test's job is to run **the thing the campaign exists to produce**, end to end, through the gate.
A `cadence` cell exercises a *different* artifact schema (`CadenceArtifact`, not `RunArtifact`;
`floor.rs:534+`), a different validity path (`valid`/`invalid_reason`), and the **only** consumer of
`host_witness` (`l3c-verify.rs:636` returns early with no witness when there are no iterations — i.e. **on
every sweep cell**). **The entire host-witness code path is exercised by cadence cells and by nothing else.**
Smoke without a cadence cell leaves DEBT-7's whole chain unexecuted — CLAUDE.md rule 2/3 verbatim.

**Fix.** State the C1+C3 coupling explicitly. Add to the smoke's mandatory exit criteria: **one
`runc-cpumax-cadence-spin` and one `gvisor-cpumax-cadence-spin`, PUBLISHED by the gate, with
`host_witness` printed and its window-scoped `usage_usec` agreeing with the in-pod figure to <1 %** (P0-1's
confirming measurement). And keep C4's mislabelled-copy refusal test — it is the right shape.

---

## P1-5 — the new `sandbox: "runsc"` vocabulary vs the gate's `gvisor` label

**Confidence: CONFIRMED.** **Category:** Measurement (fail-closed).
**Location:** `L3C-3-REDESIGN.md:48` (`sandbox: "runc"|"runsc"|"unknown"`) vs `l3c-verify.rs:84`
(`SANDBOX_GVISOR: &str = "gvisor"`) and the label validation at `:834-838` (accepts `runc|gvisor` only).

If the gate ever compares the new `sandbox` field **directly** to `label.sandbox`, every gVisor cell is
refused (`"runsc" != "gvisor"`). It must keep routing through `sandbox_of_handler` (`:534-545`), which maps
`contains("runsc") ⇒ gvisor`, `contains("runc") ⇒ runc`, else `None ⇒ REFUSE`. (I checked the aliasing:
`"runsc"` does **not** contain `"runc"` — r-u-n-s-c — so the ordering is safe, and `"unknown"` matches
neither ⇒ fail-closed. Good.) This is precisely CLAUDE.md rule 2's class (*a label vocabulary the gate
rejects*) and it is a one-line trap.
**Fix.** Keep the mapping function; add a unit test feeding the **real collector's emitted string** (not a
hand-built fixture) through it for both runtimes and for `unknown` — CLAUDE.md rule 3: the REAL producer's
output to the REAL consumer.

---

## P1-6 — the session cells' `--n 200000` gives the 100k anchor a 2-SECOND window: ~20 CFS periods behind p99.9

**Confidence: CONFIRMED.** **Category:** Measurement (D3 tail integrity).
**Location:** `pod-session.yaml:134` — `--n 200000`, hard-coded. `run-matrix.sh:37` sets
`SAMPLES=3000000` and its P1-B comment explains exactly why — but `SAMPLES` is only interpolated into
`PROBE_ARGS` for the **single-pod** cells (`run-matrix.sh:179,201`). **The session pods never see it.**

With `samples_for_rate(rate, n) = min(n, max(50_000, rate*30))` (`harness.rs:223-225`) and n=200k:

| anchor | samples | window |
|---|---|---|
| 5k | 150,000 | 30 s |
| 10k | 200,000 | 20 s |
| 50k | 200,000 | **4 s** |
| 100k | 200,000 | **2 s** |

The CFS period is 100 ms ⇒ the 100k anchor's p99.9 rests on **~20 independent stall events**. run-matrix's
own P1-B note says this in so many words: *"The estimator's effective n is ~20, not 200k: it will not
reproduce run-to-run."* It is live in the **PRIMARY D13 instrument** — the only cell measuring the real
product client edge. C3 rewrites this manifest; fix it there (`--n 3000000`, i.e. let DEBT-4's `rate*30`
rule bind).

---

## P1-7 — stale host-facts binding: C1 removes the container-id anchor and `--expect-cell` cannot see a re-run

**Confidence: CONFIRMED (mechanism).** **Category:** Measurement.
**Location:** `hostfacts-collector.yaml:90` (`F="/facts/${CELL}.json"` — cell-keyed, on a hostPath that
outlives the pod) + `run-matrix.sh:61` (`kubectl cp … || true` — a failed copy leaves the PREVIOUS attempt's
file in `$OUT`). `--expect-cell` compares NAMES (`l3c-verify.rs:289-306`), which match across re-runs — and
*"a cell is re-run precisely when it was refused"* (the gate's own words, `:886-889`).

C1 deletes the `.pre` file whose CID keying was the last per-run anchor, and the proposed schema drops
`container_id` entirely. The pod UID, however, **is already inside `pod_cgroup.path`**.
**Fix.** Emit `pod_uid` as a first-class field and add `--expect-pod-uid`, which `run-matrix.sh` sources from
`kubectl get pod -o jsonpath='{.metadata.uid}'` for the run it just executed. Bind the facts to the RUN, not
to the NAME. (And `rm -f "$OUT/${cell}.hostfacts.json"` before the copy, so a failed `kubectl cp` cannot
resurrect run 1.)

---

## P2-1 — a second, independent ±5 % quantization on `usage_usec` (1 Hz polling vs a 20 s window)

The collector polls at 1 Hz (`hostfacts-collector.yaml:142`). Even after P0-1's window fix, each window edge
quantizes to ±1 s ⇒ **±5 % on a 20 s cadence cell** — the same magnitude as M16's already-disclosed ±5 %
from `±1 clock read` on the backoff arm, and it compounds. **Fix:** poll at 10 Hz (±0.5 %) — the collector
is a `sleep 1` loop, this is free — and DISCLOSE both quantizations next to `cpu_cycle_cost_ns`. A number
with a ±10 % combined uncertainty must not be published as a bare integer.

## P2-2 — M17's beyond-ceiling D17 rate is still absent

`RATES=5000,10000,50000,100000` (`run-matrix.sh:30`) are all *intended to be sustainable* (that is M2's
whole point). PLAN M17: *"hypothesis (d) has almost no cell beyond the ceiling … the PLAN's 'the grids
already carry unsustainable 400k/800k points ⇒ nearly free' is **STALE**"*. D17 ("bend, never break") has no
cell. **Fix:** append one deliberately-beyond-ceiling anchor (e.g. 400k) to the session grid with a
pre-registered pass condition (back-pressure, no lost ACCEPTED command, `memory.peak` bounded). The memory
observable is already wired (`l3c-verify.rs:558-577`); the rate is the missing half.

## P2-3 — `container_cgroup: null` needs a LICENCE, not just a value

C2 is right that *"`null` under gVisor is a FACT, not an absence."* Make the gate enforce which fact:
`sandbox == runsc` is the **only** licence for `container_cgroup: null`. A **runc** cell with a null
`container_cgroup` is a **collector failure** and must REFUSE — otherwise the M18 fail-open (an unknown
authenticating as runc) returns in a new dress. `absent ≠ null ≠ 0` cuts both ways.

---

## POSITIVE FINDINGS (calibration — these are done well)

* **M9 itself.** Settling a design fork on our own kernel with a positive control, instead of on a GitHub
  issue, is exactly right — and the **retraction** of the `crictl` claim (M9-EVIDENCE:60-67), on the grounds
  that the tool that produced it had never been proven on a positive control, is the best epistemic work in
  the slice. Keep that standard.
* **`/proc/<pid>/exe` over `comm`** (M9-EVIDENCE:97-99): the kernel's symlink over a 15-char field the
  process controls, fail-closed on `unknown`. Correct, and it closes M18 properly.
* **C2's like-with-like rule** for `cross_check` is a genuine insight (a check that always fires is worse
  than no check). My P1-1 is that it was not applied one function over — not that it is wrong.
* **The cadence probe is genuinely clean**, and I re-derived its two load-bearing claims:
  `Rc<Cell>` not atomics inside the timed loop (`cadence.rs:250-263`), one compare inside a read the loop
  already performs (`:277-279`), zero allocation in the loop, the real `SessionNode::run`, and the
  **structural impossibility** of timing the wrong loop (`SessionNode::new` cannot be constructed without a
  `TcpStream`). The K-cancellation argument holds: `margin = c_meas/c_crit = r_crit/r_meas`, and a wrong `K`
  moves both by the same factor ⇒ **DEBT-7's 1.63× is K-invariant.** That reasoning is sound and I found no
  flaw in it.
* **Deleting `crictl` in favour of containerd's on-disk OCI annotations** removes a dependency and a failure
  mode. Good call, for the stated reason (simplicity), not the retracted one.

---

## SUMMARY — what the redesign must carry before the cluster is created

1. **Window-scope the host counters** (P0-1) — markers + polled pre/post, or the campaign publishes a D13
   refutation manufactured by container boot.
2. **Split `pod_cpu_cycle_cost_ns` from `app_cpu_cycle_cost_ns`** (P0-2) and NAME DEBT-7's cell (P0-3):
   **`runc-cpumax-cadence-spin`**, un-throttled, spin, window-scoped, CPU-cross-checked.
3. **Add the `cpu=max` cadence cells** (P0-3) — they are DEBT-7's coefficient AND the measurement that sets
   the generous tier honestly (P0-5).
4. **New metric + a same-geometry floor for the two-pod session cells** (P0-4), or the container delta is
   published with an unmeasured network hop inside it.
5. **Land M20 and N=3×M=3** in the rewritten matrix (P0-6, P0-7) — a ratified parameter with no executable
   oracle is not ratified, it is remembered.
6. **The smoke test must include a cadence cell** (P1-4b): it is the ONLY exerciser of the `host_witness`
   path, and that path is DEBT-7's entire authenticity chain.
