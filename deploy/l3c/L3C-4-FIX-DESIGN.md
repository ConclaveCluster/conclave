# L3.C-4 FIX DESIGN — four defects the FF5 smoke caught on the first live EKS run (`f3f2e98`)

> The mandatory smoke (FF5) ran on a real one-node EKS c7g.xlarge + gVisor cluster against image `f3f2e98`
> and did its job: it caught FOUR real, matrix-blocking measurement defects (preflight=FAILED) before the paid
> 315-cell matrix — plus one genuine REFUTATION disclosed per rule 6. Evidence: `deploy/l3c/evidence/smoke-f3f2e98.md`
> + `deploy/l3c/smoke-results/` (per-cell `*.verify.txt`, `*.hostfacts.jsonl`, `preflight-ok.json`). Root-cause
> analysis (proven from collector data) in the session finding notes. Design below is the aeron-distributed-architect's,
> reconciled through the RC1-8 rules / D11 / measure-first / the determinism spine. **SPEC wins; the drift gate
> re-earns every claim; the operator ratifies the matrix.json revisions (rule 7).**

## The calibration-phase framing (name it, per architect)
The campaign is formally a **two-phase pre-registered design**: the smoke is the **CALIBRATION phase** (it measures
each venue's per-class ceilings + demands), whose outputs the operator RATIFIES into `matrix.json`, executable
oracles bind (rule 7), and the matrix then MEASURES against a fixed grid. B′ (backoff 500 anchor) and M4 (measured
demand) were already this pattern; buckets 2+3 generalize it. L4/L5 reuse it deliberately.

## LOAD-BEARING CLAIM REGISTER (rule 1 — an `inference` row with an empty ratio cell is a HARD REVIEW FAILURE)
| # | claim | type | evidence |
|---|---|---|---|
| 1 | gVisor cpu=0.5 tcp sustainable ceiling ≈ 3947 ops/s | `world-fact` | `[E:smoke-…]` `gvisor-cpu05-tcp-n1-r1.failed.log` RUN INVALID achieved=3947 |
| 2 | gVisor cpu=0.5 tcp-pod2pod ceiling ≈ 4642 ops/s | `world-fact` | `gvisor-cpu05-tcp-pod2pod-n1-r1.failed.log` achieved=4642 |
| 3 | gVisor cpu=0.5 session2pod-spin ceiling ≈ 558 ops/s | `world-fact` | `gvisor-cpu05-session2pod-spin-n1-r1.failed.log` achieved=558 |
| 4 | gVisor cadence pod-slice demand ≈ 1722 mc (runc 932) | `world-fact` | `preflight-ok.json` `.findings.measured_demand_gvisor-cpumax-cadence-spin` |
| 5 | claim13 REFUTED: gVisor 0 throttled periods at boot AND steady-state | `world-fact` | `preflight-ok.json` claim13_* (boot_tax 107301 µs, 0 throttle) |
| 6 | B′ 500 anchor SUSTAINS under gVisor cpu=0.5 backoff (curve-nonempty, TWICE — f3f2e98 + b821849) | `world-fact` | curve[500] valid on BOTH smokes. ★ REFRAMED (arch, ceiling-fix): the ratified param is the 500 ANCHOR; its justification is the twice-measured SUSTAIN, **not** the p99. The p99 is N=1-UNSTABLE (1.17 ms f3f2e98 → 3.08 ms b821849) — the "2 ms" was the 1/500 inter-send gap (a sustain heuristic), **never an SLA** (D2: budgets are target-emergent); gating the matrix on the p99 VALUE would gate on the hypothesis (rule 6 — a parked node's p99 under gVisor+quota IS what the matrix exists to measure). The instability is run-to-run N=1 tail variance between two DEEP-PARK draws (§ THE gVISOR DEEP-PARK CEILING below — NOT the retracted "bistable attractor mix"); the matrix's N=3×M=3 supersedes both N=1 draws. |
| 7 | **one bracket-eligible sample ⇒ the gate's per-sample PRE-bracket refusals all pass — PER ROLE** | **`inference`** | **The biconditional is PER-ROLE, not universal (security FIND-1-1 corrected this): the gate applies the FULL per-sample checks (`check_container_cgroup` + restart/sandbox/pod-cgroup) ONLY to the SUBJECT series (`--host-facts`); the INSTRUMENT/peer series (`--instrument-facts`) gets only `check_instrument_facts` (bracket = pod_cgroup Present). So there are TWO predicates: `is_bracket_eligible` ≡ the gate's SUBJECT pre-bracket acceptance (5 conditions), proven by the A2 subject-role lockstep test; `is_instrument_bracket_eligible` ≡ the gate's INSTRUMENT bracket acceptance (pod_cgroup Present), proven by the instrument-role lockstep test. BOTH evaluated over the REAL producer's bytes through the REAL gate (rule 3). Applying the full subject predicate to the peer file (the original bug) is STRICTER than the gate ⇒ the biconditional is false for the peer ⇒ a valid two-pod cell spuriously times out (fail-closed, never a false publish). The instrument is NOT subject to the container-cgroup race (its pod slice appears early), so its weaker predicate is correct, not a shortcut. Ratio per role: waiter-eligible(sample, role) ↔ gate-accepts(sample, role) is the SAME boolean fn for that role.** |
| 8 | **demand `measured_demand_mc` (first→last PRESENT sample) ≈ steady demand (boot immaterial)** | **`inference`** | **107301 µs boot CPU / ~20 s span ≈ +5 mc on 1722 ⇒ <0.3%; within M4's 20% band. Derivation written; not gated on.** |
| 9 | streaming gate verdict ≡ load-all-then-verdict, on the SAME bytes | **`inference`** | **brackets are order-independent extrema (`max_by_key`/`min_by_key`, `:565-575`); a single-pass fold tracking best-before/best-after + incremental binding folds ⟹ identical `(bracket, bindings)` ⟹ identical verdict. Proven by the ~100k-line synthetic-series behavioral-equivalence test.** |
| 10 | gvisor-cpu3-cadence-spin schedulability (3500m Guaranteed fits the node) | **`UNVERIFIED`** | **needs a live `kubectl describe node` allocatable read during re-smoke (rule 8). The ~3695 mc figure in `run-matrix.sh:88` has no transcript. The cell is DROPPED regardless (illegal under 2× demand); this only decides whether the covariate is recoverable on a bigger box.** |
| 11 | floor's `--await-observed` file IS the gate's `--host-facts` series (the same `${key}.jsonl`) | `world-fact` | `run-matrix.sh` L209 `subject_facts=${FACTS_DIR_IN_POD}/${key}.jsonl`; L234/240/244/248/254 bind every probe arm's `floor --await-observed %s` to `$subject_facts`; L668 `l3c-verify … --host-facts "${key}.jsonl"` — SAME file, appended all cell by the `l3c-hostfacts` DaemonSet (L881); it is the 297 MiB series bucket 4 streams |
| 12 | ~~floor's verify may MATERIALIZE the await file (it is "small, per-cell")~~ — **REFUTED** | **`inference`** | **FALSE, and attempted TWICE during implementation. `select_before(&[HostFacts])` intrinsically requires a materialized slice; by row 11 that slice is the 297 MiB series ⇒ the bucket-4 OOM under the cell's memory limit, in a re-read poll loop (rule 1b — a mechanism-deletion hazard, not gone). CONSTRAINT: floor's verify STREAMS via `fold_series` (≤1 owned sample); `select_before`/`select_after` are the SMALL-fixture TEST adapters ONLY; the gate + floor both use the STREAM adapter `fold_before_bracket`/`fold_after_bracket`; one shared tie-break predicate `before_bracket_wins`/`after_bracket_wins` (rule 3 — no mirror). GUARDED by `floor_streams_the_rendezvous_series_under_a_tight_address_space_cap`: a materialize floor SIGABRTs (signal 6) under a 128 MiB `RLIMIT_AS` cap on the 228 MiB fixture; the streaming floor exits clean — proven by row 11 (the file-identity transcript) + the Linux CI RLIMIT mutation-proof (materialize floor → SIGABRT under the cap; streaming → clean).** |

---

## BUCKET 0 — smoke.sh heredoc backtick (trivial, no ceremony — per operator's proportionality call)
`smoke.sh:132` unquoted heredoc evaluated two backticked words in YAML comments. Cosmetic (measurement valid,
verified). FIX: **escape/remove the two backticks; no new lib/test.** (Audited: sole instance; `run-matrix.sh:752`
is a single-variable body, safe.) Fold into this slice's first commit.

## BUCKET 1 — container-cgroup race → OBSERVED-RENDEZVOUS on the collector's own output (HARNESS + repo; rebuild)
ROOT: the gate's PRE-window bracket takes the last sample ≤ `begin_ns`; the container scope cgroup becomes
host-observable a few ms AFTER `.sweep-begin` (pod slice precedes container scope; 20 Hz collector lag). Coin flip
(proven: passing cell present −9 ms vs failing +15 ms). Rule 5: `lookup-failed ≠ absent ≠ 0`, gate fail-closes correctly.
DESIGN (Aeron `isDriverActive` heartbeat-await lineage, NOT LoadTestRig warm-up — warm-up is open-loop vs the
collector cadence, a rule-7 hazard):
- `floor` gains repeatable `--await-observed <facts-file>`. Before `stamp_window(Begin)`
  (`floor.rs::stamp_window`, called from `floor.rs::main`; cited BY NAME because a line cite silently
  re-points under any upstream insertion — FIND-5-2): poll the file for ≥1 **bracket-eligible** sample; bounded ~60 s timeout; **fail-closed** with a named
  refusal; print `observed-rendezvous satisfied after N ms` (RC8 positive control — a silent no-op wait is the
  probe's silence).
- **Bracket-eligibility = ONE shared fn `is_bracket_eligible(&HostFacts) -> bool` in `bench/src/hostfacts.rs`** =
  EXACTLY the gate's per-sample pre-bracket requirements. TRUE iff ALL FIVE (pinned by the Step-2 tests against the
  REAL gate): (1) `pod_cgroup` Present; (2) `sandbox_evidence` Present, non-empty, AND derives to a known identity
  (Runc|Runsc, not Unknown); (3) `restart_count == Present(0)` (non-zero OR non-Present ⇒ ineligible — a restarted
  attempt's CPU is in the counters); (4) `container_cgroup` Present, OR (AbsentByConstruction AND derived sandbox ==
  Runsc); (5) **the producer's `sandbox` claim string == the evidence-derived identity string.** Producer + gate +
  waiter share the TYPE AND the PREDICATE ⇒ cannot drift (claim 7). Unit test proves eligibility ≡ gate pre-bracket
  acceptance. **★ Condition 5 is LOAD-BEARING, not over-coupling:** the gate emits `REFUSE sandbox` on a
  claim-vs-evidence disagreement (a per-sample pre-bracket refusal), so the biconditional (claim 7) is only TOTAL if
  eligibility requires it too; the honest collector derives claim and evidence from ONE fn so it never rejects a real
  sample — it only keeps the `iff` total against a tampered/synthetic sample. Dropping it turns the gate-agreement
  test RED. (Deliberately NOT in the predicate: `runtime_version` — gated only on the `after` bracket, read once at
  collector start, never flips mid-race; `sandbox_platform` — disclosed, never gated.)
- **Symmetric END await**: after `stamp_window(End)`, await one eligible sample with `sampled_at ≥ end_ns` before
  exit. The gate needs a POST bracket too (`bracket()`); the smoke only hit PRE, but POST survives today by teardown
  timing, not construction. Verify from the jsonl whether post-end samples show the container present.
- Geometry wiring (WHO marks unchanged — the sweeper, one marker): single-pod → `--await-observed /facts/<key>.jsonl`;
  two-pod → that + `/facts/<key>-peer.jsonl` (the peer instrument bracket, `check_instrument_facts :624-646`, is the
  same race class); session1pod driver awaits `<key>.jsonl` (becomes eligible only when the collector resolves the
  `conclave-node` container — the `containers:["driver"]` flavor).
- Pod templates mount `/facts` **readOnly**. NO collector change. The D6 per-execution `rm` already covers the awaited
  object (no new artifact ⇒ no stale-beacon lifecycle bug). Gate UNCHANGED, sole authority: a wrong rendezvous can only
  waste a cell (refused in ~60 s), never publish falsely.
- ★ THE gVisor READ-DIRECTION ASSUMPTION (load-bearing; corrected per cloud FIND) ★: the fix has the sandboxed
  SUBJECT read bytes the host collector APPENDS after the subject started — **host-append → sandbox-read**, a NEW
  direction. (Do NOT justify it by the window-marks mechanism: that is the OPPOSITE direction — subject WRITES, host
  READS by mtime.) It works because runsc serves bind/volume mounts with `--file-access-mounts=shared` (revalidate-on-
  access, so host appends are visible), which is the DEFAULT and the `gvisor-installer.yaml` runsc registration writes
  no options block, so it inherits it; `floor` re-opens the file each poll, so revalidation surfaces the growing file.
  Because runsc is **version-pinned** (`release-20260706`), that default is FIXED for us — no future flip under us, so
  NO option-pin is needed (it would be redundant with the version pin). This assumption is not asserted-and-trusted: it
  is **empirically GATED by the re-smoke** — a gVisor cell's `observed-rendezvous satisfied` line is a REQUIRED gated
  verdict (a gofer-read failure ⇒ 60 s timeout ⇒ failed publish ⇒ the matrix refuses to start), so it cannot reach the
  paid 315-cell matrix unverified (RC8 / rule 3: the real thing runs before we pay). ★ RE-SMOKE OBLIGATION: the
  rendezvous gated verdict MUST cover a gVisor cell specifically. ★
REJECTED: gate-walks-bracket-forward (weakens rule 5), fixed sleep (open-loop, copies collector cadence), initContainer
(chicken-egg: the container cgroup can't exist before the app container), collector-written beacon (new artifact
lifecycle + 2nd predicate location).
ASSERTIONS: offline — `--await-observed` fixture test (fail-closed on ineligible-only; proceeds on eligible, BOTH runc
and gVisor AbsentByConstruction shapes); eligibility↔gate consistency unit test; `shell_invocations.rs` auto-covers the
new flag. Smoke — gated verdict: every cell's floor log carries the rendezvous-satisfied line + zero pre-bracket
window/container-cgroup refusals.

## BUCKET 2 — gVisor cpu=0.5 ceilings → per-(geometry×runtime×quota) RATIFIED anchors (CONFIG; no rebuild)
The committed grid starts at 5000; gVisor+0.5-quota ceilings are geometry-specific (claims 1-3). Empty curves ⇒ no data.
DESIGN (fixed grid stays; values become smoke-calibrated — B′ generalized; Aeron never auto-discovers rate mid-run):
- Per-cell `rates` (the B′ `cell_rates` mechanism) derived by a WRITTEN rule: geometric ladder capped at ~C/2 of the
  class's measured ceiling C (NOT 0.8-0.9×C — N=1 ceilings vary, a boundary anchor flakes); ≥1 rate shared with the
  sibling arm; **exactly ONE above-ceiling anchor** (its achieved throughput IS the measured ceiling = the D4 throughput
  half + the D17 shed record — the correct D17 contribution; graceful-shedding BEHAVIOR is §6's oracle at load-bearing
  rungs, NOT this campaign with fake curves).
- PROPOSED values (operator ratifies): gvisor-cpu05-tcp + tcp-pod2pod → `500,1000,2000,5000`; gvisor-cpu05-session2pod-spin
  → `100,250,5000`. (500 = 0.9×C for the SPIN cell ⇒ too high; B′'s validated 500 is BACKOFF-only, don't borrow across the
  idle axis.) cpu:max cells UNTOUCHED (500000 D10-ruler overlap preserved).
- OPTIONAL (operator): add `500` to the runc-cpu05 siblings for same-rate gVisor-vs-runc comparison (hypothesis b). Cost:
  DEBT-4 ⇒ ~100 s/point ×3×3. Recommend just `500`.
ASSERTIONS: (a) generalize `backoff_curve_nonempty_at_low_anchor` (`smoke.sh:455-468`) to EVERY quota'd smoke cell
(mechanism, rule 6; how-much stays disclosed). (b) NEW receipt field + preflight tooth (M4 mirror): smoke records each
class's measured ceiling; `require_preflight` refuses if any quota'd cell's LOWEST anchor > ½ its class's measured ceiling
(integer-exact). This is the oracle binding the ratified rates to reality (rule 7).
REJECTED: in-cell pre-probe (rule 7 + destroys N×M comparability + burns quota'd CPU), global grid lowering (hours across
315 execs), empty cells (deletes the gVisor-under-quota tail D16 exists for).

## BUCKET 3 — gVisor demand under-declared → runtime-aware D9 derivation (CONFIG + oracle; no rebuild)
`l3c_matrix_manifest.rs:380-390` derives demand from `(probe, geometry)` only — runtime-blind (FIND-2-8), measured 1722
vs 1000. Sentry tax is real pod-slice physics (M9 enforcement point), not a fudge.
DESIGN: derivation becomes `(runtime, probe, geometry)`: gVisor = runc-derived + MEASURED sentry tax (722 mc for cadence).
Ratify the 5 gVisor cadence cells at **1750 mc** (headroom: M4 tolerates up to 2187 next smoke; exactly-1722 leaves zero
margin). Footnote (claim 8): `measured_demand_mc` spans pod-lifetime incl. boot ≈ +5 mc, immaterial.
- CONSEQUENCE 1: `gvisor-cpu3-cadence-spin` becomes ILLEGAL (`1750×2=3500 > 3000` under `no ⇒ demand ≤ 0.5×quota`). The
  oracle working — DO NOT soften. RESOLUTION (ranked): **DROP the cell** (M20 precedent); `gvisor-cpumax-cadence-spin`
  remains gVisor's unthrottled control. The dropped covariate ("does quota ATTACHMENT alone cost under gVisor when not
  binding?") is a DISCLOSED gap, unanswerable at 2× on a 4-vCPU node (needs quota ≥3.5 CPU). Schedulability = claim 10
  UNVERIFIED. Rejected: weaken 2× (forbidden, rule 1b); bigger instance (venue fork, defer).
- CONSEQUENCE 2: gVisor cpumax cadence request → 1750m (single-pod, schedulable). Two-pod gVisor cpumax stay 1000
  (unmeasured ⇒ M4 skips; direction-safe — under-declared demand only endangers `no`-with-quota cells, the only one was
  cpu3). Record all cpu:max measured demands as receipt FINDINGS (data exists), but DO NOT extend M4's gating scope this
  slice (gating half the matrix off N=1 forces mass re-ratification for no safety gain). Flag for NEXT ratification: a
  two-pod gVisor class measuring >~1695 mc ⇒ subject+DRIVER_CPU 2000m exceeds allocatable ⇒ re-run the co-scheduling check.

## BUCKET 4 — l3c-verify OOM (exit 137) → STREAM the series, O(1) memory (HARNESS; rebuild)
ROOT: `load_series` (`l3c-verify.rs:1538-1559`) `read_to_string` + `Vec<HostFacts>`; a 63 MB / 14.8k-line series (long
gVisor+quota backoff sweep at 20 Hz) blows the collector's Guaranteed **128Mi** limit. The limit is rule 4 working — KEEP it.
DESIGN: single-pass streaming fold over `BufReader::lines()` AFTER `load_window` (window known). Per line: parse fail-closed
(same line-numbered messages — tests read gate output); fold `bind_series_to_the_run` (`:447-513`) checks incrementally
(schema, cell, pod-uid distinct-set — bounded); maintain best-before (max `sampled_at ≤ begin`) + best-after (min `≥ end`)
as ORDER-INDEPENDENT extrema (match the current `bracket()` `max_by_key`/`min_by_key`; track extrema, never first-crossing).
Retain ≤2 `HostFacts` + current line; same for the instrument series. WATCH: (a) refusal ordering may shift — check tests
pinning output; (b) MUST still read the whole file to end (pod-uid-mixing + cell-binding refusals need all lines) — the win
is not RETAINING, not not-READING (claim 9).
ASSERTIONS: offline — ~100k-line synthetic series through the real gate = identical verdict as a small series (behavioral
equivalence); Linux RLIMIT-capped child. REAL tooth (venue, rule 3): a re-smoke step generates a long synthetic series
INSIDE the collector (duplicate a real sample, advancing timestamps) and runs `l3c-verify` under the pod's own 128Mi,
asserting the NAMED refusal and specifically NOT exit 137 — SIZE-INDEPENDENT, so bucket 2's shorter sweeps can't mask a
regression (decouples #2↔#4).
REJECTED: memory bump (band-aid, wrong direction under rule 4), external jsonl pre-trim (2nd producer edits evidence, rule 3).

---

## SCOPE / SEQUENCE / COUPLINGS
- SCOPE: #1 = `floor.rs` + `hostfacts.rs` (shared eligibility) + pod templates (readOnly /facts) + `run-matrix.sh` (flag
  wiring) → REBUILD. #4 = `l3c-verify.rs` → REBUILD. #2 = `matrix.json` + `smoke.sh` + `run-matrix.sh` (ceiling tooth) +
  oracle tests → no rebuild. #3 = `matrix.json` + `l3c_matrix_manifest.rs` + `smoke.sh` → no rebuild. #0 = `smoke.sh`.
  ⇒ ONE image rebuild covers #1+#4; ONE re-smoke (FF5, digest-bound) validates all four.
- COUPLINGS: #2 masks #4 (shorter files) — broken by #4's size-independent venue assertion. #2+#3 both extend the receipt
  schema — land together (one migration). #1 orthogonal (wait is outside the window). No fix touches the frozen ruler or any
  committed baseline.
- SEQUENCE (architect): (1) #4 streaming gate, offline-green (pure Rust). (2) #1 rendezvous, offline-green vs fixture series
  (collector `--host-root` fixture ⇒ locally testable for $0, rule 3b; only the ceiling VALUES are cloud-only and their
  transcripts exist). (3) #2+#3 one matrix.json revision the operator RATIFIES + oracle updates + receipt extensions.
  (4) rebuild image, re-smoke with the 4 new verdicts, then the matrix.
- The FF5 GOOD news is preserved as-is (disclosed, not gated): claim13 refutation, claim14 honesty, B′ validation, 38 passes.

## ★ RATIFIED #2/#3 VALUES (aeron-distributed-architect, final, operator-directed 2026-07-15) ★
Implement VERBATIM; the ceiling-preflight oracle + M4 + the drift gate re-earn everything at re-smoke.
FLAG RESOLVED: CADENCE cells never sweep (`--duration`, no `--rates`) — untouched except demand. RING cells DO
sweep (in-process) but have NO smoke transcript (not in SMOKE_CELLS) — so a `1000` insurance anchor is added
(rule 8: don't trust the unbacked "ring sustains" inference).

### matrix.json — every cell that changes (anything not listed is UNCHANGED):
| cell | rates (exact) | demand_mc | note |
|---|---|---|---|
| gvisor-cpu05-tcp | `500,1000,2000,5000` | 1000 | ladder ≤ C/2 of C≈3947 (500/1000/2000); 5000 = the one above-ceiling record anchor |
| gvisor-cpu05-tcp-pod2pod | `500,1000,2000,5000` | 1000 | same values as tcp for cross-geometry comparability (all ≤ C/2 of C≈4642) |
| gvisor-cpu05-session2pod-spin | `100,250,5000` | 1000 | C≈558: 250 ≤ C/2≈279; 100 = variance floor (S0.4 5.35× spread); 500 REJECTED (0.9×C, N=1; B′'s 500 is BACKOFF-only) |
| gvisor-cpu05-ring | `1000,5000,10000,50000,100000` | 1000 | global grid + the 1000 insurance anchor (no transcript, rule 8) |
| runc-cpu05-ring | `1000,5000,10000,50000,100000` | 1000 | symmetric 1000 comparand |
| runc-cpu05-tcp | `500,1000,2000,5000,10000,50000,100000` | 1000 | ADD-only low anchors — else ZERO shared valid rates with gVisor's {500,1000,2000} (the quota'd cross-runtime tail comparison, hypothesis b, would not exist) |
| runc-cpu05-tcp-pod2pod | `500,1000,2000,5000,10000,50000,100000` | 1000 | same pairing argument |
| runc-cpu05-session2pod-spin | `250,5000,10000,50000,100000` | 1000 | ONE shared valid rate (250) with the gVisor spin sibling; 100 on runc REJECTED (500 s/run for redundancy) |
| gvisor-cpumax-cadence-spin | (no rates) | **1750** | measured 1722 + M4 headroom (tolerates re-measure ≤2187); Burstable request → 1750m, single-pod schedulable |
| gvisor-cpu05-cadence-spin | (no rates) | **1750** | class property (M4 key = runtime\|probe\|geometry, idle-blind); legality yes ⇒ 1750 ≥ 1.5×500 ✓ |
| gvisor-cpu05-cadence-backoff | (no rates) | **1750** | see backoff note |
| gvisor-cpu1-cadence-backoff | (no rates) | **1750** | see backoff note |
| gvisor-cpu3-cadence-spin | — | — | **DROP the cell** (Q3) |
runc cadence cells ALL stay 1000 (measured 932; M4 1000 ≥ 0.8×932 ✓; runc-cpu3 legality 1000 ≤ ½×3000 ✓). KEEP
runc-cpu3-cadence-spin (satisfies the oracle's cpu==3 headroom-tier assertion — no oracle change there).

### ★ BACKOFF-DEMAND NOTE (record) ★: a backoff cell's TRUE demand is D13's open question, NOT 1750 — but
`demand_millicores` is read ONLY by (a) M4's class comparison (key omits idle ⇒ compared vs the spin-measured
1722; 1000 would REFUSE the matrix: 1000 < 0.8×1722) and (b) the oracle's derived-demand equality. It feeds NO
legality rule (`backoff ⇒ open`, no demand clause) and NO cpu_request (Guaranteed). So 1750 is the class's
conservative upper bound, INERT to the cells' own hypothesis. The honest long-term fix — an idle-aware M4 key —
is a RUNNER change OUTSIDE this slice: record as a candidate refinement (DEBT), do not do it now.

### CEILING-PREFLIGHT ORACLE (the M4 mirror, rule 7): the SMOKE records each quota'd class's measured ceiling C
into the receipt; `require_preflight` REFUSES unless `2 × min(rates) ≤ C` (integer-exact) for every quota'd cell
whose (runtime,probe,geometry,quota,IDLE) class has a measured ceiling. Classes without one are SKIPPED (like M4).
Post-fix the session-BACKOFF classes DO carry an idle-keyed ceiling ([E:smoke-06]): the gVisor cpu05 B′ cell is
DEEP-PARK C=1072 (gated `2×250=500 ≤ 1072` ✓), the runc backoff twins are SHALLOW C≈38–52k. Checks: tcp 1000≤3947
✓, p2p 1000≤4642 ✓, session-spin 200≤558 ✓. Do NOT gate on the above-ceiling anchor's existence (that's design;
optional static tooth in l3c_matrix_manifest: assert each gvisor-cpu05 sweep cell's max(rates) ≥ 5000).

### ORACLE CHANGE (rule 7): `l3c_matrix_manifest.rs` demand derivation becomes RUNTIME-AWARE —
`("gvisor","cadence",_) ⇒ 1750`, all other classes unchanged; the gvisor-cpu3 drop recorded in the docstring
(M20-style) + the disclosed gap ("does quota ATTACHMENT alone cost under gVisor when not binding?" — unanswerable
at 2× on a 4-vCPU node; needs quota ≥3500m). The smoke's generalized low-anchor verdict covers every quota'd
SMOKE cell incl. the re-anchored tcp cells + session-spin at 100.

### CLAIM-REGISTER ROWS (rule 1 — append to the register at the top):
| # | claim | type | evidence |
|---|---|---|---|
| 11 | gVisor cpu05 ceilings tcp 3947 / p2p 4642 / session-spin 558 | world-fact | the three `*.failed.log` RUN INVALID achieved figures, smoke f3f2e98 |
| 12 | gVisor cadence pod-slice demand 1722 mc | world-fact | `measured-demands.jsonl`, smoke f3f2e98 |
| 13 | anchors ≤ C/2 survive cross-box ceiling variance | inference | anchor/C ≤ 0.5; refused only if a box C′ < 2×anchor (>2× ceiling collapse); UNVERIFIED vs multi-box until the N=3 matrix; the ceiling-preflight tooth re-checks every smoke |
| 14 | cpu05 ring sustains the global grid | inference | rate-independent pacer demand, ≤10 µs/op pessimistic ⇒ ceiling ≥50k; NO transcript ⇒ the 1000 insurance anchor bounds the downside |
| 15 | 1750 on backoff cells is inert to their D13 hypothesis | inference | feeds M4 (idle-blind key) + oracle equality only; no legality clause, no cpu_request (backoff-demand note) |
| 16 | gvisor-cpu3 unschedulable at 2× margin | **UNVERIFIED** | needs a `kubectl describe node` allocatable transcript at re-smoke (rule 8) |

## ★ BEGIN-RENDEZVOUS BRACKET RACE — the re-smoke (cc5b158) caught it; architect-ratified fix ★
The bucket-1 rendezvous had a CROSS-CLOCK-DOMAIN bug: `await_rendezvous_begin` returned when ANY sample was
`is_bracket_eligible`, then floor stamped `.sweep-begin`; but the eligible sample's `sampled_at` (collector
`CLOCK_REALTIME`) can be a few µs–ms AFTER the mark's FILESYSTEM MTIME (kernel coarse clock, lagging real time
up to one jiffy). So the gate's pre-window bracket (last sample ≤ begin_mtime) was the PREVIOUS ineligible
sample. PROVEN: runc-cpumax-cadence-spin — first eligible at begin+36µs (le_begin=false), bracket = begin−52ms
[/runc]-unknown ⇒ REFUSE sandbox/restart/container. 4 of 6 re-smoke cells hit it (runc cpu:max cadence/tcp/
tcp-pod2pod — they PUBLISHED pre-rendezvous). ★ CLAIM-7-ADJACENT CORRECTION (rule 1): the original register
inference "one eligible sample at-or-before begin ⇒ pre-bracket passes" had its ratio written against the WRONG
clock pair (it assumed mtime ≈ now: `sampled_at < now ⇒ sampled_at < begin_mtime`). That unwritten step is the
bug. Eligibility-MONOTONICITY (row 15-adjacent) is likewise NO LONGER load-bearing — deleted.

RATIFIED FIX (verify-and-re-stamp — the loop's exit condition IS the gate's precondition, on the gate's actual
reads, so no clock-domain assumption survives): keep `await_rendezvous_begin` (phase-1 existence await), stamp
Begin, then NEW `verify_rendezvous_begin` (phase 2, no-op unless rendezvous+`--mark-window`, mirroring the end
await's NOTE-3): loop {read begin_ns via `window_mark_unix_ns` (the GATE'S exact helper); for each await file
select the LAST sample ≤ begin_ns (the gate's bracket selection) and require it exists && `is_bracket_eligible`
(instrument files: `is_instrument_bracket_eligible`); all-ok ⇒ print the satisfied line + return; else sleep +
RE-STAMP Begin + continue} until the shared `--await-observed-timeout` deadline ⇒ named fail-closed Err. The
RE-STAMP is essential (a fixed mtime lets an eligible sample at mtime+36µs stay ahead forever); samples +
re-touched mtimes both advance in real time ⇒ converges in ~1–2 collector intervals, deadline bounds pathology.
Window semantics CONSERVATIVE (each re-touch precedes run_probe; begin mtime = the LAST pre-sweep touch). Floor
can never proceed early (the predicate is the gate's own); it only waits longer or fails closed.
- Q2 mid-wait: HANDLED — the verified sample IS the bracket. A restart ⇒ restart_count Present(≥1), still
  bracket-ELIGIBLE (eligibility = lookups SUCCEEDED, not values) ⇒ floor proceeds ⇒ gate refuses on `restart`
  (a GENUINE refusal). A crash ⇒ LookupFailed ⇒ predicate false ⇒ deadline ⇒ fail-closed. Both correct.
- Q3 END await: no change to its `sampled_at >= end_ns` comparison (correct by construction — it reads the
  mtime), BUT close its one asymmetry with the gate: it accepts ANY eligible sample ≥ end; the gate's
  after-bracket is the FIRST ≥ end (`min_by_key`). Use the same select-then-check (select FIRST ≥ end, check
  THAT sample). One shape both sides.
- SHARED SELECTION (chosen): extract the bracket SELECTION into `hostfacts.rs` — an O(1) order-independent fold
  (max-≤-begin / min-≥-end extrema, matching the gate's `max_by_key`/`min_by_key`) — used by BOTH floor's verify
  AND `l3c-verify`'s streaming bracket (bucket 4's `fold_bracket_candidate`). The eligibility predicate is already
  shared; after this bug the SELECTION is provably load-bearing on both sides. Gate change = pure refactor pinned
  by its output tests. (Fallback: floor keeps a private fold + a randomized cross-impl equivalence test.)
- ★ MEMORY MODEL (rule 1b — the materialize hazard, register row 12, attempted TWICE during impl): the shared fold is
  the STREAM adapter (`fold_series` → `fold_before_bracket`/`fold_after_bracket`, ≤1 owned sample, O(1) over the 297 MiB
  series). floor's verify MUST use it — NEVER materialize the await file into a `&[HostFacts]` slice (that file IS the
  gate's series, register row 11 ⇒ the bucket-4 OOM). `select_before`/`select_after` are the small-fixture TEST adapters
  over the SAME predicate. Guarded by the RLIMIT streaming test (materialize ⇒ SIGABRT under the cap).
- TRANSCRIPT (RC8): `RENDEZVOUS_SATISFIED_PREFIX` prints ONLY after verification succeeds, carrying the final
  begin_ns, the bracket sample's sampled_at, the slack (begin_ns − sampled_at) per file, and the RE-STAMP count
  — so the smoke's existing gated grep automatically means the full guarantee, and `restamps=N>0` is the race
  being caught + absorbed, visible in every log.
- FF3b FREE REPRODUCTION (docker, $0, before the paid rebuild — rule 3b): the REAL fixed `floor` binary in a container
  exhibits verify-and-re-stamp. `[E:docker-venue-build]` `[E:docker-venue-cellA]` `[E:docker-venue-cellB]` `[E:docker-venue-cellC]` (`deploy/l3c/evidence/docker-venue-restamp.md`):
  cell A (forward-skew straddle) re-stamps + PROCEEDS (`restamps=19`, exit 0, RUN VALID, both marks); cell B (ineligible-only)
  PHASE-1 fail-closed (exit 1, NO begin mark); cell C (eligible-then-ineligible bracket) PHASE-2 fail-closed after 56
  re-stamps (exit 1, begin mark PRESENT — mark-state reconciled to reality, rule 6). The differential (A proceeds / B,C
  refuse, SAME binary + SAME container) + cell A's positive control (satisfied line fires) = RC8-clean intake. CAVEAT (in
  the doc): docker proves the re-stamp MECHANISM (skew-magnitude-agnostic — a controlled 1 s forward skew drives the
  IDENTICAL code path as the live sub-ms coarse-clock lag); it CANNOT reproduce the kernel-clock lag itself; ONLY the
  re-smoke proves the live skew FIRES in real runc/gVisor cells (`restamps>0` in a real floor log) and the 4-of-6
  pre-rendezvous refusals are gone.
TEST CONTRACT (regression pins): (1) CORE PIN (fails on OLD code): mark → m1; facts = ineligible@m1−10ms +
eligible@m1+1ms; ONE verification pass returns NOT-satisfied. (2) CONVERGENCE+POSTCONDITION: run the loop vs a
live-append file, append eligible@now, assert it completes AND the shared before-selection over the final file at
the final mark mtime returns an eligible sample (that postcondition IS the gate's precondition). (3) LIVE-APPEND
sharpened, through real floor: append eligible@now+5s (extreme skew, deterministic block) ⇒ NOT satisfied; append
eligible@now ⇒ satisfied. (4) END-side alignment (first-≥-end ineligible + later eligible ⇒ end verify blocks).
SCOPE: floor.rs + hostfacts.rs (the shared fold) + l3c-verify.rs (pure refactor to the shared fold) — HARNESS ⇒
image REBUILD ⇒ RE-SMOKE. No runner/template/matrix change, no new flags/artifacts/timeout.

## ★ THE gVISOR DEEP-PARK CEILING (runtime-DRIVEN) + the ceiling-model fix — the matrix's ceiling-preflight caught it at $0 ★
The re-smoke (`b821849`) matrix launch was REFUSED by the ceiling-preflight (rule-7) BEFORE any cluster spend:
`gvisor-cpu05-session2pod-backoff`'s lowest anchor 500 exceeded ½ the (idle-blind) class ceiling 250. Investigating
surfaced a first-class D13/D16 finding, not a mere anchor typo — but the finding's FIRST framing (a "bistable" node,
a "45× swing across two smokes") was itself an unauthenticated **misattribution**, caught by the process-reviewer as
FIND-2-1 and corrected here against the raw `.floor.log` records (**[E:smoke-06]**).

**THE AUTHENTICATED FINDING — a RUNTIME-DRIVEN deep-park ceiling** ([E:smoke-06], the b821849 raw floor.logs, all on
the old 500-lowest grid):
- `gvisor-cpu05-session2pod-backoff` (B′): sustained ONLY the 500 anchor; 5000/10000/50000/100000 all
  `Unsustainable`, achieved **1072, 1071, 1071, 1070 ops/s ⇒ C_deep-park = max = 1072 ≈ 1/park_max** (park_max = 1 ms,
  `conclave-core/src/idle.rs`). DEEP-PARK in BOTH committed smokes (`f3f2e98` [E:smoke-05] `@5000 absent`; `b821849`
  likewise) — **STABLE 2/2, not a swing.**
- `runc-cpu05-session2pod-backoff` — SAME quota (0.5), SAME geometry (two-pod), SAME idle (backoff), ONLY the runtime
  differs — sustained THREE points (to 10000), C ≈ **38,741**; `runc-cpu1-session1pod-backoff` sustained FOUR (to
  50000), C ≈ **52,644**. SHALLOW.
- ⇒ **the ~1072 deep-park pin is gVisor-DRIVEN** — a 36× cross-runtime split on the matched pair — **NOT
  runtime-independent.** Write the ratio: 1/park_max = 1/1 ms = 1000/s ≈ the measured 1072. LEADING HYPOTHESIS
  (unproven; the matrix characterizes it at N=3×M=3): the gVisor sentry's park-wake path costs ~park_max, so the
  Backoff loop re-parks after every op and each op eats ~1 ms of wall. **D16/D13 significance:** under gVisor the
  Backoff idle strategy pays the FULL park period per op on the wire path — a real "get out the way" violation for
  that combination, and a live input to any future **D13/D14** sandboxed-runtime default-idle decision (D14's
  safe-defaults objective), which the matrix's N=3×M=3 now quantifies properly.

**RETRACTED (FIND-2-1, rule 8 — a retraction in a durable doc is a TRIPPED WIRE, recorded here):** the earlier "the
SAME cell is BISTABLE, a 45× swing across two smokes" was a MISATTRIBUTION — the 4-point shallow curve was credited
to the gVisor B′ cell but belongs to `runc-cpu1-session1pod-backoff`, a DIFFERENT cell. **Origin (named for the audit
trail):** it entered via the architect's bistability ruling, which cited a conversation-summary attribution of that
4-point curve to the gVisor cell and was written here WITHOUT re-reading that cell's artifact — rule 8 by the
consulting agent, the second such this campaign. No same-cell attractor flip has ever been
observed (runc only shallow, gVisor only deep, across all committed draws). **BISTABILITY is therefore a DISCLOSED
OPEN HYPOTHESIS (rule 6), never an asserted finding and never gated** — the matrix may yet show a same-cell flip; it
is a result to WATCH FOR. (The row-6 p99 @500 shift 1.17→3.08 ms across the two smokes is run-to-run N=1 tail
variance between two DEEP-PARK draws, not an attractor mix.)

**THE FOUR-PART FIX (arch-ratified; all repo scripts — NO image rebuild, digest stands; re-smoke ~$0.50):**
1. **Ceiling-preflight key gains the IDLE axis** (`runtime|probe|geometry|cpu` → `…|idle`). The misfire was spin
   physics applied to a parked cell: the class ceiling 250 came from the CPU-bound SPIN cell, and the idle-blind
   key let it gate the BACKOFF cell (which parks and sustains higher). Spin & backoff now get SEPARATE ceilings.
2. **Ceiling-record semantics → ACHIEVED-AT-INVALID (as originally ratified; the impl had drifted to
   HIGHEST-SUSTAINED-ANCHOR).** `C = max(achieved over the cell's RUN INVALID records)`, else the highest sustained
   point's ACHIEVED throughput (`max_throughput_ops_per_sec` — the last valid point's achieved rate, NOT its
   offered rate; a disclosed lower bound). The sustained-anchor form is grid-quantized and cannot
   express the ½ rule (it reported 250 where the spin's true achieved-at-invalid ceiling was ~558).
3. **B′ escape hatch (as DESIGNED, not surrender):** `gvisor-cpu05-session2pod-backoff` grid re-ratified to
   `250,500,5000,10000,50000,100000`. KEEP 500 (sustained on both smokes — cross-smoke continuity); ADD 250
   (2×250=500 ≤ 1072 — real headroom vs the deep-park ceiling, since a 500-alone lowest — `2×500=1000` vs the
   MEASURED C=1072 — is only a 7% margin, i.e. no margin); RETAIN the high anchors (they re-measure the ceiling per
   run — doubly valuable given the OPEN bistability hypothesis). Option "≤125" was REJECTED (125 = ¼ of the
   twice-demonstrated sustain, derived from SPIN physics).
4. **runc backoff cells — CORRECTED SCOPING (process-reviewer FIND-1-1, architect-ratified; supersedes the
   initial "runc UNCHANGED").** The first ruling's "runc backoff UNCHANGED — their guards passed" was a BAD
   INFERENCE: the PRE-fix record condition `[idle!=backoff]` STRUCTURALLY EXCLUDED backoff cells from ceiling
   recording, so those guards passed by **never being EVALUATED** — "the guard passed" is not a premise until
   "the guard evaluated" is established. Fix 1 (removing that exclusion) NOW gates the runc SWEEP backoff cells.
   Their AUTHENTICATED ceilings, however, are NOT the gVisor deep-park ~1072: the raw b821849 logs ([E:smoke-06])
   show `runc-cpu05-session2pod-backoff` shallow at C ≈ 38,741 and `runc-cpu1-session1pod-backoff` at C ≈ 52,644,
   so `2×500 = 1000` clears their gate by 38–52× — a HUGE margin, NOT the 7% the first framing assumed (the ~1072
   is gVisor-DRIVEN, not shared physics — see the retraction above). The two PREFLIGHT-GATED runc backoff cells are
   re-anchored to a 250-lowest nonetheless — `runc-cpu05-session2pod-backoff` and `runc-cpu1-session1pod-backoff` →
   `250,500,5000,10000,50000,100000` — under ONE uniform, truthful rule: **every preflight-gated backoff cell carries
   a 250-lowest — cross-runtime COMPARABILITY where a twin exists, OPEN-HYPOTHESIS INSURANCE everywhere.**
   **Leg 1 (comparability):** the cpu05 pair now shares both low anchors (250, 500) with its gVisor twin — two shared
   points on the headline 36× runtime split. **Leg 2 (insurance — load-bearing):** demoting bistability to a DISCLOSED
   OPEN HYPOTHESIS means a runc deep-park draw is NOT ruled out (~3 shallow draws is not proof of impossibility); IF a
   future matrix draw lands a runc backoff cell in deep park it records C≈1072 and a 500-lowest is back at the 7%
   margin — the exact false-refusal Option 1 was built to prevent. Leg 2 is the SOLE justification for
   `runc-cpu1-session1pod-backoff`, whose comparability leg is **VACUOUS** (single-pod session is runc-only per M9 — no
   gVisor twin; its quota-matched pair `runc-cpu1-session2pod-backoff` kept 500), so without leg 2 that cell's 250
   would be an unjustified anchor an honest doc would have to revert. NOT "identical deep-park physics" — that
   rationale is RETRACTED. The two UNGATED `cpu1-session2pod-backoff` cells (runc + gvisor) **KEEP 500 — a DECISION, not residual
   inconsistency:** they are NOT in `SMOKE_CELLS`, so their class carries no measured ceiling and the preflight's
   skip-if-unmeasured never touches them; 500 sits far below every ceiling MEASURED so far (gVisor 1072, runc 38k+),
   so their curve cannot go empty — the 250 hedge buys them nothing (they remain a matched cross-runtime pair).

**ASYMMETRY (recorded, do not "fix"):** the idle axis is added to the CEILING key but NOT the M4 DEMAND map —
demand is inert for a backoff cell (a parked node's request is its floor regardless of idle mix), so the
idle-blind demand key stays ratified. Rule 7 oracle (`l3c_matrix_manifest.rs`) binds the new grid + the idle-keyed
ceiling. Also folded in: the **5d cpu3 allocatable read**. (The smoke DOES emit its 1-node transcript —
`[E:smoke-node-allocatable]` in `evidence/smoke-b821849.md`; the "silent non-emit" was a findings-vs-transcript
false alarm, the read lands in the evidence doc, not the findings JSON.) A DECISIVE 3-node read is now added on
the MATRIX cluster (fail-loud `set +e` window, RC8 positive control that `allocatable.cpu` is present on a Ready
node) to resolve claim-register row 6 (cpu=3.5 gVisor schedulability) on a better sample.

The guard did its job twice: it refused before a dollar was spent, AND the investigation it forced surfaced the
runtime-driven gVisor deep-park ceiling the matrix would otherwise have measured blind — and, on re-authentication
against the raw logs (FIND-2-1), caught a misattributed "bistability" narrative before it was committed as a finding.

## RE-SMOKE (FF5) EXIT CHECKLIST — the accumulated gate before the paid matrix (in ONE place; nothing in conversation)
The re-smoke REUSES image `c0da700` (`b821849@sha256:c0da700…`): the ceiling-fix touched only host scripts, a test,
and docs — NOT the baked binaries / `probe.sh` — so NO rebuild (P2-8: the digest binds, the tag is frozen build
provenance, HEAD moves freely). ALL of these are required before `run-matrix.sh --run`:
1. **Rendezvous (GATED, rule 3):** every gVisor cell emits `observed-rendezvous satisfied` with the verify-and-
   re-stamp fix live (`restamps ≥ 0`); no pre-rendezvous publish (§ BEGIN-RENDEZVOUS BRACKET RACE).
2. **Idle-keyed ceilings populated (fix 1):** the receipt carries BOTH a `…|spin` AND a `…|backoff` ceiling for the
   session two-pod class — proving the idle axis separates the arms (not the old idle-blind collapse onto 250).
3. **250 anchors sustain (the re-anchor works):** curve NON-EMPTY at 250 for ALL THREE 250-anchored backoff cells
   (`gvisor-cpu05-session2pod-backoff`, `runc-cpu05-session2pod-backoff`, `runc-cpu1-session1pod-backoff`) — a
   250-lowest that itself goes empty would defeat the fix.
4. **gVisor deep-park ceiling — DISCLOSED read, NEVER gated (rule 6):** the gVisor backoff cell's fresh ceiling
   records against ~1072. A materially different draw (e.g. a shallow gVisor curve) is NOT a fault — it is the OPEN
   bistability/attractor hypothesis PRODUCING DATA (§ THE gVISOR DEEP-PARK CEILING). Disclose it, never refuse.
5. **3-node allocatable read (claim-register rows 10/16):** the matrix cluster's fail-loud `set +e` window + RC8
   positive control resolves cpu=3.5 gVisor schedulability on a better sample (disclosed, never gated).
Consult the architect only on a TRIPPED WIRE or a disclosed anomaly OUTSIDE reads 4/5.

## ★ THE B′ MATRIX TIMEOUT — two stacked defects (FACT B proven, OPEN A pre-registered) + the wall-time tooth ★
The first D16 matrix run (`d786928` tree, digest `c0da700`) completed **33/34 cells at N=3×M=3 (297 executions),
cluster torn down clean**. ONE cell — `gvisor-cpu05-session2pod-backoff`, the headline gVisor deep-park B′ — FAILED
all 9 runs (`phase=Timeout`, floor pod hit the 1500 s `wait_pod_phase … Succeeded` cap, run-matrix.sh:571). The
`.failed.log`s carry rendezvous (restamps=0) then ZERO RUN lines. Root cause = TWO STACKED DEFECTS; fixing one alone
cannot make the cell pass (architect advisory, arch-smoke):

**FACT B (PROVEN by arithmetic — the MASKED defect): a ceiling-pinned cell's full matrix sweep cannot fit the
1500 s cap, BY CONSTRUCTION.** The smoke exports `SAMPLES=200000` (smoke.sh:59-60, "proves the pipeline, not the
tail"); the matrix runs `SAMPLES=3000000` (run-matrix.sh:75). DEBT-4's per-rate budget `n = min(SAMPLES,
max(50k, offered×30))` ASSUMES `achieved ≈ offered` — but a deep-park cell pins at `achieved ≈ C ≈ 1109` REGARDLESS
of offered, so wall-per-point = `n / C`. For the B′ grid:
- SMOKE (n capped at 200k): 250→200s, 500→100s, 5000→140s, 10000/50000/100000→~187s each = **≈1001 s ≈ 16.7 min —
  matches the observed 16.3-min window, authenticating the model.**
- MATRIX (n up to 3M): 250→200s, 500→100s, 5000→140s, 10000→280s, **50000→n=1.5M→1400s**, **100000→n=3M→2799s** =
  **≈4919 s ≈ 82 min ≫ 1500 s.** The 50000-point ALONE nearly consumes the cap. **A perfectly healthy cell fails
  9/9, and FF5 structurally could not have caught it** (it validated a 200k-sample wall-profile the matrix does not
  run). This is a real scope-limit of the calibration phase — the wall-time tooth below mechanizes it away.

**OPEN A — RETRACTED (a PHANTOM; there is no second defect; FACT B is the COMPLETE explanation).** An initial reading
noted FACT B predicts three RUN lines (250/500/5000) before the cap, yet the `.failed.log`s carry ZERO — and both the
lead and the consultant hypothesised a second defect (the subject crawling <33/s at the 250 anchor; the third
rule-8-adjacent inference error this campaign). **Wrong.** The mechanism, authenticated from source: floor's RUN lines
are **DEFERRED NOTES** — `run_probe` builds a ready-to-print machine line per rate
(`harness.rs::run_probe` → `harness.rs::valid_line` / `::invalid_line`) and floor prints the WHOLE BATCH
only AFTER the sweep returns (`floor.rs::main`'s `for line in &lines { println!(…) }`; stdout is a LineWriter, so
this is NOT a SIGKILL buffer-loss). A floor killed mid-sweep prints ZERO RUN lines no matter how many points
completed. With achieved ≈1109, points 250/500/5000/10000 completed SILENTLY by t≈705 s and the pod died ~795 s into
the @50000 point — EXACTLY FACT B's arithmetic. **The subject was HEALTHY throughout.** Consequence: the re-run needs
NO attended "discriminator" (there is nothing to discriminate) — a glance at the hostfacts on the first execution is
near-free confirmation, optional not load-bearing. The real thing this exposed is **floor's ZERO mid-sweep
observability** — the deferred printing that MANUFACTURED both phantom theories — addressed by the streaming slice in
item 5.

**THE FIX SET (measurement-integrity-correct; all host-side — NO image rebuild, digest c0da700 stands):**
1. **Trim the B′ grid to `250,500,5000`.** NOT a concession — it applies the ALREADY-RATIFIED bucket-2 rule ("exactly
   ONE above-ceiling anchor; rates ≫ C all achieve ≈C ⇒ redundant, expensive records") to the one cell that was
   grandfathered with FOUR above-ceiling anchors. Its spin sibling already has this shape (`100,250,5000`). Post-trim
   sweep ≈440 s ≪ 1500 s. Ratify + oracle rows. The runc backoff twins STAY (shallow C≈38.7k/52.6k, full sweeps fit
   ~480 s, published 9/9).
2. **★ SPLIT-VARIANCE WALL-TIME PREFLIGHT TOOTH (the mechanization — kills this defect class).** For every cell whose
   class has a receipt ceiling `C`, require
   **`Σ_{r ≤ C/2} n(r)/r  +  2 × Σ_{r > C/2} n(r)/C  ≤  pod_cap − 100`** (integer arithmetic; DEBT-4 `n(r)` + the
   receipt's measured `C`). **THE MODEL (write the ratio):** the ½-cap margin exists to absorb CEILING VARIANCE (a
   slower box stretches ceiling-bound points ∝ 1/C), but a SUSTAINED anchor's wall is `n/R`, set by the open-loop
   PACING CLOCK and box-INDEPENDENT — **structural to D3** (the CO-corrected probe emits at the scheduled rate `R`
   regardless of box speed, as long as the box keeps up — which a sustained anchor does), and CORROBORATED by impl's
   cross-check: projected `gvisor-cpu05-session2pod-spin` 963 s vs the smoke's observed `HOST-WINDOW` ~965.6 s
   (**~0.2%** — that precision is only possible because most of the wall is deterministic pacing; a corroborating
   cross-check of impl's read, NOT a gated `[E:…]` world-fact). A flat margin on the
   DETERMINISTIC part manufactures a FALSE POSITIVE (@750 it refused session2pod-spin's 700 s of pure clock, a cell
   that PUBLISHED 9/9 at ~963 s). The split gives the 2× (assume-`C`-halves) margin ONLY to ceiling-bound rates
   (`r > C/2` — where the box can hurt you) and NONE to the rate-bound anchors (`r ≤ C/2`, which stay rate-bound even
   if `C` halves — the SAME variance envelope the ceiling-anchor rule already uses to ratify sustained anchors ≤ C/2,
   so the two teeth now share ONE model, not two constants). The `−100 s` covers non-sweep overhead (rendezvous wait
   ≤60 s, 512-op warmups, artifact write, end-rendezvous — disclosed, not tuned). **Verdicts:** session2pod-spin
   700+528 = **1228 ≤ 1400 ⇒ ADMIT** (healthy, on principle not a bent constant); B′ pre-trim 300+8924 = **9224 ⇒
   REFUSE**; B′ trimmed 300+270 = **570 ⇒ ADMIT**; runc twins ≈592 ⇒ ADMIT (published 9/9, consistent). Lives in
   `require_preflight` (reads the live receipt); the offline oracle mirrors it. **REJECTED (A) trimming
   session2pod-spin** (discarding a unique VALID low point to satisfy a margin the mechanism MISAPPLIED — the
   guard's error is not the cell's, the ≤125-vs-spin-ceiling shape rejected before). **REJECTED (B) a flat 80%
   threshold** (no variance model — admits the healthy cell by COINCIDENCE of where 963 falls, and would false-
   NEGATIVE a hypothetical 1200 s pure-ceiling grid that DOUBLES to 2400 s when `C` halves). **COVERAGE (disclosed):**
   the tooth guards ONLY classes with a smoke-MEASURED ceiling (`skip-if-unmeasured`, the M4 pattern the ceiling
   tooth already uses) — so a hypothetical deep-park timeout in a NON-`SMOKE_CELLS` class (e.g.
   `gvisor-cpu1-session2pod-backoff`, which keeps the 100000 anchor) is NOT caught OFFLINE; it is backstopped only by
   the live 1500 s pod cap (fail-fast). Empirically benign — that cell published 9/9 in run 1 (cpu=1 does not
   deep-park) — and consistent with the ceiling tooth's identical coverage + DEBT-19's disclosed-guard-gap spirit.
3. **VERIFY log capacity** — the trimmed total ops vs `LOG_CAPACITY=64 MiB` (`session_log_capacity_for_sweep`); the
   runc twins' 9/9 pass is evidence 64 MiB suffices, but compute it; if the PRE-trim sweep exceeded it that is a third
   latent defect the trim also removes — one line either way.
   **COMPUTED (impl-rendezvous, `session_log_capacity_for_sweep` = `Σ_rates (WARMUP=512 + samples_for_rate(r,3M))×24 B + 64 KiB slack`):**
   - **Trimmed B′ `250,500,5000`** = (50512+50512+150512)×24 + 65536 = **6,102,400 B ≈ 5.82 MiB ≪ 64 MiB (11× headroom)** —
     fits clean, NO overflow at any anchor. This is the co-equal evidence with the runc twins' 9/9.
   - **PRE-trim B′ `250,500,5000,10000,50000,100000`** = 5,053,072 rt ×24 + 65536 = **121,339,264 B ≈ 115.7 MiB > 64 MiB** —
     the predicted THIRD latent defect. The two-pod B′ node log is the FLAT `--log-capacity 64 MiB` (`run-matrix.sh:271`),
     NOT the single-pod path's workload-exact `session_log_capacity_for_sweep`, so the 100000 anchor (3 M appends = 72 MB
     alone) would `LogFull` mid-point. It was MASKED because FACT-B's timeout killed the pod at the 50000 anchor — cumulative
     through 50000 is only 2,052,560 rt = **46.98 MiB < 64 MiB**, so the pod died BEFORE reaching the overflowing 100000
     point. The trim removes BOTH the timeout and the latent `LogFull`; the trimmed sweep never approaches 64 MiB.
4. **REJECTED: raising the pod cap to ~90 min** — ~12 node-hours across 9 runs collecting queue-growth at 46–93× above
   the cell's ceiling (NOT tail evidence) for four redundant measurements of the same `C`.
5. **DEFERRED to a future floor slice (`DEBT-20` — demand-gated, full loop): the LOSSLESS bail + streaming
   observability.** The full-n unsustainable run is NOT pure waste — its achieved IS the long-window ceiling
   measurement. The real waste is (i) measuring the same `C` at 2–4 redundant offered rates (KILLED NOW by the
   one-anchor trim) and (ii) 22–45 min where ~3 min gives the same `C` within noise (a LATER fix). A heuristic bail
   (achieved < offered/2 after X%) could MISCLASSIFY a marginally-sustainable run that recovers — worse than wasted
   time. The PROVABLY LOSSLESS form: stop when `elapsed > 1.0204×(n/R) + 1/R` (the maximum legal completion time — past
   it, even infinite catch-up leaves total > max, so the verdict is ALREADY Unsustainable). It changes NOTHING on any
   sustainable run or any committed baseline's valid curve; `@100000` it bails at ~31 s vs 45 min. PAIRED with the
   observability fix the OPEN-A phantom exposed: **print each RUN line AS its rate completes** (streaming, not deferred
   to the batch loop in `floor.rs::main`), so a mid-sweep death never again erases the progress record and manufactures phantom stalls.
   Both touch the MEASURED binary (floor = the D10 recorder) ⇒ rebuild + re-smoke + a no-behavior-change-on-valid
   proof — all UNNECESSARY for this re-run, which the trim already unblocks.

**RE-RUN MECHANICS + INSTRUMENTATION (to authenticate/discriminate OPEN A):**
- Re-run ONLY this cell via a new `--only-cell` filter on `enumerate_executions`; fresh 3-node cluster (the
  `node_count==replicas` assert forces N=3×M=3), digest `c0da700` REUSED (host-side changes only). The 33 published
  cells' evidence is untouched.
- **No new smoke is required by FF5's letter**: the receipt is digest-valid, the trimmed grid is a strict SUBSET of
  smoke-validated behavior on this exact cell (250/500 sustained, 5000-goes-invalid — all three smokes), and the new
  tooth is OFFLINE (run it against the EXISTING receipt before the cluster goes up). If the board is uneasy, the
  $0.50 smoke is cheap insurance — operator's call.
- **Confirmation only (OPEN A retracted — nothing to discriminate):** the trim makes the healthy cell fit; the re-run
  should PASS 34/34. A near-free glance at the collector's 20 Hz hostfacts on the first execution confirms the healthy
  profile (usage tracking the ~1109/s deep-park serve; `throttled` present as expected for a quota'd cell). Optional,
  not load-bearing.
- **PRE-REGISTERED (FACT B ⇒ healthy cell ⇒ expect PASS):** post-trim the sweep is ≈435 s ≪ 1500 s ⇒ **34/34**
  expected, and the new wall-time tooth ADMITS the trimmed grid while it would have REFUSED the pre-trim one (so the
  tooth is exercised live, not only offline). A post-trim STALL would be a genuine SURPRISE against FACT B — it would
  fail FAST (≤1500 s), and ONLY then would attended `cpu.stat` evidence become load-bearing. Not expected.

## Traceability
D16 (containerized characterization) · D13 (idle: the ceilings/anchors are the parked-vs-spin evidence) · D17 (the
above-ceiling shed record) · D9 (runtime-aware demand) · D11 (unprivileged; readOnly hostPath) · D14 (self-sizing request
= measured demand) · rules 1 (claim register) / 3 (real producer→real consumer) / 4 (instrument memory limit) / 5 (eligibility
enum) / 6 (mechanism not hypothesis) / 7 (oracle binds ratified rates+demands) / 8 (claim 10 UNVERIFIED transcript).
