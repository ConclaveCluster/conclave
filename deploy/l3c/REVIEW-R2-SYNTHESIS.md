# L3.C-3 R2 — review board, round 2 (the IMPLEMENTATION). Five seats.

**Verdict: the science is sound; the campaign is not yet runnable.** `just ci` exit 0, 296 tests, baselines
byte-untouched. The core authentication is **genuinely fail-closed** (security threw ~20 forgeries at the real
gate; every verdict-flip failed closed) and **DEBT-7's coefficient comes out uncorrupted at ≈1.63×** (drift wrote
the ratio on both arms; D3's window-bracket is a FULL fix, not half). All six R1 P0s are GENUINELY_FIXED.

**But three seats independently found paid-cell blockers the smoke is blind to.** DO NOT COMMIT until the P0s and
the load-bearing P1s are fixed and re-reviewed.

---

## P0 / BLOCKERS

### P0-1 — the Burstable pod-slice finder cannot find a `cpu: max` cell. It refuses DEBT-7's coefficient cell. *(cloud + wiring, independently, both reproduced against the real binary)*
`hostfacts.rs:780` matches the exact leaf `kubepods-pod<uid_>.slice` — the **Guaranteed** name. Under the systemd
driver (EKS AL2023) a **Burstable** pod's leaf is `kubepods-burstable-pod<uid_>.slice` — **the driver renames the
leaf, not just the parent.** Every `cpu: max` cell is Burstable by construction ⇒ `LookupFailed` ⇒ REFUSE.
**117 of 315 executions**, including `runc-cpumax-cadence-spin` (the cell that IS DEBT-7's coefficient) and 13 of
15 unthrottled controls. Invisible to the smoke: all four smoke cells are cpu=0.5 (Guaranteed), and **every
fixture builds only the Guaranteed tree — the producer is validated against a tree that mirrors its own bug.**
The R1 drift seat already filed this exact fix (a glob) and it was not applied.
**Fix:** match `kubepods-*pod<uid_>.slice` (suffix/glob), unique-or-REFUSE; or read `linux.cgroupsPath` from the
OCI spec. + a Burstable fixture + a `cpu: max` smoke cell.

### P0-2 — teardown race: the right bracket can be a post-exit sample whose facts are `LookupFailed` ⇒ a good cell is refused. *(cloud)*
`floor` stamps `.sweep-end` then exits; containerd reaps the app task dir O(10–500 ms) later; the collector's
first sample `≥ end` can land after the reap ⇒ `restart_count` and `container_cgroup` are `LookupFailed` (both
hard refusals). The implementer built an `IdentityLatch` for exactly this — and applied it to identity **only**,
not to the other two teardown-sensitive facts.
**Fix:** latch `containers` and the last `Present(container_cgroup)` per pod_uid, exactly like identity; emit the
latched value on a teardown poll. (`restart_count` is read from the kubelet log dir, which survives exit — so a
genuine restart is still counted.)

### FIND-2-1 — `l3c-verify --help` exits 1 ⇒ the smoke AND the matrix runner abort at pre-flight. *(process)*
The pre-flight probes `l3c-verify --help`; the arg parser reads `(flag,value)` pairs, `--help` has no value ⇒
`Err` ⇒ exit 1 ⇒ `set -e` kills the smoke before any geometry ⇒ no `preflight-ok.json` ⇒ the matrix refuses to
start. **The campaign cannot run at all, on a healthy binary.** A rule-2 violation, in the round that headlined
rule 2 — the `[E:local-10]` transcript executed every *rendered* invocation and never touched this one, because
it lives in the cluster half.
**Fix:** a real `--help`/`-h` ⇒ usage + exit 0, before the pair loop. + a test.

### FIND-2-2 — `conclave-node --mark-window` is phantom-wired, AND the gate's refusal message tells the operator to use it. *(process + wiring ruling (a): DELETE)*
No production caller passes it (the runner gives `--mark-window` only to `floor`, correctly — a node-stamped
window folds in the node's pre-measurement busy-spin throttling, inflating the naive-cell trap's evidence). Its
only exercise is a test of its own CLI. **And the gate's bracketless-cell refusal text instructs the operator to
run `conclave-node --mark-window` — i.e. to corrupt the measurement.**
**Fix:** delete `--mark-window`/`--run`/`stamp_window` from `conclave-node`, delete its test case, delete the
parenthetical from `l3c-verify`'s refusal message.

---

## P1 / WARNINGS

### FIND-R2-1 — D3's bracket SLACK is un-gated ⇒ a false "★ D13 REFUTATION CANDIDATE ★" from non-measurement throttling. *(security, reproduced)*
Throttling in the gaps `[before,begin]` / `[end,after]` leaks into the "windowed" delta; `check_throttling`
fires the refutation NOTE on `delta.nr_throttled > 0`, asserting "throttled DURING ITS MEASUREMENT WINDOW" while
the same line discloses the slack the throttle actually sits in. Reduced from ~95 boot periods to ≤1/side at
10 Hz — **but not eliminated, and it grows without bound if the collector itself throttles** (P1-3). Only the
`open` DISCLOSURE is corrupted (the `yes`/`no` gated arms are safe), so it is a WARNING — but a fabricated
refutation is the single most valuable result the campaign can produce, faked.
**Fix:** compute slack in CFS periods; when `nr_throttled <= slack_periods`, downgrade to **`SLACK-AMBIGUOUS`**
(do not assert "during the window"); optionally REFUSE when slack exceeds a small multiple of the poll interval.

### FIND-R2-2 — `Fact<T>` silently ignores unknown keys ⇒ the load-bearing "unknown key ⇒ REFUSE" claim is materially FALSE. *(security, reproduced)*
`#[serde(deny_unknown_fields)]` is a **no-op on a tagged enum** (serde limitation). Every nested *struct* rejects
unknown keys; every `Fact<T>` evidence field silently drops a third sibling key. `restart_count =
{"state":"present","value":0,"junk":1}` ⇒ **PUBLISHED.** No verdict-flip today (state/value still read by name),
but it is **the R1 `Option`→`Ok(None)` P0 reproduced one level down by the fix for it**, and the unit test proves
the claim exactly where it holds (top-level struct) and not where it fails. A false rationale is worse than no
check (rule 1).
**Fix:** correct the three claim sites; add a test that injects a junk key *inside* a `Fact` wrapper and pins the
real behaviour; if wrapper-level rejection is required, use a `deserialize_with` validator.

### P1-3 — the collector's uncached path is a full cgroup-tree walk at 20 Hz ≈ 2.4× its 100m quota. *(cloud, with arithmetic)*
Steady state is fine (~6–10 mc vs 100). But `read_pod_cgroup` caches only on success; on failure it re-walks
`/sys/fs/cgroup` to depth 6 (~200–500 dirs, a stat/entry) every tick ⇒ ~200–250 mc demand ⇒ **the instrument
throttles, misses samples, and widens D3's slack for every pod on the node.** P0-1 puts every `cpu: max` cell on
that path permanently. The comment claims "NOT a filesystem walk" — false on the failure path (rule 1).
**Fix:** negatively cache the lookup failure (re-search ≤1 Hz); root the search at `.../kubepods.slice`; emit the
measured inter-sample gap and have the gate DISCLOSE it (an executable check on the ratified ≥10 Hz).

### P1-4 — `runtime_version` is read once at startup and is a hard refusal; nothing sequences it after the gVisor installer. *(cloud)*
The collector and the installer are applied together, then both waited on. If the collector starts before the
installer's `cp runsc` lands, `runtime_version` is a **permanent `LookupFailed`** ⇒ every cell on that node
refused. A race that usually goes the right way, on a paid non-reproducible cluster, across three nodes.
**Fix:** sequence the applies (installer rollout → then collector); add `require_host_binary
/host/usr/local/bin/runsc` to `probe.sh` (FF1 — die loudly, don't latch silence); retry the read on
`LookupFailed`.

### P1-5 — the smoke's "all four geometries" coverage claim is FALSE, and no oracle binds `SMOKE_CELLS`. *(cloud + wiring)*
`SMOKE_CELLS` is a hand-written string of two geometries × two runtimes, all cpu=0.5/Guaranteed. It never
exercises the single-pod session control template, `tcp-pod2pod` (the inverted-role geometry, *"never run at
all"*), Burstable/`cpu: max`, or the in-process probes. **RC7 inside the file written to close RC7** — a coverage
claim that reads as coverage. The three P0/P1s above hide in exactly the tuples it omits.
**Fix:** derive `SMOKE_CELLS` from a coverage rule (one cell per `(geometry, pod-template, QoS, runtime)` tuple in
`matrix.json`); add a test binding the smoke list to that rule.

### P1-6 / FIND-2-7 — the claim-13 boot probe reads the pod LIFETIME and calls it "the sentry's BOOT tax" — the R1 P0, re-committed in the smoke built to validate the fix for it. *(cloud + process)*
`sleep 30` burns ~0 CPU, but the pod slice burns boot **+ 30 s of steady-state sentry/gofer background CPU**, and
a lifetime counter cannot say *when*. If the throttling is steady-state sentry overhead it is **inside every
gVisor cell's measurement window, and D3 does NOT remove it** — a bigger finding than claim 13 as posed, which
the experiment as written would report as "claim 13 CONFIRMED."
**Fix:** read the 20 Hz series the collector already emits: report the boot delta (~t+2 s) and the t+30 s value
separately; disclose both. Free.

### FIND-2-3 — the `-peer` instrument facts are fetched, declared "FAIL CLOSED" for rule 4, and read by nothing. *(process — phantom evidence, in the round that wrote D6)*
**Fix:** `l3c-verify --instrument-facts <peer.jsonl>` ⇒ REFUSE if the pacer's *windowed* `nr_throttled > 0`
(physics for a pacer given headroom; forbids no legitimate experiment).

### FIND-2-4 — the DRIVER pod gets 1.5× headroom; the matrix's own rule demands 2× for any "will not throttle" claim. *(process)*
The instrument (whose non-throttling rule 4 depends on) is exempt from its own rule.
**Fix:** `DRIVER_CPU=2000m` (schedulable: 1000+2000 ≤ ~3695 mc allocatable) + assert it in the manifest oracle.

### FIND-2-8 — D9's demand model omits the gVisor sentry ⇒ the matrix's legality proof is blind to the term the campaign exists to measure. *(process)*
`demand_millicores` is derived from `(probe, geometry)` only; a gVisor pod slice can burn 1.5–2× wall (the sentry,
in parallel, inside the slice). So a gVisor `expect=no` control asserted at `demand ≤ 0.5×quota` on a 1000 mc
figure may really be at 1500–2000 mc. An executable oracle re-deriving the wrong number from the wrong model
reads as *more* rigorous than a sentence. (See M4.)

---

## P2 / NOTES (each counts toward the zero-tolerance exit)

- **(b) inode-compare**: omission accepted (basename is M9's rule, threat out of model), but `hostfacts-collector.yaml:24-26,118-121` *asserts the mechanism exists*. Fix the comments; the deferral must be a **DEBT-N** entry, not conversation (FIND-R2-4, rule "no forward obligation lives only in conversation").
- **(c) `usage_usec == 0` curve gate**: keep it (fail-closed, forbids no experiment) but **ratify into D4** — an executable gate no ratified parameter authorizes is the mirror image of RC7.
- **Drift L3C-R2-001**: `Cell` has no `idle` field ⇒ the artifact's measured `idle` is not bound to `--label-idle`. Add it; refuse mismatch on a cadence artifact.
- **Drift L3C-R2-002**: the `HOST-WITNESS` line says "sentry+gofer INCLUDED … NOT DEBT-7's coefficient" on the runc coefficient cell, where there is no sentry and it ≈ IS the coefficient. Branch the prose on `label.sandbox`.
- **Drift L3C-R2-003**: `ring`/`framed` spawn a busy-spin echo thread ⇒ real demand ≈ 2000, not 1000. Latent (current cells safe). Fix the oracle's derivation.
- **P2-7 (cloud)**: `read_container_cgroup` picks `containers.first()` (sorted by hex = arbitrary) ⇒ on a two-container session cell the host `container_cgroup` is a coin flip between driver and node, and `cross_check` prints a fabricated AGREES/DIVERGES. Select by name `conclave-node`; refuse if absent.
- **P2-8 (cloud)**: the smoke's "COMMIT the evidence" instruction moves HEAD ⇒ `run-matrix.sh`'s HEAD-equality check deadlocks; and `image_digest` is recorded and never read (only the mutable tag is compared). Bind the receipt to the image **digest** (compare against the running collector's `imageID`); drop/scope the HEAD check.
- **FIND-2-6 (process)**: claim 5 in the register is a `world-fact` whose cited transcript (`[E:m9-04]` arm A) has no `exe` measurement — the register carries an unbacked `world-fact` on its first use. Re-type as `inference`/`UNVERIFIED-until-smoke`, or take the free transcript.
- **P2-9/12, FIND-2-5, P2-1, FIND-R2-3/5/6, FIND-2-10/13**: doc/geometry-comment corrections; `kubectl wait` can't short-circuit on `Failed` (poll `.status.phase`); `pod_name`/`pod_namespace`/`cell.metric` emitted-and-ungated; `--subject-facts` fallback to the driver's cgroup; the FF3 transcripts are not linted. All bounded/disclosure-only; fix in the sweep.

---

## ★ PART 2 — THE POLICY AUDIT (the operator's actual question) ★

The process seat audited the rules themselves, adversarially. **The finding: the rules that HELD are the ones a
compiler or `cargo test` enforces (5, 6, 7-for-the-cell-list, FF1, FF2). Every rule that binds the OPERATOR
rather than the artifact is still an EXHORTATION** — and worse:

> **Rule 8 / FF3 is claimed *"Enforced in `just test`"* in THREE durable docs (`L3C-ROOT-CAUSE.md`,
> `L3C-3-DESIGN-R2.md`, `REVIEW-R1-SYNTHESIS.md`) — and NOTHING in `bench/tests/` reads `deploy/l3c/evidence/`.**
> The rule declared to "outrank the rest" is the only one with no teeth, and three documents assert it is
> enforced when it is not. *That is a rule-1 violation about rule 8, in the artifact that created rule 8.*

The structural cause of why four errors were committed *after* the rules forbidding them: **every one happened
while creating a rule-compliance artifact.** In "writing the mechanism" mode, the mechanism is the subject, not
the object — you do not apply a rule to the thing that *is* the rule.

**The smallest set of additional MECHANISMS (highest marginal catch-rate; ~170 lines, all `cargo test`):**
- **M1 — `evidence_transcripts.rs`**: every `[E:…]` citation in docs resolves to a heading in `evidence/`; every
  `[E-ABSENT]` has a companion `[E-CONTROL]`; every transcript block has a `$ ` command AND an `exit N` line; the
  `2>/dev/null` / `|| true` lint extends to `**/*.md` fences and `**/*.yaml`. **Makes rule 8/FF3 TRUE instead of
  falsely advertised.** (Catches the `[E:m9-04]` arm-A gap and FIND-2-6 at write time.)
- **M2 — `shell_invocations.rs`** *(highest catch-per-line)*: extract every `<known-binary> <flags…>` from
  `deploy/l3c/**/*.{sh,yaml}` and **execute each flag-shape against the real `CARGO_BIN_EXE_*`**. Makes rule 2
  mechanical. **Catches FIND-2-1 and the whole RC2 class.**
- **M3 — the GUARD REGISTRY**: the "must-survive tests" list already exists in prose (`L3C-3-DESIGN-R2.md:293`);
  commit it as `(test_name, hazard)` data + a test asserting each named test still exists. **Makes rule 1b
  (mechanism deletion) a mechanism** — deleting a guard needs deleting its row, a diff a reviewer sees.
- **M4 — demand is a MEASURED fact**: the smoke reads each `cpu: max` cadence cell's `usage_usec/wall`, records
  the measured demand into `preflight-ok.json`, and the runner refuses to start if any ratified
  `demand_millicores` is >20% below the measured demand of its class. **Closes FIND-2-8.** (~40 s cluster time.)

**Explicitly NOT built** (ceremony that manufactures the appearance of rigor): a "claim-register linter" (one
`sed` from compliance — keep the register an *honest exhortation, labelled one*); another Step-0.5 paragraph;
a seventh seat (six seats found ~63 defects across two rounds — the marginal defect is found by `cargo test`,
not another pair of eyes).

**The one process change:** when a slice's deliverable IS a policy mechanism, the Step-2 test writer must write
the test for the MECHANISM ITSELF before it is built — you cannot review a rule with the same mind writing it.

**And immediately: correct the THREE docs that falsely claim FF3 is "Enforced in `just test`"** — until M1 lands,
say "enforced by review" (the true statement), not "enforced in `just test`" (the false one). *A false claim
about a rule is the very thing the rule exists to prevent.*

---

## What HELD (trust calibration — the seats were asked)
- The `Fact<T>` + `deny_unknown_fields` + walk-every-key-at-every-depth test is *"the best mechanism in the
  repo"* (process). The producer→consumer seam is real; `derive_sandbox` is one function both halves call.
- D3's window-bracket is a **full** fix — E cancels on both arms; DEBT-7's coefficient (the runc/cpumax/spin
  cell's wall + in-pod-kernel numbers) bypasses the collector window entirely; margin ≈ 1.63×, K-invariant.
- The gate got strictly **stricter**; no drift budget weakened; no SHAM_FIX; determinism spine untouched.
- `seccompProfile: RuntimeDefault` on every pod (k8s does not apply it unless asked) — *"the single most
  important cloud-honesty line in the slice."* `TCP_NODELAY` on both ends of every socket, product included.
- The metric is derived from the physical path — a pod2pod curve cannot shadow a committed loopback baseline id.
- The anti-affinity holds in both directions on a real scheduler; the lifecycle is fail-closed; **no D11
  violation leaked into the product path** (`conclave-core` still pure-std, zero deps; privilege lives only in
  the instrument).
- Window-mark MTIME bracketing (M6/time-alibi) and the single `enumerate_executions` (RC7) both verified clean.
