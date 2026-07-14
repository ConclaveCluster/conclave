# L3.C-3 — STEP 2. The executable oracles for DESIGN R2.

**Status: RED at HEAD, for exactly the right reasons.** Three new files, 17 tests, all failing on MISSING
BEHAVIOUR — never on a typo (verified: `cargo clippy --all-targets -D warnings` clean, `cargo fmt --check`
clean, and the ONLY compile error in the workspace is `CARGO_BIN_EXE_l3c-hostfacts` not existing yet, which is
the correct red state for a binary the design says to build).

| file | tests | red at HEAD because |
|---|---|---|
| `bench/tests/l3c_producer_consumer_seam.rs` | 11 | `l3c-hostfacts` does not exist (COMPILE error — the intended red) |
| `bench/tests/l3c_matrix_manifest.rs` | 2 | `deploy/l3c/matrix.json` does not exist; `run-matrix.sh --list-cells` does not exist |
| `bench/tests/l3c_probe_authentication.rs` | 3 | `deploy/l3c/lib/probe.sh` does not exist; 4 live `2>/dev/null`/`|| true` violations in `run-matrix.sh` |

**I wrote no implementation and read none.** Every host-facts document these tests feed the gate is produced by
the REAL producer from a synthetic fixture tree, or is a MUTATION of those real bytes. Nothing is hand-built in
the shape the gate wants — that is the mirror that produced two rounds of P0s.

---

## THE CLI CONTRACT THESE TESTS PIN (the implementer must satisfy exactly this surface)

```text
l3c-hostfacts --host-root <dir> --facts-dir <dir> --once
    Enumerates every `l3c-*` pod from <host-root>/run/containerd/io.containerd.runtime.v2.task/k8s.io/*/config.json
    (annotations: container-type, sandbox-name, sandbox-uid, sandbox-namespace — M9 mechanism 1).
    APPENDS one timestamped `HostFacts` sample per pod per poll to <facts-dir>/<cell>.jsonl.
    Exits ZERO on a healthy tree. `--host-root` is the `env::capture(root)` pattern: EVERY path is re-rooted,
    INCLUDING the absolute targets of /proc/<pid>/exe symlinks.

floor --mark-window <dir>            (additive; also conclave-node)
    Touches <dir>/<run>.sweep-begin before the first offered rate and <dir>/<run>.sweep-end after the last.
    Off the measured path. `--run <cell>` already carries the cell name.

l3c-verify … --host-facts <cell>.jsonl   (now a SAMPLE SERIES)
             --window-marks <dir>        (NEW — the gate finds <dir>/<expect-cell>.sweep-{begin,end})
             --expect-pod-uid <uid>      (NEW — from `kubectl get pod -o jsonpath='{.metadata.uid}'`; REQUIRED)

deploy/l3c/matrix.json               the RATIFIED matrix: {replicas, runs, cells[{cell,runtime,cpu,probe,
                                     metric,idle,expect_throttle,demand_millicores,geometry}]}
deploy/l3c/run-matrix.sh --list-cells
                                     one JSON object per PLANNED EXECUTION (cell × replica × run) on stdout,
                                     exit 0, with NO cluster, NO $IMAGE, NO kubectl.
deploy/l3c/lib/probe.sh              `require_tool` etc.; sourced on a real `.`/`source` line by every
                                     evidence shell.
```

**Fixture-tree shape** (`l3c_producer_consumer_seam.rs`, `Fixture::add_cell`) encodes M9's three ratified
mechanisms verbatim: containerd's on-disk OCI spec; the pod-level cgroup (`kubepods-pod<UID with - → _>.slice`,
**own `cgroup.procs` EMPTY** — cgroup-v2's no-internal-process rule, so a non-recursive enumerator finds
nothing); and the host kernel's `/proc/<pid>/exe`. The runc tree has an app scope + a pause proc; the runsc
tree has ONE unlimited sandbox scope, ten runsc procs, and **no container cgroup at all.**

---

## THE ORACLES

### A. THE SEAM IS REAL, NOT A MIRROR (D1)
**`l3c_producer_consumer_seam.rs::the_real_collectors_bytes_publish_the_honest_label_and_refuse_the_same_bytes_mislabelled`**
Defends: *"producer and consumer were never tested across the seam"* — the meta-finding of two rounds; three
wiring breaks (flag names, label vocabulary, JSON schema) survived 47 green tests.
One collector run over a two-pod host (runc + runsc); honest label ⇒ PUBLISH, same bytes mislabelled ⇒ REFUSE,
both runtimes. Also exercises the `runsc→gvisor` vocabulary map in the only place it can be exercised.

**How an implementer could still cheat it:** make `l3c-hostfacts` a stub that emits a canned document keyed on
the cell name. **CLOSED** by
`the_sandbox_identity_comes_from_the_host_kernel_and_never_from_the_cells_name` (below) — a pod NAMED
`runc-cpu0.5-cadence-spin` whose every process is runsc. A name-parser answers `runc`, publishes, and that test
is the only thing in the suite that goes red. **This was a real hole in my own first draft: every cell in the
real matrix is named `<runtime>-cpu<N>-<probe>`, so a name-parsing collector would have passed FF2 perfectly
while measuring nothing.**

### FF2. THE DIFFERENTIAL CONTROL
**`…::the_sandbox_identity_probe_returns_different_answers_for_runc_and_runsc_in_one_run`**
**`…::the_sandbox_identity_comes_from_the_host_kernel_and_never_from_the_cells_name`**
Defends: RC8/FIELD INFIDELITY — the `comm` bug. gVisor's sentry sets its host `comm` to literally `exe`, so a
`comm`-grep returns "runc" for BOTH arms and passes every single-arm fixture ever written for it. In ONE run:
`identity(runc)=="runc" && identity(runsc)=="runsc"`.

**Cheat:** none I can find, once the lying-name test is present. A probe reading any subject-controlled field
(`comm`, cmdline, the cell name, a label) fails one arm or the other.

### B. `absent` ≠ `null` ≠ `0`, ENFORCED BY THE TYPE SYSTEM (D2)
**`…::every_evidence_field_is_required_and_a_missing_or_null_one_is_refused`**
**`…::the_three_evidence_states_are_distinguishable_and_absent_by_construction_is_runsc_only`**
Defends: the FALSE repo-wide doctrine (`drift.rs:117-139`, `l3c-verify.rs:742-752`, `env.rs`) that removing
`#[serde(default)]` makes a missing key a parse error. It does not, for any `Option<_>`.
The loop walks **every key the producer emits, at every depth** (the throttling counters are NESTED — a nested
`Option` is exactly as fail-open and harder to see), deletes it ⇒ must REFUSE; nulls it ⇒ must REFUSE. Plus: an
unparseable line anywhere in the series ⇒ REFUSE; and the producer's honest document must contain **no `null`
anywhere.**
The three-state test is the one I am proudest of: **the `AbsentByConstruction` bytes are LIFTED FROM THE RUNSC
ARM'S REAL DOCUMENT** and pasted onto the runc cell (⇒ REFUSE), and the `LookupFailed` bytes come from a REAL
failing lookup (a `cpu.stat` that is a **directory**, so the read fails EISDIR for every uid, root included).
I never hand-write the enum shape, so the test cannot accidentally agree with a mis-tagged implementation.

**Cheat:** a gate that refuses *everything* passes every arm here — killed by the positive control at the top of
each test and by the eight PUBLISH arms elsewhere. A gate that hashes the document and refuses any change would
pass; but it would fail the PUBLISH arms of C (which mutate the series legitimately). I consider this closed.

### C. ★ THE DELTA BRACKETS THE WINDOW, NOT THE POD (D3 — THE R1 P0) ★
**`…::the_windowed_delta_brackets_the_measurement_and_boot_throttling_decides_nothing`**
**`…::a_cell_with_no_bracketing_sample_pair_or_no_window_marks_is_refused`**
Defends: R1's central claim (*"zero-start ⇒ absolute IS the delta"*), which would have made the naive-cell trap
a rubber stamp, REFUSED every unthrottled control, and **published "★ D13 REFUTATION CANDIDATE ★" out of
container start-up CPU.**

The series is FOUR real polls, and **only one pair of them is the bracketing pair:**

| poll | counters | position |
|---|---|---|
| 0 `EARLY` | throttled=0 | the cgroup exists; nothing has run |
| 1 `BOOT` | throttled=95 | ≤ `.sweep-begin` — **the LEFT bracket** |
| — | | ← the measured window (`floor --mark-window`) |
| 2 `CLEAN` | throttled=95 | ≥ `.sweep-end` — **the RIGHT bracket** |
| 3 `LATE` | throttled=195 | teardown; it throttled again, AFTER us |

bracket (1,2) ⇒ Δthrottled **0** — the truth. Naive (0,3) ⇒ 195. (0,2) ⇒ 95. (1,3) ⇒ 100. **Every wrong pair
says the quota bit during the measurement, and all three assertions invert:** backoff prints a refutation
(fabricated), spin publishes (the trap rubber-stamped), the 2.0 control is refused as contaminated.
Arm (4) is the **positive control on the disclosure itself**: move the throttling INSIDE the window and the
refutation MUST be printed — so "never say `refutation`" is not a way to pass arm (1).
The bracketing-failure test is the **mandatory negative**: `floor` run WITHOUT `--mark-window` ⇒ the gate must
REFUSE. If it publishes, the flag is phantom-wired and every delta is a lifetime absolute again.

**How an implementer could still cheat it (the honest residual):** a gate that selects brackets **by INDEX**
(`sample[1]` and `sample[len-2]`) gets the right pair on my 4-sample series by luck. It then FAILS arm (4),
whose series is 3 samples (`[EARLY, BOOT, THROTTLED]`, bracket = (1,2)) — `sample[len-2]` is `BOOT`, the delta
is zero, no refutation is printed, RED. So the index cheat dies, but only just, and only in arm (4). **A
reviewer should confirm the gate compares the sample's timestamp against the mark's mtime.**
**Second residual, and it is NOT testable offline:** I cannot distinguish a gate that reads the marks' **host-set
mtime** from one that reads a timestamp the SANDBOX wrote into the file — on the dev box the two clocks are the
same clock. D3 says the mtime; **a reviewer must check it.** (This is the M6 alibi problem in the TIME dimension:
under gVisor a sandbox-written timestamp is the sandbox's own account of when it started.)

### D. THE PHYSICS TOOTH (D4)
**`…::a_quota_with_zero_elapsed_cfs_periods_in_the_window_is_refused_on_every_expectation_arm`**
**`…::a_cadence_cell_that_burned_no_kernel_cpu_while_iterating_is_refused`**
Defends: `nr_periods` is never checked, so a fully zeroed counter block — *what any read failure produces* —
publishes as "the outcome D13 predicts" (`open`) and passes every control (`no`). Tested on **all three arms**,
because the false rationale (*"a zeroed counter can only make the gate STRICTER"*) is true only of `yes`.
The counters are FROZEN across the window (the collector reads the same `cpu.stat` twice), so the pod's lifetime
values stay large, positive and plausible. The refusal must NAME `period`, so a refusal for the wrong reason
(e.g. a gate that rejects `spin`+`no` a priori) does not satisfy it.
The usage tooth uses a cell whose `nr_periods` DOES advance, so the periods tooth cannot be what refuses it.

**Cheat:** an implementer could gate `usage_usec == 0` ONLY on cadence artifacts (which is all the design
ratifies, since only they carry `iterations`). **A curve cell with `usage_usec == 0` and `n > 0` is therefore
still publishable, and I did NOT invent a rule for it** — that is a design question, and I flag it below rather
than legislate it into a test.

### E. SANDBOX IDENTITY, FAIL-CLOSED (D5)
**`…::sandbox_identity_checks_runsc_first_and_a_conclusion_contradicting_its_evidence_is_refused`**
Defends: *"my collector shipped the fail-open INVERSE of my own written rule"* — a cgroup holding BOTH a runsc
proc and an app proc classified as **runc**.
The mixed fixture (10 runsc procs + 1 app proc in one sandbox scope) must classify `runsc`, PUBLISH under
`gvisor`, REFUSE under `runc`. Then three mutations of the producer's own bytes — `sandbox` tampered to
`runsc` (while the evidence still shows a floor exe), to `unknown`, and to `kata` — must all REFUSE.

**Cheat:** a gate that IGNORES the producer's `sandbox` field and only derives from `sandbox_evidence` would
pass the first tamper and **fail** the `unknown`/`kata` arms (its derived verdict would match the label and it
would publish). That is deliberate: the gate must read BOTH and refuse the disagreement, per D5.

### F. FACTS BIND TO THE RUN, NOT THE NAME (D6)
**`…::host_facts_bind_to_the_run_not_to_the_cell_name`**
**`…::a_restarted_or_evidence_free_or_unversioned_cell_is_refused`**
Defends: `--expect-cell` is **mathematically invariant** to the stale-facts error it is documented to catch
(WRITE THE RATIO: both sides are `<cell>`, on every run, forever; the term that changes — the pod UID —
appears in neither). Also the N=3×M=3 HARD PREREQ: a MIXED series (a previous pod's samples still in the file,
followed by this run's) must be REFUSED, never silently filtered — a bracketing pair drawn across two pods is a
fabricated delta. Also: `--expect-pod-uid` omitted ⇒ REFUSE (a gate you can forget to arm is not a gate);
`restart_count > 0` (from a REAL two-attempt pod-log directory) ⇒ REFUSE; `restart_count: null` ⇒ REFUSE;
`sandbox_evidence: []` ⇒ REFUSE; `runtime_version` absent on a gVisor cell ⇒ REFUSE.
**The expected UID is taken from the FIXTURE'S OCI annotation, never from the document being authenticated** — a
check whose expectation is derived from its subject cannot fail, which is the R1 P0 itself.

**Cheat:** none found. The `pod_uid` mutation leaves an otherwise impeccable, publishing document.

### G. THE RATIFIED-PARAMETER ORACLE (D8; CLAUDE.md rule 7)
**`l3c_matrix_manifest.rs::the_runners_enumerated_cell_list_equals_the_ratified_matrix_manifest`**
**`l3c_matrix_manifest.rs::the_ratified_matrix_satisfies_every_parameter_the_design_ratified`**
Defends: RC7, live through two rounds — the runner does N=1 where PLAN ratified N=3×M=3, silently drops the
ratified `tcp-pod2pod-rt` cell, and has a dead `case 3` branch that **reads as coverage**.
The equality is a multiset over EVERY field of EVERY planned execution including `replica` and `run`, so N=1
emits 1/9 of the lines and fails on 8 missing executions per cell.
**The second test is what stops the manifest from being a mirror:** it holds the manifest against the DESIGN —
N=3×M=3; the cpu=3 headroom tier; a `<runtime>-cpumax-cadence-spin` cell per runtime; a `tcp-pod2pod-rt` FLOOR
cell; every gVisor session cell two-pod; two-pod session cells on `session-pod2pod-rt` and single-pod ones on
`session-tcp-rt`; **a runc single-pod GEOMETRY CONTROL at every quota where a runc two-pod session cell exists**;
no `log` cell at a tight quota (M20); `backoff ⇒ open` ALWAYS (rule 6); `open` FORBIDDEN for spin; and D9's
`yes ⇒ demand ≥ 1.5× quota` / `no ⇒ demand ≤ 0.5× quota`.
**`demand_millicores` is DERIVED FROM THE CODE, not declared:** the test asserts `log ⇒ 2000`,
`session single-pod ⇒ 2000`, `session two-pod ⇒ 1000`, `ring|framed|tcp|cadence|tcp-pod2pod ⇒ 1000`, and PANICS
on an unknown probe. Otherwise D9 is satisfiable by writing a bigger number.

**★ THE BIGGEST RESIDUAL CHEAT IN THE WHOLE SUITE ★:** `--list-cells` could be a **separate code path from the
run loop** — a wish-list function that prints the ratified matrix while the loop below still runs something
else. That is RC7's exact shape (a dead branch that reads as coverage), and **no offline test can catch it.**
REQUIRED STRUCTURAL FIX, and the reviewer must confirm it in 30 seconds: **`run-matrix.sh` must have exactly ONE
cell-enumeration function; `--list-cells` prints it, and the execution loop ITERATES THE SAME FUNCTION.** If the
implementer writes a second list, the oracle is decorative.

### H. FF1 — THE UNAUTHENTICATED INSTRUMENT
**`l3c_probe_authentication.rs::a_required_tool_that_is_absent_from_path_makes_the_probe_exit_nonzero_naming_the_tool`**
**`l3c_probe_authentication.rs::no_evidence_shell_silences_stderr_or_swallows_a_failure`**
**`l3c_probe_authentication.rs::every_evidence_shell_sources_the_probe_preamble`**
Defends: `find` is not in `amazonlinux:2023`; it exited **127**, `2>/dev/null` swallowed it, and **three "NO
CGROUP" verdicts — the premises of a redesign — were a missing binary.**
The FF1 test carries a POSITIVE CONTROL (`require_tool sh` on a normal PATH ⇒ exit 0, prints `CONTROL-OK`) —
**without it the test is green against a probe.sh that does not exist**, because `source` of a missing file
already exits non-zero. It also asserts the probe dies BEFORE the evidence command runs (a `require_tool` that
warns and continues is `2>/dev/null` with extra steps).
The lint currently catches exactly the 4 live violations and correctly skips the *comment* at
`run-matrix.sh:124` that explains the anti-pattern:

```
run-matrix.sh:61   kubectl cp …/facts/${cell}.json … >/dev/null 2>&1 || true   ← THE FACTS FILE. Twice-swallowed.
run-matrix.sh:110  kubectl delete pod … >/dev/null 2>&1 || true                ← --ignore-not-found already exits 0
run-matrix.sh:114  kubectl logs … || true
run-matrix.sh:126  kubectl exec … -- cat "/out/${f}" > … 2>/dev/null           ← the ARTIFACT
```

**Cheat:** move the offending command into a YAML-embedded script or a file that is not `*.sh` (the lint walks
`deploy/l3c/**/*.sh`). And `every_evidence_shell_sources_the_probe_preamble` is a source-line grep — **the
weakest test in the suite**, and I say so in its doc comment; proving a bash script sources a library, offline,
cannot be done behaviourally.

---

## CONTRACT NOTES THE IMPLEMENTER MUST KNOW (or my PUBLISH arms will fail on them for the wrong reason)

1. **The in-pod facts DIVERGE from the host facts in every fixture, by construction.** `floor --env-root` reads a
   static in-pod `cpu.stat`, so its delta is `throttled: 0` while the host's windowed delta is 185. The gate must
   **DISCLOSE the divergence and publish** (this is already locked by the must-survive test
   `l3c_verify_discloses_a_host_versus_in_pod_fact_divergence_rather_than_dropping_it`). A gate that REFUSES on
   divergence fails eight of my PUBLISH arms.
2. **`/proc/<pid>/exe` symlink targets are ABSOLUTE HOST PATHS** (`/usr/local/bin/runsc`). Under `--host-root`
   they must be re-rooted (the `env::capture(root)` pattern) or matched on BASENAME (M9's rule, after the
   `/app/floor` retraction). The fixture provides both: real files at `<root>/usr/local/bin/{floor,runsc,pause}`
   AND absolute symlink targets.
3. **`<root>/usr/local/bin/runsc` is an EXECUTABLE that answers `--version`** — because `runtime_version` is a
   fact D6 refuses a gVisor cell without, and a fact must be READ. The runc fixture ALSO has runsc installed on
   the node (as the real node does), so *"a runsc binary exists"* can never be the identity test.
4. **The pod slice's own `cgroup.procs` is EMPTY** in every fixture. A non-recursive proc enumeration finds
   nothing, concludes `unknown`, and every cell is refused.
5. **The collector must APPEND** (`a_cell_with_no_bracketing_sample_pair…` asserts two polls leave two samples).
   An overwriting collector destroys the series and D3 has nothing to bracket with.

## NAMED GAPS — things I did NOT test, and why (raise these at Step 4 rather than assume them covered)

* **The ≥10 Hz poll rate (D3)** — not observable offline. Manifest review item.
* **`resources.limits.cpu: 100m` on the collector DaemonSet (D1, cloud P1-9)** — a YAML fact. It currently runs
  BestEffort and unbounded **on the node whose p99.9 we measure.** Manifest review item.
* **The gate reading mark MTIME rather than file content** (see C's second residual). Code review item.
* **`--listen-addr` and the two-pod geometry (D7)** — I test only that the MANIFEST ratifies it. The flag itself
  wants a fail-closed CLI test in the shape of `l3c_floor_flags.rs` (default `127.0.0.1` ⇒ the committed
  `session-tcp-rt` recording path is byte-identical; an explicit pod IP ⇒ binds it; a bogus value ⇒ exits
  non-zero BEFORE opening a socket). **Recommend the implementer adds it; it is a real hole today** —
  `session_tcp.rs:415` hard-binds `Ipv4Addr::LOCALHOST` and all 12 session cells would die `ECONNREFUSED`
  **after the cluster is paid for.**
* **A CURVE cell with `usage_usec == 0` and `n > 0`** — D4 ratifies the rule only for `iterations`, which only
  cadence carries. I did not invent a rule. **Design question for the board.**
* **FF3 (the evidence transcript) and FF4 (Step 0.5 fact intake)** — process/workflow artifacts, not code
  surfaces; out of scope for an executable oracle in `bench/tests/`.
