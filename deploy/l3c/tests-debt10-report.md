# DEBT-10 Step-2 oracles — report

Three disclosure-only P2s from the L3.C-3 R2 board, each pinned by an executable oracle that is RED against
the current tree for the RIGHT reason (missing behaviour, not a typo). `just check` clean; the two existing
oracle files (`l3c_gate_r2_fixes.rs`, `l3c_collector_finder.rs`) and `common/hostfacts.rs` were NOT edited —
new files only. NOT committed.

New files:
- `bench/tests/l3c_gate_debt10.rs` — DEBT-10a (gate slack cap).
- `bench/tests/l3c_collector_debt10.rs` — DEBT-10b + DEBT-10c (collector).

Both feed the input through the REAL shared `conclave_bench::hostfacts` types (10a reuses `common/hostfacts.rs`;
10b/10c drive the REAL `l3c-hostfacts` binary against a synthetic host tree and read its REAL bytes back), so a
schema change is a compile error here too.

---

## DEBT-10a — THE SLACK CAP (l3c-verify)

- **file:test** — `bench/tests/l3c_gate_debt10.rs :: a_loose_bracket_is_refused_never_published_as_slack_ambiguous`

**Contract pinned.** When the total bracket slack exceeds a small bound K CFS periods — a bracket that loose
has NOT bracketed the measurement window — the gate REFUSES the cell; it does NOT publish a `SLACK-AMBIGUOUS`
verdict on an untrustworthy bracket. K is left to the implementer (in terms the gate already has), constrained
to `20 < K < 2000` CFS periods by the two positive controls + the un-editable `l3c_gate_r2_fixes.rs` 20-period arm.

**Three arms, one shortcut cannot satisfy** (built by rewriting only each sample's `sampled_at_unix_ns` via
`HostFixture::write_mutated`, so the counters/delta are identical across arms and only the bracket WIDTH changes):
- LOOSE (2000 CFS periods of slack around a 200-period window) + a moderate window-internal throttle (5) ⇒ must
  REFUSE. **RED now.**
- TIGHT (~1 period) + the SAME 5 throttles ⇒ 5 is beyond the slack ⇒ PUBLISH and print the genuine D13
  refutation. Positive control: the cap must not swallow the healthy case.
- SMALL-but-tight (2 periods) + slack-only throttle (1 ≤ 2) ⇒ PUBLISH `SLACK-AMBIGUOUS`. Positive control: the
  cap must REFUSE only a loose bracket, never collapse every slack case into a refusal.

**RED-now proof.** Executed against HEAD: the two positive controls PASS; the loose arm fails with
`published=true` and the gate's own output shows `slack_before_ns=100000000000 slack_after_ns=100000000000` and
`NOTE throttling: SLACK-AMBIGUOUS — this BACKOFF cell recorded 5 throttled period(s) … the bracket extends 2000
CFS period(s) BEYOND the marked window …`. `slack_periods` is un-capped, so `5 <= 2000` launders the ambiguity
into a disclosed note and the cell PUBLISHES. The oracle asserts `!published && "l3c-verify: refuse"`.

**Cheat analysis.**
- A panic also exits non-zero — pinned by requiring the exact `l3c-verify: REFUSE` marker (absent from a
  publishing run, which prints `PUBLISH`) AND by the TIGHT positive control, which shares the loose arm's cell
  artifact, fixture and label and differs ONLY in bracket width, so the accept path demonstrably works.
- "Downgrade harder / never say refutation" cannot pass: the loose arm carries an HONEST window-internal
  throttle, so the fix must refuse the untrustworthy BRACKET, not silence the disclosure.
- "REFUSE every slack case" cannot pass: the SMALL-slack arm (and the un-editable 20-period arm in
  `l3c_gate_r2_fixes.rs`) must still PUBLISH `SLACK-AMBIGUOUS`, forcing `K > 20`.
- The loose bracket is 2000 periods (10× the window each side) — unambiguously above any reasonable K a
  "has this bracketed the window?" bound would pick, so the oracle does not over-constrain the implementer's K.

---

## DEBT-10b — NEGATIVE-CACHE + ROOTED SEARCH (collector)

Two files-worth of behaviour; split into one RED-now behavioural oracle (the rooting) and one robustness guard
(the negative cache), because the negative cache's core claim is a perf property with no offline observable.

### 10b(i) — rooted search — **RED now, behavioural**

- **file:test** — `bench/tests/l3c_collector_debt10.rs :: the_pod_slice_search_is_rooted_at_kubepods_slice_not_the_cgroup_root`

Pins that the pod-slice search is rooted at `.../kubepods.slice`, not the cgroup root. A DECOY leaf of the same
`kubepods-pod<uid_>.slice` name is placed under `system.slice`. `CGROUP_ROOT = "sys/fs/cgroup"` and
`read_pod_cgroup` walks from there to depth 6, so it DESCENDS `system.slice`, matches the decoy too, sees TWO
matches, and `find_unique_pod_slice` returns `LookupFailed` (ambiguous). A search rooted at kubepods.slice never
descends system.slice ⇒ one match ⇒ `Present`.

**RED-now proof.** Executed against HEAD: the collector returns `pod_cgroup = lookup-failed` (ambiguous); the
oracle asserts `Present` with the REAL leaf's `cpu.max` (`"50000 100000"`, never the decoy's `"99999 100000"`).

**Cheat analysis.** The decoy is explicitly NOT a production scenario — it is the MINIMAL input that makes the
search SCOPE observable (a match outside kubepods.slice is reachable only by a cgroup-root walk). The distinct
decoy `cpu.max` means a fix that "resolves" the ambiguity by *preferring* a match (while still walking
system.slice — i.e. NOT fixing the throttle) would have to pick the real leaf to pass; a reviewer confirms the
scope is actually narrowed (see NOT-offline-testable below).

### 10b(ii) — negative cache — **robustness guard (green now and after)**

- **file:test** — `bench/tests/l3c_collector_debt10.rs :: a_missing_pod_slice_is_stable_lookup_failed_and_found_once_it_appears`

Drives the REAL collector in interval mode against a pod that is enumerated (sandbox task present) but has no
cgroup slice, then creates the slice mid-run. Pins two invariants the negative cache the fix introduces must not
break: STABILITY (an absent slice is `lookup-failed` on every poll — never flaps or crashes) and LIVENESS (once
the slice appears, a later poll finds it — a negative-cached failure must be re-searched, never permanently
masked). This is GREEN today (no cache) and must stay green after (cache with a bounded TTL).

### ★ NOT offline-testable — must be confirmed by CODE REVIEW ★

The load-bearing claim of DEBT-10b/P1-3 is a **perf property**: on a FAILURE tick the collector must NOT re-walk
the whole cgroup tree, and must re-search a cached failure **at most ~1 Hz**. Neither half is observable offline:
- **"does not deep-walk every tick"** needs a call-count / stat-count / walked-dir marker the collector does not
  emit, and I may not add one (production source is out of bounds). The rooting oracle proves the search SCOPE is
  narrowed (a decoy outside kubepods.slice is unreachable), which is the biggest walk reduction — but it does not
  prove the *cache* skips the re-walk on a repeat failure tick.
- **"re-search ≤1 Hz"** — the exact TTL is the implementer's choice; the liveness guard tolerates any bounded TTL
  (≤ ~a few seconds) and cannot distinguish "re-searched every tick" (today) from "re-searched at 1 Hz" (fixed).

A reviewer must confirm by eye: (a) `find_unique_pod_slice` is invoked with the root joined to `.../kubepods.slice`
(not `CGROUP_ROOT`); and (b) a `LookupFailed` from `read_pod_cgroup` is negatively cached (a timestamped
"searched-and-missed" per pod_uid) and re-searched at most ~1 Hz, so a steady-state failure tick performs no
directory walk. I did NOT fake a perf assertion for either.

---

## DEBT-10c — TEARDOWN LATCH: NotFound-ONLY + UNION (collector)

### 10c(i) — the latch masks a real read failure — **RED now**

- **file:test** — `bench/tests/l3c_collector_debt10.rs :: a_mid_run_container_read_failure_is_not_masked_but_teardown_still_latches`

Two pods in ONE collector run. Pod X: the container scope stays PRESENT but its `cpu.stat` is made unreadable
(atomic rename of a file exposing none of the four counters ⇒ `read_cgroup` → `Fact::LookupFailed`, the EACCES/EIO
class). Pod Y: a genuine teardown (task dir + cgroup scope reaped ⇒ `find_unique_scope` → `Ok(None)` →
`AbsentByConstruction`), the positive control.

`read_container_cgroup` today latches the last `Present` and emits it on ANY `!Present`, so pod X's read-failure
`LookupFailed` is masked as a stale `Present` — weakening the guard that the gate refuses a container cgroup the
collector could not read. The fix latches ONLY a teardown-shaped (`AbsentByConstruction`) result and passes a
`LookupFailed` straight through.

**RED-now proof.** Executed against HEAD: pod X's post-corruption sample is `container_cgroup = present`
(masked); the oracle asserts `lookup-failed`. The pre-mutation positive controls (both `present`) PASS; the pod Y
teardown-latch control is verified green today by the existing
`l3c_collector_finder :: container_cgroup_and_restart_count_are_latched_across_teardown` (same setup), so after
the fix both X (`lookup-failed`) and Y (`present`) pass.

**Cheat analysis.** A panic can't fake it (`state()` is an exact string). "Keep masking everything" fails X;
"stop latching to fix the masking" fails the pod Y positive control (teardown must still restore `present`). The
read failure is scope-PRESERVING and atomic, so it can never be mistaken for a teardown/NotFound — only a fix
that discriminates the two Fact variants passes both arms.

### 10c(ii) — the container-set latch is overwritten, undercounting a driver restart — **RED now**

- **file:test** — `bench/tests/l3c_collector_debt10.rs :: the_container_set_latch_is_unioned_across_a_one_at_a_time_reap`

A two-container pod (driver + node); the driver carries a real restart (`0.log` + `1.log` ⇒ restart_count 1).
A ONE-AT-A-TIME reap: `[driver, node]` → reap driver → `[node]` → reap node → `[]`. On the `[node]` poll,
`scan_pods` OVERWRITES `container_latches` from `{driver, node}` to `{node}`, so when the set empties and is
restored from the latch the driver is FORGOTTEN and its restart is undercounted to 0. The fix UNIONs the latch.

**RED-now proof.** Executed against HEAD: the final full-teardown sample's `restart_count = Some(0)`; the oracle
asserts `Some(1)`. The positive control (restart_count is `Some(1)` while both containers are live) PASSES,
proving the restart is real and counted, so the drop to 0 is specifically the driver being forgotten.

**Cheat analysis.** The driver's kubelet log dir SURVIVES the reap (as on a real node), so the restart is still
countable IFF the driver is remembered — the observable pins "driver not forgotten", which both "union" and
"never shrink" achieve (both are valid per the review's "UNION … never replace"). Without a real driver restart
the count would be 0 either way; the positive control rules that out. `wait_for(+2)` between reaps guarantees the
collector observes the `[node]`-only set (the overwrite point) before the set empties.

---

## Verification run (against HEAD, macOS dev box)

- `just check` — clean (fmt + clippy `--all-targets -D warnings`).
- `cargo test --test l3c_gate_debt10` — the one test FAILS at the loose-bracket arm (positive controls pass);
  `published=true`, gate prints a 2000-period SLACK-AMBIGUOUS note. RED for the right reason.
- `cargo test --test l3c_collector_debt10` — `rooted-search` FAILS (`lookup-failed` from the ambiguous decoy),
  `read-failure` FAILS (`present`, masked), `union` FAILS (`Some(0)`, undercounted), negative-cache guard PASSES.
  Stable across repeated runs.
- `l3c_gate_r2_fixes` (4) + `l3c_collector_finder` (3) still PASS (unedited); full suite compiles
  (`cargo test --all --no-run`).

Harness / environment / artifacts: `l3c-verify` and `l3c-hostfacts` are the REAL binaries via
`CARGO_BIN_EXE_*`; fixtures under `CARGO_TARGET_TMPDIR`; the gate artifact is the committed
`bench/tests/fixtures/l3c_cell_backoff_throttled.json`. No drift-budget number is involved (these are the D16
instrument's fail-closed/robustness behaviours, not a latency layer), so no baseline diff applies to this slice.
