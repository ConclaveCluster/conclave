# Testing a streaming/bounded-memory REFACTOR: the answer must not change, the read must reach EOF, and it must not OOM

Earned at L3.C-4 bucket 4 (`bench/tests/l3c_verify_streaming.rs`): `l3c-verify` `load_series` did
`read_to_string` + `Vec<HostFacts>` and got OOMKilled (exit 137) on a 63 MB series inside the collector
pod's 128 MiB limit. The fix streams a single-pass fold. A refactor like this has THREE properties to pin,
and the split between "red now" and "green now" is itself a correctness question — get it wrong and you
either hand back a fake-red test or a toothless one.

## The one that BITES the unmodified code is the NEW property; the rest are PRESERVATION guards
A behaviour-preserving refactor's equivalence/fail-closed/read-to-EOF tests PASS against the correct
current code (it just uses more memory) and gain teeth against a WRONG refactor. Only the NEW property
(bounded memory) is red-now. **Do not contrive a preservation guard to fail now — a guard that fails
against correct current behaviour is a bad test.** State this honestly (a WHEN-RED CALENDAR in the module
doc): "N goes green WITHOUT any of 1..N-1 going red". The orchestrator asked to "see them fail to prove they
bite" — for preservation guards the honest answer is the RATIO (which wrong fold each kills), not a red run.

## Bounded-memory (cannot-OOM) is provable OFFLINE with RLIMIT_AS — but the discriminator is PUBLISH-vs-REFUSE, NOT signal-vs-code
Spawn the REAL binary as a child, set `RLIMIT_AS` in `Command::pre_exec` (`libc::setrlimit`, unix), feed a
series whose RAW BYTES exceed the cap. **★ RLIMIT_AS ≠ cgroup OOM-kill. ★** My first version asserted the
load-all gate is SIGABRT-killed (`status.code()==None`) — that premise is TOOLCHAIN-FALSE and shipped a test
that PASSED against the unfixed load-all gate (a false test). Proven on a real `rust:1.96.1` aarch64 Linux
run: `RLIMIT_AS` is enforced, but Rust's allocator handles it GRACEFULLY — `malloc`/`mmap` return `ENOMEM`,
`read_to_string` surfaces a **recoverable `io::Error(OutOfMemory)`**, NOT an abort. So the load-all gate's
`load_series` gets `Err`, prints `REFUSE — … out of memory`, exits 1. A `code().is_some()` /
`code ∈ {0,1}` assertion is SATISFIED by that exit-1 refusal ⇒ green against load-all ⇒ worthless.
**The correct discriminator is the VERDICT:** make the huge series a valid PUBLISHING cell and assert the
gate PUBLISHES under the cap (`out.contains("PUBLISH cell=")` / exit 0). load-all under the cap ⇒ ENOMEM ⇒
REFUSE / exit 1 (RED now); an O(window) fold reads line-by-line ⇒ PUBLISH / exit 0 (green only after fix).
RLIMIT_AS models memory-BOUNDEDNESS; the production `exit 137` (cgroup OOM-killer SIGKILL under a cgroup
MEMORY limit — physical pressure, no graceful ENOMEM) is a DIFFERENT mechanism and belongs to the in-venue
assertion (a synthetic series inside the real collector under its 128Mi), not the offline test.
* **CONFIRM red-at-HEAD ON THE REAL PLATFORM (rule 3b).** The signal-death premise was invisible on the mac
  dev box (test 5 no-ops there) and only a Linux docker run caught it. A `#[cfg(linux)]` red-now test whose
  red-now you cannot observe locally is UNVERIFIED until someone runs it on the venue — say so, and get it run.
* **A POSITIVE CONTROL is part of the probe (RC8):** a SMALL series under the SAME cap must PUBLISH first —
  proving the cap permits real work, not so tight the binary can't run. If it fails, the cap is wrong, not
  the gate.
* **Size precondition:** `assert!(bytes > RLIMIT_AS_BYTES)` so a publish can't be an accident of a small file.
* **Sizing:** cap comfortably above baseline VM (a single-threaded Rust bin is tens of MiB) + the fold's few
  MiB; file bytes > cap. 256 MiB cap / 350 MiB file worked. Stream the huge file (`while written < target`),
  never build it in a Vec or the TEST OOMs.
* **Gate it `#[cfg(target_os = "linux")]`** with a compiling no-op elsewhere — macOS RLIMIT_AS does not cap
  address space the same way (the venue is Linux). The red-now proof is then only observable on Linux; say so.

## Behavioural equivalence + order-independence: SMALL-vs-LARGE brackets + EXTREMA DECOYS
Prove "streaming doesn't change the answer" by running the REAL binary on a SMALL and a ≥100k-line series
whose IN-WINDOW content and BRACKETS are identical (put ONE before-bracket at `begin-slack`, ONE after at
`end+slack`, and all fillers strictly in-window so `bracket()`'s `max<=begin`/`min>=end` extrema never see
them) and asserting the disclosed `windowed_delta={...}` block (pure numbers, no paths) is byte-identical +
same exit code + same PUBLISH/REFUSE. A monotonic series does NOT distinguish `max_by_key` from a
"keep-last-qualifying" fold, so add a SEPARATE out-of-order test: emit the TRUE before-bracket BEFORE a
smaller-timestamp decoy, and a larger-timestamp decoy BEFORE the true after-bracket. Tune the decoys'
counters so a wrong pick makes the windowed `nr_throttled` delta 0 ⇒ the cell flips PUBLISH→REFUSE (naive-
cell trap). Correct extrema ⇒ delta 290 ⇒ PUBLISH. This kills first-crossing/last-qualifying folds.

## Read-to-EOF: put the VIOLATION deep, AFTER both brackets, with the base series otherwise PUBLISHING
A streaming fold's tempting "optimisation" is to stop once both brackets are found. Kill it: base series
publishes on its own; append (a) a malformed line, (b) a different-pod_uid sample, (c) a different-cell
sample — each in-window (never a bracket) and DEEP past the brackets. A full read refuses (naming the exact
1-based FILE line for the malformed one — count `push`es to know it); an early-exit fold never sees it and
publishes. The malformed-line test also pins the line-numbered message is preserved (assert
`line {N} is not a HostFacts sample`), killing silent-skip and renumbering folds.

## Harness facts (reuse)
Build samples through the REAL `HostFacts` type + `serde_json::to_string` (rule-3 non-mirror). Stamp window
marks with `File::set_times(FileTimes::new()...)` at a FIXED absolute instant (`common/hostfacts.rs`
pattern) so disclosed numbers are deterministic. Reuse a committed publishing `--cell` fixture
(`l3c_cell_gvisor_unmarked_unthrottled.json`) — the cell NAME lives entirely in the host series + marks +
`--expect-cell`, so the artifact is a constant and the SERIES is the only variable. A gVisor spin cell needs
no in-pod facts (disclosed-absent), so runsc evidence + throttled delta + label `gvisor/0.5/spin/yes`
publishes. `run_gate` returns `(status.code(), status.success(), stdout+stderr)`.
