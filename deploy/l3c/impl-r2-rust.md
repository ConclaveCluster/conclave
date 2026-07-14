# L3.C-3 — STEP 3, THE RUST CORE. Implementation report.

**Gate status: `just ci` EXIT 0.** 76 test binaries green; the drift gate PASSes all 10 verdicts (5 peer
floors `NoBaseline`, L1/L2/L3.1a `WithinBudget`, L2/L3.1a `D12WithinEnvelope`). **The committed baselines are
byte-untouched** (`git diff --stat bench/baselines/` is empty) — every new flag defaults to today's
behaviour.

| pre-written oracle | result |
|---|---|
| `l3c_producer_consumer_seam.rs` (the contract) | **12/12 pass** — first run, no test edited |
| `l3c_matrix_manifest.rs` (deploy-owned) | 2/2 pass |
| `l3c_probe_authentication.rs` (deploy-owned) | 3/3 pass |
| the 7 MUST-SURVIVE tests | **all 7 pass, retargeted, none weakened** |

---

## 1. What I built

### (a) `bench/src/hostfacts.rs` — the SHARED types (D1/D2)
One `HostFacts` type, emitted by `l3c-hostfacts` and deserialized by `l3c-verify`. **Schema drift is now a
compile error.**

* **`Fact<T>` is an adjacently-tagged enum** (`Present` | `AbsentByConstruction{why}` | `LookupFailed{detail}`),
  never an `Option`. `#[serde(deny_unknown_fields)]` on every struct; **no `Option` anywhere in the evidence
  schema**. Missing key ⇒ serde error ⇒ REFUSE. Null ⇒ serde error ⇒ REFUSE. Unknown key ⇒ REFUSE.
  A lib unit test walks every emitted key and proves each of those three, *and* proves the doctrine false
  (`Option<u64>` with a missing key ⇒ `Ok(None)`, silently).
  > **Why adjacent (`{"state":…,"value":…}`) and not internal tagging as the design sketched:** serde
  > *cannot* serialize an internally-tagged newtype variant whose payload is a primitive. `Fact<u32>` /
  > `Fact<String>` would panic at runtime. A schema that cannot carry a `u32` fact is not a schema.
* **`derive_sandbox()` is ONE function called by BOTH halves** — runsc checked FIRST (a runsc exe is positive
  proof; an app exe proves "not sandboxed" only if no runsc exe is present). Basename match, with the kernel's
  `" (deleted)"` suffix stripped.
* `mark_window()` / `window_mark_unix_ns()` — the D3 marks, defined once, written by `floor` and read by
  `l3c-verify`, so **the file-name contract is compiler-owned too**.
* `Collector` — the producer's logic, `--host-root`-injectable, unit- and binary-tested.

### (b) `bench/src/bin/l3c-hostfacts.rs` — the collector, a REAL BINARY
`--host-root <dir> --facts-dir <dir> (--once | --interval-ms <ms>)`. Enumerates `l3c-*` pods from
containerd's on-disk OCI spec (no crictl), measures the **POD-level** cgroup (found by SEARCH — Burstable
lives under `kubepods-burstable.slice/`), **APPENDS** a timestamped JSONL series, and reads sandbox identity
from the host kernel's `/proc/<pid>/exe`, **recursively** (the pod slice's own `cgroup.procs` is empty by
cgroup-v2's no-internal-process rule). ESRCH ⇒ skip; EACCES ⇒ hard error. Identity is **latched write-once**
and the latched EVIDENCE travels with it (see §4, defect 3).

### (c) `bench/src/bin/l3c-verify.rs` — the gate, rewritten for the new schema
`--host-facts <cell>.jsonl` (a SERIES) · `--window-marks <dir>` (NEW) · `--expect-pod-uid <uid>` (NEW,
REQUIRED). D3 bracketing, D4 physics teeth, D5 derived identity, D6 run-binding, D10/D11 disclosures. Detail
in §2.

### (d) `--mark-window <dir>` on `floor` and `conclave-node` (D3)
`floor` stamps `<dir>/<run>.sweep-begin` **immediately before `run_probe`** and `.sweep-end` immediately
after — *tight around the measured window and nothing else*: probe construction (spawning the echo/node
child, the accept handshake, the session handshake) falls OUTSIDE it. Fail-closed: a window that cannot be
stamped exits non-zero **before the artifact is written**.

### (e) The two-pod geometry (D7/D8)
* `session_tcp.rs`: `--listen-addr <ip>`, **default `127.0.0.1`** ⇒ the committed `session-tcp-rt` recording
  path is byte-identical. The WILDCARD is refused (D7: bind the pod IP, not `0.0.0.0`).
* **The metric is DERIVED FROM THE PHYSICAL PATH, never from a flag**: `session_metric_for(addr)` /
  `tcp_metric_for(addr)` — loopback ⇒ the committed ids, routable ⇒ `session-pod2pod-rt` / `tcp-pod2pod-rt`.
  **An operator cannot record a pod-to-pod curve under the loopback baseline's id by forgetting a flag**, and
  cannot forge one by remembering the wrong one.
* `tcp.rs`: `tcp-echo --listen <addr>` (bind + announce + await) and `floor --probe tcp --peer <addr>`
  (connect out) — the **`tcp-pod2pod-rt` FLOOR**. *Renaming a layer cell is not running a floor cell.*
  **`tcp-echo --connect`'s non-loopback refusal is UNTOUCHED** — see §3.

---

## 2. The gate, item by item (design D3–D11)

| item | what the gate now does |
|---|---|
| **D3** | Selects the LAST sample `<=` the begin mark's **MTIME** and the FIRST `>=` the end mark's MTIME, differences them, **REFUSES if no bracketing pair exists**. Compares the sample's `sampled_at_unix_ns` against the **file's mtime** (host-set, through the gofer) — *never* a timestamp inside the file. Both marks are written EMPTY, so there is nothing in them to read. |
| **D4** | quota attached ∧ windowed `nr_periods == 0` ⇒ REFUSE, on **all three** expectation arms. `usage_usec == 0` while the cell measured anything ⇒ REFUSE. **WRITES THE RATIO**: `HOST-WINDOW … accounted_ns=<nr_periods × period_us × 1000> observed_ns=<end_mtime − begin_mtime>` beside the pod-LIFETIME absolute (disclosed, never gated — a large divergence IS the sandbox-boot finding). |
| **D5** | RE-DERIVES the identity from `sandbox_evidence` with the shared `derive_sandbox`, and REFUSES when the producer's `sandbox` conclusion disagrees with its own evidence. `runsc→gvisor` mapped explicitly. `unknown` / `conflict` / unrecognised ⇒ REFUSE. Both bracket samples must agree. |
| **D6** | `--expect-pod-uid` REQUIRED; every sample must carry it; **>1 distinct `pod_uid` in the series ⇒ REFUSE** (never silently filtered). `restart_count` absent ⇒ REFUSE, `> 0` ⇒ REFUSE. `runtime_version` absent ⇒ REFUSE. `sandbox_evidence` empty ⇒ REFUSE. `container_cgroup` `LookupFailed` ⇒ REFUSE; `AbsentByConstruction` admissible **only** where the derived sandbox is runsc. |
| **D10** | `identity_closes` / the residual are published **ONLY for a single-threaded subject (runc + spin)**. Everything else gets `HOST-AMPLIFICATION cpu_amplification_x1000` (integer-exact; `1630` = 1.630×) — the sentry's CPU tax, kernel-attested. **The lying-clock claim is RETRACTED in the docstring**: under a pod-level numerator that includes the sentry, a lying clock and an honest sentry are indistinguishable. |
| **D11** | Emits **`pod_cpu_ns` / `pod_cpu_cycle_cost_ns`** and says in the line itself: *"the D16 COST: sentry AND gofer INCLUDED … **This is NOT DEBT-7's coefficient** — DEBT-7 takes it from the runc/cpumax/spin cadence cell, which is unquota'd, single-threaded and sentry-free."* The in-pod cross-check compares **LIKE WITH LIKE** (in-pod capture ⇄ host **CONTAINER** cgroup). Under runsc there is no comparand and the line says so (`comparand=NONE … DIVERGES BY CONSTRUCTION … the slice contains the pause container and, under gVisor, the sentry and the gofer`). |

**The false docstring at the old `l3c-verify.rs:284-306` is corrected**, not relocated: `--expect-cell` now
says what it actually does (it pairs the two FILES and names the window marks) and states that it is
*mathematically invariant* to the stale-re-run error — both sides are the cell name, on every run, forever;
the term that changes (the pod UID) appears in neither. **`--expect-pod-uid` is the flag that catches it**,
and it has its own test.

**The false rationale is deleted from all three sites** (`drift.rs`, `l3c-verify.rs`, `env.rs`) and replaced
with the retraction + the derivation:
> *"a zeroed counter can only ever make the gate STRICTER"* is TRUE for `expect=yes` and **FALSE** for
> `expect=no` (absent ⇒ 0 ⇒ "did not throttle" ⇒ the control PASSES on fabricated evidence) and for
> `expect=open` (⇒ "the outcome D13 predicts" ⇒ PUBLISHES).

I also removed the **no-op `#[serde(default)]`** from every `Option` field of `EnvFacts` / `CpuStatDelta` /
`Cell`. Behaviour is byte-identical (it was a no-op); what changes is that the code no longer *advertises a
fail-closed guarantee it never provided*. It is kept only where it does real work (`curve`, `iterations` —
non-`Option` fields legitimately absent on the other artifact shape) and beside `skip_serializing_if` on
`Provenance::env_facts`, where the comment now says explicitly that it grants no fail-closed property.

---

## 3. THE TEAM-LEAD ADDENDA

### Addendum 1 — the PLATFORM must be READ, never assumed (D3/provenance)
`ProcEvidence` now carries the **FULL `/proc/<pid>/cmdline`** (NUL-split), host-sourced and unspoofable from
inside the sandbox exactly like `exe`. `HostFacts::sandbox_platform` is derived **only** from what the kernel
shows:

* `--platform=<X>` (or `--platform <X>`) on a runsc cmdline ⇒ `Present("<X>")` — **read**;
* a readable cmdline with **no such flag** ⇒ `Present("unspecified (no --platform flag on the runsc-sandbox
  command line; whatever <runtime_version> defaults to was NOT interrogated, and naming it here would be a
  fabricated provenance field)")`;
* **nothing readable** ⇒ `LookupFailed` — `absent ≠ null ≠ 0` applies to strings too;
* a runc pod ⇒ `AbsentByConstruction` (no sandbox ⇒ no sandbox platform).

**It is never recorded as `systrap`.** DISCLOSED, never gated (the gate prints a `NOTE platform:` line when
it could not be read and refuses nothing on it) — exactly as instructed. Unit-tested on all four arms.

### Addendum 2 — `--interval-ms`, and the poll loop is IN-PROCESS
`--once` is unchanged (the seam tests pin it and still pass, unedited). `--interval-ms <ms>` runs the loop
**in-process**. Mutually exclusive with `--once`; **both ⇒ exit non-zero before any work**; neither ⇒ exit
non-zero (there is no default cadence — a defaulted ratified parameter is one nothing executable asserts).
**An interval slower than 100 ms is REFUSED** — that is D3's ≥10 Hz, enforced by an executable oracle at the
point of use.

What is hoisted out of the per-tick path (CLAUDE.md rule 4 — *the instrument must not manufacture the
result*): the `runsc --version` exec (once per process), the **parsed OCI annotations** (a task's `config.json`
is immutable; ~60 of them re-parsed at 20 Hz is ~1200 JSON parses/s of self-inflicted load), the resolved
cgroup paths, and the identity latch. The per-tick hot path is `cpu.max` + `cpu.stat` + `cgroup.procs` +
one `readlink`+`cmdline` per process.

> **What I deliberately did NOT cache: the per-process `exe`/`cmdline` reads.** ~12 procs × 2 syscalls ×
> 20 Hz ≈ 480 syscalls/s ≈ 0.24 % of a core — negligible against 100 milli-CPU. Caching them would trade the
> correctness of the gate's most load-bearing evidence (*which sandbox ran this cell*) against PID reuse, for
> ~2 ms of CPU per second. **That is not a trade this instrument may make.**

The deploy side has already landed the matching DaemonSet (`exec l3c-hostfacts … --interval-ms 50`) and the
Dockerfile ships the binary. I verified the two halves' CLIs match, flag for flag.

---

## 4. BUGS FOUND (and fixed at the root)

**1. `#[serde(tag=…)]` on `Fact<T>` would have panicked at runtime for every primitive fact.**
The design's sketch (`Present(T)` under an *internally*-tagged enum) cannot serialize `Fact<u32>` or
`Fact<String>` — serde refuses a tagged newtype variant whose payload is not a map. It compiles; it dies at
the first `restart_count`. Fixed by adjacent tagging (`tag="state", content="value"`), which carries any `T`.
*Found by executing it, not by reading it.*

**2. `l3c_verify_fails_closed_on_an_incomplete_label…` was passing for the WRONG REASON.**
Its `full()` helper never passed `--label-expect-throttle` or `--expect-cell`, so **every one of its eight
cases exited non-zero because of THOSE missing flags** — it would have gone on passing even if the defect each
case names (a defaulted `--label-sandbox`, an unreadable cell) had been silently accepted. Its own docstring
claimed the opposite (*"every case here carries a COMPLETE, valid `--host-facts` … so a refusal cannot be
blamed on the missing-host-facts rule"*). Fixed: the helper now builds the COMPLETE invocation minus exactly
one thing, and a **POSITIVE CONTROL** asserts the complete invocation PUBLISHES. Two new cases added
(`no --window-marks`, `no --expect-pod-uid`).

**3. The identity latch had to latch the EVIDENCE, not just the ANSWER.**
A teardown poll (app exited) can classify nothing. If it emitted the latched *conclusion* with *this poll's*
(empty/unclassifiable) evidence, the gate — which **re-derives** the identity from the evidence — would refuse
its own producer's honest sample. And if that sample were the first at-or-after the end mark, it would be the
gate's right BRACKET. So the latch carries `(sandbox, evidence)` and emits them together.
*Test: `the_collector_polls_in_process_and_latches_the_identity_it_established` — a real teardown (the
`cgroup.procs` empties, `/proc/<pid>` disappears) against the real daemon.*

**4. A host-visible `pause` process must classify as `runc`, or the LEFT BRACKET is `unknown`.**
The first polls of a runc pod see only the pause container (the app has not exec'd yet). With
`pause` excluded from the evidence set, those samples are `unknown` — and *the last sample at-or-before the
begin mark* can be one of them, refusing a perfectly good cell. Under runsc the pause container **is** a runsc
process (M9: the app is invisible to the host kernel), so a host-visible `pause` is positive proof the pod is
**not** sandboxed. Included, with the reasoning in the code.

**5. Serde's error text put arbitrary digits into an evidence-bearing refusal.**
`missing field 'usage_usec' at line 1 column 179` — and `the_second_witness_is_host_derived_and_absent_is_not_zero`
asserts the gate never prints `179` (the in-pod-derived witness). A **column number** decided a
must-survive test. The refusal now carries the reason, the file and the LINE (which the gate counts itself)
and drops serde's byte-column: in a JSONL file the column of a 2 kB single-line object tells an operator
nothing, and noise in the form of arbitrary digits is worse than useless. *I fixed the message, not the test.*

**6. ★ A guard I wrote myself, and killed before it cost a cluster run. ★**
I added `floor --listen + --mark-window ⇒ REFUSE`, reasoning that in a two-pod cell the *node* is the subject
and must stamp its own window. **I then read the deploy side's runner and found it gives `--mark-window` to
`floor` in exactly that mode** — and *they are right*: the driver's window is the SWEEP's window, and it is
the TIGHTER one. The node's own window runs from `connect` to EOF, which includes the time it sat there
**busy-spinning while the driver was still constructing and warming up** — and under a tight quota that idle
spin THROTTLES. A node-stamped window would fold pre-measurement throttling into the cell's evidence and
inflate the very number the naive-cell trap reads. **My guard would have refused every two-pod session cell.**
Reverted; the reasoning is now a comment where the guard was. *(Which legitimate experiment does this guard
forbid? — asked, answered, guard deleted.)*

---

## 5. WHERE I WAS TEMPTED TO CUT A CORNER AND DID NOT

* **`tcp-echo --connect` refuses a non-loopback target**, and `tcp_crossing.rs` pins that refusal by name.
  The two-pod floor needs a cross-pod echo. **The one-line "fix" was to delete the guard.** Instead I
  **inverted the geometry**: the echo BINDS (`--listen`) and the driver CONNECTS OUT (`--peer`). The measured
  path is identical (one established TCP connection across one CNI/veth hop; the direction of the initial SYN
  is not on the measured hot path), the §7 posture is strictly *tighter* (no measurement peer ever gains the
  ability to connect off-host), and **the guard and its test are untouched.**
* **The `--label-idle none` / `--expect-cell` tests could have been made green by loosening the gate.** They
  were not; the gate got stricter and the tests were re-pointed at the same contradictions.
* **The metric could have been a `--metric` flag** (trivial, and an operator could then record anything under
  any id). It is derived from the bind/peer address — physics, not a promise.
* **I did not weaken, skip, rename, `#[ignore]` or `#[cfg]`-exclude a single test**, and I did not touch the
  three contract files.

---

## 6. PRODUCTION WIRING TRACES (every new component, to the entry point)

```
1. THE COLLECTOR
   deploy/l3c/hostfacts-collector.yaml:101  exec l3c-hostfacts --host-root /host --facts-dir /facts --interval-ms 50
     -> l3c-hostfacts.rs:91  Collector::new(&cli.host_root)
     -> l3c-hostfacts.rs:93  collector.poll()
        -> hostfacts.rs:Collector::scan_pods()      (containerd OCI specs)
        -> hostfacts.rs:Collector::read_pod_cgroup() (the pod slice, by SEARCH)
        -> hostfacts.rs:Collector::identify()        (/proc/<pid>/exe, recursive, latched)
        -> hostfacts.rs:derive_platform()            (--platform off the runsc cmdline)
     -> l3c-hostfacts.rs:101 append_sample()  => /facts/<cell>.jsonl   [OBSERVABLE: the series]

2. THE WINDOW (D3)
   deploy/l3c/run-matrix.sh:~183  floor … --mark-window /out --run <key>
     -> floor.rs:swept_run()  -> stamp_window(Begin) -> hostfacts.rs:mark_window()
     -> floor.rs:swept_run()  -> run_probe(...)                       [the MEASURED window]
     -> floor.rs:swept_run()  -> stamp_window(End)   -> hostfacts.rs:mark_window()
        => /out/<key>.sweep-{begin,end}, MTIME set by the HOST kernel   [OBSERVABLE: the marks]

3. THE GATE
   deploy/l3c/run-matrix.sh:535  l3c-verify --cell … --host-facts <key>.jsonl --window-marks /out
                                            --expect-cell <key> --expect-pod-uid <uid> --label-*
     -> l3c-verify.rs:load_series()   (every line must parse AS THE SHARED TYPE)
     -> l3c-verify.rs:load_window()   -> hostfacts.rs:window_mark_unix_ns()  (the MTIME)
     -> l3c-verify.rs:bracket()       (last <= begin, first >= end, else REFUSE)
     -> l3c-verify.rs:check_identity()-> hostfacts.rs:derive_sandbox()  (the SAME function the producer used)
     -> l3c-verify.rs:check_physics() (D4 teeth)
     => exit 0 = PUBLISH / non-zero = REFUSE                            [OBSERVABLE: the verdict]

4. THE TWO-POD GEOMETRY
   run-matrix.sh:165  floor --probe session --listen 7777 --listen-addr $(POD_IP)
     -> floor.rs:session arm -> SessionTcpListener::bind(cli.listen_addr, port)
        -> session_tcp.rs:session_metric_for(addr)  => "session-pod2pod-rt"  [OBSERVABLE: artifact.metric]
   run-matrix.sh:171  floor --probe tcp --peer <echo-pod-ip>:7777   |   tcp-echo --listen <own-pod-ip>:7777
     -> floor.rs:tcp arm -> TcpProbe::connect_to_peer()
        -> tcp.rs:tcp_metric_for(peer.ip())          => "tcp-pod2pod-rt"    [OBSERVABLE: artifact.metric]
```

**Delete any of these and something goes red**: delete `--mark-window`'s stamp ⇒
`a_cell_with_no_bracketing_sample_pair_or_no_window_marks_is_refused` (arm 3) publishes ⇒ RED. Delete the
collector's APPEND ⇒ the same test's `series.len() >= 2` ⇒ RED. Delete `derive_sandbox` from the gate ⇒
`sandbox_identity_checks_runsc_first_and_a_conclusion_contradicting_its_evidence_is_refused` ⇒ RED.

---

## 7. WHAT IS **NOT** DONE / UNCERTAIN — read this part

1. **★ `conclave-node --mark-window` is PHANTOM-WIRED TODAY. ★** The design's item (d) says "floor **+
   conclave-node**", and I built both. But `run-matrix.sh` gives `--mark-window` to **exactly one process per
   execution, and that is always `floor`** (their comment: *"`conclave-node` accepts the flag and is
   deliberately NOT given it"*) — and per defect 6 above, **that is the correct call**. So `conclave-node`'s
   flag has **no production caller**. I left it in because the two implementers' artifacts have to agree and
   theirs documents the split — **but a wiring auditor will flag it, and they will be right.** *The board
   should rule: delete it, or name the geometry that needs it.* (Its fail-closed path — `--mark-window`
   without `--run` — is tested, but a test is not a production caller.)
2. **The inode-compare hardening (D5's last bullet) is NOT implemented.** `readlink` returns a path resolved
   in the target's mount namespace, so a container that named a binary `runsc` would be classified as
   sandboxed. I did not add `(st_dev, st_ino)` vs the node's `/usr/local/bin/runsc` because: (a) it makes the
   identity of all 27 gVisor cells depend on runsc living at exactly that path, and a node layout change would
   refuse them all; (b) **no test can validate it against a real node**, so it would ship unexercised; (c) the
   threat (a hostile container forging a host binary NAME) is not in a single-tenant, destroyed-after-run
   measurement cluster's model. M9's ratified rule is the basename, and that is what is implemented.
   **Disclosed, not silently skipped — the board should rule.**
3. **`usage_usec == 0` on a CURVE cell is now GATED, and the design did not ratify that.** The test-writer
   explicitly left it open (*"a design question for the board"*). I gated it: a cell that produced a curve
   round-tripped millions of times, so the kernel charged it CPU — it is the identical physics as the cadence
   rule, and it **forbids no legitimate experiment**. If the board disagrees, the two-line change is in
   `check_physics()`.
4. **The non-loopback metric derivation is proven as a PURE FUNCTION, not e2e.** A dev box cannot bind a
   routable address deterministically. `the_metric_is_derived_from_the_physical_path_the_packets_take` proves
   the rule; the e2e arms prove the plumbing over loopback. The gap closes in the cluster smoke.
5. **The gate reads the marks' MTIME, and no offline test can prove it** (the test-writer said so: on a dev
   box the two clocks are the same clock). **Reviewer, check this by eye:** `load_window()` →
   `hostfacts::window_mark_unix_ns()` → `fs::metadata(path).modified()`. The marks are written **EMPTY**
   (`fs::write(path, b"")`), so there is nothing inside them that *could* be read.
6. **15 dead host-fact JSON fixtures deleted** (`bench/tests/fixtures/l3c_host_{runc,runsc,cadence,control,collector_delta}*.json`).
   They *were* the mirror — hand-written in the shape the gate wanted, which is the meta-finding. Their data
   now lives in `host_spec()` as typed Rust flowing through the real shared type.
   **`l3c_host_collector_prepost.json` is KEPT** — it is deliberately unparseable (the old producer's
   document) and is the input to `l3c_verify_refuses_host_facts_it_cannot_fully_parse`.
7. **`#![allow(dead_code)]` on `bench/tests/common/hostfacts.rs`.** It is `#[path]`-included into several test
   binaries, each using a different subset; Rust's reachability runs per-binary. It suppresses nothing about
   production code and no assertion depends on it. (No `#[allow]` anywhere in `bench/src/**`.)
8. **`tcp_crossing.rs` touched:** `TcpProbe::child_pid()` is now `Option<u32>` (there is no child in
   `--peer` mode — an honest `None`, not a `0` sentinel, because that test feeds the pid to `kill(1)`). Two
   call sites gained `.expect("the spawn path owns a tcp-echo child")`. **No assertion changed.**

## 8. TESTS I BELIEVE ARE WRONG

**None.** One is *fragile* and I hardened the environment around it rather than touching it:
`the_second_witness_is_host_derived_and_absent_is_not_zero` greps the gate's output for the digit string
`179`. Any arbitrary number the gate prints (a temp path, an epoch timestamp, a serde column) can satisfy that
grep by accident. I made every number the gate prints in that test **deterministic** (a fixed window instant
pinned with `File::set_times`, fixtures under `CARGO_TARGET_TMPDIR`, and serde's byte-column dropped from the
refusal) so the assertion means exactly what it says — forever, and not just until the epoch's digits roll
over into `179…` in October 2026. **The assertion itself is untouched.**
