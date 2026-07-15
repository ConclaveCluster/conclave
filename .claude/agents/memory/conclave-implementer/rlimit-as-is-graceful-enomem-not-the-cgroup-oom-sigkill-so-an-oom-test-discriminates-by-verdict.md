# An offline `RLIMIT_AS` OOM test discriminates by VERDICT (publish/refuse), never by signal-vs-code

Confirmed on rust:1.96.1 / aarch64 Linux (docker), rule-3b reproduction for L3.C-4 bucket 4:

- **`RLIMIT_AS` is enforced** (a 300 MB alloc under `ulimit -v 262144` OOMs — perl exit 12), BUT
- **Rust's `std::fs::read_to_string` fails GRACEFULLY under it**: the failing `malloc`/`mmap` returns `ENOMEM`,
  which surfaces as a *recoverable* `io::Error { kind: OutOfMemory }` — **NOT a SIGABRT**. A probe doing
  `read_to_string(350MiB)` under a 256 MiB cap printed `Err(OutOfMemory)` and **exited 0** (it handled the Err).

So a gate whose `load_series` did `read_to_string` **cleanly REFUSED (exit 1)** under the cap — it was NOT
signal-killed. A test asserting `status.code().is_some()` / `matches!(code, Some(0)|Some(1))` is therefore
**SATISFIED by the load-all gate it was meant to fail against** — a toolchain-false premise that only a real
Linux run catches (rule 3b). **This is distinct from the PRODUCTION defect (exit 137 = the cgroup
OOM-killer's SIGKILL under a cgroup *memory* limit — physical-memory pressure, no graceful `ENOMEM`).**
`RLIMIT_AS` models memory-BOUNDEDNESS, not the cgroup OOM-kill.

**The fix / the rule:** an offline "streaming survives where load-all OOMs" test must discriminate on the
**VERDICT** — feed a valid *PUBLISHING* series and assert the gate reaches `PUBLISH` (exit 0): a streaming
O(window) fold publishes under the cap; a load-all gate hits `ENOMEM` and REFUSES (exit 1). `code∈{0,1}` is
too lenient — it accepts the refuse. Reproducing the true SIGKILL(137) needs an actual cgroup memory limit
(the campaign's re-smoke venue assertion), not a per-process `RLIMIT_AS`.

**Why:** a bounded-memory test whose red-at-HEAD was never confirmed on the real platform is an unauthenticated
instrument — a green test that guards nothing. Always run the Linux reproduction (`docker run rust:<pinned>`)
BEFORE building on the bite. See [[shell-invocations-scanner-only-sees-literal-flag-tokens-on-a-binary-line]]
for the sibling "confirm the mechanism actually fires" lesson.
