S0.4 shared-memory IPC floor (`shm-ipc-rt`, SPEC §10 AC5) — cloud-lens facts (2026-07-10):

1. **MAP_SHARED mmap of a REGULAR temp file (via memmap2 `map_mut`) + cross-process
   AtomicU64 is the MOST container-portable shared-memory option** — fully unprivileged,
   default-Docker/containerd-seccomp-allowed, gVisor-implemented; no io_uring, no privilege.
   It is deliberately BETTER than the alternatives: `/dev/shm`/`shm_open` is capped by
   Docker's default `--shm-size` (64 MB) and is a separate tmpfs that may be absent;
   `memfd_create` has thinner gVisor history and can't be handed to a child by path.
   Mapping a NAMED regular file the child re-opens by path sidesteps all of it. memmap2
   0.9's supply chain is clean (→ libc only; NO selectable io_uring backend). This is the
   D11-correct primitive; note it as a positive. `MmapMut`=MAP_SHARED (not COW MAP_PRIVATE);
   the corrupt-child/identity tests behaviorally PROVE it's shared. [[first-standard-d11-cloud-native]]

2. **tmpfs backing is HONEST for a shared-memory floor — the INVERSION of the S0.3 tmpfs
   BLOCKER.** For a shm round trip the backing store is causally irrelevant to the number:
   the hot path touches only resident RAM pages, never fsyncs, never writes back, never
   evicts. On the D10 `/tmp`=tmpfs there isn't even dirty-page writeback, so tmpfs is the
   CLEANER medium than an EBS-backed file. Contrast S0.3 where tmpfs→noop_fsync fabricated a
   RAM number mislabeled as durability. RULE: judge tmpfs by WHAT THE FLOOR MEASURES —
   fabrication hazard for a DURABILITY floor, correct-and-honest for a MEMORY floor. Correctly
   NO `!tmpfs` gate here. [[nitro-ebs-is-nvme-and-container-var-tmp-is-ephemeral]]

3. **NEW rig geometry to watch: two CROSS-PROCESS busy-spinners sharing ONE affinity mask.**
   `taskset -c 2,3 ./floor` sets the MASK {2,3}; the spawned echo INHERITS it (affinity
   survives clone+execve). So driver+echo are confined to the SET, NOT pinned one-per-core —
   "a core each" is an EMERGENT CFS outcome, not enforced. This is the FIRST floor with this
   geometry (ring=2 threads/1 proc same emergent placement; UDP echo BLOCKS in recv_from =
   no CPU contention; fdatasync not CPU-bound). Two never-blocking cross-proc spinners that
   ping-pong need BOTH on distinct cores every RT; transient co-location (non-isolcpus cores
   2,3, RCU/timer tick, vCPU steal) stalls a RT a full quantum. Persistent pathology unlikely
   (CFS balances 2 equal never-blocking tasks one-per-core and holds, no wake churn); residual
   is sub-ms transient the two-stage median-of-medians absorbs → NOTE, not WARNING. If a
   mid-band (500k/1M/2M) committed VALUE fails the v1.5 2× reproducibility bar, the FIX is
   per-entity pinning (driver `taskset -c 2`, echo `taskset -c 3`), converting emergent→
   enforced. Low anchors (2000 rt/s, 500µs period) have huge headroom → reproduce trivially;
   keep as stable low point. Recommend tightening docs from "pinned to a core each" to
   "confined to 2,3 (one-per-core by CFS placement)".
