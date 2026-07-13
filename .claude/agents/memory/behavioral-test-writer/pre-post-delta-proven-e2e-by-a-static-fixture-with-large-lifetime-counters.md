# Prove a pre/post-sweep DELTA end-to-end with a STATIC fixture carrying LARGE lifetime counters

When a slice must stamp a `post − pre` DIFFERENCE of a kernel counter into an artifact (L3.C-1:
`cpu.stat`'s Δ`nr_periods`/Δ`nr_throttled`/Δ`throttled_usec` around the sweep), the obvious e2e
test is impossible: a STATIC fixture file cannot change between the binary's two reads, so the
delta is always 0, and there is no race-free way to mutate it mid-sweep (a timed rewrite is a
flake, and forbidden as synchronisation).

THE TRICK — turn that into the teeth. Give the fixture LARGE lifetime counters
(`nr_throttled 4242`). Then:
  * an implementation that reads pre and post and SUBTRACTS stamps **0** (the honest answer);
  * an implementation that stamps the RAW post-sweep counters stamps **4242**.
Assert `== 0`, exactly. Deterministic, no timing, no Linux, no new API — the whole proof runs
through the binary + the artifact JSON on a macOS dev box.

WHY IT IS LOAD-BEARING (say this in the test): the gate's most important refusal (the naive-cell
trap: a spin-under-quota cell that recorded ZERO throttling) is decided entirely on Δ`nr_throttled`.
If that number is the container's LIFETIME counter, then throttling during image start-up — near
certain under a 0.5-CPU quota — makes every cell look like the quota bit it, the trap never fires,
and the authenticity gate silently becomes a rubber stamp while staying green.

Companion pattern: pin the whole capture through an INJECTABLE ROOT (`floor --env-root <dir>` reads
`<root>/sys/fs/cgroup/cpu.max`, `<root>/sys/fs/cgroup/cpu.stat`, `<root>/proc/version`; default `/`).
Fixture values the test invented (a specific quota string, a specific kernel line) cannot be
produced by a binary that hard-codes plausible facts — only by one that actually opened the files.
And the ABSENT case (no cgroup at all) is then a FIRST-CLASS, natively-executed outcome on darwin,
not a `#[cfg(target_os)]` skip — a skipped test is a phantom test.

Read the artifact back as `serde_json::Value`, not a typed struct: it pins the ON-DISK contract
(what the gate and the committed baselines actually are) while naming ZERO new Rust API, so the
test compiles TODAY and the implementer keeps full freedom over code shape.
