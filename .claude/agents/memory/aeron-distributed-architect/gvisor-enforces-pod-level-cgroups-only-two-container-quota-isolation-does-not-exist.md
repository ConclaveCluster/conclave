gVisor (runsc) does NOT enforce per-container CPU limits inside a multi-container pod
sandbox: one Sentry runs every container's code, and runsc sets the cgroup of the
sandbox from the FIRST (pause) container — pod-level only. Kubernetes' pod-level
cgroup gets the SUM of the containers' limits (plus RuntimeClass overhead if declared).
Sources: google/gvisor#190 ("gvisor only support POD level resource limitation…
no way to set the resource limitation for container created in CRI situation",
open since 2019); google/gvisor#9580 (on cgroup v2 + systemd — EKS AL2023's exact
config — gVisor also fails to DETECT the quota internally).

Consequence found at the L3.C re-consult (2026-07-13): the M1 fix (two-container pod,
quota on the `conclave-node` container alone, busy-spinning driver generous alongside)
is a runc-only mechanism. Under gVisor the driver and the node share ONE pod-level
quota inside one Sentry — M1 recurring verbatim — and the host-side collector reading
the CONTAINER's cgroup sees ~zero usage/throttle (the Sentry's threads live in the
pod/sandbox cgroup).

How to apply: any per-container cgroup isolation scheme must be re-verified per
sandbox runtime. For gVisor, subject-vs-instrument isolation needs TWO PODS on one
node (driver pod runc/generous, node pod gVisor/quota'd, via pod IP — which is also
the more product-faithful D5 any-pod edge), and host facts must be read from the POD
sandbox cgroup, not the container cgroup. Single-container gVisor pods stay
label-consistent (pod quota == container label when no RuntimeClass overhead is set).
