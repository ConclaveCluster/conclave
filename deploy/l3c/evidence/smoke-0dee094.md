# Evidence — the L3.C smoke (FF3 transcripts)

**Venue:** EKS `conclave-l3c-smoke`, us-east-1, one c7g.xlarge / AL2023. Cluster destroyed after the run (D10).
**git:** `0dee094657f752935670f2eaca89ece3e9bdb3c3`  **image:** `323960980662.dkr.ecr.us-east-1.amazonaws.com/conclave-l3c:b821849@sha256:c0da700a2801bacfa3dddeefb7b17045a60a3a40f8de7e3feaa0d23153ae9bbe`

Every block below records THE EXACT COMMAND, ITS EXIT STATUS, and ITS RAW OUTPUT — written BY the
probe, at the moment it ran. A claim of ABSENCE carries its positive control. (FF3 / CLAUDE.md rule 8.)

## [E:smoke-01] the collector's host-authentication preamble, re-run against the live node

```
$ kubectl exec -n kube-system l3c-hostfacts-llh68 -- bash /usr/local/lib/l3c/probe.sh authenticate-host /host/sys/fs/cgroup
PROBE-AUTH-OK host_init=/usr/lib/systemd/systemd cgroup_root=/host/sys/fs/cgroup runsc=/host/usr/local/bin/runsc
```
**exit 0.**

## [E:smoke-02] ★ CLAIM 13 — the gVisor sentry's CPU, measured BY PHASE ★

A pod at cpu=0.5 whose only command is `sleep 30`. NO duty loop ⇒ every throttled CFS period is
100% sandbox overhead, BY CONSTRUCTION. Read from the HOST's pod-slice SERIES (20 Hz), bracketed
into a BOOT span (first 2 s) and a STEADY span (the rest of the pod's life).

| arm | throttled@boot | throttled@steady | throttled@end | usage_usec@end (E) |
|---|---|---|---|---|
| runc | 0 | — | 0 | 32880 |
| gVisor | 0 | 0 | 0 | 134970 |

**E_gvisor − E_runc = 102090 µs of CPU** — the sentry's total tax over the pod's life.
The STEADY column is the one that matters: throttling there is INSIDE every gVisor cell's window and
D3 does NOT remove it.

## [E:smoke-03] ★ FF2 — THE DIFFERENTIAL CONTROL for the sandbox-identity probe ★

Same probe, same run, both arms of a known-different pair:

| pod | collector's `sandbox` (from the host kernel's /proc/<pid>/exe) |
|---|---|
| l3c-bootprobe-runc | `runc` |
| l3c-bootprobe-gvisor | `runsc` |

A probe that answers the same on both arms DISCRIMINATES NOTHING — and the `comm` probe answered
`runc` for both.

## [E:smoke-04] CLAIM 14 — the sentry's platform, READ (never asserted)

| arm | `sandbox_platform` (from the host kernel's /proc/<pid>/cmdline) |
|---|---|
| gVisor | `unspecified (no --platform flag on the runsc-sandbox command line; whatever runsc version release-20260706.0 defaults to was NOT interrogated, and naming it here would be a fabricated provenance field)` |
| runc (differential arm) | `absent-by-construction: this pod is not sandboxed (the host kernel executes its own processes), so there is no sandbox platform to record` |

DISCLOSED, NEVER GATED: no cell is refused on its platform. The point is only that this value came
from the LIVE SANDBOX, not from a manual. The installer used to ASSERT "Graviton has no nested virt
⇒ runsc uses systrap" and call it "a fact to record" — and NOTHING READ IT. A provenance field
asserted from documentation is a fabricated provenance field (D3).

## [E:smoke-05] B' — the idle-axis LATENCY channel (DISCLOSED, never gated)

gVisor, cpu=0.5, 2-pod session; ONLY the idle strategy differs. p99 in ns (measured this run):

| quantity | value (ns) |
|---|---|
| backoff p99 @ 500 (backoff-only deep anchor) | `1113087` |
| the 2 ms round-trip budget | `2000000` |
| backoff p99 @ 5000 (shared anchor) | `absent` |
| spin p99 @ 5000 (shared anchor) | `absent` |

PRE-REGISTERED D13 IDLE-AXIS LATENCY EXPECTATIONS (two regimes; the SIGN FLIP is the D13 result —
DISCLOSED, never gated; the gated discriminator is the throttle differential above, not this):
  * TIGHT QUOTA (cpu=0.5): backoff expected FASTER than spin at every shared anchor — a park-wake
    (~ms) beats a CFS throttle stall (~tens of ms, the frozen remainder of a 100 ms period). Local
    runc ref: at 5000 backoff 15.7 ms vs spin 21.5 ms; at 500 (backoff-only) 7.55 ms vs spin 27.3 ms
    (spin max 51.2 ms ≈ one 50 ms frozen window). On a quiet EKS box the separation should WIDEN.
    Direction disclosed; magnitude is a RESULT, not an assertion.
  * UNTHROTTLED (cpu=1/max): direction REVERSES — backoff pays the park/yield-wake and is SLOWER
    than spin (local 3–8× at p99). Those numbers come from the CAMPAIGN's cpu1/cpumax cells, not
    this smoke.
  * The quota regime where parking flips from a latency COST to a latency WIN is the D13 DELIVERABLE
    — the measured justification for the Backoff default (D13/D14) and the "bend" half of D17's first
    direct measurement.
  * A backoff cell with nonzero nr_throttled at HIGH anchors is a legitimate D13 data point (the
    ladder resets under load ⇒ spin-equivalent), NEVER a fault.

DEEP-PARK HYPOTHESIS (★ UNVERIFIED — observe on the quiet cluster, NEVER gate ★): the bounded ladder
predicts a backoff cell's p99 FALLS from the 500 anchor toward mid rates, by a SUB-MILLISECOND amount
bounded above by park_max + venue timer slack (≈1 ms + slack) — resolvable only where ambient tails
are ≪ 1 ms. The local $0 run could NOT isolate it: its CO-corrected noise tail GROWS with offered rate
(a ms-scale host stall backlogs ~stall×rate subsequent samples), and that rising noise term swamped —
and locally INVERTED — the falling sub-ms park term. A quiet-venue backoff curve that still RISES from
500 toward mid rates at sub-ms ambient tails REFUTES the hypothesis; one that FALLS by ≲1 ms confirms
it and measures the venue's effective park+slack from the LATENCY side — cross-checkable against the
cadence-backoff cells' iterations/s figure (two independent instruments, one physical quantity: the
strongest authentication either gets).

## [E:smoke-node-allocatable] the measured node's allocatable + allocated CPU (claim 10 — could a cpu=3.5 gVisor cell fit? DISCLOSED; the cpu3 cell is dropped regardless)

```
$ kubectl describe node ip-192-168-6-150.ec2.internal
Name:               ip-192-168-6-150.ec2.internal
Roles:              <none>
Labels:             alpha.eksctl.io/cluster-name=conclave-l3c-smoke
                    alpha.eksctl.io/nodegroup-name=measured
                    beta.kubernetes.io/arch=arm64
                    beta.kubernetes.io/instance-type=c7g.xlarge
                    beta.kubernetes.io/os=linux
                    conclave/role=measured
                    eks.amazonaws.com/capacityType=ON_DEMAND
                    eks.amazonaws.com/nodegroup=measured
                    eks.amazonaws.com/nodegroup-image=ami-0bf4c1a2e4375072a
                    eks.amazonaws.com/sourceLaunchTemplateId=lt-00aeb52f6d9172453
                    eks.amazonaws.com/sourceLaunchTemplateVersion=1
                    failure-domain.beta.kubernetes.io/region=us-east-1
                    failure-domain.beta.kubernetes.io/zone=us-east-1c
                    k8s.io/cloud-provider-aws=3b465c3fdc0d6c473d9eb7f6d2b281eb
                    kubernetes.io/arch=arm64
                    kubernetes.io/hostname=ip-192-168-6-150.ec2.internal
                    kubernetes.io/os=linux
                    node.kubernetes.io/instance-type=c7g.xlarge
                    topology.k8s.aws/zone-id=use1-az4
                    topology.kubernetes.io/region=us-east-1
                    topology.kubernetes.io/zone=us-east-1c
Annotations:        alpha.kubernetes.io/provided-node-ip: 192.168.6.150
                    node.alpha.kubernetes.io/ttl: 0
                    volumes.kubernetes.io/controller-managed-attach-detach: true
CreationTimestamp:  Wed, 15 Jul 2026 22:08:47 -0400
Taints:             <none>
Unschedulable:      false
Lease:
  HolderIdentity:  ip-192-168-6-150.ec2.internal
  AcquireTime:     <unset>
  RenewTime:       Wed, 15 Jul 2026 23:30:30 -0400
Conditions:
  Type             Status  LastHeartbeatTime                 LastTransitionTime                Reason                       Message
  ----             ------  -----------------                 ------------------                ------                       -------
  MemoryPressure   False   Wed, 15 Jul 2026 23:27:17 -0400   Wed, 15 Jul 2026 22:08:46 -0400   KubeletHasSufficientMemory   kubelet has sufficient memory available
  DiskPressure     False   Wed, 15 Jul 2026 23:27:17 -0400   Wed, 15 Jul 2026 22:08:46 -0400   KubeletHasNoDiskPressure     kubelet has no disk pressure
  PIDPressure      False   Wed, 15 Jul 2026 23:27:17 -0400   Wed, 15 Jul 2026 22:08:46 -0400   KubeletHasSufficientPID      kubelet has sufficient PID available
  Ready            True    Wed, 15 Jul 2026 23:27:17 -0400   Wed, 15 Jul 2026 22:08:56 -0400   KubeletReady                 kubelet is posting ready status
Addresses:
  InternalIP:   192.168.6.150
  ExternalIP:   54.227.90.11
  InternalDNS:  ip-192-168-6-150.ec2.internal
  Hostname:     ip-192-168-6-150.ec2.internal
  ExternalDNS:  ec2-54-227-90-11.compute-1.amazonaws.com
Capacity:
  cpu:                4
  ephemeral-storage:  41866220Ki
  hugepages-1Gi:      0
  hugepages-2Mi:      0
  hugepages-32Mi:     0
  hugepages-64Ki:     0
  memory:             7953984Ki
  pods:               58
Allocatable:
  cpu:                3920m
  ephemeral-storage:  37510166465
  hugepages-1Gi:      0
  hugepages-2Mi:      0
  hugepages-32Mi:     0
  hugepages-64Ki:     0
  memory:             6937152Ki
  pods:               58
System Info:
  Machine ID:                 ec2e9853fdf0afa784f7e27840dc198b
  System UUID:                ec2e9853-fdf0-afa7-84f7-e27840dc198b
  Boot ID:                    10e45f2e-1ebd-4bbe-af41-2c0c061f4913
  Kernel Version:             6.1.174-217.345.amzn2023.aarch64
  OS Image:                   Amazon Linux 2023.12.20260611
  Operating System:           linux
  Architecture:               arm64
  Container Runtime Version:  containerd://2.2.4+unknown
  Kubelet Version:            v1.31.14-eks-8f14419
ProviderID:                   aws:///us-east-1c/i-0480b7337c8df409a
Non-terminated Pods:          (8 in total)
  Namespace                   Name                               CPU Requests  CPU Limits  Memory Requests  Memory Limits  Age
  ---------                   ----                               ------------  ----------  ---------------  -------------  ---
  kube-system                 aws-node-6kdb2                     50m (1%)      0 (0%)      0 (0%)           0 (0%)         81m
  kube-system                 coredns-79767d7cc-jwqbh            100m (2%)     0 (0%)      70Mi (1%)        170Mi (2%)     85m
  kube-system                 coredns-79767d7cc-tlg45            100m (2%)     0 (0%)      70Mi (1%)        170Mi (2%)     85m
  kube-system                 gvisor-installer-m6zm8             0 (0%)        0 (0%)      0 (0%)           0 (0%)         80m
  kube-system                 kube-proxy-cmxhj                   100m (2%)     0 (0%)      0 (0%)           0 (0%)         81m
  kube-system                 l3c-hostfacts-llh68                100m (2%)     100m (2%)   128Mi (1%)       128Mi (1%)     80m
  kube-system                 metrics-server-78d7d8f656-8mvf9    100m (2%)     0 (0%)      200Mi (2%)       400Mi (5%)     80m
  kube-system                 metrics-server-78d7d8f656-phls6    100m (2%)     0 (0%)      200Mi (2%)       400Mi (5%)     80m
Allocated resources:
  (Total limits may be over 100 percent, i.e., overcommitted.)
  Resource           Requests    Limits
  --------           --------    ------
  cpu                650m (16%)  100m (2%)
  memory             668Mi (9%)  1268Mi (18%)
  ephemeral-storage  0 (0%)      0 (0%)
  hugepages-1Gi      0 (0%)      0 (0%)
  hugepages-2Mi      0 (0%)      0 (0%)
  hugepages-32Mi     0 (0%)      0 (0%)
  hugepages-64Ki     0 (0%)      0 (0%)
Events:
  Type    Reason          Age   From             Message
  ----    ------          ----  ----             -------
  Normal  RegisteredNode  3m1s  node-controller  Node ip-192-168-6-150.ec2.internal event: Registered Node ip-192-168-6-150.ec2.internal in Controller
```
**exit 0.**
