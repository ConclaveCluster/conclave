# DEBT-10b/10c — collector hardening, verified GENUINELY_FIXED (2026-07-14)

Re-verified for the L3.C D16 host-facts collector (`bench/src/hostfacts.rs`):

- **Rooted search:** root the pod-slice search at `sys/fs/cgroup/kubepods.slice`, not the cgroup root — a
  same-named decoy under `system.slice` is then unreachable, and all three QoS leaves (Guaranteed depth-1,
  Burstable/BestEffort depth-2) still resolve under `kubepods.slice`. Caveat: assumes the EKS-default kubelet
  `cgroupRoot=/`; a non-default `--cgroup-root` would miss and **fail closed** (LookupFailed ⇒ gate refuses,
  burns time, never fabricates). Not a blocker; worth an eyeball only if the rig runs a non-default kubelet.
- **Negative cache** = the actual P1-3 self-throttle fix: a `pod_uid`-keyed `(Instant, detail)` cache serves a
  repeat `LookupFailed` within `NEG_CACHE_TTL=1s` with NO directory walk (≤1 walk/sec at 20 Hz vs 20), cleared on
  success so a flapping slice never serves stale. A throttled 100m collector on the measured node misses samples ⇒
  missing brackets ⇒ the gate refuses good cells ⇒ the campaign authenticates nothing — so this protects the tail
  numbers themselves (rule 4: the instrument must not manufacture the result by throttling on the measured node).
  **The perf claim is code-review-only — no offline oracle can prove "no walk on a repeat failure tick"; verify it
  by eye, do not accept a faked call-count assertion.**
- **Teardown latch:** `container_cgroup` is a GATED refusal in `l3c-verify` (not disclosure-only), so latching ONLY
  on a teardown-shaped `AbsentByConstruction` (and passing a real `LookupFailed`/EACCES straight through) moves a
  real fail-closed guard *stricter*. The container-set UNION latch is the faithful pod-scoped `restart_count =
  MAX-over-all-containers` contract; REPLACE undercounts a reaped driver's restart (fail-open), UNION counts it
  (fail-closed via `check_restart_count`). The union supplies only the `conclave-node` container_id; the cgroup
  read stays live, so a reaped subject yields `AbsentByConstruction`, never a resurrected foreign reading.

Pattern: when a perf/scope fix has no offline observable, a decoy OUTSIDE the intended search root makes the SCOPE
testable; the cache/TTL half stays a code-review claim, disclosed honestly, never a fabricated assertion.
