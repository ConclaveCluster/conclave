# L3.C-3 — STEP 3, THE DEPLOY LAYER. Implementation report.

**Scope: `deploy/l3c/**` only.** I did not touch `bench/src/**` or `bench/tests/**`.

**Status of the pre-written contract in my scope: 4 of 5 pass.** The fifth is a defect **in the test**, proved
with a transcript, reported and NOT touched (§5).

```
l3c_matrix_manifest.rs      the_ratified_matrix_satisfies_every_parameter_the_design_ratified  ok
l3c_matrix_manifest.rs      the_runners_enumerated_cell_list_equals_the_ratified_matrix_manifest ok
l3c_probe_authentication.rs every_evidence_shell_sources_the_probe_preamble                    ok
l3c_probe_authentication.rs no_evidence_shell_silences_stderr_or_swallows_a_failure            ok
l3c_probe_authentication.rs a_required_tool_that_is_absent_from_path…naming_the_tool           FAILED  ← TEST DEFECT (§5)
```

---

## 1. WHAT I BUILT

| file | what |
|---|---|
| `lib/probe.sh` **(new)** | FF1. `probe_die` / `require_tool` / `require_host_pid` / `require_cgroupfs` / `probe_authenticate_host`. Dies LOUDLY, NAMING the missing thing, **before** any evidence command. Sourced by `run-matrix.sh` + `smoke.sh`; **EXECUTED by the collector DaemonSet** as its pre-flight; **shipped in the image**. |
| `matrix.json` **(new)** | The RATIFIED matrix. 35 cells × N=3 × M=3 = **315 planned executions**. §2. |
| `run-matrix.sh` | Rewritten. **ONE** cell enumeration; `--list-cells` prints it and the execution loop iterates it; N=3 replicas **in parallel, one per node**, cells serial per node; per-execution facts/marks/pod cleanup; the gate runs **on the node**. |
| `pod-single.yaml` | THE SUBJECT (one container). Also the subject of both two-pod geometries. |
| `pod-driver.yaml` **(new)** | THE PEER/DRIVER pod: runc, **Guaranteed at an explicit limit**, own pod IP via downward API. |
| `pod-session.yaml` | Narrowed to **the runc SINGLE-POD GEOMETRY CONTROL** (driver + node, two containers, one pod). |
| `hostfacts-collector.yaml` | Rewritten: runs the **`l3c-hostfacts` Rust binary** (`--interval-ms 50`, 20 Hz), `resources.limits.cpu: 100m`, host tree under `/host`, FF1 pre-flight. No `dnf`/`jq`/`findutils`/`crictl`/heredoc. |
| `Dockerfile` | Ships `l3c-hostfacts` + `lib/probe.sh` (`/usr/local/lib/l3c/probe.sh`). |
| `smoke.sh` | Rewritten. FF5: fail-CLOSED (`jq -e … // error`), **a verdict is an assertion**, four geometries end-to-end through the **matrix's own code**, mislabel-refusal on the **same bytes**, FF2, **claim 13**, **claim 14**, `preflight-ok.json`. |
| `gvisor-installer.yaml` | `crictl` verify dropped; the **"systrap" assertion deleted** (team-lead addendum, claim 14); config-dump stderr no longer swallowed; FF1 tool check. |
| `evidence/local-reproduction.md` **(new)** | FF3 transcripts for **every** factual claim I put in the code. |

**Wiring (no phantoms).** `probe.sh` ← sourced by `run-matrix.sh:60` and `smoke.sh:57`, **executed** by
`hostfacts-collector.yaml` (`bash /usr/local/lib/l3c/probe.sh authenticate-host /host/sys/fs/cgroup`), shipped
by `Dockerfile`. `matrix.json` ← `run-matrix.sh:enumerate_executions` ← `--list-cells` **and**
`run_replica`/`render_all_manifests` ← `smoke.sh::cell_json`. Delete any one of them and the campaign stops.

---

## 2. THE RATIFIED MATRIX (35 cells) — and the D9 legality that shaped it

D9's coded rule (`yes ⇒ demand ≥ 1.5× quota`, `no ⇒ demand ≤ 0.5× quota`) is **much more binding than it
looks**, and it is what the matrix is shaped by. Written out, per demand class:

| demand | cpu=0.5 | cpu=1 | cpu=2 | cpu=3 | cpu=max |
|---|---|---|---|---|---|
| **1000 mc** (ring/tcp/cadence/tcp-pod2pod/session 2-pod) | `yes` ✓ | **ILLEGAL** for spin/none (demand == quota: the CFS boundary) | `no` (exactly on the 0.5× line) | `no` ✓ | `no` ✓ |
| **2000 mc** (log, session 1-pod) | `yes` ✓ | `yes` ✓ | only `open` | only `open` | `no` ✓ |

Consequences, all deliberate:
* **No cpu=1 spin/none cell exists.** It cannot: `yes` needs demand ≥ 1500 mc, `no` needs ≤ 500 mc, and `open`
  is forbidden for spin. **The operator's only escape would be to lie**, which is precisely what D9 was raised
  to prevent. The 1.0 boundary is measured by the cadence-**backoff** cells (`open`) instead.
* **Every `no` control sits at `cpu: max` or `cpu: 3`**, never at cpu=2. That makes the controls immune to the
  demand derivation being off by a thread: an unquota'd cell cannot throttle *at all* (physics), and `cadence`
  at cpu=3 is genuinely single-threaded (no pacer, no echo peer).
* **`log` only at `cpu: max`** — M20 drops it at tight quotas, and at 2/3 it can only be `open`, which is not
  what a zero-syscall control is for.
* The **cpu=3 tier** is the "a quota is attached but generous" control (`*-cpu3-cadence-spin`): it separates
  *the quota exists* from *the quota binds*.
* **14 cells are `cpu: max`.** They are **Burstable by construction** — there is no way to express "no CFS
  quota" in a Guaranteed pod (measured: `[E:local-05]`).

**Schedulability on the real 4-vCPU node** (allocatable ≈ 3695 mc after DaemonSets): worst case is a two-pod
cell at cpu=1 (1000 + 1500 driver = 2500) and the cpu=3 cadence cell (3000). **No two-pod cell exists above
cpu=1** — a cpu=3 two-pod cell (3000 + 1500) would be **unschedulable**, which is why the session two-pod
control lives at `cpu: max` instead.

**Cost:** 25 sweep cells + 10 cadence cells × 3 runs ≈ **5 hours** on 3 boxes ≈ **$3**.

---

## 3. BUGS FOUND (mine, and caught by executing)

| # | title | root cause | fix |
|---|---|---|---|
| B1 | **My smoke's jq read the wrong schema** | `Fact<T>` is **ADJACENTLY tagged** (`{"state":…,"value":…}`), not internally. I wrote `.pod_cgroup.cpu_stat.nr_throttled`; the truth is `.pod_cgroup.value.cpu_stat…`. **This is the same class of defect that made the last smoke print a fabricated M9 verdict.** | Ran the REAL `l3c-hostfacts` against a synthetic host tree and read its REAL bytes (`[E:local-09]`). Corrected, plus an explicit `.state != "present" ⇒ error` check. |
| B2 | **I inverted the pod2pod geometry** | I assumed `tcp-echo` could only `--connect`, so I made the SUBJECT listen and rendered `tcp-echo --connect … --connect-timeout 120` — **a flag that does not exist**. | The binary's usage string says `(--connect \| --listen) [--accept-timeout]`. The **peer LISTENS** in both two-pod geometries; `floor --probe tcp --peer` connects out. One code path now, no inversion (`[E:local-10]`). |
| B3 | **My own lint violation** | `probe.sh`'s error message contained the literal `2>/dev/null` on a non-comment line. | Reworded. **The lint is right**: an opt-out marker is how a lint dies. |
| B4 | **`set -e` footgun** | `[ "$probe" = "session" ] && floor_pod="$peer"` returns 1 when false and **kills the function**. | `if … then … fi`. (This is the same shape as the `set -u` crash that killed the last runner on cell #1.) |
| B5 | **The mislabel arm corrupted TWO things** | My first draft passed a wrong `--expect-pod-uid` *and* a wrong `--label-sandbox`. The gate would have refused **for the UID**, and I would have "proved" a sandbox check that might not exist. | The mislabel arm now flips **exactly one term** and keeps the honest UID (`execute_one` records it, since the pod is deleted afterwards). |
| B6 | **`kubectl create --dry-run=client` is not cluster-free** | It downloads the OpenAPI schema from the apiserver. My "client-side, no cluster spend" preflight would have failed on a fresh box. | Moved to *after* cluster creation and *before* the 5-hour run — where it is worth something. Comment corrected. |
| B7 | **The runner never applied the DaemonSets** | The smoke applies them on the SMOKE cluster, which it destroys. The matrix cluster had never seen them; the runner only checked `rollout status`. | `run-matrix.sh` now applies both (idempotent) before asserting the rollout. "The operator remembers" is not a mechanism. |
| B8 | **A smoke cluster taint would have stranded coredns** | I copied the taint from `cluster.yaml`, where a separate `system` nodegroup exists to hold coredns. The smoke has ONE node. | No taint in the smoke cluster; the pods' tolerations are harmless without one. |

---

## 4. WHAT I EXECUTED vs MERELY WROTE

**EXECUTED (transcripts in `evidence/local-reproduction.md`):**
* `docker --cpus=0.5`, linux/arm64, on the built image — **the whole runc chain, for $0** (CLAUDE.md rule 3b):
  the real quota (`50000 100000`), **200/200 periods throttled**, `usage_usec` = 0.502 CPU, identity closing to
  0.032 %, and `cycle_cost 364 ns` (wall) vs `182 ns` (kernel) = **exactly 2×, the quota** — P1-A's warning,
  reproduced.
* ★ **The ratification experiment.** The single-pod session cell at cpu=0.5 (driver + node in ONE cgroup).
  **I predicted it would be a designed-to-fail cell and I was wrong** — it produces 3 valid points. But its
  **p99 is 54 ms against a 2.44 µs min**, 1306/1307 periods throttled: **a 10–30 µs CNI hop is 0.05 % of that
  signal.** That is why the attributable geometry-control pair is the **unquota'd** one, and why the
  tight-quota single-pod cells are ratified as the **disclosed contamination arm**.
* An **unquota'd** cgroup: `cpu.max = max`, **`nr_periods = 0`**, full `usage_usec` — so D4's periods tooth
  **must** be conditioned on a quota being attached, or all 14 `cpumax` cells (including DEBT-7's coefficient
  cell) are refused.
* **A free 3-node k3d cluster**: all **423 rendered manifests** validated against a **real apiserver**; the
  **anti-affinity proved in BOTH directions** (my own peer admitted to the node; a foreign cell **refused**,
  `didn't match pod anti-affinity rules`; the same cell on another node **schedules** — which is what N=3 in
  parallel needs); `cpu: max` ⇒ **Burstable**, quota'd ⇒ **Guaranteed**.
* **The REAL `l3c-hostfacts`** against a synthetic host tree, both arms → **FF2 rehearsed offline on real
  bytes** (`runc` vs `runsc`), claim-13 counters, claim-14 platform (`systrap`, **read**).
* **Every invocation `run-matrix.sh` renders**, against the real binaries: zero argument defects, and
  `--mark-window` really touches `<run>.sweep-begin/end`.
* `run-matrix.sh --list-cells` (315 lines, no IMAGE, no kubectl); sourcing `run-matrix.sh` is inert.
* The smoke's jq on all four inputs: a real **`0` is a value**; `null`, absent, and an empty series all **die**.

**WRITTEN BUT NOT EXECUTED (needs EKS — and the reason is now a transcript, not a claim):**
* `smoke.sh` end to end, and `run-matrix.sh --run`. Both need gVisor (there is no runsc on macOS/OrbStack) and
  a multi-node EKS cluster with the containerd task dir. Everything **inside** them that could be run locally
  was: the enumeration, the rendering, the manifests, the scheduling, the jq, the binaries' arguments, and the
  collector's real output.
* `kubectl exec … l3c-verify …` (the gate on the node) — the flags are verified against the built binary; the
  invocation itself needs a pod.

---

## 5. ★ A PRE-WRITTEN TEST IS WRONG. I DID NOT TOUCH IT. ★

**`bench/tests/l3c_probe_authentication.rs:47-55`** — `probe_sh()` does:

```rust
Command::new("bash").arg("-c").arg(&script).env("PATH", path).output().expect("bash must be invocable")
```

with `path` = a directory that does not exist. **Rust resolves the program through the CHILD's `PATH`**, so
**`bash` itself cannot be found** and the test panics at `.expect("bash must be invocable")` — *before it can
assert anything about the probe.* Proved in isolation:

```
Command::new("bash")      + PATH=<empty>  => Err(Os { code: 2, kind: NotFound })
Command::new("/bin/bash") + PATH=<empty>  => Ok(ExitStatus(0))
```

**The fix belongs to the test's author: `Command::new("/bin/bash")` (one word).** The positive-control arm
(`require_tool sh` on a normal PATH) **passes against my `probe.sh` today** — the panic is on the second call.

**The probe satisfies the test's INTENT**, run identically with bash resolved absolutely: exit **1**, the
message **names `find`**, and **`REACHED-THE-EVIDENCE` is never printed** — it dies *before* the evidence
command, which is the whole of FF1 (`[E:local-08]`).

*I could have made this test pass by committing a `deploy/l3c/no-such-bin-dir/bash` symlink. That is gaming a
fixture, and it is exactly the kind of thing this review board exists to catch. I did not.*

---

## 6. CROSS-SEAM NOTES FOR THE RUST IMPLEMENTER (not defects — coupling I depend on)

1. **The collector runs with `--host-root /host`** and the DaemonSet mounts `/host/{proc,sys/fs/cgroup,run/containerd,var/log/pods,usr/local/bin}`. It **cannot** be `/`: the host's `/usr/local/bin/runsc` would have to shadow the container's `/usr/local/bin`, deleting `l3c-hostfacts` itself. Your `RUNSC_BIN`/`CGROUP_ROOT`/`PROC` constants are already relative and joined onto the root — this works as-is. ✔ verified by reading `hostfacts.rs`.
2. **`nr_periods == 0` is LEGITIMATE for the 14 `cpu: max` cells** (measured, `[E:local-03]`). D4's periods tooth must fire only when a quota is attached.
3. **The `cpumax` cells are Burstable** ⇒ `kubepods-burstable.slice/`. Your pod-slice search already handles both prefixes. ✔
4. **The subject container is named `conclave-node` in every template**, whatever binary it runs — your container-cgroup and restart-count lookups key on it.
5. **`--mark-window` is passed to EXACTLY ONE process per execution** (the one running the sweep — `floor`). Two writers would race on the same `sweep-begin` and the mtime would be the last toucher's. `conclave-node` accepts the flag and is deliberately not given it.
6. For `tcp-pod2pod`, floor runs with `--peer` (not `--listen`), so it stamps `env_facts` (the SUBJECT's slot) — which is correct, and is a happy consequence of your peer-connects-out design.

---

## 7. WHAT IS NOT DONE / UNCERTAIN

* **`just check` / `just test` are RED** — entirely from `cargo fmt` diffs in the parallel implementer's
  in-flight files (`bench/src/hostfacts.rs`, `bench/src/bin/l3c-hostfacts.rs`, `bench/src/bin/l3c-verify.rs`).
  **Zero fmt/clippy findings in my scope** (it contains no Rust). I did not run `cargo fmt` on their files.
* **The smoke has never run on EKS.** Everything runnable without gVisor + EKS has been run.
* **The 100m collector limit vs 20 Hz** — I moved to the binary's in-process `--interval-ms 50` precisely to fit
  it, but I have not measured the collector's CPU under load on a real node. If it throttles, samples arrive
  late and the bracket slack grows (it is DISCLOSED by the gate, not silent).
* **The two-pod cells have never been run at all** (they need `--listen-addr`/`--peer`, which landed while I was
  writing). Their arguments are verified; their *behaviour* across pods is not.
* **The `evidence/smoke-<sha>.md` transcript is written by `smoke.sh`** at run time and must be COMMITTED
  afterwards (FF3). It does not exist yet.
* I did **not** commit anything.
