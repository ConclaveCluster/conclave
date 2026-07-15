---
name: decouple-floor-diffable-via-drift-gate-biconditional-and-split-the-physics-tooth
description: Floor-probe family hardening (task #63) — the two structural moves that remove the last sustain-coupling from the floor tests and make the AC7 tooth non-flaky
metadata:
  type: project
---

When applying the shared `assert_sweep_pipeline` (EXIT-IFF + stdout↔artifact bijection + curve invariants)
across the eight `floor_*_probe.rs` files, two couplings survive the helper and must be fixed the same way in
every file — [[real-syscall-floor-e2e-valid-couples-to-devbox-sustaining-lowest-grid-rate]] is the failure
mode both generalize.

**1. The drift-gate ROUNDTRIP test is INHERENTLY sustain-coupled — fix it with the architect's C′ SELF-DIFF
biconditional.** The `..._output_is_a_valid_baseline_the_drift_gate_accepts` test feeds floor's artifact to the
real `drift-gate` and asserted `gate.status.success()` — which needs `valid:true`, which needs the sweep to
sustain. Even the "robust" `[10,25]` low pair CLIPS under `cargo test`'s own parallelism (MEASURED: framed
`offered=10 achieved=9`, `offered=25 achieved=24` → `valid:false`), so the assertion flakes. ★ THE ARCHITECT'S
FINAL RULING IS *BOTH*, NOT "PICK ONE" — run floor ONCE, invoke the gate TWICE, each pinning a different
contract (together ~ms), each asserting `assert_eq!(gate.success(), artifact.valid)` deterministically: ★
- **(1) NoBaseline IFF** — `drift-gate --candidate X` alone: `diff(None, valid)=NoBaseline` (pass);
  `diff(None, invalid)=InvalidCandidate` (fail). Load-invariant, but it never reaches the ratio-COMPARE path.
- **(2) C′ SELF-DIFF** — `drift-gate --baseline X --candidate X`: identical curves ⇒ every shared-rate ratio
  and the throughput ratio are exactly 1× ⇒ `valid ⇒ WithinBudget` (exit 0); `invalid ⇒ InvalidBaseline` (exit
  non-zero — NOT InvalidCandidate: with a baseline present the gate checks BASELINE validity FIRST, `drift.rs`
  ~:596 before :607; VERIFIED `FAIL InvalidBaseline … exit=1`). This is the ONLY place floor's REAL local bytes
  reach the intersection/ratio arithmetic — `just ci` diffs committed-vs-committed and the fixture tests use
  fixture bytes — so a floor serialization field/unit/ordering change that still PARSES but breaks the compare
  would stay green under NoBaseline + fixtures and first surface on the paid D10 rig; self-diff catches it
  offline. Do NOT delete the NoBaseline call when adding self-diff (I did — the architect said keep both).
No coverage loss: the `valid→WithinBudget` direction against a REAL prior is also exercised by the per-probe
`committed_*_baseline_...` / cross-layer-oracle tests (fixed known-valid artifacts, never flaky). Apply to ALL
eight, including the ratified tcp/session (they had the coupled `assert!(valid)+assert!(success)` form — a
latent flake). NOTE: the committed-baseline tests keep `--candidate` alone (NoBaseline on a FIXED valid
artifact — deterministic, no self-diff needed).

**2. The AC7 unsustainable tooth is a SEPARATE test with a PHYSICS anchor, never folded into the main sweep
grid.** Do not put the above-ceiling rate in the deliverable's `--rates` (the `[10,25,8M]` shape). Split it:
the deliverable sweeps only the robust low pair `[10,25]` through the helper; a dedicated
`floor_<probe>_prints_an_unsustainable_tooth_above_the_<X>_ceiling` sweeps a single above-ceiling rate and
layers `assert_ac7_unsustainable(stdout, metric, anchor, physics_justification)` on the direction-agnostic
pipeline. The anchor must be unsustainable by PHYSICS on ANY box, not by dev-box luck (rule 6: gate on physics,
never hypothesis) — the OLD grid-tops (framed/log 8M, tcp/session 800k) were unsustainable on Graviton but a
FAST box/CI could approach them and silently DISARM the tooth. Tiers used (uniform rule: EVERY sweep-probe
carries exactly one tooth; only the non-sweep cadence tests are tooth-free): in-process ring/framed/log **1e9**
(1 ns/RT); wire tcp/**udp**/session/shm **1e8** (10 ns/RT); durability fdatasync **5e7** (above even the
tmpfs-noop ~1M/s ceiling — the S0.3 tmpfs trap). ★ udp DOES get the tooth — do NOT trust a file's own comment
that says "no unsustainable band": `UdpProbe::round_trip` SENDS + BLOCKS on recv + verifies (serial RTT-bound
ping-pong, not fire-and-forget), so udp has an RTT-bound band exactly like tcp; the in-process echo removes
only the COLD-PEER reschedule mode. A pinned anchor next to a false "no band" rationale is itself a rule-1
defect — fix the comment in the SAME change. ★ The single-rate above-ceiling sweep writes an EMPTY curve ⇒ invalid ⇒
floor exits non-zero, and the helper's EXIT-IFF already asserts that — so the AC7 test also gets the full
pipeline contract for free.

**Consequence for the deliverable test's name/meaning:** with the AC7 tooth split out and the helper
decoupled, `..._writes_a_valid_tail_ordered_ascending_curve` now PASSES even on a fully-clipped (empty-curve)
run — by design (the helper's EXIT-IFF holds either way). The name means "WHEN a curve exists it is
valid/ascending/tail-ordered," not "a curve always exists." Flag this to the board; it is the whole point of
the decouple.

**The sustain gate is 2% of the WINDOW, not the idle time between ops — do NOT assume a low-rate,
high-idle sweep is sustain-robust.** I left the fdatasync `honors_the_scratch_dir_override` part-(a)
`assert!(artifact.valid)` coupled, reasoning "rate 25 × 64 samples × ~5 ms F_FULLFSYNC = 320 ms work in a
2.56 s window ⇒ 2.2 s of slack." WRONG: the sustain rule is `achieved >= 0.98*offered`, i.e. the whole run
must finish within ~2% of the nominal window (~51 ms), NOT "each op fits in its inter-arrival gap." Under 16
spinners the tail F_FULLFSYNC latency pushed the last completion 107 ms past nominal → `offered=25 achieved=24`
→ `valid:false` → the assertion FLAKED (3/8 iterations). Corollary: a probe whose per-op cost is a blocking,
descheduling syscall (fdatasync, TCP) is MORE prone to a tail clip under load, not less. Decouple EVERY live
`assert!(valid)` — a "routing works" / "flag honored" proof is carried by the artifact being WRITTEN with the
right metric (whether valid or not), and the DISTINGUISHER (a bad dir must fail) is made load-robust by
asserting it prints NO `RUN` lines (it failed at construction, before any sweep — a fallback-to-default sweep
would print RUN lines even when it clips). Only the 16-spinner flake bar reveals these; the 12-spinner /
`--n 2000` measurements did not.

**Redundant manual bijection tests go away.** The per-file
`..._stdout_run_valid_lines_match_the_written_artifact` test's logic IS clause 2 of the helper (run by the
deliverable). Delete it (or, where the probe needs an AC7 test it lacked — e.g. ring — REUSE the slot for the
AC7 test: net −bijection +AC7, no extra floor spawn). Removing it also removes a redundant serialized floor
spawn per file. The now-unused `kv` helper fn must be deleted too, or `clippy -D warnings` fails.
