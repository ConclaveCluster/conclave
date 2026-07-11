L2 single-node log+apply+respond — the D13 idle-strategy cloud verdict + the pure-std container-native node (2026-07-11):

1. **How to judge an idle strategy's cloud-friendliness (the D13 crux).** Four checks, all PASSED at L2:
   (a) the PRODUCT default must be Backoff, not spin — `Node::new` -> `IdleStrategy::backoff()`
   (conclave-core/src/node.rs:62). A product busy-spin under a container CFS quota burns the quota
   while IDLE, throttles at the period boundary, tail explodes ms–100ms (the exact D13 self-harm).
   (b) BusySpin must be injected ONLY by the ruler — `floor --idle spin` / `LogApplyProbe` use
   BusySpin (the dedicated D10 box may spin); the product path stays Backoff. SANCTIONED, not a
   violation. (c) Backoff must GENUINELY yield: idle.rs escalates 10× `spin_loop` -> 20×
   `thread::yield_now()` (sched_yield) -> `thread::sleep(nanos)` (nanosleep, doubling 1µs..1ms).
   yield_now/sleep are real CPU-yielding syscalls = CFS-quota-friendly, NOT a spin-in-disguise; and
   on work_count>0 it RESETS without spinning (no idle burn under load). (d) the committed gated
   baseline being BusySpin is HONEST when regime-matched (here to L1 framed's spinning echo, so the
   cross-layer D4/D12 diff is apples-to-apples) AND the spin-vs-park delta is a DISCLOSED non-gating
   Backoff sweep (ENVELOPE.md §1c, all TBM until recorded). RULE: ruler spins, product parks,
   spin-vs-park disclosed — that split is the correct D13 posture, not a mislabel.

2. **The CFS-quota gate-confirmation is the WRITTEN L3 obligation, not conversation-only.** D13 is
   "RESOLVED-as-default, gate-confirmed per layer": the measurement that actually JUSTIFIES Backoff
   (spin THROTTLES / backoff wins under a real `cpu.max`) needs a quota'd run. At L2 only the
   unquota'd dedicated-box spin floor + a disclosed unquota'd backoff sweep exist; the quota'd run is
   a written PLAN L3 obligation ("run the same floor binaries once in a real k8s pod — EKS, default
   seccomp, CFS quota, unpinned — commit the delta"). Confirm this stays written whenever an idle
   strategy binds a layer; a dedicated-box backoff sweep shows only the park-WAKE cost, never the
   quota THROTTLE cost that is the D11 point.

3. **A pure-std, zero-dependency runtime crate is the maximally container-native outcome.**
   `conclave-core` (log/node/idle/command/frame/framing) is pure std, ZERO deps: the log is an
   in-process `Vec<u8>` (anonymous heap via the global allocator), the ring is `alloc_zeroed` (heap),
   the node is one `std::thread` + `AtomicBool`(Acquire/Release) + std atomics. NO mmap syscall (heap
   != mmap-the-syscall; even where glibc mmaps a large alloc it is MAP_ANONYMOUS, unprivileged,
   seccomp/gVisor-clean), no io_uring, no libc, no multicast, no kernel-bypass, no SCHED_FIFO, no
   mlock/hugepages, no /proc//sys, no pinning-as-correctness. The node runs on the CALLER's thread
   (doesn't spawn) — thread-mapping is a per-deployment choice, so it composes onto a fractional-vCPU
   single-thread container. This is the D11 gold standard; note it as a positive.

4. **Aeron preTouch (`Log::with_capacity` -> pre_touch) is cloud-honest at L2 but carries a cgroup
   forward note.** pre_touch strides `region[i]=black_box(0); i+=4096` — 4096 is a SAFE page-size
   LOWER BOUND: it never under-touches on 4K/16K(macOS)/64K(aarch64) pages (correct portability, do
   NOT flag it as a fixed-page-size assumption). It is OFF the measured path (construction only). BUT
   pre-touch COMMITS the full capacity as RSS immediately — under a cgroup `memory.max` the operator
   must size log capacity <= memory.max. At L2 this is fine (only the floor sizes big, on an 8GB
   dedicated box; capacity is a constructor param, no baked RAM constant; cgroup-sizing deferred to
   L3/L10, written). NOT a finding at L2 (no product entry point sizes a log yet) — but WATCH the L3
   product default: a baked/unbounded default log capacity that a container OOM-kills would be a real
   Resource/cgroup BLOCKER there. Related: [[first-standard-d11-cloud-native]].
