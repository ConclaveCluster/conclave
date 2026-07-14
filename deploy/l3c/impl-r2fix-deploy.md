# L3.C-3 R2-fix — Step-3 DEPLOY-layer implementation report

**Scope:** `deploy/l3c/**` + the two oracles I own in `bench/tests/` (`l3c_matrix_manifest.rs` retargeted,
`l3c_smoke_coverage.rs` new). **`bench/src/**` NOT touched** (the Rust implementer owns it in parallel).

**Gate status (this box, `just`):**
- `just check` — **exit 0** (fmt + `clippy --all-targets -D warnings`).
- `just test` — **exit 0** (cargo test --all: 83 test binaries ok, 0 failures).
- `just ci` — **exit 0** (drift gate: 5 peer floors `NoBaseline`, framed-ring/log-apply/session-tcp
  `WithinBudget` + `D12WithinEnvelope`; committed baselines byte-untouched — no measurement path touched).

The oracles this fix targets all PASS: `l3c_matrix_manifest` (2/2, retargeted), `guard_registry` (2/2),
`evidence_transcripts` (4/4), `shell_invocations` (2/2), `l3c_cli_help` (2/2), `l3c_probe_authentication`
(3/3), `l3c_collector_finder` (9/9 — Rust side), `l3c_smoke_coverage` (2/2, NEW). Not committed.

---

## Fix-by-fix

### P1-4 — sequence the applies + authenticate `runsc`
- `run-matrix.sh` main() and `smoke.sh` §2: installer `apply` → `rollout status ds/gvisor-installer` → THEN
  collector `apply` → `rollout status ds/l3c-hostfacts`. The collector reads `runsc --version` ONCE and the
  gate refuses a gVisor cell whose `runtime_version` is `LookupFailed`, so the installer MUST finish first.
- `lib/probe.sh`: new `require_host_binary`, called from `probe_authenticate_host`, dies LOUDLY naming
  `runsc` (FF1) if the host binary is missing/not-executable instead of latching silence. The runsc path is
  derived from the cgroup-root arg (`${cgroup_root%/sys/fs/cgroup}/usr/local/bin/runsc`), so it is
  `/host/usr/local/bin/runsc` in the collector and `/usr/local/bin/runsc` on a bare host.
- **EXECUTED:** `bash -n` all three; `l3c_probe_authentication` 3/3 (require_host_binary defined, doesn't
  break the require_tool tests).

### P1-5 — smoke coverage is derived, not hand-picked (+ the NEW oracle)
- `SMOKE_CELLS` is now ONE cell per distinct `(geometry, pod-template, QoS-class, runtime)` tuple in
  `matrix.json` — **14 tuples ⇒ 14 cells** (was 4, all cpu=0.5/Guaranteed). It now exercises Burstable
  (`cpu: max`, the P0-1 finder path), the single-pod session template, and `tcp-pod2pod` (the inverted role
  that had never run), and includes the three cells the board named by name.
- **NEW oracle `bench/tests/l3c_smoke_coverage.rs`:** computes the tuple set from `matrix.json` in Rust and
  asserts `SMOKE_CELLS` (parsed offline from `smoke.sh`, joining `\`-continued lines) covers EVERY tuple, that
  every smoke cell EXISTS in the matrix, and that the three named cells are present. Held against the DESIGN
  (matrix.json), not a mirror of itself.
- **EXECUTED:** oracle 2/2 PASS; cross-checked with jq that the matrix has exactly 14 distinct tuples and
  `SMOKE_CELLS` parses to 14 cells (one per tuple).
- **Cost note (disclosed):** 14 cells raises the smoke from ~30 min to ~50-60 min / ~$1. That is the price of
  real coverage; a hand-picked subset is the RC7 defect the oracle exists to forbid.

### P1-6 — claim-13 boot probe reads the 20 Hz SERIES (boot vs steady-state)
- `smoke.sh` §3: new `boot_series <cell> <counter>` reads the collector's 20 Hz series and brackets the
  counter's delta over `[t0 .. t0+BOOT_WINDOW_SECS]` (boot) and `[t0+BOOT_WINDOW_SECS .. end]` (steady) from
  the first PRESENT sample. The evidence block and findings report boot / steady / end SEPARATELY. If
  `steady > 0`, a `claim13_sentry_throttle_is_steady_state` finding is emitted plainly ("★ BIGGER THAN CLAIM
  13 ★ … inside every gVisor cell's window, D3 does NOT remove it"). DISCLOSED, never gated (rule 6).
- **EXECUTED offline:** built a synthetic 3-sample series and ran the exact `boot_series` jq — returns
  `{boot:23, steady:175, end:198}` as computed by hand.

### FIND-2-4 — `DRIVER_CPU=2000m`, ratified + asserted
- `matrix.json` gains top-level `"driver_cpu": "2000m"`; `run-matrix.sh` READS it
  (`DRIVER_CPU="${DRIVER_CPU:-$(jq -r '.driver_cpu' "$MATRIX")}"`), so plan and code cannot diverge (rule 7).
- `pod-driver.yaml` comment corrected (2000m = 2× the pacer, was "1500m = 1.5×").
- **Manifest oracle RETARGETED (I say so):** `l3c_matrix_manifest.rs` `Manifest` gains a `driver_cpu` field
  (required by `deny_unknown_fields`) and `the_ratified_matrix_satisfies_every_parameter_the_design_ratified`
  now asserts `driver_mc ≥ 2×1000` AND `driver_mc + max(two-pod subject request) ≤ 3695` (schedulable:
  2000+1000 = 3000 ≤ ~3695 on c7g.xlarge). This is the ratified-field change the task authorised.
- **EXECUTED:** oracle 2/2; `--render-manifests` shows the peer and session-1pod-max driver rendering
  `cpu: "2000m"`; `--list-cells` still 315.

### FIND-2-3 (runner half) — wire `--instrument-facts`
- `run-matrix.sh execute_one`: for two-pod cells the fetched `${key}-peer.jsonl` is now READ by the gate via
  a conditional `--instrument-facts` (was fetched, declared FAIL-CLOSED, read by nothing). Verified the Rust
  side landed `l3c-verify --instrument-facts` (`l3c-verify.rs:1598`, `check_instrument_facts` REFUSES a
  windowed-throttled pacer). The smoke's mislabel arm is now FAITHFUL — it passes the same honest
  `--subject-facts`/`--instrument-facts` as the honest arm, varying ONLY `--label-sandbox`.

### M3 — commit `guard-registry.json`
- `deploy/l3c/guard-registry.json` = `{"guards":[{test,hazard}…]}`, the six `DESIGN_RATIFIED_MUST_SURVIVE`
  rows, each with the hazard its deletion re-opens. (No `_comment` key — `Registry`/`Guard` use
  `deny_unknown_fields`.)
- **EXECUTED:** `guard_registry` 2/2 PASS; all six rows verified to exist as `#[test]`.

### M4 — demand is a MEASURED fact (closes FIND-2-8)
- `smoke.sh`: `measured_demand_mc <key>` = `usage_usec`-delta/wall over the PRESENT series (millicores). For
  each cpu:max cadence cell that published, records `{"class":"<rt>|<probe>|<geo>","demand_mc":N}` into
  `preflight-ok.json` (`measured_demand` map).
- `run-matrix.sh require_preflight`: REFUSES to start if any ratified `demand_millicores` is >20% below its
  class's measured demand (`5·declared < 4·measured`, integer-exact).
- **EXECUTED offline:** the `measured_demand_mc` jq returns 975 mc for a synthetic ~1-core series; the
  receipt `jq -n` produces the `measured_demand` map; the refusal arithmetic verified — runc(975)/declared
  1000 ⇒ OK, gvisor(1630)/declared 1000 ⇒ REFUSE; empty measured ⇒ `{}`.
- **⚠ DISCLOSED tension (see "oracle I believe is under-specified" below):** the manifest oracle derives
  demand from `(probe, geometry)` ONLY (cadence ⇒ 1000, all runtimes). If the real gVisor cadence demand
  exceeds 1250 mc (the sentry tax), M4 will REFUSE the campaign on the live cluster — which is the FIND-2-8
  safety WORKING. Reconciling it (a runtime-aware demand model, which cascades into the cpu-tier legality
  proof) is a real-data decision, correctly deferred to the live run. M4 stays offline-green (it only runs on
  `--run`).

### P2-8 — bind receipt to image DIGEST; drop the HEAD check
- `require_preflight` no longer gates on `git rev-parse HEAD == receipt.git` (the smoke's "COMMIT the
  evidence" step moves HEAD ⇒ deadlock); `git` dropped from its `require_tool` (unused now). The `.git` field
  is kept as PROVENANCE (printed, not gated).
- New `require_running_image_digest`, called AFTER the collector rolls out (its imageID is only readable when
  running), compares the running collector's `imageID` against `receipt.image_digest` — the immutable
  binding. Every smoke evidence read is `jq -e '… // error()'`; verdicts are assertions.

### P2-9 / P2-12 — geometry comments + `kubectl wait` short-circuit
- Corrected the BACKWARDS `tcp-pod2pod` docs in `run-matrix.sh` header, `pod-single.yaml`, `pod-driver.yaml`
  to match the CODE (peer `tcp-echo --listen`, subject `floor --probe tcp --peer`, PEER FIRST — read from the
  binaries per `[E:local-10]`/impl-r2-rust §5, not guessed).
- New `wait_pod_phase <pod> <timeout> <want>` polls `.status.phase` and breaks on `Succeeded|Failed`,
  replacing the three `kubectl wait --for=jsonpath=…=Succeeded/Running` calls (the sweep wait, the peer
  Running wait in `run-matrix.sh`, and the boot-cell wait in `smoke.sh`) — a failed cell now aborts in ~2 s
  instead of burning the 15/25-minute timeout.
- **EXECUTED:** verified `[ test ] && continue` under `set -e` is safe (loop completes) but rewrote the M4
  guard as `if … then continue; fi` to match the codebase's stated convention.

### (b) inode-compare comment + DEBT-9
- `hostfacts-collector.yaml:24-26,117-121` corrected: identity is a BASENAME match of `/proc/<pid>/exe`
  (M9's rule) + `runsc --version`; the inode-compare hardening is DELIBERATELY DEFERRED (single-tenant,
  fixed-image, destroyed-after-run threat model), citing **DEBT-9**.
- `PLAN.md`: **DEBT-9** added to the ledger (the deferral no longer lives only in conversation); the summary
  line now reads THREE open items (DEBT-7/8/9).

---

## Bugs / defects found while doing this

1. **`run-matrix.sh` shells `git` nowhere after P2-8** — the only `git` use was the HEAD-equality check I
   removed. Dropped `git` from `require_tool` in main() (a required-but-unused tool).
2. **The smoke's mislabel arm was UNFAITHFUL for session/two-pod cells** — it omitted the honest
   `--subject-facts`/`--instrument-facts`, so once P1-5 added session cells it could have refused the
   mislabelled arm for a MISSING FACT rather than the sandbox lie (the exact "WRITE THE RATIO" trap the smoke
   comment warns about). Made faithful (vary ONLY `--label-sandbox`).
3. **`_comment` in a `deny_unknown_fields` registry would not parse** — my first `guard-registry.json` had a
   top-level `_comment`; `Registry` rejects unknown keys. Removed it (caught by running `guard_registry`).

## Oracle I believe is under-specified (not "wrong" — flagging for the board)
- **`l3c_matrix_manifest.rs`'s demand derivation is runtime-BLIND** (`(probe, geometry)` only). That is
  exactly FIND-2-8, one layer down: the offline oracle asserts `demand_millicores == 1000` for BOTH runc and
  gVisor cadence, while M4 will (correctly) refuse the gVisor cells on the live cluster if the sentry tax
  pushes their real demand past 1250 mc. The manifest oracle and M4 can BOTH be right only if gVisor's real
  cadence demand is ≤1250 mc — a genuinely open, measured question. I did NOT make the manifest oracle
  runtime-aware, because bumping the gVisor demand breaks the cpu=3 `expect=no` control's D9 legality
  (`2·1630 > 3000`) and cascades into cluster sizing — a design change that must be made on real data, not
  guessed. **Left as-is; M4 is the live safety; flagged so it is a board decision, not a silent choice.**

## What I did NOT touch / what is the Rust side's
- `bench/src/**` (Rust implementer, parallel). Verified the CLI contract landed: `l3c-verify --help`/`-h`
  ⇒ exit 0, `--instrument-facts` REFUSES a throttled pacer, the P0-1 Burstable finder + P0-2 teardown latch
  (`l3c_collector_finder` 9/9). `--instrument-facts` is passed via a conditional array, so `shell_invocations`
  mechanism B does not statically extract it (same as `--subject-facts`); the smoke (FF5) exercises it live.
- The bench lib compile state OSCILLATED during this task (the Rust implementer was mid-edit). Every gate
  result above is from a moment the lib compiled; the FINAL `just ci` must be re-run by the orchestrator once
  both implementers' work is quiesced.

**Not committed. Awaiting review.**
