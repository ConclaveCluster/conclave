Inside a gVisor sandbox, /sys/fs/cgroup is the Sentry's SYNTHETIC cgroupfs and it is
cgroup-v1-layout-only, even on a cgroup v2 host (google/gvisor#13007: "the sentry's
synthetic cgroupfs is v1-only, so containers always see per-controller legacy mounts
regardless of the host mode"; `stat -fc %T /sys/fs/cgroup` returns tmpfs;
cgroup.controllers does not exist). Therefore v2-path fact capture
(/sys/fs/cgroup/cpu.max, root cpu.stat) returns NOTHING inside a gVisor pod.

Consequence found at the L3.C re-consult (2026-07-13): a verify gate that makes
IN-POD v2 cgroup facts mandatory for every cell refuses 100% of gVisor cells BY
CONSTRUCTION — the failure is discovered only after the EKS spend. And any
"kernel second witness" derived from in-pod cpu.stat (the M8 usage_usec
conservation identity) is absent or sandbox-emulated exactly on the cells whose
wall clock is suspect.

How to apply: authenticity/witness evidence for a sandboxed cell must come from the
HOST side (pod-level cgroup + containerd runtime handler + host usage_usec); keep
in-pod capture mandatory only on runc (where it is real and anti-phantom), disclosed-
if-present on gVisor. Always run a one-box smoke test of capture+gate under BOTH
runtimes before paying for a matrix.
