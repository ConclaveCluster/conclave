# M9 — SETTLED ON REAL INFRASTRUCTURE (not on a literature search)

**Venue:** EKS `conclave-l3c-smoke`, us-east-1, one c7g.xlarge / AL2023 / containerd 2.2.4 (config v3) /
gVisor `latest` (systrap platform, Graviton has no nested virt). Cluster destroyed after the run.

**The question (M9):** three reviewers concluded from the gVisor literature that runsc cannot enforce
*per-container* CPU limits. If true, the two-container M1 fix does not exist under gVisor and the backoff
arms would have published silently wrong numbers. **We did not redesign on a literature search.** We ran a
BusySpin duty loop (wants a full core) under a 0.5-CPU quota and read the **host's** cgroup.

---

## The measurement

| | **runc** (positive control) | **gVisor / runsc** |
|---|---|---|
| app container's own cgroup on the host | exists, `cpu.max = 50000 100000` | **does not exist — 0 matches for the app container id** |
| where the processes actually live | the container's own scope | ONE *sandbox* scope, `cpu.max = **max** 100000` (**unlimited**) |
| pod slice `cpu.max` | `50000 100000` | `50000 100000` |
| did a spinning loop throttle? | **229 / 248 periods** | **284 / 296 periods** |
| `usage_usec` over ~25 s wall | 12.42 s ⇒ **0.497 CPU** vs a 0.500 quota | 10.91 s / 23 s ⇒ ~0.47 CPU |

Cgroup paths observed:
```
/sys/fs/cgroup/kubepods.slice/kubepods-pod<UID>.slice            cpu.max = 50000 100000   <- THE ONLY LIMIT
  └── cri-containerd-<SANDBOX-id>.scope                          cpu.max = max 100000     <- 10 runsc procs, UNLIMITED
```

## The verdict — M9 is LIVE, but narrower than the smoke test's binary

**The quota DOES bind a spinning loop under gVisor — but only at the POD level.** All runsc processes sit in
a single *unlimited* sandbox scope; enforcement happens solely because that scope is a child of the pod slice
and cgroup-v2 quota is hierarchical. The app container has **zero cgroups of its own.**

1. **Single-container gVisor cells are VALID.** One container ⇒ the pod quota *is* the container quota. The 27
   gVisor cells are not all dead.
2. **The two-container M1 fix DOES NOT EXIST under gVisor.** A driver + node in one pod land in one unlimited
   sandbox under **one shared** 0.5-CPU pod quota. The driver's CPU would silently eat the node's budget, *and*
   the pacer itself would throttle — injecting coordinated omission directly into the instrument. Those cells
   would have published confident, wrong numbers.
   **⇒ the gVisor session cells MUST become TWO PODS** (driver pod: runc, generous; node pod: gVisor, quota'd;
   connected by pod IP). Which is *also* more product-faithful — D5's edge is any-pod TCP — and doubles as the
   ratified `tcp-pod2pod-rt` cell.

## What this ALSO explains: why the host-facts collector was never going to work

The collector reads the **container's** `cpu.stat`, located by container id. Under gVisor **that cgroup does not
exist** (0 matches, measured above). It was not reading a stale object — it was reading an object that *is not
there*. Its own comment asserted the opposite:

> *"Found by container id — works identically for runc and for runsc"* — **measured FALSE.**

An assumption written as a fact and never executed. That is the root cause this review exists to kill.

**Its second, independent defect:** the collector image is `amazonlinux:2023`, which **has no `find`** (proved
directly in this run), and its bootstrap installs only `jq tar`. Line 94 is `CG=$(find /sys/fs/cgroup …)` under
`set -euo pipefail` — a 127 in a command substitution, which `set -e` turns into an immediate exit. A missing
dependency, provable by inspection.

### ⚠ RETRACTED: "crictl is absent from the AL2023 node."
Earlier in this session I concluded that from `find /host/usr /host/opt /host/bin -name "crictl*"` returning
nothing — **run in a container that had no `find`.** The same swallowed 127. Evidence *against* the claim: the
`gvisor-installer` initContainer runs `/host/usr/bin/crictl … | grep -q runsc` under `set -e` and **succeeded**
(it reached Running, and gVisor pods scheduled). So `crictl` very likely DOES exist at `/usr/bin/crictl`.
**The claim is withdrawn as unproven.** The redesign drops `crictl` anyway — not because it is missing, but
because containerd's on-disk OCI annotations are a simpler host-sourced source of truth, and the sandbox
identity has to come from `/proc/<pid>/exe` regardless.

---

## The forced redesign — every number host-sourced, `crictl` gone

Three mechanisms, each **validated live on both runtimes** in this run:

**1. Cell enumeration — from containerd's on-disk OCI spec. No `crictl`.**
`/run/containerd/io.containerd.runtime.v2.task/k8s.io/<id>/config.json` carries
`io.kubernetes.cri.{sandbox-name, sandbox-uid, container-type}`. `sandbox-name` IS the pod name (`l3c-<cell>`).
Verified: 20 task dirs, every pod correctly named and UID'd.

**2. The measurement — the POD-level cgroup**, `kubepods-pod<UID with - → _>.slice`.
It exists under both runtimes, carries the quota under both, and is the **only** enforcement point under gVisor.
For a one-container pod it is exactly the subject. Its counters **start at zero** per pod (the slice is created
fresh), so the absolute value IS the delta — which deletes the entire pre/post `.pre`-file machinery that
produced P0-4.
*Note this is not a compromise: under gVisor the sentry's syscall-interposition CPU is genuinely part of the
cost of running the workload in gVisor. Pod-level accounting captures it. That is what D16 wants to characterize.*

**3. Sandbox identity — the host kernel's `/proc/<pid>/exe`, fail-closed.**
| runtime | what the HOST sees running in the pod's cgroup | MEASURED? |
|---|---|---|
| runc | `comm = floor pause sh` | ✅ measured |
| runc | `exe` = *not captured* — per `deploy/l3c/Dockerfile:43` it is **`/usr/local/bin/floor`** | ⚠ **NOT measured** — a repo fact, not an observation |
| runsc | `comm=exe` ×10, **`exe=/usr/local/bin/runsc`** ×10, cmdline `runsc-sandbox` / `runsc-gofer` — the app is INVISIBLE to the host kernel | ✅ measured |

Rule (fail-closed): **check `runsc` FIRST** — the presence of a runsc exe is positive proof of sandboxing, whereas
the presence of an app exe proves "not sandboxed" ONLY if no runsc exe is present. Then: any exe is the app
binary ⇒ `runc`. Procs empty, or an exe unreadable, or unclassifiable ⇒ **`unknown` ⇒ REFUSE.**

> ### ⚠ RETRACTED: `exe=/app/floor`.
> An earlier revision of this table recorded `exe=/app/floor` for the runc arm. **That was never measured.** The
> runc pod's `exe` was never printed — only its `comm`. `/app/` does not exist in the image; the Dockerfile
> installs to `/usr/local/bin/`. **This was a fabricated observation in the document written to establish the
> facts — a D3 violation at the source.** It also mattered: **both `floor` and `runsc` live under
> `/usr/local/bin/`**, so an identity rule reasoned against `/app/` would have been reasoning about a path that
> does not exist. The rule above therefore matches on the **basename** (`…/floor$`), never on a directory prefix.
> *Second retraction in this document. See RC8 — a retraction is a TRIPPED WIRE, not a correction.*

⚠ **`comm` IS NOT IDENTITY.** gVisor's sentry re-execs itself, so its host `comm` is literally **`exe`** — a
first cut that grepped `comm` for "runsc" silently labelled a **gVisor cell as runc**. `comm` is a 15-char field
the process controls. `/proc/<pid>/exe` is a kernel-maintained symlink to the real binary. Use the symlink.

---

## Method notes earned the hard way in this run (all are instances of `absent ≠ null ≠ 0`)

* **`find` is not in `amazonlinux:2023`.** It exited 127, `2>/dev/null` swallowed it, and the empty string read
  as "no throttling." Three "NO CGROUP FOUND" verdicts were a **missing binary**, not evidence.
  ⇒ **A tool must prove itself on a positive control before its silence is believed.**
* **A `hostPath: /` mount does NOT include `/sys`** (submounts are not recursive). Mount `/sys/fs/cgroup`.
* **Reading host `/proc/<pid>/*` requires `hostPID: true`** — without it the host PIDs do not exist in the
  reader's namespace and every lookup returns empty. Which then defaulted to `runc`. Fail-open, again.
* **`pod-single.yaml`'s pod anti-affinity WORKS** — it refused to co-schedule two cells on one node
  (`FailedScheduling: didn't match pod anti-affinity rules`). Cells must be run **serially**. This is the
  measurement-isolation guarantee doing its job, not a bug.
