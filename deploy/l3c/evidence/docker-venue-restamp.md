# L3.C-4 — BEGIN-RENDEZVOUS verify-and-re-stamp: local docker venue reproduction (rule 3b)

The FREE, $0 local reproduction the board required BEFORE any image rebuild: the FIXED `floor` binary, in a
container (the deployment shape — unprivileged, glibc, its own kernel clock), exhibits verify-and-re-stamp
under a CONTROLLED forward skew, and fails closed on both fail-closed paths.

Fixtures are built from REAL collector output — `deploy/l3c/smoke-results/runc-cpumax-session1pod-spin-n1-r1.hostfacts.jsonl`,
one of its 999 eligible runc samples (`sandbox=runc`, `pod_cgroup`/`container_cgroup` present, `restart_count`
present 0) and its leading race sample (`sandbox=unknown`, `container_cgroup`/`restart_count` lookup-failed) —
with ONLY `sampled_at_unix_ns` re-stamped. Timestamps are computed with the CONTAINER's own `date +%s%N`, so
floor's `.sweep-begin` mtime and the fixture timestamps share one kernel clock (no host↔VM clock offset). No
`2>/dev/null` / `|| true` on any evidence command (RC8). The three cells run on the SAME binary in the SAME
container: cell A is the positive control (the probe path fires, the satisfied line prints); A-proceeds-vs-B/C-refuse
is the differential a no-op await could not produce.

## [E:docker-venue-build] — build the fixed floor as a linux binary in a throwaway rust container (no image rebuild/push)

```
$ docker run --rm -v "$PWD":/src:ro -v "$SCRATCH":/out -w /src rust:1.96.1 cargo build -p conclave-bench --bin floor --release --target-dir /out/target-docker
    Finished `release` profile [optimized] target(s)
$ file "$SCRATCH/target-docker/release/floor"
ELF 64-bit LSB pie executable, ARM aarch64, version 1 (SYSV), dynamically linked, interpreter /lib/ld-linux-aarch64.so.1, for GNU/Linux 3.7.0, not stripped
exit 0
```

## [E:docker-venue-cellA] — forward-skew straddle ⇒ floor RE-STAMPS and proceeds (restamps=19)

Cell A's series straddles the live window: `race@now−10ms` (the previous ineligible bracket), `eligible@now+1s`
(the race — an eligible sample landing AFTER floor's freshly-stamped `.sweep-begin` mtime, the exact shape that
made the OLD code refuse), `eligible@2e18` (the far-future END after-bracket, so floor fully completes). The
re-stamp loop advances `.sweep-begin` until the gate's bracket (last sample ≤ mtime) IS the eligible one —
**restamps=19**, the race caught and absorbed — then the probe runs and the run is VALID. (`MEMORY
peak_bytes=4182016` ≈ 4 MB RSS is recorded for completeness, but it does NOT prove the memory model here:
cell A's fixture is only 3 samples, so a `Vec` and a stream cost the same few KB — RSS discriminates
streaming-vs-materialize ONLY on a series large enough that a `Vec` blows the cap. That floor never
materializes the ~297 MiB `${key}.jsonl` is established by the CODE — `fold_series`, no `Vec<HostFacts>` /
`read_to_string` — and by the executable RLIMIT guard, NOT by this number.)

```
$ docker run --rm -v "$SCRATCH":/host debian:stable-slim sh /host/run-cells.sh   # cell A stanza
$ floor --probe framed --out /host/dwork/a/o.json --n 5 --rates 10 --mark-window /host/dwork/a/marks --env-note cellA --run cellA --await-observed /host/dwork/a/f.jsonl --await-observed-timeout 30
awaiting-rendezvous: polling 1 rendezvous file(s) for a bracket-eligible sample of "cellA" before the measured window opens (timeout 30s)
observed-rendezvous satisfied after 1016 ms (begin_ns=1784138705187962840 restamps=19; /host/dwork/a/f.jsonl: sampled_at=1784138705142945032 slack_ns=45017808)
awaiting-rendezvous-end: polling 1 rendezvous file(s) for the gate's after-bracket (the FIRST sample at or after the window closed at 1784138705589121528 ns) to be eligible
observed-rendezvous satisfied after-end 0 ms (end_ns=1784138705589121528; /host/dwork/a/f.jsonl: sampled_at=2000000000000000000 slack_ns=215861294410878472)
RUN VALID metric=framed-ring-rt offered_ops_per_sec=10 n=5 min=1689 p99=3423 p99_9=3423 p99_99=3423 p99_999=3423 max=3423
SUMMARY metric=framed-ring-rt valid=true points=1 max_throughput_ops_per_sec=10
MEMORY peak_bytes=4182016 max=max
EXIT_A=0
marks_A: cellA.sweep-begin cellA.sweep-end
```

exit 0 — floor proceeded; both `.sweep-begin` and `.sweep-end` stamped; the satisfied line carries `restamps=19`.

## [E:docker-venue-cellB] — ineligible-only ⇒ PHASE-1 fail-closed, NO begin mark

Two race samples, never an eligible one. Floor fails closed in PHASE 1 (the existence pre-gate), which runs
BEFORE `stamp_window(Begin)` — so `.sweep-begin` is NOT stamped. The mark dir is empty.

```
$ floor --probe framed --out /host/dwork/b/o.json --n 5 --rates 10 --mark-window /host/dwork/b/marks --env-note cellB --run cellB --await-observed /host/dwork/b/f.jsonl --await-observed-timeout 3
awaiting-rendezvous: polling 1 rendezvous file(s) for a bracket-eligible sample of "cellB" before the measured window opens (timeout 3s)
floor: no bracket-eligible sample appeared in the rendezvous file /host/dwork/b/f.jsonl before the window opened within the --await-observed timeout: the host-facts collector never observed this cell as bracket-eligible (pod slice, and for the subject its sandbox identity, zero restarts and container cgroup, all present at once). Refusing to proceed — a measured window that opens before an eligible sample is exactly the container-cgroup pre-window race this removes
EXIT_B=1
marks_B: []
```

exit 1 — named refusal; `marks_B` is EMPTY. (This RECONCILES the board's mark-state question: on the PHASE-1
path the begin mark does NOT exist, because floor refuses before stamping.)

## [E:docker-venue-cellC] — phase-2 fail-closed ⇒ re-stamps then refuses, begin mark EXISTS

`eligible@now−100ms` makes PHASE 1 pass (an eligible sample exists), then `race@now−50ms` is the LATEST sample
≤ `.sweep-begin`, so the gate's bracket is forever that ineligible one. Floor re-stamps to the deadline and
refuses **after 56 re-stamp(s)** — and because phase-1 passed, `stamp_window(Begin)` ran, so `.sweep-begin`
EXISTS. This is the board's phase-2 scenario, confirmed: fail-closed WITH the begin mark present.

```
$ floor --probe framed --out /host/dwork/c/o.json --n 5 --rates 10 --mark-window /host/dwork/c/marks --env-note cellC --run cellC --await-observed /host/dwork/c/f.jsonl --await-observed-timeout 3
awaiting-rendezvous: polling 1 rendezvous file(s) for a bracket-eligible sample of "cellC" before the measured window opens (timeout 3s)
floor: the gate's pre-window bracket — the LAST host-facts sample at or before .sweep-begin (mtime 1784138711665284705 ns) — was not bracket-eligible within the --await-observed timeout, after 56 re-stamp(s): the collector never wrote a sample the gate would SELECT as the before-bracket that clears every per-sample check. Refusing to proceed — a window whose pre-bracket is ineligible is exactly the cross-clock BEGIN-RENDEZVOUS race this removes (an eligible sample can sit a few µs after the mark's coarse filesystem mtime)
EXIT_C=1
marks_C: [cellC.sweep-begin]
```

exit 1 — named refusal citing `56 re-stamp(s)`; `marks_C` HAS `cellC.sweep-begin` (stamped in phase-1,
re-stamped 56× in phase-2, then refused).

## What this docker check CAN and CANNOT prove (honest CAN/CANNOT)

- **CAN (deterministic, in-container):** the verify-and-re-stamp MECHANISM — begin re-stamps `.sweep-begin`
  until the gate's actual bracket (last sample ≤ begin mtime) is eligible (cell A, `restamps=19`), converges,
  and completes with a VALID run; and it FAILS CLOSED on both paths — phase-1 (ineligible-only, no mark, cell B)
  and phase-2 (eligible-exists-but-bracket-never-clears, mark present + re-stamped, cell C). The re-stamp loop
  is agnostic to skew MAGNITUDE — it re-stamps until the bracket clears whether the skew is 36 µs (the live
  race) or the 1 s forced here — so the controlled skew drives the IDENTICAL code path.
- **DOES NOT prove (a common overclaim):** the `MEMORY peak_bytes≈4 MB` line does NOT prove floor streams. The
  cell fixtures are ≤3 samples, so a `Vec` and a stream cost the same few KB; RSS only discriminates on a
  cap-blowing series. The memory model (floor never materializes the ~297 MiB `${key}.jsonl`) is established by
  the CODE (`fold_series`, no `Vec<HostFacts>`/`read_to_string`) and the executable RLIMIT guard — NOT here.
- **CANNOT (a physical race):** reproduce the LIVE sub-ms coarse-clock skew — the filesystem mtime lagging
  `CLOCK_REALTIME` by <1 jiffy — that CAUSES the race in a real gVisor/runc cell. This check forces the skew
  synthetically; it does not reproduce the kernel-clock lag.
- **ONLY the re-smoke proves:** that the live skew actually FIRES in real runc/gVisor cells (a real cell's
  floor log carrying `restamps>0`, the race caught+absorbed) and that the 4-of-6 pre-rendezvous refusals the
  cc5b158 re-smoke recorded are gone.
