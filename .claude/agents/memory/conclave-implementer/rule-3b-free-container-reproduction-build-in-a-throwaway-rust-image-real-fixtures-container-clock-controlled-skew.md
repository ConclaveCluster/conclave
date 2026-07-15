# Rule 3b: a $0 local container reproduction of a deploy-venue behavior — the recipe that worked

L3.C-4 begin-race fix. Before any paid EKS re-smoke, the board required a FREE local proof that the REAL
`floor` binary re-stamps in a container. The recipe (all `$0`, no image rebuild/push, no cloud):

1. **Build the FIXED binary as a linux ELF in a throwaway `rust:<toolchain>` container**, repo mounted
   read-only, target-dir OUTSIDE the repo so it never touches the host `target/`:
   `docker run --rm -v "$PWD":/src:ro -v "$SCRATCH":/out -w /src rust:1.96.1 cargo build -p <crate> --bin <bin> --release --target-dir /out/target-docker`.
   The rust image is debian-glibc, so the binary runs in `debian:stable-slim` (both arm64 on Apple Silicon).
2. **Fixtures from REAL committed producer output (rule 3), not hand-written.** Pull a real sample from
   `deploy/l3c/smoke-results/*.hostfacts.jsonl` via `jq`, substitute ONLY the volatile field
   (`sampled_at_unix_ns`) with a distinctive sentinel, `sed`-replace it per line at run time.
3. **★ COMPUTE TIMESTAMPS WITH THE CONTAINER'S OWN CLOCK, not the host's. ★** Docker Desktop on macOS runs a
   LinuxKit VM whose clock can differ from the macOS host by 10s–100s of ms; if the fixture is dated on the
   host (macOS `date` has no `%N` anyway) and the binary reads the VM clock, a sub-second skew fixture is
   wrong. Generate the fixture INSIDE the container (`now=$(date +%s%N)` in the run script) so the binary's
   `.sweep-begin` mtime and the fixture share ONE kernel clock.
4. **Force a CONTROLLED LARGE skew to drive a mechanism whose LIVE trigger is a race you can't force.** The
   live begin-race is a sub-ms coarse-clock lag; the re-stamp loop is AGNOSTIC to skew magnitude (it re-stamps
   until the bracket clears), so an eligible sample dated `now+1s` drives the IDENTICAL code path and yields a
   deterministic `restamps=19`. State this in the CAN/CANNOT: the container proves the MECHANISM; only the
   re-smoke proves the live race FIRES.
5. **RC8 controls:** run all cells on the SAME binary in the SAME container — a positive-control cell that
   proceeds + a differential cell that fails closed. No `2>/dev/null`/`|| true` on any evidence line.
6. **Land the transcript as FF3 evidence** in `deploy/l3c/evidence/*.md`: `## [E:id]` headings (self-resolving),
   each block a ```-fence with a `$ command` line AND an exit-status line (`EXIT_x=N` inside the fence does
   NOT satisfy the lint — its `_` breaks `has_exit_status`; add a prose `exit N` line). Verify with
   `cargo test -p conclave-bench --test evidence_transcripts --test shell_invocations` BEFORE reporting.

**Bonus proof it gives for free:** floor's `MEMORY peak_bytes` line in the container (~4 MB here) is live
evidence the streaming (`fold_series`) held — the binary never materialized the 297 MiB series.

Related: [[one-selection-two-memory-models-single-source-the-comparison-predicate-not-the-fold]],
[[a-verify-loop-that-brackets-on-a-live-host-clock-mark-forces-test-fixtures-to-straddle-the-window]].
