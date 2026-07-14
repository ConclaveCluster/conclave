# L3.C D16 host-facts collector (the MEASUREMENT INSTRUMENT, not the product): three cloud-cgroup facts that decide whether a containerized-characterization campaign authenticates or silently refuses — verified GENUINELY_FIXED at R2-fix (2026-07-13)

The D16 collector (`bench/src/hostfacts.rs`, `l3c-hostfacts`) reads the EC2 host's cgroupfs/containerd/proc
from OUTSIDE the sandbox (a gVisor cell reading its OWN /proc is the sandbox's alibi). It is the instrument;
D11 constrains the PRODUCT, not the rig (same precedent as the D10 taskset pin). Three cloud facts:

1. **The systemd cgroup driver renames the LEAF by QoS, not just the parent.** A Guaranteed pod's slice is
   `kubepods.slice/kubepods-pod<uid_>.slice`; a **Burstable**'s is
   `kubepods.slice/kubepods-burstable.slice/kubepods-burstable-pod<uid_>.slice`; BestEffort likewise. **Every
   `cpu: max` (unquota'd) cell is Burstable BY CONSTRUCTION** (there is no way to express "no CFS quota" in a
   Guaranteed pod). A finder hard-coded to the Guaranteed leaf name refuses EVERY cpu:max cell — including the
   DEBT-7 coefficient cell — as `LookupFailed` (117/315 executions). FIX = glob
   `name.starts_with("kubepods") && name.ends_with("pod<uid_>.slice")`, unique-or-REFUSE (UIDs are globally
   unique, so a good glob cannot match two pods or a QoS parent; ambiguity fails closed). This is a P0 a
   Guaranteed-only fixture cannot catch — the fixture mirrors the bug. Always fixture all three QoS leaves.

2. **The teardown reap race: `floor` stamps `.sweep-end` then exits; containerd reaps the APP container task
   dir + its cgroup scope O(10-500 ms) later, while the SANDBOX (pause/runsc) task lingers.** So the first
   host-facts sample at-or-after the window's end can land AFTER the reap: `pod.containers` goes empty ⇒
   `container_cgroup` and `restart_count` fall to `LookupFailed` (both HARD gate refusals) ⇒ a good cell dies.
   FIX = LATCH the last-non-empty container set AND the last-Present `container_cgroup` per pod_uid, exactly
   like the identity latch, and re-emit on a teardown poll. KEY correctness property: the latch inserts ONLY on
   `Fact::Present`, so a **runsc** pod (container_cgroup is AbsentByConstruction — M9, never Present) gets NO
   latch and keeps its honest `AbsentByConstruction`. The **pod_cgroup** (the GATED subject) is NOT latched and
   does not need to be: the pod slice survives until the sandbox dies, so the after-bracket reads it live.
   Residual (NOTE, bounded): the container_cgroup latch also masks a genuine mid-run LookupFailed-after-Present,
   but container_cgroup's VALUE is disclosed-only (the cross-check), the gated verdict is pod_cgroup, and the
   scope path is stable — so masking degrades only a secondary fail-closed guard.

3. **A runtime-blind offline demand model is SOUND when backed by a live MEASURED-demand safety (M4) — because
   the only demand-consuming legality proof applies only to QUOTA'D cells.** The manifest oracle derives
   `demand_millicores` from (probe, geometry) only, blind to the gVisor sentry tax (a gVisor pod slice burns
   1.5-2× wall — the sentry runs in parallel INSIDE the slice; and the tax scales with SYSCALL rate, so it is
   LARGER for tcp/session than for a busy-spin cadence cell). The fix leaves the model runtime-blind but adds
   M4: the smoke MEASURES each cpu:max cadence cell's real pod-slice demand (usage_usec/wall) and
   `run-matrix.sh require_preflight` REFUSES the campaign if any ratified `demand_millicores < 0.8× measured`
   (`5·declared < 4·measured`, class key `runtime|probe|geometry` identical on both sides). Why this is not a
   hole despite M4 measuring ONLY cadence: the D9 legality proof `demand*2 <= quota` (expect=no) is VACUOUS for
   an unquota'd cpu:max cell, and EVERY gVisor `expect=no` control is cpu:max EXCEPT `gvisor-cpu3-cadence-spin`
   — a CADENCE cell whose class M4 measures. So the one quota'd gVisor expect=no control that actually consumes
   demand is exactly the class M4 covers; a high sentry tax there ⇒ M4 refuses at live time ⇒ forces
   re-ratification, fail-closed. RULE for judging "measured-fact closes a blind-model finding": work the
   SCHEDULE (which cells does the consuming check actually gate?), not the intent — the gap only matters if a
   gate consumes the un-measured quantity. Here it does not.

CLOUD-TAIL note carried: the collector runs at 20 Hz (`--interval-ms 50`) under a 100m Guaranteed limit ON THE
MEASURED NODE (CLAUDE.md rule 4: the instrument must not manufacture the result by throttling). A
success-only cache + un-rooted `search_dirs(sys/fs/cgroup, depth 6)` re-walks the WHOLE cgroup tree (incl.
system.slice) on every FAILURE tick. P0-1 + serial one-cell-per-node scheduling + `kubectl delete --wait=true`
reduce that to a bounded transient (one walk per cell on first sight); the recommended negative-cache /
root-at-kubepods.slice were NOT implemented, but the gate DISCLOSES `slack_before_ns`/`slack_after_ns`, so a
throttled collector's widened bracket is visible. Risk resolved; robustness nit remains. Related:
[[first-standard-d11-cloud-native]], [[nitro-ebs-is-nvme-and-container-var-tmp-is-ephemeral]].
