**`cargo test --all` runs test BINARIES SEQUENTIALLY** (parallelism is *within* a binary, across its own
test threads — measured: peak concurrent test binaries = 1, by sampling the process table each second
during a full run). So a CPU-pegging test in one crate can NEVER overlap a measured sweep in another
crate's binary. Anything blaming cross-crate test parallelism for a starvation flake is wrong.

I got this wrong once and nearly serialized 12 test files in `conclave-core` behind a lock, to fix a
contention that does not exist. That is RC1 — NARRATIVE OVER ALGEBRA — applied to a schedule instead of a
ratio: **before blaming a mechanism, MEASURE that the mechanism can even occur.** Sampling `ps` for 40
seconds killed the hypothesis in one command; a plausible story had already survived a paragraph of
reasoning.

**The real cause of an intermittent `RUN INVALID … Unsustainable` on a dev box** is almost always that the
probe's LOWEST grid rate has too little headroom over the box's loaded ceiling — and on macOS the reliable
culprit is **`XprotectService`/`syspolicyd` malware-scanning the freshly rebuilt test binaries**, which
eats ~1.5 cores for a few seconds *immediately after `cargo build`*, i.e. exactly when the tests start.
That is why it is intermittent and why it passes in isolation moments later. Reproduce it deliberately with
a handful of background spinners; then look at `ps -eo pcpu,comm | sort -rn | head`.

The fix is headroom, not serialization: point the E2E pipeline test at a LOW ANCHOR (`floor --rates
100000`) so it has ~15× margin instead of 1.03×, and pin the "committed grid unchanged" property with a
SEPARATE, load-independent assertion — the printed `RUN VALID`/`RUN INVALID` rate list, which `run_probe`
emits for every grid rate whether or not it sustained. Seen at L3.C-1.
