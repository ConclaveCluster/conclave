---
name: a-parallel-cloud-campaign-must-respect-the-account-vcpu-service-limit
description: Parallelizing an N-pair (or N-box) paid cloud campaign is bounded by the account's per-instance-family vCPU service limit, not just wall-clock — overrun it and RunInstances fails VcpuLimitExceeded mid-campaign.
metadata:
  type: project
---

At L4.0 (the two-box cross-node floor campaign) I parallelized 7 pairs (14 × c7g.xlarge = 56 vCPUs) to
cut wall time ~4× — correct. But I then launched the cross-AZ arm's 7 pairs **while the same-AZ arm was
still running**: 28 instances = 112 vCPUs against the account's **64-vCPU limit for the Graviton
instance bucket**. Result: `RunInstances … VcpuLimitExceeded`, only 1/7 cross-AZ pairs fit, 6 failed.

**The rule:** a family's vCPU service-limit caps concurrency. c7g.xlarge = 4 vCPUs ⇒ 64/4 = **16
instances = 8 pairs max concurrent**. A single 7-pair arm (56 vCPUs) fits; **two 7-pair arms in parallel
do NOT.** Sequence the arms (or gate concurrency at ≤8 pairs). Check `aws service-quotas
get-service-quota --service-code ec2 --quota-code L-1216C47A` (Running On-Demand Standard/Graviton) — or
just remember the number for this account: **64 Graviton vCPUs.**

**What held (the safety net worked):** every failed pair's per-invocation EXIT-trap teardown + the
cloud-init self-destruct fired — **0 leaked instances/CPGs/SGs/keys**, confirmed by tag. The only cost
was the wasted launches, which self-terminated. So over-parallelizing past the quota is fail-SAFE (no
leak, no bad data) but wastes a launch wave. The orchestrator's per-pair 2-attempt retry + resume-on-
existing-artifact meant re-running the arm (once the quota was free) skipped the 1 pair that succeeded.

See [[an-rc8-authenticated-label-for-a-connect-out-driver-must-arrive-in-band-not-via-a-flag]] and
[[a-listen-echo-peer-serves-one-connection-per-process-so-a-multi-run-cross-node-launcher-needs-a-reaccept-loop]].
