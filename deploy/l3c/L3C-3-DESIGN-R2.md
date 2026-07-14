# L3.C-3 — DESIGN R2. Supersedes `L3C-3-REDESIGN.md` (REJECTED by the board, R1).

**Read first:** `M9-EVIDENCE.md` (the measured facts) and `REVIEW-R1-SYNTHESIS.md` (why R1 was rejected).
R1's central claim — *"the pod slice starts at zero ⇒ the absolute value IS the delta"* — is **FALSE**. Zero-start
is true; *pod creation is not measurement start*. Everything below follows from correcting that.

**Nothing here is optional. Each item traces to a P0 the board found.**

---

## ★ THE LOAD-BEARING CLAIM REGISTER ★  *(CLAUDE.md rule 1, the mechanism)*

R1 had no register. Its central claim was an **inference** that travelled as prose and was audited by nobody
until four reviewers independently killed it. **An `inference` row with an empty evidence cell is a hard review
failure.** `UNVERIFIED` is a legal entry; **empty is not.**

| # | claim | type | evidence |
|---|---|---|---|
| 1 | Under runsc the app container has **no cgroup of its own**; the pod slice is the sole enforcement point | `world-fact` | **`[E-ABSENT:m9-03]`** (0 matches) **+ `[E-CONTROL:m9-00]`** (the positive control that makes the 0 a measurement) |
| 2 | The pod slice's quota **does** throttle a spinning loop under runsc | `world-fact` | **`[E:m9-02]`** — 284/296 periods, still climbing on a 2nd sample |
| 3 | A pod slice's counters **start at zero** | `world-fact` | **`[E:m9-01]`, `[E:m9-02]`** — 5 reads, both runtimes; `nr_periods × 100 ms` tracks pod age |
| 4 | ~~Therefore the absolute value IS the delta~~ | **`inference`** | **★ FALSE — THE R1 P0. ★** `host_cpu_cycle_cost = U_pod/I = c_true + E/I`. **Pod creation ≠ measurement start.** Zero-start makes absolute = the **LIFETIME** delta, not the **WINDOW** delta. On the backoff arm (I ≈ 1.9e4) the offset is **+206 % (runc) / +2 056 % (gVisor)**. ⇒ **D3.** |
| 5 | `/proc<pid>/exe` discriminates the two sandboxes | **`inference` / UNVERIFIED-until-smoke** | **Downgraded from `world-fact` — FIND-2-6.** `[E:m9-04]`'s gVisor arm is measured (`exe=/usr/local/bin/runsc` ×10); its **runc arm captured `comm` only** — the runc `exe` was never read this session (which is exactly why `exe=/app/floor` was fabricated and retracted). So the DIFFERENTIAL control has one measured arm. The `comm` bug (both arms → `runc`) IS measured and is the load-bearing negative. The two-arm `exe` control is **closed in the smoke (FF5)**, not here. The M9 conclusion still holds via `[E:m9-03]` (no host cgroup under runsc — a structural cross-check independent of `exe`). |
| 6 | containerd's on-disk OCI annotations give pod name + UID ⇒ `crictl` unneeded | `world-fact` | **`[E:m9-05]`** — 20 task dirs, every pod named and UID'd |
| 7 | `#[serde(default)]` on an `Option` is a **no-op**; a missing key silently yields `Ok(None)` | `mechanism` | Verified against serde by the security seat. ⇒ **D2** (tagged enums), and the test `from_str::<HostFacts>(missing_field).is_err()` is what holds it |
| 8 | `nr_periods == 0` under an attached quota is **impossible** over a 20–90 s window | `inference` | 100 ms CFS period ⇒ ≥190 periods in 19 s. **Forbids no legitimate experiment** — a cell that produced a curve necessarily had a runnable cgroup. ⇒ **D4** |
| 9 | The sentry's CPU belongs in D16's cost but **must not** be in DEBT-7's coefficient | `inference` | D16 measures *the cost of running under gVisor*; DEBT-7 needs *the node's duty-loop cost*. One field, two consumers, **opposite requirements** ⇒ emit both. ⇒ **D11** |
| 10 | Two-pod-for-everything removes the geometry confound | **`inference`** | **FALSE as stated.** It *moves* it: a CNI/veth hop (~10–30 µs) enters the measured path, and **its coefficient does not transfer across sandboxes** (under gVisor the packet goes through the sentry's userspace netstack), so it cannot be subtracted afterwards. Removing it needs the **runc single-pod GEOMETRY CONTROL**. ⇒ **D7** |
| 11 | ~~Cells run serially — the anti-affinity enforces it~~ | **`inference`** | **★ FALSE. ★** `topologyKey: kubernetes.io/hostname` forbids two cells **per NODE**, not per cluster. The transcript **`[E:m9-06]`** is honest; the *inference* is not — it serialized because the **smoke cluster had ONE node**, and the matrix cluster has **three**. **A venue property promoted to a design property.** ⇒ **D8** |
| 12 | The pod slice survives a **container restart** ⇒ a restarted cell carries the failed attempt's counters | `inference` | Follows from the slice being pod-scoped, not container-scoped (claim 1). **UNVERIFIED by transcript** — cells are `restartPolicy: Never`, so it is unreachable today; gated defensively (`restart_count > 0` ⇒ REFUSE) rather than assumed away. |
| 13 | The gVisor sentry's boot exceeds 50 ms CPU within a 100 ms period ⇒ every cpu=0.5 gVisor cell throttles at boot | `inference` | **UNVERIFIED by direct transcript.** Argued from 10 runsc procs + a Go runtime at sandbox start. **It does not need to be true for D3 to be required** — D3 is forced by claim 4 alone; this only sets *how large* the error is. **Flagged so it is not quietly load-bearing.** ⇒ measure it in the smoke (FF5). |
| 14 | runsc on Graviton runs the **systrap** platform (no nested virt ⇒ no KVM) | `world-fact` | **★ UNVERIFIED — AND IT IS STAMPED INTO PROVENANCE. ★** `gvisor-installer.yaml:7-8` asserts it *from documentation*, calls itself *"a FACT TO RECORD"*, and stamps it into **every gVisor cell**. **We never read it.** That is a fabricated provenance field (D3) — the same class as the retracted `exe=/app/floor`. Our only live-sandbox transcript (`[E:m9-04]`) **truncated the cmdline column at 58 chars**, so it cannot even tell us whether a `--platform` flag was present. ⇒ **the collector CAPTURES the full sandbox cmdline and records the platform AS READ**; absent an explicit `--platform`, it records **`unspecified`**, never `"systrap"`. *"The default" is a claim about a binary we did not interrogate.* DISCLOSED, never gated. |

> **Claims 13 and 14 were both found by the register itself, on its first use, in the design that introduced it.**
> Neither was a coding error. Both were assertions travelling as prose in documents that read as authoritative —
> which is precisely the failure mode a register exists to expose. **Rule 1's mechanism works because it makes an
> unbacked claim *visibly* unbacked, instead of merely unverified.**

---

## D1 — THE COLLECTOR IS A RUST BINARY THAT SHARES THE GATE'S TYPES  *(all four seats)*

`bench/src/bin/l3c-hostfacts.rs` + `bench/src/hostfacts.rs`, shipped in the existing image beside `l3c-verify`.

**Why, precisely:** in bash, `absent`, `null`, `""` and `0` are the same thing — **the rule `absent ≠ null ≠ 0`
is not expressible in the language the producer was written in.** Two consecutive rounds produced a P0 at the
producer/consumer seam because the contract between them is hand-maintained JSON across two languages, checked by
nothing. Put both halves in one crate and **the compiler owns the seam.**

* `--host-root <path>` (default `/`), exactly like `env::capture(root)`. This makes the collector **testable
  against a synthetic fixture tree** — the first time the producer has ever been executable in `just test`.
* Emits `HostFacts` via `serde_json::to_string`; `l3c-verify` deserializes **the same type**. Schema drift is a
  **compile error.**
* Deletes as dependencies: `dnf`, `jq`, `findutils`, `bash`, `crictl`, and the YAML heredoc.
* The DaemonSet keeps only real privilege: `hostPID: true`, `privileged`, and the host mounts. Add
  `resources.limits.cpu: 100m` — it currently runs **BestEffort and unbounded on the node whose p99.9 we
  measure** (cloud P1-9).

## D2 — ★ EVIDENCE FIELDS ARE NOT `Option`. THEY ARE TAGGED ENUMS. ★  *(security seat; a repo-wide doctrine is false)*

**Verified against serde:** `Option<T>` with a missing key deserializes to `Ok(None)` **silently — with or
without `#[serde(default)]`.** `#[serde(default)]` on an `Option` is a **NO-OP.** The repo states the opposite in
three places (`drift.rs:117-139`, `l3c-verify.rs:742-752`, `env.rs`). The earlier P0-4 fix worked only because
`cpu_stat_delta` happens **not** to be an `Option`.

```rust
#[derive(Serialize, Deserialize)]
#[serde(tag = "state", rename_all = "kebab-case")]
enum Fact<T> {
    Present(T),
    AbsentByConstruction { why: String },   // e.g. no container cgroup under runsc — THE FACT (M9)
    LookupFailed { detail: String },        // the COLLECTOR failed — NOT the same thing
}
```
* `AbsentByConstruction` is admissible **only** where physics permits it (a container cgroup, only when
  `sandbox == runsc`). Anywhere else ⇒ **REFUSE**.
* `LookupFailed` ⇒ **always REFUSE**.
* A **missing key** ⇒ serde error ⇒ REFUSE. Add `#[serde(deny_unknown_fields)]` to `HostFacts`.
* **`CpuStatDelta`'s three throttling counters become non-defaulting.** Delete the false rationale at
  `drift.rs:164-166` (*"a zeroed counter can only ever make the gate STRICTER"*) — it is **false for the `no`
  arm** (absent ⇒ 0 ⇒ "did not throttle" ⇒ the control **PASSES** on fabricated evidence) **and for the `open`
  arm** (⇒ *"the outcome D13 predicts"* ⇒ **PUBLISHES**). A false rationale is worse than no check: the team
  believes a guarantee it does not have.
* **Test that holds the rule:** `from_str::<HostFacts>(json_missing_a_field).is_err()`.

## D3 — ★ THE DELTA BRACKETS THE MEASUREMENT WINDOW, NOT THE POD ★  *(all four seats — the R1 P0)*

The pod's counters accrue from **pod creation**: pause, image start, dynamic linking, the 64 MiB log allocation,
`tcp-echo` spawn, the connect-retry — and under gVisor the **sentry + gofer boot**, which exceeds 50 ms of CPU
inside a 100 ms period, so **every gVisor cell at cpu=0.5 throttles before the duty loop starts.**

**Mechanism:**
1. The collector polls at **≥10 Hz** (at 1 Hz the bracket quantization is ±5 % of a 20 s window — material for
   DEBT-7) and appends a **timestamped sample series** (jsonl on the hostPath), one line per pod per poll.
2. The subject marks its window with **host-observed** brackets — never the sandbox's clock. The cell `touch`es
   `/out/<cell>.sweep-begin` and `.sweep-end` on the shared hostPath; **the mtime is set by the host kernel**
   (through the gofer, under gVisor). `floor`/`conclave-node` gain an additive `--mark-window <dir>` flag, called
   once before the first offered rate and once after the last — off the measured path, same discipline as the
   existing pre/post capture.
3. `l3c-verify` selects the last sample **≤ begin** and the first sample **≥ end**, differences them, and
   **REFUSES if no bracketing pair exists.** It DISCLOSES the bracketing slack.
4. Both the **windowed delta** and the **pod-lifetime absolute** are emitted. The absolute is disclosed, never
   gated — a large divergence is itself the sandbox-boot finding.

## D4 — THE PHYSICS TOOTH THAT COSTS NOTHING  *(security + cloud, independently)*

The gate's entire throttle logic is `delta.nr_throttled > 0`. **`nr_periods` is never checked.** A fully zeroed
counter block — what *any* read failure produces — publishes as *"NOT throttled — the outcome D13 predicts"* for
every backoff cell, and passes every control.

* **A quota is attached and `nr_periods == 0` ⇒ REFUSE.** A window in which zero CFS periods elapsed is a window
  that was never measured. A 20–90 s cell at a 100 ms period must show ≥190 periods. **This forbids no legitimate
  experiment** — a cell that produced a curve necessarily had a runnable cgroup.
* **WRITE THE RATIO, ALWAYS:** disclose `nr_periods × period_us` against the artifact's own measured window. A
  host window materially longer than the sweep independently catches D3's bug; materially shorter catches a stale
  or partial fact.
* `usage_usec == 0` with `iterations > 0` ⇒ **REFUSE** (physically impossible; today it publishes as an
  authoritative witness with `cpu_cycle_cost_ns = 0`).

## D5 — SANDBOX IDENTITY: check `runsc` FIRST, and let the GATE derive it  *(security P1-3, P0-6)*

* **My collector shipped the fail-open inverse of my own written rule.** The design said *"**every** exe resolves
  to runsc ⇒ runsc"*; the code checked **`any` exe matches the app ⇒ runc, FIRST**. A cgroup holding both a runsc
  proc and an app proc classifies as **runc** — mis-labelling a gVisor cell, the exact defect `comm` caused.
  **Check `runsc` first:** a runsc exe is *positive proof* of sandboxing; an app exe proves "not sandboxed" ONLY
  if no runsc exe is present.
* Enumerate procs **recursively** — cgroup v2's no-internal-process rule means the pod slice's own
  `cgroup.procs` is **empty by construction**; the procs live in child scopes. (My code does this; the R1 *prose*
  did not, and a literal implementation would have refused all 54 cells.)
* **The gate derives the verdict from `sandbox_evidence`, and REFUSES if the producer's `sandbox` disagrees.**
  Today the gate consumes the producer's *conclusion*. The classification rule belongs in tested Rust.
* Vocabulary: the producer emits `runsc`; the gate's label is `gvisor`. **Map `runsc→gvisor` explicitly**; a
  naive `host.sandbox != label.sandbox` refuses all 27 gVisor cells, and the pressure is then to *loosen* it —
  M18 in mirror image. Everything unrecognised ⇒ REFUSE.
* Distinguish `ESRCH` (the proc exited mid-poll — skip) from `EACCES/EPERM` (unreadable — REFUSE).
* **Latch** identity write-once on the first positive identification; never downgrade to `unknown`; a *different*
  non-unknown identity on a later poll ⇒ `conflict` ⇒ REFUSE.
* Harden with an inode compare (`stat -L /proc/<pid>/exe` → `(st_dev, st_ino)` vs the host's
  `/usr/local/bin/runsc`): a container cannot forge a host inode. `readlink` alone returns a path resolved in the
  *target's* mount namespace.

## D6 — BIND THE FACTS TO THE **RUN**, NOT THE **NAME**  *(security P1-6, process P0-2)*

`--expect-cell` compares `host.cell == expect_cell`. **The cell name is invariant across re-runs**, and a cell is
re-run *precisely when it was refused*. The docstring claims this catches a stale facts file; **it is
mathematically invariant to that error.** A false rationale, again.

* The collector already emits `pod_uid`. **The gate must read it:** `--expect-pod-uid <uid>` from
  `kubectl get pod -o jsonpath='{.metadata.uid}'`. Mismatch ⇒ REFUSE.
* `run-matrix.sh` deletes `/facts/<cell>.*` before each cell.
* **HARD PREREQ for N=3×M=3** — nine same-named pods per cell against one cell-keyed facts file is a silent
  run-mixer the gate cannot see.
* Also read and gate the fields the collector already emits and the gate ignores: `restart_count` (null ⇒
  REFUSE; >0 ⇒ REFUSE — the pod slice survives a container restart), `runtime_version` (absent on a gVisor cell
  ⇒ REFUSE, D3), `sandbox_evidence` (empty ⇒ REFUSE). *Facts nobody reads are phantom evidence.*

## D7 — THE TWO-POD GEOMETRY, AND THE CONTROL THAT MAKES IT ATTRIBUTABLE  *(cloud P0-3/P0-6/P0-7, drift)*

**R1's C3 was unimplementable and would have destroyed attribution.**

* `session_tcp.rs:415` binds `Ipv4Addr::LOCALHOST`. A cross-pod driver **cannot reach a loopback listener**: all
  12 session cells would die `ECONNREFUSED` after the cluster is paid for. ⇒ additive **`--listen-addr <ip>`**,
  default `127.0.0.1` so the committed `session-tcp-rt` recording path is **byte-identical**. The driver pod binds
  its **own pod IP** (downward API `status.podIP`) — not `0.0.0.0`, keeping the §7 posture as tight as a pod
  allows. Order of operations: create driver → `wait Running` → read `.status.podIP` → render node pod with
  `--connect <ip>:7777`. **No Service, no DNS** (`conclave-node --connect` parses a `SocketAddr`).
* **A new metric name.** `SESSION_TCP_METRIC = "session-tcp-rt"` is the committed **loopback** baseline's id and
  **the differ keys on `metric`**. The two-pod cell is `session-pod2pod-rt`.
* *"It doubles as the ratified `tcp-pod2pod-rt` cell"* — **FALSE.** That is a **floor** (probe `tcp`), this is a
  **layer**. `TcpProbe` has **no external-peer mode**; it binds `127.0.0.1:0` and spawns its echo child locally.
  **Build it**, or the pod2pod layer has no same-geometry floor to stand on (the L1/L2/L3.1a gating discipline).
* ★ **KEEP ONE runc SINGLE-POD SESSION CELL PER QUOTA AS THE GEOMETRY CONTROL.** ★ M9 kills that geometry only
  under gVisor. Without the control, moving *every* session cell to two pods makes runc-vs-gVisor clean by making
  **pod-vs-ruler unattributable** — a CNI/veth hop worth ~10–30 µs whose coefficient **does not transfer across
  sandboxes** (under gVisor the packet goes through the sentry's userspace netstack). Then:
  `(runc 2-pod) − (runc 1-pod)` **measures the CNI hop**; `(gvisor 2-pod) − (runc 2-pod)` is a **clean sandbox
  delta.** Cost: 3 cells. **The confound is removed, not moved.**
* **Placement:** co-locate via `nodeSelector: kubernetes.io/hostname` — **never `nodeName`**, which bypasses the
  scheduler entirely and with it the anti-affinity that M9 measured working. Subject label
  `conclave/purpose: l3c-cell`, driver `l3c-driver` + `conclave/cell: <cell>`; the subject's anti-affinity covers
  **both**, so **a leaked driver from a previous cell BLOCKS the next cell** (fail-closed, visible) instead of
  silently contaminating it. Assert after scheduling: `driver.nodeName == node.nodeName`, else ABORT.
* **Lifecycle:** `run_pod` deletes **both** pods before and after (unconditionally); waits on the **driver** for
  `Succeeded`; caps `conclave-node --timeout` at ~300 s. Today a failed driver leaves the node pod **busy-spinning
  a core for an hour** next to every subsequent cell. Pre-flight per cell: **assert zero `l3c-*` pods on the
  target node.**

## D8 — RC7 IS STILL LIVE. THE RATIFIED PARAMETERS GET AN ORACLE.  *(process P0-7/P0-8, cloud P1-5/P1-6, drift)*

`run-matrix.sh` runs each cell **exactly once**. Ratified and **unimplemented**:
* **N=3 pods × M=3 runs.** `cluster.yaml` already provisions 3 measured nodes. **DEBT-7 cannot close on a single
  draw from a lottery S0.4 measured at 5.35× spread.** *(Correction to R1: **"cells run serially — the
  anti-affinity enforces it" is FALSE.** `topologyKey` is `kubernetes.io/hostname`, so it forbids two cells **per
  node**, not per cluster. It serialized on the **one-node smoke cluster** and I promoted a venue property into a
  design property — RC8, inside the redesign written to fix RC8.* The rule is: **one cell per node at a time; the
  3 N-replicas run in parallel, one per node.**)
* **`tcp-pod2pod-rt`** — does not exist. Renaming a layer cell is not running a floor cell.
* **The cpu=3 headroom tier (M11/M20)** — never generated; the runner's own `case` has a dead `3` branch that
  *reads as coverage*. Two-thread probes (`log`, and every session cell) have demand ≈ 2 cores, so at cpu=2 the
  `expect=no` **control sits exactly on the boundary** and will be refused as CONTAMINATED.
* **M20's ratified drop of the tight-quota in-process cells** — still generating `log-backoff@0.5`, an
  independent second route to a fabricated D13 refutation.
* **No unquota'd cell exists** (tiers are 2/1/0.5) ⇒ **no cell supplies DEBT-7's coefficient**, which P1-A
  requires to be the **UNQUOTA'D, CPU-derived spin `cycle_cost_ns`**. Add `<runtime>-cpumax-cadence-spin`. ~40 s
  of cluster time, zero code change (`label_millicpu("max")`/`quota_millicpu` already agree).

**★ The oracle (CLAUDE.md rule 7):** a committed **matrix manifest** (cells × tiers × N × M × metric names) and a
test asserting **the runner's enumerated cell list EQUALS the ratified list.** Anything emitted-and-not-ratified,
or ratified-and-not-emitted, **fails `just test`.**

## D9 — THE `expect_throttle` PRE-REGISTRATION MUST BE PHYSICS, OR IT MUST NOT GATE  *(cloud P1-8, security P1-8, process P1-9)*

Demand, read from the code: the harness pacer busy-spins **in the same thread** as `round_trip()` ⇒
`ring`/`framed`/`tcp`/session-driver = **1 core**; `cadence` = **1 core**; `log` spawns the node duty loop ⇒
**2 cores**. The runner marks only `2|3` generous, so **every cpu=1 spin cell pre-registers `yes`** — at
**demand == quota**, the CFS accounting boundary, where zero throttled periods is perfectly valid. The gate then
refuses it as THE NAIVE-CELL TRAP, and `open` is forbidden for spin. **The operator's only escape is to lie.**

Everything measured to date (docker 100/100; M9 284/296) is at **demand = 2× quota. The 1.0 boundary has never
been measured.** ⇒ declare each cell's **demand in cores**; the runner asserts `yes ⇒ demand ≥ 1.5× quota`,
`no ⇒ demand ≤ 0.5× quota`; a boundary cell **refuses to launch** or runs **disclosed-ungated**. Measure the 1.0
boundary in the smoke first. *(Rule 6: gate only where the outcome is physics.)*

## D10 — gVisor: `identity_closes` is a SINGLE-THREADED property. Publish `cpu_amplification` instead.  *(drift P1-3)*

`wall − cpu − throttled ≈ 0` holds for one thread. The gVisor pod slice holds ~10 runsc threads; at the generous
tier `cpu` can legitimately be **1.5–2× wall** ⇒ residual ≈ −100 % ⇒ `identity_closes: false` on **every** gVisor
cell, which our disclosure tells the operator to read as steal. **Restrict the residual to single-threaded
subjects (runc + spin).** For gVisor publish instead:

```
cpu_amplification = cpu_ns / wall_ns        # >1 ⇒ the sandbox burns CPU in PARALLEL on our behalf
```
**That is a direct, kernel-attested quantification of the sentry's CPU tax** — hypothesis (b) measured from an
angle nothing else in the matrix reaches. Disclose; never gate.

Related: retract the host-witness docstring's claim that it catches a **lying/virtualized wall clock**. Under a
pod-level numerator that includes the sentry, **a lying clock and an honest sentry are indistinguishable.**

## D11 — DEBT-7's ATTRIBUTION vs D16's COST: ONE FIELD, TWO CONSUMERS, OPPOSITE REQUIREMENTS  *(drift P0-2)*

**D16 *wants* the sentry's CPU** (it is the cost of running under gVisor). **DEBT-7 *must not have it*** (it needs
the node's duty-loop cost). These cannot be the same number. Emit **both**, name them differently, and state which
consumer reads which:
* `pod_cpu_ns` — the D16 cost (sentry included). Disclosed.
* **DEBT-7's coefficient comes from the `runc`, `cpumax`, `spin` cadence cell's CPU-derived `cycle_cost`** —
  unquota'd, single-threaded, sentry-free. Name that cell explicitly in PLAN.

---

## THE FORCING FUNCTIONS — RC8, made executable *(process seat, Part 2)*

**RC8 — THE UNAUTHENTICATED INSTRUMENT.** *A null result from a probe that has never produced a positive is not a
fact — it is the probe's silence.* Every rule binds an artifact under test; **nothing binds the shell in which
premises are established.** The failure is **directional**: a null is exactly the shape of a design conclusion.

* **FF1 — the positive control is part of the probe.** `deploy/l3c/lib/probe.sh`, sourced by the collector *and
  by every ad-hoc debug invocation*: `require_tool`, `require_host_pid` (`readlink /proc/1/exe` must be the
  **host's** init), `require_cgroupfs`. **`2>/dev/null` and `|| true` FORBIDDEN on any command whose output
  becomes evidence — a greppable lint.** Test: with `find` off `PATH`, must exit non-zero **naming the tool**.
* **FF2 — the differential control for any discriminator.** *(Kills `comm`, which no fixture can.)* A probe that
  **assigns a label** is trusted only if, in the same run, it returns **different answers on both arms of a
  known-different pair**. runc pod + gVisor pod ⇒ assert `identity(runc)=="runc" && identity(gvisor)=="runsc"`.
  **The `comm`-grep probe returns "runc" for both and fails this in one second.**
* **FF3 — the evidence transcript.** No factual claim enters a durable artifact without a committed transcript of
  the **exact command, its EXIT STATUS, and its raw output**. A claim of **absence** additionally requires the
  **positive-control transcript from the same context**. Enforced **by review today; by `just test` once M1
  lands** (as of R2 nothing reads `evidence/` — corrected from a false "Enforced in `just test`"). *"crictl does not exist" could
  not have been written. `/app/floor` would fail this today.*
* **FF4 — Step 0.5, FACT INTAKE**, in `adversarial-development-workflow.md`. Facts enter the repo as *(committed
  probe + transcript + positive control)*, reviewed by the same seats as code. **"Ad-hoc operator shell" ceases
  to exist as a producer of facts.** Tripwire: **a RETRACTION in a durable evidence doc is a TRIPPED WIRE.**
  *(`M9-EVIDENCE.md` carries two.)*
* **FF5 — the recursion closer.** The smoke becomes **the instrument's own gate**: for each of the four
  geometries, the collector's **real output** must (i) **PUBLISH** the honest label and (ii) **REFUSE** a
  deliberately mislabelled copy of the same bytes; and the identity probe must **discriminate** the runtimes
  (FF2). It emits `PREFLIGHT-OK` (git SHA + image digest + every verdict), and **`run-matrix.sh` REFUSES TO START
  without it.**

  ★ **THE SMOKE ALSO SETTLES CLAIM 13 — the boot-CPU term `E` — with a cell that costs ~30 s.** ★
  Run a **gVisor pod at cpu=0.5 whose only command is `sleep 30`.** It has **no duty loop**, so **every CFS
  period it throttles is 100 % SANDBOX BOOT, by construction.** Read the pod slice:
  * `nr_throttled > 0` ⇒ **claim 13 CONFIRMED** — the sentry's boot alone exhausts a 0.5 quota, `E` is measured
    directly (`usage_usec`), and **D3's window-bracketing is not merely prudent, it is mandatory.**
  * `nr_throttled == 0` ⇒ **claim 13 REFUTED** — the boot term is small, and the *magnitude* of R1's error was
    overstated (though **D3 is still forced by claim 4 alone**: pod creation is not measurement start, whatever
    `E` turns out to be).

  Run the same cell under **runc** as the differential arm (FF2), so `E_gvisor − E_runc` **is the sentry's boot
  tax, measured, not argued.** *This is the experiment I should have run instead of asserting the number.* `smoke.sh` today is itself fail-open — it reads `.cpu_stat_delta.nr_throttled`, gets `"null"`,
  `[ "null" -gt 0 ]` errors, `set -e` **does not fire inside an `if`**, and it prints **"❌ M9 IS LIVE"**. Every
  evidence read becomes `jq -e '… // error("ABSENT")'`; **a verdict is an assertion, not a printout.**

## Tests that MUST survive the schema move (weakening any of them = SHAM FIX)

`l3c_verify_refuses_a_sandbox_label_that_contradicts_the_host_runtime_handler` (M18) ·
`l3c_verify_refuses_host_facts_it_cannot_fully_parse` · `the_gate_consumes_the_collectors_real_output_and_reads_the_evidence_in_it` ·
`l3c_verify_publishes_the_unthrottled_control_and_refuses_a_contaminated_one` (RC6) ·
`the_second_witness_is_host_derived_and_absent_is_not_zero` (RC5) · `l3c_verify_refuses_any_cell_with_no_host_facts`

## Deliberate exclusions, recorded so they are not silent  *(cloud seat)*

* The `requiredDuringScheduling` anti-affinity **forbids the noisy-neighbour cell by construction** — the one
  thing every real cloud tenant experiences. Correct for D16 (isolation is the point), but it is a **D17
  "bend, don't break" / D11 cloud-reality** question and must be a **named exclusion with a forward obligation**,
  not an unexamined side-effect of a scheduling constraint.
* **D11 forward obligation:** this whole authentication method needs `privileged` + `hostPID` + hostPath
  `/sys/fs/cgroup` + the containerd socket ⇒ **the D16 characterization is EKS-self-managed-node-only and cannot
  be reproduced on Fargate / GKE Autopilot / Cloud Run**, which forbid all four. Any future claim that Conclave
  stays low-latency on a fully managed serverless platform needs a **different** authentication story (there is no
  host to read). ⇒ a `DEBT-N` entry, now.
