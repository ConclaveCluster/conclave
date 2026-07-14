# L3.C-3 R2 fix + policy oracles — Step-2 test-writer report

**Scope:** the 7 fix oracles (A–G) + 3 policy mechanisms (M1–M3) the R2 board's P0/P1 list and Part-2
policy audit demanded. **All are ADDITIVE** — no existing test was edited. `just check` is GREEN
(fmt + `clippy --all-targets -D warnings`). Every deliverable is **RED at HEAD for the right reason**
(assertion / behaviour / missing-file / missing-flag — never a compile error or a typo), verified by running
each new test binary against the built tree.

Not committed. Awaiting review.

---

## New test files

| file | oracles | RED-now driver |
|---|---|---|
| `bench/tests/l3c_collector_finder.rs` | A, B, G | collector can't find Burstable leaf / no teardown latch / picks driver cgroup |
| `bench/tests/l3c_cli_help.rs` | C | `l3c-verify --help` / `-h` / `l3c-hostfacts --help` exit 1 |
| `bench/tests/l3c_gate_r2_fixes.rs` | D, E, F | junk Fact key published / idle unbound / slack refutation faked |
| `bench/tests/evidence_transcripts.rs` | M1 | 2 real evidence-doc violations (see below) |
| `bench/tests/shell_invocations.rs` | M2 | `l3c-verify --help` exits 1 |
| `bench/tests/guard_registry.rs` | M3 | `deploy/l3c/guard-registry.json` does not exist |

---

## Oracle-by-oracle

### A — P0-1 Burstable / BestEffort finder  ·  `l3c_collector_finder.rs`
- **Tests:** `the_collector_finds_a_burstable_and_besteffort_pod_slice_not_only_the_guaranteed_one`,
  `a_cpu_max_burstable_cadence_cell_authenticates_end_to_end`.
- **Defends:** P0-1 — `read_pod_cgroup` searches for the exact GUARANTEED leaf `kubepods-pod<uid_>.slice`;
  the systemd driver renames the LEAF, so a Burstable pod is `kubepods-burstable-pod<uid_>.slice` and
  BestEffort is `kubepods-besteffort-pod<uid_>.slice`. Every `cpu: max` cell (incl. DEBT-7's coefficient) is
  Burstable ⇒ `LookupFailed` ⇒ REFUSE.
- **RED now:** yes. The real `l3c-hostfacts` emits `pod_cgroup: lookup-failed` for the Burstable/BestEffort
  trees; the end-to-end arm's real `l3c-verify` then REFUSES (`a bracketing sample carries no POD cgroup
  reading (before: lookup-failed, after: lookup-failed)`). The **Guaranteed arm PUBLISHES today** (positive
  control) — proving the full collect→floor→collect→verify machinery is sound and the RED is purely the leaf
  name.
- **Cheat resistance:** the tree is read by the REAL collector (not hand-built facts); a fix that hard-codes
  one QoS still loses the other two (all three arms). The Guaranteed positive control blocks "refuse-nothing"
  fakes.

### B — P0-2 teardown latch  ·  `l3c_collector_finder.rs`
- **Test:** `container_cgroup_and_restart_count_are_latched_across_teardown`.
- **Defends:** P0-2 — after the app container's task dir is reaped post-window, `pod.containers` empties, so
  `container_cgroup` and `restart_count` fall to `LookupFailed` (both hard refusals); a bracket landing on
  that sample refuses a good cell.
- **RED now:** yes. Driven through the REAL `l3c-hostfacts --interval-ms 20`; the container task dir + cgroup
  scope are removed mid-run; the post-teardown sample's `container_cgroup` is `lookup-failed` (asserted
  `present`). The **pre-teardown sample is the positive control** (both facts `Present`), asserted first.
- **Cheat resistance:** a latch of the ANSWER-only can't fake a `Present` cgroup with real counters; the
  teardown is real (files removed while polling); deterministic via a deadline-bounded `wait_for`, no fixed
  sleep as synchronisation.

### C — FIND-2-1 `--help`  ·  `l3c_cli_help.rs`
- **Tests:** `l3c_verify_help_and_short_help_exit_zero_and_print_usage`,
  `l3c_hostfacts_help_exits_zero_and_prints_usage`.
- **Defends:** FIND-2-1 — pre-flight `l3c-verify --help` exits 1 (`--help requires a value`), so the smoke and
  the matrix runner abort before any geometry runs.
- **RED now:** yes — both binaries exit 1 on `--help` today (confirmed: `got exit Some(1)`).
- **Cheat resistance:** each arm carries a KNOWN-BAD-flag positive control (a stub that exits 0 for anything
  fails it), and requires a printed `usage` banner.

### D — FIND-R2-2 `Fact<T>` unknown key  ·  `l3c_gate_r2_fixes.rs`
- **Test:** `a_junk_sibling_key_inside_a_fact_wrapper_is_refused`.
- **Defends:** FIND-R2-2 — `#[serde(deny_unknown_fields)]` is a no-op on the adjacently tagged `Fact<T>` enum,
  so `restart_count: {"state":"present","value":0,"junk":1}` is silently accepted and the cell PUBLISHES.
- **RED now:** yes — the cell publishes today (confirmed: full disclosure output, exit 0). The junk key is
  injected into the REAL producer type's serialized bytes; the positive control (untouched bytes) publishes.
- **Cheat resistance:** ignoring the key = publish = fail. Only a wrapper-level `deserialize_with` validator
  (or equivalent) passes. Pins the design's own claim "unknown key ⇒ REFUSE".

### E — Drift L3C-R2-001 idle-binding  ·  `l3c_gate_r2_fixes.rs`
- **Test:** `a_cadence_artifacts_measured_idle_is_bound_to_the_label`.
- **Defends:** Drift L3C-R2-001 — `Cell` has no `idle` field, so a cadence artifact's measured `"idle":
  "spin"` is discarded and `--label-idle` is trusted blindly (a spin cell relabelled `backoff` then gets
  `open`, disarming the naive-cell trap).
- **RED now:** yes — the artifact (idle=spin) verified with `--label-idle backoff` PUBLISHES today
  (`NOT throttled … the outcome D13 predicts`). Positive control: the SAME artifact under `--label-idle spin`
  must publish (isolates the mismatch, not "refuse everything").
- **Cheat resistance:** the fix must READ the artifact's idle and refuse a mismatch on a cadence artifact;
  refusing everything fails the matching arm.

### F — FIND-R2-1 slack gate  ·  `l3c_gate_r2_fixes.rs`
- **Test:** `slack_only_throttling_is_not_announced_as_a_window_refutation`.
- **Defends:** FIND-R2-1 — the windowed delta spans the whole `[before-sample, after-sample]` bracket (wider
  than the marked window by the slack), and `check_throttling` fires "★ D13 REFUTATION CANDIDATE ★ … DURING
  ITS MEASUREMENT WINDOW" on `nr_throttled > 0` — a fabricated refutation from non-measurement throttling.
- **RED now:** yes — a backoff/`open` cell with 5 windowed throttled periods (≤ the ~20 slack periods the
  common fixture's 1 s/side samples span) prints the unqualified "DURING ITS MEASUREMENT WINDOW" refutation
  today. Asserts the downgrade to `SLACK-AMBIGUOUS`. **Positive control:** a window-INTERNAL 214/300 throttle
  MUST still print the refutation, so "never say refutation" is not a way to pass.
- **Cheat resistance:** the positive control forces the refutation to survive for genuine window-internal
  throttling; only a slack-period computation distinguishes the two.

### G — P2-7 container-by-name  ·  `l3c_collector_finder.rs`
- **Test:** `the_host_container_cgroup_is_the_conclave_node_container_not_the_driver`.
- **Defends:** P2-7 — `read_container_cgroup` picks `containers.first()` (hex-sorted = arbitrary), so on a
  driver+node session pod the host `container_cgroup` is a coin flip.
- **RED now:** yes — the DRIVER's id sorts first, so the collector emits the driver's counters
  (`usage_usec 1111111`, scope `cri-containerd-aaaa….scope`) where it must emit the node's (`7777777`).
- **Cheat resistance:** distinct per-container counters + the id-ordering make `first()` provably wrong; the
  fix must select by name `conclave-node`.

### M1 — FF3 evidence lint  ·  `evidence_transcripts.rs`
- **Tests:** `(a)` `every_evidence_citation_resolves_to_a_committed_transcript`;
  `(b)` `every_absence_claim_block_cites_a_resolving_positive_control`;
  `(c)` `every_evidence_transcript_records_its_command_and_exit_status`;
  `(d)` `no_evidence_fence_or_yaml_shell_line_silences_stderr_or_swallows_a_failure`.
- **Defends:** rule 8 / FF3, "enforced in `just test`" — a claim that was false because nothing read
  `deploy/l3c/evidence/`.
- **Status now: ALL FOUR GREEN.** M1 was RED at HEAD via **two real evidence-doc violations** (c)/(d) — the
  coordinator has since FIXED both (Arm A of `[E:m9-04]` now `comm`-only + `exit 0` + an explicit note that
  the runc `exe` was never measured this session, so the differential control closes in the smoke; and
  m9.md:27's `dnf … >/dev/null 2>&1` stderr-swallow removed). Rule (b) was relaxed per the **board ruling**
  (below). So M1 now enforces FF3 with no outstanding violations on the current tree.
- **Cheat resistance:** citation resolution is by transcript id (not a hand list); (b) is per-block and
  requires the cited control to RESOLVE to a committed heading (a control citation to an undefined transcript
  does not satisfy it); (c) triggers on any fenced `$ ` block; (d) targets `$ ` transcript command lines (so a doc
  that QUOTES the anti-pattern without a `$ ` prompt — e.g. `tests-r2-report.md`'s violation listing — is
  correctly NOT flagged, avoiding a false positive).

### M2 — shell invocations  ·  `shell_invocations.rs`
- **Tests:** `every_help_probe_the_deploy_scripts_rely_on_exits_zero` — **FAIL** (mechanism A / FIND-2-1);
  `every_flag_the_runner_passes_the_authenticity_binaries_is_recognised` — **PASS** (mechanism B, durable
  guard).
- **Defends:** rule 2 — invocations executed against the real binary. Mechanism A derives the `--help` probes
  from the deploy scripts and runs them; mechanism B extracts every flag the scripts pass `l3c-verify` /
  `l3c-hostfacts` and asserts the parser RECOGNISES it (with a known-bad-flag positive control per binary).
- **RED now:** yes, mechanism A (`l3c-verify --help` exits 1). Mechanism B is a green-now guard on the two
  binaries whose parser wording (`unexpected argument: <flag>`) is confirmed; `--help`/`-h` are excluded from
  it (they are mechanism A's job, not data flags).
- **Cheat resistance:** mechanism A's KNOWN-BAD control blocks "exit 0 for anything"; mechanism B's positive
  control blocks a parser that never complains. Both are driven from the scripts, not a mirror.

### M3 — guard registry  ·  `guard_registry.rs`
- **Tests:** `every_registered_guard_still_exists_as_a_test`, `the_registry_covers_every_guard_the_design_ratified_as_must_survive` — both **FAIL**.
- **Defends:** rule 1b — the "Tests that MUST survive the schema move" list lives only as prose, so a guard
  can be deleted silently.
- **RED now:** yes — `deploy/l3c/guard-registry.json` does not exist. **The registry is the deliverable the
  IMPLEMENTER commits** (I write tests only, and it lives in `deploy/`, not `bench/tests/`). Schema:
  `{"guards":[{"test":"<fn>","hazard":"<what its deletion re-opens>"}]}`, carrying at minimum the six rows in
  `DESIGN_RATIFIED_MUST_SURVIVE` (I verified all six exist as `#[test]` today, so once committed the file goes
  green).
- **Cheat resistance:** arm (a) requires each row be a real `#[test]` ATTRIBUTE (demoting a guard to a helper
  fails); arm (b) holds the registry against the design's list (a registry mirroring a hollowed-out suite
  fails).

---

## Evidence-doc violations M1 surfaced (both now FIXED by the coordinator)

M1 was RED at HEAD via two real evidence-doc violations. Both have since been fixed and M1(c)/(d) are green.

1. **`deploy/l3c/evidence/m9.md` :: `### Arm A — runc` (`[E:m9-04]`) had NO exit-status line.** FIND-2-6 made
   mechanical: claim 5's cited transcript arm A was a hand-written `comm` summary with no exit status. FIXED:
   Arm A is now `comm`-only with `exit 0` and an explicit note that the runc `exe` was never measured this
   session, so the differential control closes in the smoke — an honest transcript.
2. **`deploy/l3c/evidence/m9.md:27`** ran `… sh -c 'dnf install -y findutils >/dev/null 2>&1; command -v
   find'` — a stderr-swallow on an evidence command line. FIXED: the stderr-swallow removed.

---

## Notes / carries for the implementers (not test-writer scope)

- **M4 (demand-is-a-measured-fact)** needs a live cluster + a `smoke.sh` change — **not written** (per the
  task). Deploy implementer: measure each `cpu: max` cadence cell's `usage_usec/wall` in the smoke, record it
  into `preflight-ok.json`, and have `run-matrix.sh` refuse to start if any ratified `demand_millicores` is
  >20% below its class's measured demand (closes FIND-2-8).
- **FIND-2-2** (`conclave-node --mark-window` phantom flag) is a DELETION finding — an ADD-only Step-2 cannot
  assert the ABSENCE of a flag without over-fitting; it is covered in spirit by M3's guard-registry
  discipline and by M2 if a future runner ever passes it. Left to the implementer to DELETE the flag + its
  CLI test + the parenthetical in `l3c-verify`'s refusal message.
- **The three docs that falsely claim FF3 is "Enforced in `just test`"** (`L3C-ROOT-CAUSE.md`,
  `L3C-3-DESIGN-R2.md`, `REVIEW-R1-SYNTHESIS.md`): once M1 lands and is wired into `just test`, the claim
  becomes TRUE. Until then, the synthesis asks they say "enforced by review". M1 IS the fix.
- **M1(b) — RESOLVED by board ruling.** The same-id nuance I flagged was ruled on: a SHARED positive control
  (same context, a different id) is correct and better practice; a per-absence duplicate is ceremony. Rule
  (b) is now `every_absence_claim_block_cites_a_resolving_positive_control` — an absence-claim block must
  cite at least one control whose id RESOLVES to a committed transcript (same-id OR a shared cross-reference
  in the same block). GREEN on the current tree (the `[E-ABSENT:m9-03]` block cites `[E-CONTROL:m9-00]`,
  which resolves). (a)/(c)/(d) unchanged.
- **Retargets:** none required. Oracle A's task text ("extend the fixture builders in `common/hostfacts.rs`
  and the seam fixtures") describes the IMPLEMENTER's refactor; the oracle is self-contained (its own compact
  host-tree builder) so it compiles clean at HEAD and fails on behaviour, not on a not-yet-existing builder
  method. The implementer may still hoist the builder into `common/` — the oracle does not require it.
