> # ⛔ REJECTED BY THE REVIEW BOARD. SUPERSEDED BY `L3C-3-DESIGN-R2.md`. DO NOT IMPLEMENT.
> **Kept for traceability only.** Four seats (cloud/D11, security, drift, process) reviewed this independently
> and **all four found the same P0** — the central claim of section C1:
>
> > *"a pod slice is created fresh per pod and its counters start at zero ⇒ **the absolute value IS the delta**"*
>
> **Zero-start is TRUE. The inference is FALSE. Pod creation is not measurement start.** The lifetime counter
> would have made the naive-cell trap a rubber stamp, falsely refused every unthrottled control, and made
> **every backoff cell print "★ D13 REFUTATION CANDIDATE ★" out of container start-up CPU** — the campaign
> coming home having "refuted" a ratified §8 decision using sandbox boot.
>
> `bench/src/env.rs:30-35` says this will happen, in those words, and the author had read it.
>
> **Read instead:** `L3C-3-DESIGN-R2.md` (the corrected design, with a LOAD-BEARING CLAIM REGISTER) and
> `REVIEW-R1-SYNTHESIS.md` (the full verdict). ~28 P0/P1 findings; see also RC8 in `L3C-ROOT-CAUSE.md`.

# L3.C-3 — the redesign FORCED by the M9 measurement (proposal, for review) — ⛔ REJECTED

Read `M9-EVIDENCE.md` first — every claim below rests on it, measured on real EKS/containerd/runsc, not on a
literature search. Cluster destroyed after the run.

---

## What M9 proved

1. **Under gVisor the app container has NO cgroup of its own.** All runsc processes live in ONE *unlimited*
   sandbox scope. The **pod slice** is the sole enforcement point (`cpu.max = 50000 100000`), and it DOES
   throttle a spinning loop (284/296 periods). Under runc, the container has its own cgroup AND the pod slice
   carries the quota too.
2. ⇒ **A one-container gVisor pod is correctly quota'd.** The 27 gVisor cells are not all dead.
3. ⇒ **A two-container gVisor pod is NOT.** Driver + node share one unlimited sandbox under ONE 0.5-CPU pod
   quota. The driver's CPU silently eats the node's budget, and the *pacer itself throttles* — injecting
   coordinated omission straight into the instrument. **The M1 two-container fix does not exist under gVisor.**

---

## The four changes

### C1 — the host-facts collector: POD-level cgroup, containerd OCI annotations, `/proc/<pid>/exe` identity

| | before (broken) | after |
|---|---|---|
| enumerate cells | `crictl ps` + jq on CRI labels | containerd's on-disk OCI spec: `/run/containerd/io.containerd.runtime.v2.task/k8s.io/*/config.json` → `io.kubernetes.cri.{sandbox-name,sandbox-uid,container-type}`. **No `crictl`.** |
| the cgroup | the **container's**, by container id — **does not exist under gVisor** | the **pod slice**, `kubepods-pod<uid with - → _>.slice`. Exists and carries the quota under BOTH runtimes. |
| pre/post delta | `.pre` file keyed by container id; the source of P0-4 | **deleted.** A pod slice is created fresh per pod and its counters start at zero ⇒ **the absolute value IS the delta.** (Evidence + the restart caveat below.) |
| sandbox identity | containerd's `runtime_handler` | `/proc/<pid>/exe` for every proc in the pod's cgroup — the host kernel's own record. **Fail-closed.** |
| deps | installs `jq tar`; **uses `find`, which `amazonlinux:2023` does not have** ⇒ 127 under `set -e` | installs `jq tar findutils`, and **proves each tool on a positive control before trusting its silence.** |

**⚠ `comm` IS NOT IDENTITY.** gVisor's sentry re-execs itself: its host `comm` is literally `exe`. A first cut
that grepped `comm` for "runsc" labelled a **gVisor cell as runc**. Use the kernel's `/proc/<pid>/exe` symlink.

**The "counters start at zero" claim — evidence, and the edge it leaves open.**
Five reads across both runtimes, `nr_periods × 100 ms` vs pod age: 248→24.8 s (25 s pod), 232→23.2 s (~23 s),
230→23.0 s (~23 s), and one pod sampled twice, 37→3.7 s then 296→29.6 s. The counters track pod age from zero
under BOTH runtimes. Pod UIDs are unique, so a slice is never reused across pods.

**BUT a pod slice survives a CONTAINER RESTART.** A cell whose container crashed and restarted would carry the
*failed attempt's* throttling and CPU into the published counters — a plausible, positive, and WRONG number that
`--expect-cell` cannot see (the name still matches). Our cells are `restartPolicy: Never`, but that is a
property of the manifest, not an assertion.
⇒ **the collector records `restart_count`, and the gate REFUSES any cell with `restart_count > 0`.**
This is the pod-level analogue of the container-id-keyed `.pre` file that P0-4 was about, and it must not be
re-introduced as an assumption.

Identity rule (fail-closed):
* every exe resolves to the runsc binary ⇒ `runsc`
* any exe is the app binary (`floor` / `conclave-node`) ⇒ `runc`
* no procs readable, or any exe unreadable ⇒ **`unknown` ⇒ the gate REFUSES**

### C2 — the gate's `HostFacts` schema follows the physics

`cpu_stat_delta` becomes a lie twice over: it is no longer a *delta*, and it is no longer the *container's*.
Proposal:

```
host_facts := {
  cell, source:"host",
  sandbox: "runc"|"runsc"|"unknown",       # from /proc/<pid>/exe. `unknown` ⇒ REFUSE.
  sandbox_evidence: [ "<exe path>", ... ],  # DISCLOSED, so a human can audit the call
  pod_cgroup: { path, cpu_max, cpu_stat: {nr_periods, nr_throttled, throttled_usec, usage_usec} },
                                            # AUTHORITATIVE under both runtimes. Absolute, zero-start.
  container_cgroup: null | { ...same... },  # runc ONLY. `null` under gVisor is a FACT, not an absence.
  runtime_version
}
```
* `usage_usec` stays `Option<u64>` — **`absent` ≠ `null` ≠ `0`**, and `#[serde(default)]` stays FORBIDDEN on
  evidence fields.
* **`cross_check` (in-pod vs host) must compare LIKE WITH LIKE.** The in-pod capture sees the *container's*
  cgroup. Comparing it to the *pod* cgroup would diverge on **every runc cell** (the pause container's cgroup is
  in the pod's total) — turning the check into noise operators learn to ignore, which is worse than no check.
  ⇒ cross-check in-pod against `container_cgroup` when it exists; under gVisor emit an explicit
  **`CROSS-CHECK NOT-APPLICABLE (no container cgroup under runsc — see M9)`**, which is DISCLOSED, never silent.
* the **host witness** (`usage_usec/wall_ns`) uses the POD cgroup. Under gVisor that includes the sentry's
  syscall-interposition CPU — which is **correct**: that CPU *is* part of what a duty cycle costs under gVisor,
  and characterizing it is the entire point of D16.

### C3 — ★ M21 (NEW, a PLANNING defect): all session cells use ONE geometry ★

If the gVisor session cells become two pods while the runc session cells stay two-containers-one-pod, then the
runc-vs-gVisor comparison **confounds the sandbox with the measurement geometry**. Two variables move at once
and neither arm is attributable. This is not an implementation bug — the plan never stated that the sandbox arm
must hold geometry fixed.

⇒ **Every session cell becomes TWO PODS, on both runtimes**: driver pod (runc, generous, unquota'd) + node pod
(the sandbox under test, quota'd), connected by pod IP. Also *more product-faithful* — D5's edge is any-pod TCP
— and it doubles as the ratified `tcp-pod2pod-rt` cell.

Consequences to handle:
* the driver must **retry the connect** (the node pod may not be up yet) — cloud P0-8 already required this.
* the two pods must be **co-located on the measured node** but must NOT contaminate each other: the driver is
  unquota'd, so pin both to the node and let the node's spare cores carry the driver.
* `pod-single.yaml`'s **pod anti-affinity refused to co-schedule two cells** (measured: `FailedScheduling`).
  The two-pod design MUST NOT trip it — the driver+node pair is ONE cell and must be allowed together, while
  two *different* cells must still be forbidden. **This guard is load-bearing and easy to break.**

### C4 — `smoke.sh` / `run-matrix.sh` / `gvisor-installer.yaml`

* drop the `crictl` verify step (see the retraction in `M9-EVIDENCE.md` — `crictl` probably *does* exist; we
  simply no longer depend on it). Verify the runsc handler by **running a gVisor pod and reading `/proc/exe`.**
* cells run **SERIALLY** — the anti-affinity enforces it, and that is correct for measurement isolation.
* the smoke test stays the **mandatory exit criterion**: no matrix run until one cell of every geometry
  (single-pod runc, single-pod gVisor, two-pod runc, two-pod gVisor) has run end-to-end and the gate has
  PUBLISHED it *and* REFUSED a deliberately mislabelled copy of the same bytes.

---

### C5 — ★ THE STRUCTURAL FIX: the collector becomes a RUST BINARY in the gate's own crate ★

**This is the root cause, not a style preference.** Every P0 in this slice's producer/consumer seam has the same
shape: the collector emits `{pre,post}`, the gate reads `cpu_stat_delta`, nothing subtracts them, and
`#[serde(default)]` turns the schema mismatch into a silent `None` — so every backoff cell PUBLISHED with zero
throttling evidence and the naive-cell trap could not fire on real data. It was green in tests and inert in
production.

That seam exists because **producer and consumer are written in different languages with a hand-maintained JSON
contract between them.** No compiler checks it. And the producer is a **bash script embedded in a YAML block
scalar — an artifact that CANNOT be unit-tested, which is precisely why it never was.** Rule 3 ("a fail-closed
gate validated only against hand-written fixtures is not validated") was aimed at the gate; the *producer* was
never testable at all.

⇒ **`l3c-hostfacts` becomes a Rust binary in `bench/`, shipped in the same image as `floor` / `l3c-verify`,
and it SHARES THE STRUCTS with `l3c-verify`.** The seam cannot drift, because the compiler owns it.

It reuses the existing injectable-root pattern (`env::capture(root: &Path)`, already fixture-tested in
`bench/tests/l3c_provenance_capture.rs`): the collector takes `--host-root <path>`, so a test can build a
**synthetic cgroup + containerd tree in a tempdir — one runc-shaped, one runsc-shaped (no container cgroup, all
procs' exe → runsc)** — and assert the emitted JSON. That is an EXECUTABLE ORACLE for the producer, which is
what rule 7 demands and what has never existed.

It also DELETES, as dependencies: `dnf`, `jq`, `findutils`, `bash`, `crictl`, and the YAML heredoc.

The DaemonSet keeps only what genuinely needs privilege: `hostPID: true`, `privileged`, and the host mounts
(`/sys/fs/cgroup`, `/run/containerd`, `/var/log/pods`, `/proc` via hostPID).

---

### C6 — a LATENT defect found while reading `bench/src/env.rs` (for the board to rule on)

`parse_cpu_stat` defaults `nr_periods` / `nr_throttled` / `throttled_usec` to `0` when the line is absent, and
its doc comment justifies this as safe because *"a zeroed counter can only ever make the gate STRICTER"*.

**That argument is FALSE for one arm.** It holds for `--label-expect-throttle yes` (absent ⇒ 0 ⇒ "did not
throttle" ⇒ REFUSE — stricter). It **inverts** for `--label-expect-throttle no`, the *unthrottled control*, where
the gate refuses when throttling is PRESENT: absent ⇒ 0 ⇒ "did not throttle" ⇒ **PASSES**. A control cell whose
`cpu.stat` lacked the counters would be certified clean **with zero evidence**.

Currently latent, not live: a wholly-absent `cpu.stat` yields `cpu_stat: None` ⇒ `cpu_stat_delta: None`, which the
gate's required-facts check already refuses. The hole is only reachable via a `cpu.stat` that is PRESENT but
PARTIAL — which is exactly what a virtualized `/sys` (gVisor) could hand us.

**A justification that does not hold is a bug awaiting a refactor.** Proposal: make the three counters `Option`
like `usage_usec`, and let the gate refuse on absence in BOTH arms. Board to rule.

---

## The standing question for every reviewer

**Which legitimate experiment does this design forbid?** and **write the ratio — whatever cancels is what the
check is blind to.** Both rules were earned in this slice; both are in `CLAUDE.md`.
