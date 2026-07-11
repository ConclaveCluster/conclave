# An atomic memory-ordering choice (Relaxed vs Release/Acquire) is a memory-model + drift concern, NOT a cloud-placement concern; and a hand-rolled `#[repr(align(N))]` CachePadded is a portable language feature, not a dependency or a pinning requirement

Two cloud-lens calibrations from the L1 framing ring (`bench/src/framing.rs`, FIND-1-9 + FIND-1-10):

1. **Ordering is placement-independent.** When the drift/impl side downgrades an atomic store
   (FIND-1-10: the negative-claim latch `Release` -> `Relaxed`) or adds an `Acquire` load, the cloud
   lane must NOT treat it as creating a core-affinity / pinning dependency. Atomic ops are
   placement-independent by construction — the hardware cache-coherence protocol delivers inter-core
   visibility regardless of which vCPU the writer/reader land on or whether they migrate under CFS.
   Memory ordering is about happens-before edges in the abstract machine, not about which core runs
   where. Correctness of a commit-latch ring rests on the commit `Release` <-> poll `Acquire` on the
   SAME word; a `Relaxed` claim-marker the reader ignores (`<=0` stop) is container-portable and
   tail-neutral. Do not re-file an ordering change as a placement/pinning finding — that is the drift
   lane's number, not a D11/D13 concern.

2. **`#[repr(align(128))]` CachePadded is portable and dependency-free.** The false-sharing fix wrapped
   a shared atomic in a hand-rolled `#[repr(align(128))] struct CachePadded(AtomicU64)`. This is a Rust
   LANGUAGE feature (an alignment attribute), not a syscall/privilege/dep: it served by the std global
   allocator (unprivileged, default-seccomp/gVisor-clean), adds an O(1)-per-ring (~128-256 byte)
   metadata cost NOT a per-frame cost, and over-aligns harmlessly on a 64-byte-line arch. Hand-rolling
   the newtype over adding `crossbeam-utils` is D9-correct (no dep tree for one field; rtrb already
   vendors the same). The 128 is the correct crossbeam/rtrb convention for the x86_64 (64-byte line,
   128-byte L2 prefetch pair) and aarch64 (Graviton3 / Apple-Silicon 128-byte pair) targets D11 ships
   to; a larger-cache-line arch (s390x, 256B) would be under-aligned, but D11 rules those out. A
   `CachePadded` / false-sharing mitigation is a TUNING improvement, never a "correct only when pinned"
   dependency — don't flag it as pinning-as-correctness.
