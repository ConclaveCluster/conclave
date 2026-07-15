# Evidence — the L3.C smoke (FF3 transcripts)

**Venue:** EKS `conclave-l3c-smoke`, us-east-1, one c7g.xlarge / AL2023. Cluster destroyed after the run (D10).
**git:** `cc5b158f280e94ee64424501bc9a51baf47766a4`  **image:** `323960980662.dkr.ecr.us-east-1.amazonaws.com/conclave-l3c:cc5b158@sha256:bd73e11607ab20933423215ee1e8a72f98d53655c827729ee340eef1e2cfeb29`

Every block below records THE EXACT COMMAND, ITS EXIT STATUS, and ITS RAW OUTPUT — written BY the
probe, at the moment it ran. A claim of ABSENCE carries its positive control. (FF3 / CLAUDE.md rule 8.)

## [E:smoke-01] the collector's host-authentication preamble, re-run against the live node

```
$ kubectl exec -n kube-system l3c-hostfacts-8dnq5 -- bash /usr/local/lib/l3c/probe.sh authenticate-host /host/sys/fs/cgroup
PROBE-AUTH-OK host_init=/usr/lib/systemd/systemd cgroup_root=/host/sys/fs/cgroup runsc=/host/usr/local/bin/runsc
```
**exit 0.**

## [E:smoke-02] ★ CLAIM 13 — the gVisor sentry's CPU, measured BY PHASE ★

A pod at cpu=0.5 whose only command is `sleep 30`. NO duty loop ⇒ every throttled CFS period is
100% sandbox overhead, BY CONSTRUCTION. Read from the HOST's pod-slice SERIES (20 Hz), bracketed
into a BOOT span (first 2 s) and a STEADY span (the rest of the pod's life).

| arm | throttled@boot | throttled@steady | throttled@end | usage_usec@end (E) |
|---|---|---|---|---|
| runc | 0 | — | 0 | 35470 |
| gVisor | 0 | 0 | 0 | 147033 |

**E_gvisor − E_runc = 111563 µs of CPU** — the sentry's total tax over the pod's life.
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
