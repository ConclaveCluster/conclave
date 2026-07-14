# Evidence — THE FREE REPRODUCTION (CLAUDE.md rule 3b), L3.C-3 deploy layer

> **★ 3b. THE FREE REPRODUCTION COMES FIRST. "IT NEEDS THE CLOUD" IS A CLAIM, AND IT NEEDS A TRANSCRIPT. ★**

**Venue:** the dev box — macOS/arm64, **OrbStack** (`Docker Engine 29.4.0`, server `linux/arm64`, **cgroup v2**,
`CgroupDriver=cgroupfs`, 10 CPUs) and **k3d v5.9.0 / k3s v1.35.5** (a 3-agent cluster, created and destroyed).
**Cost: $0.** Every transcript below records **the exact command, its EXIT STATUS, and its raw output** (FF3).

The image is `deploy/l3c/Dockerfile` built for `linux/arm64` from a clean `git archive HEAD` (`dc5564f`), so the
binaries are the ones the campaign ships — not a host build.

**This file exists because five ratified parameters and four code comments in this slice would otherwise have
been assertions.** Three of them turned out differently from what I predicted before running them.

---

## [E:local-01] `docker --cpus=0.5` imposes a REAL CFS quota — the POSITIVE CONTROL for throttling

The whole matrix rests on "a CFS quota throttles a spinning duty loop". Here it is, for free, on the machine the
campaign was designed on.

```
$ docker run --rm --platform=linux/arm64 --cpus=0.5 -v <out>:/out conclave-l3c:local \
    'echo "--- cpu.max BEFORE: $(cat /sys/fs/cgroup/cpu.max)"; cat /sys/fs/cgroup/cpu.stat;
     floor --probe cadence --idle spin --duration 20 --out /out/x.json --env-note "…" --run "…";
     cat /sys/fs/cgroup/cpu.stat'

--- cpu.max BEFORE: 50000 100000
--- cpu.stat BEFORE:
usage_usec 14953
nr_periods 0
nr_throttled 0
throttled_usec 0

CADENCE metric=node-cadence-idle valid=true idle=spin wall_ns=20000098998 clock_reads=53656
        clock_refresh_cycles=1024 iterations=54943744 iterations_per_sec=2747173 cycle_cost_ns=364
        max_read_gap_ns=55232056 cpu_cycle_cost_ns=182
MEMORY peak_bytes=4542464 max=max
IDENTITY-RESIDUAL metric=node-cadence-idle idle=spin wall_ns=20000098998 residual_ns=6376998 closes=true

--- cpu.stat AFTER:
usage_usec 10048432
user_usec 3928480
system_usec 6119951
nr_periods 200
nr_throttled 200
throttled_usec 9962814
```
**exit 0.**

* `cpu.max = 50000 100000` — a real 0.5-CPU quota, 100 ms period.
* **200 / 200 periods throttled.** A BusySpin duty loop wants a whole core; the quota bit every single period.
* `usage_usec` 10.048 s over 20.000 s wall = **0.502 CPU against a 0.500 quota.**
* `nr_periods = 200` over 20 s ⇒ the 100 ms CFS period, confirmed. **D4's physics tooth** (*a quota is attached
  and `nr_periods == 0` ⇒ REFUSE*) forbids no legitimate experiment: ≥190 periods in 19 s is arithmetic.
* The conservation identity CLOSES to 6.4 ms in 20 s = **0.032 %**.
* ★ `cycle_cost_ns = 364` (wall-derived) vs `cpu_cycle_cost_ns = 182` (kernel-derived) — **exactly 2×**, which
  is the quota. This is **P1-A / D11's warning, reproduced**: a quota'd cell's *wall*-derived `cycle_cost`
  overstates the duty-loop cost by 1/quota. DEBT-7's coefficient must come from the **UNQUOTA'D** cell.

---

## [E:local-02] ★ THE RATIFICATION QUESTION: can a SINGLE-POD session cell survive its own quota? ★

**The design (D7) and `bench/tests/l3c_matrix_manifest.rs` REQUIRE a runc single-pod session cell at every
quota where a runc two-pod cell exists** — the GEOMETRY CONTROL. I predicted it would be worthless: driver +
node in one cgroup at cpu=0.5 is 2 cores of demand in half a core, so I expected the pacer to be starved and
**every rate to come back `RUN INVALID`, i.e. a cell designed to fail.** I ran it instead.

`floor --probe session` spawns `conclave-node` as a CHILD PROCESS in the same cgroup — which is precisely the
single-pod geometry's cgroup shape.

```
$ docker run --rm --platform=linux/arm64 --cpus=0.5 -v <out>:/out conclave-l3c:local \
    'floor --probe session --rates 5000,10000,50000,100000 --n 3000000 --read-timeout 30 \
           --out /out/local-runc-cpu05-session1pod-spin.json --env-note "…" --run "…"'

RUN VALID   metric=session-tcp-rt offered=5000   n=150000  min=2440 p99=54034431 p99_9=59834367 max=64258047
RUN VALID   metric=session-tcp-rt offered=10000  n=300000  min=2420 p99=55574527 p99_9=61767679 max=71172095
RUN VALID   metric=session-tcp-rt offered=50000  n=1500000 min=2374 p99=106692607 p99_9=150601727 max=175636479
RUN INVALID metric=session-tcp-rt offered=100000 reason=Unsustainable achieved_ops_per_sec=73903
SUMMARY metric=session-tcp-rt valid=true points=3 max_throughput_ops_per_sec=50000
MEMORY peak_bytes=123170816 max=max

--- cpu.stat AFTER:
usage_usec 65374036
nr_periods 1307
nr_throttled 1306
throttled_usec 66091167
```
**exit 0.**

**MY PREDICTION WAS WRONG, AND THE MEASUREMENT CORRECTED IT.** The cell *does* produce a curve — 3 valid
points — so it is ratifiable and is NOT a designed-to-fail cell.

**But read the number.** `p99 = 54 ms` against a `min` of **2.44 µs**: the tail is **entirely CFS stall**
(1306/1307 periods throttled), and the pacer is starved inside the subject's own cgroup (CLAUDE.md rule 4).
⇒ **A 10–30 µs CNI hop is 0.05 % of that signal — INVISIBLE.** So:

* the tight-quota single-pod session cells are RATIFIED as the **DISCLOSED contamination arm** (the M1 hazard,
  measured rather than argued), and
* the **attributable** geometry-control pair — the one that actually measures the CNI hop — is the **UNQUOTA'D**
  one (`runc-cpumax-session1pod-spin` vs `runc-cpumax-session2pod-spin`), where neither half throttles.

That is why the matrix ratifies BOTH, and why `pod-session.yaml` says so at the top.

---

## [E:local-03] An UNQUOTA'D cgroup: `nr_periods = 0` is a FACT, not a failure

The ratified `<runtime>-cpumax-*` cells (14 of 35, including **DEBT-7's coefficient cell**) are unquota'd. What
does the kernel report for them?

```
$ docker run --rm --platform=linux/arm64 conclave-l3c:local \
    'echo "cpu.max = [$(cat /sys/fs/cgroup/cpu.max)]";
     floor --probe cadence --idle spin --duration 5 --out /tmp/c.json --env-note u --run u >/dev/null;
     cat /sys/fs/cgroup/cpu.stat'

cpu.max = [max 100000]
usage_usec 5014350
user_usec 1977743
system_usec 3036606
nr_periods 0
nr_throttled 0
throttled_usec 0
```
**exit 0.**

* `cpu.max = max 100000` ⇒ `label_millicpu("max") = None` ⇒ the cell's label authenticates.
* **`nr_periods = 0`, and that is CORRECT**: with no bandwidth limit the kernel counts no CFS periods.
* `usage_usec = 5.014 s` over 5 s wall = **1.0 CPU** — a full core, and the number DEBT-7 needs.

⇒ **D4's `nr_periods == 0 ⇒ REFUSE` tooth MUST be conditioned on a quota being ATTACHED** (as D4 states). An
unconditional version would refuse all 14 unquota'd cells — including the one cell that supplies DEBT-7's
coefficient. *(Cross-seam note for `l3c-verify`: this is a live hazard, not a hypothetical.)*

---

## [E:local-04] ★ THE ANTI-AFFINITY, ON A REAL SCHEDULER — both arms, one run ★

`pod-single.yaml` / `pod-driver.yaml` carry a **new** anti-affinity construction I wrote for this round: two
ANDed match expressions — *any `l3c-cell`/`l3c-driver` pod* **whose `conclave/cell` execution key is NOT mine**.
It has to do two OPPOSITE things at once: **admit my own peer** (a two-pod cell needs both halves on one node)
and **refuse a leaked driver from a previous cell**. If it is wrong in either direction, every two-pod cell
either deadlocks for 25 minutes or is silently contaminated. **It is a discriminator, so it needs a
DIFFERENTIAL CONTROL (FF2).**

Venue: a free 3-agent k3d cluster, labelled/tainted exactly like `cluster.yaml`'s measured nodegroup.

### Arm A — my OWN peer, same node: BOTH must schedule
```
$ kubectl apply -f runc-cpu05-session2pod-spin-n1-r1.subject.yaml
$ kubectl apply -f runc-cpu05-session2pod-spin-n1-r1.peer.yaml
$ kubectl get pods -o custom-columns=NAME:.metadata.name,NODE:.spec.nodeName,PHASE:.status.phase

l3c-runc-cpu05-session2pod-spin-n1-r1        k3d-l3c-verify-agent-0   Pending
l3c-runc-cpu05-session2pod-spin-n1-r1-peer   k3d-l3c-verify-agent-0   Pending
```
**exit 0.** Both are **BOUND to the same node** (`.spec.nodeName` is set by the scheduler; `Pending` is only the
image pull of a deliberately bogus image ref — scheduling is the thing under test).

### Arm B — a DIFFERENT cell onto the SAME node: MUST be refused
```
$ kubectl apply -f runc-cpu05-ring-n1-r1.subject.yaml     # nodeSelector: the same node
$ kubectl get pod l3c-runc-cpu05-ring-n1-r1 -o jsonpath='{.spec.nodeName}|{.status.phase}'
|Pending
$ kubectl get events --field-selector involvedObject.name=l3c-runc-cpu05-ring-n1-r1

FailedScheduling   0/4 nodes are available: 1 node(s) didn't match pod anti-affinity rules,
                   3 node(s) didn't match Pod's node affinity/selector.
```
**exit 0.** `.spec.nodeName` is **EMPTY** — the scheduler REFUSED it, **naming the anti-affinity**. Fail-closed
and visible, which is the entire point: *a leaked driver BLOCKS the next cell instead of contaminating it.*

### Arm C — the same cell on a DIFFERENT node: must schedule (this is what N=3 IN PARALLEL requires)
```
$ kubectl get pod l3c-runc-cpu05-ring-n2-r1 -o jsonpath='NODE=[{.spec.nodeName}] phase={.status.phase}'
NODE=[k3d-l3c-verify-agent-1] phase=Pending
```
**exit 0.** ⇒ The three N-replicas run **in parallel, one per node**, exactly as D8 ratifies — and the
correction that cost a review round (*"the anti-affinity serializes cells"* — it does not; `topologyKey` is
`kubernetes.io/hostname`, so it forbids two cells **per node**) is now enforced by a rule that was **tested in
both directions.**

---

## [E:local-05] The QoS of a `cpu: max` cell — Burstable BY CONSTRUCTION

```
$ kubectl get pod l3c-runc-cpumax-cadence-spin-n3-r1 \
    -o jsonpath='qos={.status.qosClass} requests={…requests} limits={…limits}'
qos=Burstable   requests={"cpu":"1","memory":"1Gi"}   limits={"memory":"1Gi"}

$ kubectl get pod l3c-runc-cpu05-ring-n2-r1 -o jsonpath='…'
qos=Guaranteed  requests={"cpu":"500m","memory":"1Gi"} limits={"cpu":"500m","memory":"1Gi"}
```
**exit 0.** There is **no way to express "no CFS quota" in a Guaranteed pod**, so every `cpu: max` cell is
**Burstable** and its slice lives under **`kubepods-burstable.slice/`**, not `kubepods.slice/`.
⇒ *Cross-seam note for `l3c-hostfacts`:* the pod-cgroup finder must search the cgroup tree **recursively** (or
know both prefixes). A finder hard-coded to `kubepods.slice/kubepods-pod<uid>.slice` finds **nothing** for all
14 unquota'd cells — and "no cgroup found" is exactly the shape of a design conclusion (RC8).

---

## [E:local-06] Every planned manifest parses — against a REAL apiserver

```
$ IMAGE=… bash run-matrix.sh --render-manifests <dir>        # exit 0
$ for m in <dir>/*.yaml; do kubectl create --dry-run=client -f "$m"; done
validated 423 manifests; failures=0
```
**exit 0.** 315 subject manifests (35 cells × 3 replicas × 3 runs) + 108 peer manifests, every one a valid Pod.
Plus `gvisor-installer.yaml` and `hostfacts-collector.yaml` (`created (dry run)`).

⚠ **And the invocation I would otherwise have shipped unexecuted:** `kubectl create --dry-run=client` **still
contacts the apiserver** (it downloads the OpenAPI schema). Without a cluster it fails with
`failed to download openapi: dial tcp [::1]:8080: connect: connection refused` — so a "client-side, no cluster
needed" validation step is **not** cluster-free. `run-matrix.sh` therefore runs it **after** the cluster exists
and **before** the 5-hour matrix, which is where it is worth something.

---

## [E:local-07] The smoke's `jq` — `absent` != `null` != `0`, proved on all four inputs

The previous `smoke.sh` read `.cpu_stat_delta.nr_throttled` (a renamed path), got the **string** `"null"`,
`[ "null" -gt 0 ]` errored, **`set -e` does not fire inside an `if` condition**, and it printed a **fabricated
M9 verdict**. Every evidence read is now `jq -e '… // error("ABSENT: …")'`:

| input | result |
|---|---|
| a real series, `nr_throttled = 7` | **exit 0**, value `7` |
| **a real `0`** | **exit 0, value `0`** — a MEASUREMENT, not a hole |
| `nr_throttled: null` | **exit 5** — `ABSENT: .pod_cgroup.cpu_stat.nr_throttled` |
| `pod_cgroup` absent-by-construction | **exit 5** — `ABSENT: .pod_cgroup.cpu_stat` |
| empty series | **exit 5** — `ABSENT: no samples … the collector never saw this pod` |

The one that matters is row 2: a gate that cannot tell a measured `0` from a missing field would refuse every
honest unthrottled control.

---

## [E:local-08] The FF1 test's own invocation cannot spawn `bash` — a defect in the TEST, reported not fixed

`bench/tests/l3c_probe_authentication.rs:50-55` runs `Command::new("bash").env("PATH", <a dir with no bash>)`.
**Rust resolves the program through the CHILD's `PATH`**, so `bash` itself is not found and the test panics at
`.expect("bash must be invocable")` **before it can assert anything about the probe.**

```
$ cat spawnrepro.rs   # the same three calls, isolated
Command::new("bash")     + PATH=<empty>  => Err(Os { code: 2, kind: NotFound })
Command::new("/bin/bash") + PATH=<empty>  => Ok(ExitStatus(unix_wait_status(0)))
Command::new("bash")     + inherited PATH => Ok(ExitStatus(unix_wait_status(0)))
```
**exit 0.** The one-word fix belongs to the test's author: `Command::new("/bin/bash")`.

**The probe satisfies the test's INTENT today** — same scenario, bash resolved absolutely:
```
$ env PATH=<no-such-bin-dir> /bin/bash -c '. lib/probe.sh || exit 97; require_tool find; echo REACHED-THE-EVIDENCE'
l3c-probe FATAL: required tool `find` is NOT on PATH (PATH=…/no-such-bin-dir).
```
**exit 1.** Non-zero ✓, names `find` ✓, and **`REACHED-THE-EVIDENCE` was never printed** ✓ — it died BEFORE the
evidence command, which is the whole of FF1.

---

## [E:local-09] ★ THE REAL COLLECTOR'S REAL BYTES → THE REAL `jq`. It caught a live defect in `smoke.sh`. ★

The previous smoke died of a **jq path the schema had renamed** — `"null"`, a bash integer error, `set -e` not
firing inside an `if`, and a **fabricated design verdict**. So the new smoke's jq is validated **against the
producer**, not against my memory of it: a synthetic host tree (containerd OCI annotations + a pod slice whose
own `cgroup.procs` is empty + absolute `/proc/<pid>/exe` symlinks), fed to the REAL `l3c-hostfacts`.

```
$ target/debug/l3c-hostfacts --host-root <fixture> --facts-dir <fixture>/facts --once
exit=0

$ jq -c '{sandbox, sandbox_platform, pod_cgroup: .pod_cgroup.state}' <fixture>/facts/fixture-cell.jsonl
{"sandbox":"runc",
 "sandbox_platform":{"state":"absent-by-construction","value":{"why":"this pod is not sandboxed …"}},
 "pod_cgroup":"present"}
```
**exit 0.** ⇒ **`Fact<T>` is ADJACENTLY TAGGED: `{"state":…,"value":…}`.** My smoke read
`.pod_cgroup.cpu_stat.nr_throttled`; the truth is **`.pod_cgroup.value.cpu_stat.nr_throttled`**. **I had the
same class of defect the last smoke died of, and executing the producer is what found it.**

With the fixture extended to a second (runsc) pod — one unlimited sandbox scope, ten runsc procs, no container
cgroup (M9's shape) — the corrected expressions were run against **both real documents**:

```
FF2 differential control:  runc-arm => runc     gvisor-arm => runsc
claim13 (nr_throttled):    runc=200   gvisor=284
claim13 (usage_usec, E):   runc=10048432  gvisor=14122555
claim14 (platform):        gvisor => systrap
claim14 (platform):        runc   => absent-by-construction: this pod is not sandboxed …
```
**exit 0.** The identity probe returns **DIFFERENT answers on both arms** (FF2) and the platform is **READ off
the sentry's own `/proc/<pid>/cmdline`** (claim 14) — the value the installer used to *assert* from a manual.
The runc arm's `absent-by-construction` is the third state doing its job: `absent` != `null` != `0`.

---

## [E:local-10] EVERY invocation `run-matrix.sh` renders, EXECUTED against the real binaries (rule 2)

Six defects in the last round were **flags that did not exist.** So every distinct command shape the runner
renders was run against the shipped binaries and checked for `unexpected argument` / `requires a value`:

```
✓ args parse  cadence                (exit=0: CADENCE metric=node-cadence-idle valid=true …)
✓ args parse  ring                   (exit=0: RUN VALID metric=inproc-ring-rt …)
✓ args parse  tcp (solo)             (exit=0: RUN VALID metric=tcp-loopback-rt …)
✓ args parse  tcp --peer             (exit=1: failed to create the tcp transport-floor probe: Connection…)
✓ args parse  log                    (exit=0: RUN VALID metric=log-apply-rt …)
✓ args parse  session listen-podip   (exit=1: LISTEN addr=127.0.0.1:7791 …)
✓ args parse  session listen-loop    (exit=1: LISTEN addr=127.0.0.1:7792 …)
✓ args parse  tcp-echo --listen      (exit=1: LISTEN addr=127.0.0.1:7793 …)
✓ args parse  conclave-node          (exit=1: failed to connect to 127.0.0.1:9 …)
✓ args parse  l3c-hostfacts          (exit=1: REFUSE — the containerd task directory … )

$ ls <tmp>/ | grep sweep
r.sweep-begin
r.sweep-end
```
**Zero argument defects**, the non-zero exits are all *runtime* (no peer to connect to — correct), and
**`--mark-window` really touched the brackets**, named by the `--run` id. That last line matters: the gate finds
the marks by `--expect-cell`, so the runner sets `--run` and `--expect-cell` to the SAME execution key.

**And it corrected me twice.** `tcp-echo` has **no `--connect-timeout`** — it has `--listen`/`--accept-timeout`,
so **the peer LISTENS and `floor --probe tcp --peer` connects OUT.** My first draft inverted that geometry and
rendered a `tcp-echo --connect … --connect-timeout` that **does not exist**. The metric is then derived from the
peer's address (`tcp_metric_for` / `session_metric_for`: loopback ⇒ the committed ids, routable ⇒ the pod2pod
ids) — *"never from a flag the operator could forget"*, which is also why `matrix.json` can declare them.
