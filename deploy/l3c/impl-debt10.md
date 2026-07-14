# DEBT-10 Step-3 implementation report

Scope: `bench/src/**` only. No test file, fixture, or baseline touched. `just check` + `just test` GREEN
(321 tests, 0 failed). NOT committed.

Files changed:
- `bench/src/bin/l3c-verify.rs` — DEBT-10a (gate slack cap).
- `bench/src/hostfacts.rs` — DEBT-10b (rooted search + negative cache + corrected comment) and DEBT-10c
  (teardown latch: NotFound-only + union).

Data-flow / production wiring (the components are reached through the two REAL D16 binaries the oracles drive):
- `l3c-verify` `main` → `verify()` → `check_throttling()` → the new `SLACK_CAP_PERIODS` refusal → non-zero
  exit / `l3c-verify: REFUSE window-slack …` (observable: exit code + stderr line the oracle asserts).
- `l3c-hostfacts` `main` loop → `Collector::poll` → `Collector::sample` → `read_pod_cgroup` (rooted search +
  negative cache) / `read_container_cgroup` (NotFound-only latch); `Collector::poll` → `scan_pods`
  (unioned container-set latch). Observable: the emitted `HostFacts` bytes the oracles read back.

---

## DEBT-10a — THE SLACK CAP (`l3c-verify`)

`check_throttling`'s `ExpectThrottle::Open if throttled` arm now computes `slack_periods` and, **before**
FIND-R2-1's `nr_throttled <= slack_periods` downgrade, REFUSES the cell (`Refusal "window-slack"`) when the
total slack exceeds a cap. Above the cap the bracket sits so far outside the marked window that the whole
windowed delta is untrustworthy, so neither a `SLACK-AMBIGUOUS` note nor a refutation may be published off it
— a fabricated D13 *non*-refutation is exactly as corrosive as a fabricated refutation. The tight/small-slack
positive controls are unchanged (they fall through to the existing refutation / `SLACK-AMBIGUOUS` branches).

### The K I chose: `SLACK_CAP_PERIODS = 100` CFS periods, and why

**The oracles pin `20 < K < 2000`, expressed as a count of CFS periods (the unit `slack_periods` already
returns).** The bound is not free — it is fixed by two un-editable tests:
- `l3c_gate_r2_fixes.rs :: slack_only_throttling_is_not_announced_as_a_window_refutation` builds its bracket
  with `common/hostfacts.rs`'s default `SAMPLE_SLACK_NS = 1 s` on **each** side ⇒ exactly `2 s / 100 ms =`
  **20 CFS periods** of slack, and requires that 20-period bracket to still PUBLISH `SLACK-AMBIGUOUS`. So the
  cap must NOT refuse 20 ⇒ **K ≥ 20** (with `slack > K` I need K ≥ 20; I chose comfortably above it).
- `l3c_gate_debt10.rs`'s LOOSE arm is `2000` periods and must REFUSE ⇒ **K < 2000**; its SMALL arm is `2`
  periods and must PUBLISH ⇒ K ≥ 2 (subsumed).

**Rationale (one line, in the const doc):** at the ratified ≥10 Hz cadence a healthy bracket has ≤1–2 periods
of slack; even a collector degraded to ~1 Hz on each side (the P1-3 self-throttling hazard, which is the exact
thing that inflates `slack_periods`) produces only ~20 periods and still legitimately brackets — FIND-R2-1
discloses that as `SLACK-AMBIGUOUS` and publishes. `K = 100` periods = **10 s of total slack** sits an order
of magnitude above that legitimate degraded case, yet well below a bracket whose slack rivals the measurement
window itself (the shortest L3.C sweep is 20 s = 200 periods) — such a bracket is bracketing the POD, not the
window.

> **Note on the invocation prompt's "K=10 or K=8" suggestion — I did NOT use it.** K=8/10 is below 20 and
> would make `l3c_gate_r2_fixes.rs`'s 20-period arm REFUSE, breaking an un-editable must-survive test. The
> prompt is internally inconsistent (it also states the authoritative bound `20 < K < 2000`, which K=8/10
> violates). Per the hard rule "the oracle files + all existing tests are the contract," the oracle bound
> wins; K=100 satisfies every arm. Flagging it here rather than silently choosing, since the prompt's
> concrete numbers and its stated bound disagree.

The measured slack is still DISCLOSED unchanged (`disclose_window` prints `slack_before_ns`/`slack_after_ns`
even on the refused cell), and the refusal restates it in periods against the cap.

---

## DEBT-10b — ROOTED SEARCH + NEGATIVE CACHE (`hostfacts.rs`)

### (i) Rooted search — oracle-pinned
`read_pod_cgroup` now searches from `self.root.join(CGROUP_ROOT).join(KUBEPODS_SLICE)` (`.../kubepods.slice`)
instead of `CGROUP_ROOT`. Every QoS leaf (`kubepods-pod…`, `kubepods-burstable-pod…`,
`kubepods-besteffort-pod…`) lives beneath `kubepods.slice`, so all three are still found (the finder test's
Guaranteed depth-1 and Burstable/BestEffort depth-2 leaves all pass), while a same-named decoy under
`system.slice` is now unreachable ⇒ one match ⇒ `Present`. `read_container_cgroup`'s scope search is beneath
the resolved pod slice already, so it inherits the narrowing.

### (ii) Negative cache — the load-bearing perf fix (code-review-only, IMPLEMENTED)
New field `pod_slice_misses: BTreeMap<String, (Instant, String)>`. On a lookup MISS, `read_pod_cgroup` records
`(Instant::now(), detail)`; on a subsequent MISS tick within the TTL it returns the cached `LookupFailed`
**without walking the tree**; on a successful find it removes the entry (the `pod_slices` path cache takes over
the steady-state fast path).

- **TTL = `NEG_CACHE_TTL = Duration::from_secs(1)`.** Mechanism: `Instant`, exactly as the collector uses
  `SystemTime`/`Instant` for its own timing (production code — `Instant`/`SystemTime` are legitimate here,
  this is the instrument, not a determinism-bound apply path). At 20 Hz a steady-state failure tick walks the
  cgroup tree at most **once per second** (1 of ~50 ticks), not 20×/s — closing P1-3's ~200–250 mc self-throttle.
- **Bounded, never a permanent mask (liveness):** because the TTL elapses, a slice that later APPEARS (a pod
  enumerated before its cgroup is created) is re-searched and found within one second — pinned green by
  `a_missing_pod_slice_is_stable_lookup_failed_and_found_once_it_appears`.

Reviewer eye-check (a) and (b) from the Step-2 report are both satisfied: (a) `find_unique_pod_slice` is
invoked with the root joined to `.../kubepods.slice`; (b) a `LookupFailed` is timestamp-cached per pod_uid and
re-searched at most ~1 Hz. No perf assertion was faked.

### (iii) Corrected the false comment
The `Collector` struct doc bullet claimed a steady-state poll is "a handful of `read` calls rather than a
filesystem walk" — true only on the success path, false on the failure path (rule 1). The bullet now states
the negative cache makes it true "WHETHER the pod slice is present OR absent," names the TTL and the P1-3
walk it eliminates, and notes the rooting narrows even a live search off `system.slice`/`user.slice`.

---

## DEBT-10c — TEARDOWN LATCH: NotFound-ONLY + UNION (`hostfacts.rs`)

### (i) `container_cgroup_latches` — latch/emit ONLY on teardown
`read_container_cgroup` now matches all three `Fact` variants explicitly:
- `Present` → latch and return (unchanged).
- `AbsentByConstruction` (scope reaped ⇒ `find_unique_scope` = `Ok(None)`) → emit the latched `Present` if
  one exists, else the honest `AbsentByConstruction` (runsc keeps its fact — no latch).
- `LookupFailed` (EACCES/EIO — the scope is PRESENT but `cpu.stat` unreadable) → passes **straight through
  fail-closed**, never masked by a stale `Present`. The old code emitted the latch on ANY `!Present`, which
  masked this read failure and weakened the guard that the gate refuses a container cgroup it could not read.

### (ii) `container_latches` — UNION across polls, never REPLACE
`scan_pods` now unions the current live set into the latch (dedup + sort) instead of overwriting it, and
reports that high-water-mark union as the poll's container set. A one-at-a-time reap
`[driver, node] -> [node] -> []` therefore keeps remembering BOTH: the `[node]` poll no longer forgets the
driver, so when the set empties and is restored the driver's surviving kubelet log dir still counts its
restart. Reporting the union (not only the transient live subset) also makes `restart_count` faithful to its
documented contract — "the MAXIMUM attempt index over ALL of the pod's containers" — since the pod slice is
POD-scoped and every container's dead-attempt CPU is inside its counters.

**Design choice (union-and-report vs. union-latch-only):** both satisfy the oracle and the review's "UNION …
never replace." I report the union on every non-empty poll (not just restore it on the empty poll) because
(a) it is the documented `restart_count` semantics, and (b) it removes a teardown-timing dependence — the
`[node]`-only poll then also counts the driver, so the final asserted sample is restart=1 regardless of which
poll the collector was killed on. For single-container pods and pods with both containers live (every existing
test), union == live set, so no existing behaviour changes.

---

## Corners I was tempted to cut and did NOT

- **Take the prompt's K=8/10 verbatim.** It would have silently broken the un-editable `l3c_gate_r2_fixes.rs`
  20-period arm. I derived K from the actual fixture slack (exactly 20 periods) and the oracle bound, chose
  K=100, and flagged the prompt discrepancy instead of quietly picking a number.
- **Skip 10b(ii) because no test pins it.** The report flags it as the actual P1-3 perf fix; skipping the
  untested half is precisely the un-caught-bug class this slice exists to fix. Implemented with a real
  timestamped cache + bounded TTL and traced the "no walk on a steady-state failure tick" property by hand.
- **Fake the perf property with a call-count marker.** Production source may not sprout a test-only counter;
  the perf claim stays code-review-only (as the Step-2 report declares), not a fabricated assertion.
- **Mask the read failure to "keep the teardown test green."** The whole 10c(i) point is that a `LookupFailed`
  must NOT be masked; I discriminated the two `Fact` variants rather than widening the latch.
- **Root the search so tightly it drops Burstable/BestEffort.** I verified all three QoS leaves sit under
  `kubepods.slice` (finder test) before narrowing, so the rooting keeps P0-1's fix intact.
- **Loosen the drift check / touch a baseline.** Not applicable to this slice (D16 instrument robustness, no
  latency layer) and untouched regardless.

## Oracles I believe are wrong
None. All three Step-2 oracle files are internally consistent and pass for the right reasons. The only
inconsistency is inside the **invocation prompt** (its "K=10 or K=8" concrete suggestion contradicts its own
stated `20 < K < 2000` bound and the un-editable 20-period arm) — resolved in favour of the oracle bound, as
documented above.

## Verification
- `just check` — clean (fmt + clippy `--all-targets -D warnings`).
- `just test` — `JUST_TEST_EXIT=0`, 321 tests passed, 0 failed, 0 errors. Includes all four DEBT-10 oracle
  tests plus the must-survive `l3c_gate_r2_fixes` (3), `l3c_collector_finder` (4), `l3c_producer_consumer_seam`,
  `l3c_hostfacts_seam`, `l3c_verify_gate`, and the `hostfacts` unit tests.
- `git diff --stat`: only `bench/src/bin/l3c-verify.rs` and `bench/src/hostfacts.rs`.
