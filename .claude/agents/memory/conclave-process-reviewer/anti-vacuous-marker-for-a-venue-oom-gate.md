# Auditing an exit-137 / OOM-survival venue gate: the anti-vacuous POST-STREAM marker

**Step-4 seat, L3.C-4 re-smoke prep.** A GATED venue assertion that "the streamed gate survives a >cgroup-limit
series" (the real cgroup-OOM SIGKILL the offline `RLIMIT_AS` test can't reproduce — RLIMIT gives graceful ENOMEM)
must clear THREE vacuous-pass vectors, and a passing exit code alone clears none:

1. **A POST-STREAM MARKER proves the pressure was actually applied.** PASS requires a named exit (0/1) AND an
   output marker that only a POST-`stream_series` verdict prints (`REFUSE window` / `PUBLISH cell=`). The reason:
   the binary's `--cell`/`--host-facts`-read errors exit 1 BEFORE the series is streamed, so a bare `exit==1`
   check passes vacuously on a cell-load error that never touched the huge file. Verify the marker string is
   emitted strictly AFTER the streaming pass in the real binary's `main` (here: `main` calls `stream_series`
   before `verify`, and `REFUSE window` comes from `verify`), so `marker ⟹ whole series read ⟹ pressure applied`.
2. **A SIGNAL DEATH must FAIL, via the `code()`-shape.** A SIGKILL (137) / SIGABRT (134) surfaces as `$?` ≥ 128;
   the gate PASSES only on `exit ∈ {0,1}`, so a signal death fails the numeric check AND leaves the marker
   PRESTREAM (no post-stream output) — double-fail. Confirm the inner shell captures `$?` without `set -e`
   aborting first, and that if the OOM-killer kills the shell itself the receipt line is absent ⇒ fail-closed.
3. **The size must clear the limit unconditionally.** `synthetic_bytes > cgroup_limit` (192→256 MiB by doubling
   vs a 128Mi cgroup) means a load-all `read_to_string` allocation alone exceeds the limit regardless of what
   else the pod uses — so the OOM is guaranteed for the regression and impossible for the O(1) fold. Check the
   doubling always OVERSHOOTS the limit.

**Liveness, not just safety:** verify the seed the venue reads (`/facts/<key>.jsonl`, `/out/<key>.json`) STILL
EXISTS when the assertion runs. A per-execution `rm` keyed by `<key>` at execution START (not end) leaves each
cell's facts/artifact in place afterward, so a section running after the cell loop finds them; a missing seed
must fail-closed (NOSRC ⇒ no parsed exit ⇒ FAIL), never skip. **Venue-only shell (kubectl-exec heredocs) is not
offline-testable** — `shell_invocations` checks only the binary FLAGS; audit the inner `set -u` var-assignments
and quoting by inspection, and rely on the mandatory smoke (FF5) as the real execution before the paid matrix.
