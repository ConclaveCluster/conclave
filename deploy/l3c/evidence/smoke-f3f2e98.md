# Evidence — the L3.C smoke (FF3 transcripts)

**Venue:** EKS `conclave-l3c-smoke`, us-east-1, one c7g.xlarge / AL2023. Cluster destroyed after the run (D10).
**git:** `f3f2e981cd54c823b0c9071435a3f8df631e421e`  **image:** `323960980662.dkr.ecr.us-east-1.amazonaws.com/conclave-l3c:f3f2e98@sha256:18e77b1ea3607fc2db105e4ca75e96fcb8317fc8576eae433e5286dd993596fd`

Every block below records THE EXACT COMMAND, ITS EXIT STATUS, and ITS RAW OUTPUT — written BY the
probe, at the moment it ran. A claim of ABSENCE carries its positive control. (FF3 / CLAUDE.md rule 8.)

## [E:smoke-01] the collector's host-authentication preamble, re-run against the live node

```
$ kubectl exec -n kube-system l3c-hostfacts-r4f4n -- bash /usr/local/lib/l3c/probe.sh authenticate-host /host/sys/fs/cgroup
PROBE-AUTH-OK host_init=/usr/lib/systemd/systemd cgroup_root=/host/sys/fs/cgroup runsc=/host/usr/local/bin/runsc
```
**exit 0.**

## [E:smoke-02] ★ CLAIM 13 — the gVisor sentry's CPU, measured BY PHASE ★

A pod at cpu=0.5 whose only command is `sleep 30`. NO duty loop ⇒ every throttled CFS period is
100% sandbox overhead, BY CONSTRUCTION. Read from the HOST's pod-slice SERIES (20 Hz), bracketed
into a BOOT span (first 2 s) and a STEADY span (the rest of the pod's life).

| arm | throttled@boot | throttled@steady | throttled@end | usage_usec@end (E) |
|---|---|---|---|---|
| runc | 0 | — | 0 | 33665 |
| gVisor | 0 | 0 | 0 | 140966 |

**E_gvisor − E_runc = 107301 µs of CPU** — the sentry's total tax over the pod's life.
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
| backoff p99 @ 500 (backoff-only deep anchor) | `1173503` |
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
