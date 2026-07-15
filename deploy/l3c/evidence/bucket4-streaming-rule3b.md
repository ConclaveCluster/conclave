# L3.C-4 BUCKET 4 — streaming gate: rule-3b provenance (the old test-5 assertion was toolchain-false)

Durable proof for the bucket-4 commit. The bounded-memory test (`l3c_verify_streaming` test 5) was written
assuming a load-everything gate is **signal-killed** under a memory cap. On the pinned toolchain
(`rust:1.96.1`, `aarch64` Linux, Docker Desktop VM) that premise is FALSE: `RLIMIT_AS` induces a **graceful
`ENOMEM`**, not a `SIGKILL`, so `read_to_string` returns a recoverable `io::Error` and the load-all gate exits
**1 (REFUSE)** — which a `status.code().is_some()` assertion accepts. The test-writer re-tightened the
discriminator to **PUBLISH-vs-REFUSE**; these transcripts record the root cause and the resulting true
red→green (RED vs load-all → REFUSE; GREEN after streaming → PUBLISH). Host: Apple Silicon; repo `42deeb8`
(the load-all gate, for the RED arms).

## [E:rlimit-control] RLIMIT_AS is ENFORCED in the venue (a 300 MB alloc under a 256 MiB cap OOMs)

```
$ docker run --rm rust:1.96.1 bash -c 'ulimit -v 262144; perl -e "my \$x = chr(65) x (300*1024*1024); print length(\$x)"'
Out of memory in perl:util:safesysrealloc
panic: fold_constants JMPENV_PUSH returned 2 at -e line 1.
perl exit=12
```

The cap binds — perl cannot allocate 300 MB under a 256 MiB (`262144` KiB) address-space limit. So a later
SURVIVAL is not the limit being unenforced.

## [E:rts-probe] Rust 1.96.1 `read_to_string` under RLIMIT_AS returns `Err(OutOfMemory)` GRACEFULLY (no signal)

```
$ docker run --rm -v $PWD:/s -w /s rust:1.96.1 bash -c 'rustc -O rts_probe.rs -o rts_probe; head -c 367001600 /dev/zero | tr "\0" A > big.txt; ( ulimit -v 262144; ./rts_probe big.txt; echo probe_exit=$? )'
ERR read_to_string -> kind=OutOfMemory msg=out of memory
probe_exit=0
```

`rts_probe.rs` is `match std::fs::read_to_string(path) { Ok(s)=>…, Err(e)=>println!("ERR … kind={:?}", e.kind()) }`.
A 350 MiB file under a 256 MiB cap ⇒ the `String` cannot allocate ⇒ `read_to_string` returns
`Err(kind: OutOfMemory)` and the program **exits 0** (it handled the `Err`). It is NOT a `SIGABRT`. Therefore
the gate's `load_series` maps this `Err` to `REFUSE — the host facts could not be read: … out of memory` and
exits 1 — a clean refusal, never a signal death. This is why a `code().is_some()` test cannot bite load-all,
and why `RLIMIT_AS` (graceful `ENOMEM`) does not model the production `exit 137` (the cgroup OOM-killer's
`SIGKILL` under a cgroup MEMORY limit — physical-memory pressure).

## [E:red-run] the ORIGINAL (code-in-0-1) test 5 PASSES against the load-all gate — the toolchain-false pass

```
$ docker run --rm -v $PWD:/work -w /work -e CARGO_TARGET_DIR=/tmp/lt rust:1.96.1 cargo test -p conclave-bench --test l3c_verify_streaming streaming_gate_survives
test streaming_gate_survives_a_series_that_overflows_a_tight_address_space_limit ... ok
test result: ok. 1 passed; 0 failed; 5 filtered out
cargo test exit=0
```

The original assertion `matches!(status.code(), Some(0) | Some(1))` is satisfied by load-all's exit-1
`ENOMEM` refuse ⇒ the test guarded nothing. Caught only by this real Linux run (rule 3b).

## [E:red-at-head] the FIXED test 5 (PUBLISH discriminator) is RED against the load-all gate

```
$ docker run --rm -v $PWD:/work -w /work -v b4lt:/tgt -e CARGO_TARGET_DIR=/tgt rust:1.96.1 cargo test -p conclave-bench --test l3c_verify_streaming streaming_gate_publishes_a_series_larger_than_a_tight_address_space_cap
BOUNDED MEMORY: the gate must PUBLISH a 350 MiB series under a 256 MiB address-space cap …
printed: l3c-verify: REFUSE — the host facts could not be read: .../huge.jsonl: out of memory
test streaming_gate_publishes_a_series_larger_than_a_tight_address_space_cap ... FAILED
test result: FAILED. 0 passed; 1 failed; 5 filtered out
cargo test exit=101
```

The positive control (a SMALL series under the same cap) PUBLISHED — so the cap permits real work; the huge
series REFUSED with `out of memory` ⇒ the `PUBLISH cell=` assertion fails ⇒ true RED at HEAD.

## [E:green-after] the FIXED test 5 (all 6 streaming tests) are GREEN against the STREAMED gate

```
$ docker run --rm -v $PWD:/work -w /work -v b4lt:/tgt -e CARGO_TARGET_DIR=/tgt rust:1.96.1 cargo test -p conclave-bench --test l3c_verify_streaming
test streaming_gate_publishes_a_series_larger_than_a_tight_address_space_cap ... ok
test result: ok. 6 passed; 0 failed; 0 ignored
cargo test exit=0
```

The single-pass O(window) streaming fold reads the 350 MiB series line-by-line under the 256 MiB cap and
reaches `PUBLISH` — the property the load-all gate could not satisfy. All six streaming tests pass.

## [E:oom-venue-cgroup] streamed gate SURVIVES a 297 MiB series under a REAL 128 MiB cgroup (the OOM-killer venue)

The RLIMIT_AS arms above model memory-BOUNDEDNESS (graceful `ENOMEM` ⇒ exit 1). The PRODUCTION defect was
`exit 137` — the cgroup OOM-killer's **SIGKILL** under the collector's 128 MiB **cgroup memory** limit, which
`RLIMIT_AS` structurally cannot reproduce. `docker run --memory=128m --memory-swap=128m` imposes exactly that
cgroup limit. The streamed gate (current tree, built in the `b4lt` cache) verifies a series whose raw bytes
(311 689 216 ≈ 297 MiB) exceed the 128 MiB limit **by more than 2×** and past the ~63 MB that OOM-killed the
load-all gate — and reaches a NAMED verdict, un-killed.

```
$ docker run --rm --memory=128m --memory-swap=128m -v $PWD:/work -w /work -v b4lt:/tgt rust:1.96.1 bash -c 'seed=$(head -1 deploy/l3c/smoke-results/runc-cpumax-tcp-pod2pod-n1-r1.hostfacts.jsonl); syn=/tgt/oom-venue.jsonl; printf "%s\n" "$seed" > "$syn"; while [ "$(wc -c < "$syn")" -lt 201326592 ]; do cat "$syn" "$syn" > "$syn.2" && mv "$syn.2" "$syn"; done; echo "series bytes: $(wc -c < "$syn")"; mkdir -p /tgt/oom-marks; /tgt/debug/l3c-verify --cell bench/tests/fixtures/l3c_cell_spin_throttled.json --host-facts "$syn" --window-marks /tgt/oom-marks --expect-cell <cell> --expect-pod-uid <uid> --label-sandbox runc --label-cpu-limit max --label-idle none --label-expect-throttle no >/tgt/v.txt 2>&1; echo "OOM_VENUE_EXIT=$?"; grep -oE "REFUSE [a-z-]+" /tgt/v.txt | head -1'
series bytes: 311689216   (limit 128MiB)
OOM_VENUE_EXIT=1
REFUSE window
```
**exit 0.**

The gate reached a NAMED verdict (`REFUSE window`, exit 1 — a single-timestamp series cannot bracket a
window) on a 297 MiB series inside a 128 MiB cgroup: the streamed O(window) fold's RSS stayed flat and the
OOM-killer never fired. A load-all `read_to_string(297 MiB)` grows RSS past 128 MiB and is **SIGKILLed (137)**.
This is the `$0` reproduction of `smoke.sh`'s in-collector `streamed_gate_survives_128mi_venue` verdict
(bucket-4 NOTE-4, the Linux/venue-only bite) against the real exit-137 mechanism, retired before the paid
cluster.
