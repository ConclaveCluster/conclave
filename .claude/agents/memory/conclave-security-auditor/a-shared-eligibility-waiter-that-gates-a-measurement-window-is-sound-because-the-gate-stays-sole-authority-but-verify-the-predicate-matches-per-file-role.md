# An observed-rendezvous WAITER that blocks a measurement window until the collector's own output shows an eligible sample is sound as a fail-closed PRE-condition IFF the real gate stays the SOLE authority (waiter feeds nothing into the verdict) — but a waiter that reuses ONE eligibility predicate across files of DIFFERENT gate-roles (subject vs instrument) breaks the "waiter ≡ gate" biconditional for the weaker-checked role, fail-CLOSED (spurious timeout), never fail-open.

L3C-4 BUCKET 1 (2026-07-14, uncommitted). `floor` gained `--await-observed <facts-file>` (repeatable):
before stamping `.sweep-begin` it polls the host-facts collector's OWN output (mounted readOnly at /facts)
and refuses to open the window until it observes a `is_bracket_eligible(&HostFacts)` sample; symmetric END
await after `.sweep-end`. Fail-closed refusal (`?` → floor.rs:483 → ExitCode::FAILURE, artifact NOT written,
begin mark never stamped).

WHY THE CORE IS SECURE (the load-bearing property, CONFIRMED — this made it a clean-ish pass):
- The GATE (`l3c-verify.rs`) is UNCHANGED by the diff (git diff --stat) and remains SOLE AUTHORITY. The
  waiter's result is never persisted into the artifact or the facts; it only DELAYS when begin_ns is stamped.
  So a WRONG rendezvous can only WASTE a cell (refuse in ~60s) — it can NEVER cause a false PUBLISH. That is
  the whole security argument, and it holds by construction. A malicious/buggy subject that ignores the await
  and opens early just re-exposes the SAME race the gate already refuses; a subject cannot forge a pass.
- readOnly mount genuinely blocks a subject forging its own eligibility: the volumeMount `readOnly: true` is
  an MS_RDONLY bind mount that overrides the collector's `chmod 0777 /facts` (mode can't beat a RO mount);
  /facts (`/var/log/l3c-facts`) is a DIFFERENT hostPath from the writable /out (`/var/log/l3c-out`), and no
  symlink-in-/out traversal reaches it. Stale-beacon closed by the D6 per-execution `rm <key>.jsonl` +
  the gate's `--expect-pod-uid` binding (the waiter does NOT check pod_uid, but the gate does).
- Deserialization fail-closed: `scan_for_eligible` = `read_to_string` (Ok-guarded ⇒ false) +
  `serde_json::from_str::<HostFacts>(line).ok()` filter_map — a truncated/partial line during the collector's
  concurrent append parse-fails ⇒ skipped, never a panic, never mis-accepted (HostFacts is deny_unknown +
  no Option + hand-written Fact Deserialize, so a partial object can't parse as eligible).
- Determinism: the await + Instant::now reads sit OUTSIDE the window (before Begin / after End) and are bench
  harness, not the conclave-core apply path. No apply-path clock/RNG.

THE FINDING (WARNING, fail-CLOSED, NOT a false-publish): the waiter applies the SAME full 5-condition
`is_bracket_eligible` to `<key>-peer.jsonl` (the INSTRUMENT file) as to `<key>.jsonl` (the SUBJECT). But the
gate applies the FULL per-sample checks (check_identity/check_restart_count/check_container_cgroup) ONLY to
the `--host-facts` SUBJECT series; the `--instrument-facts` peer series gets ONLY `check_instrument_facts`
(bracket() = pod_cgroup present + non-throttled). So the design's load-bearing "claim 7" biconditional
(waiter-eligible ↔ gate-pre-bracket-accepts, ONE boolean fn) is materially FALSE for the peer file — the
waiter is STRICTER there. The Step-2 lockstep test only feeds samples as `--host-facts` (subject), so the
peer mismatch is untested. Direction is fail-CLOSED (over-refusal / spurious ~60s timeout + cell re-run),
never a false publish, so WARNING not BLOCKER — but it is a false-rationale (CLAUDE rule 1) + a real paid-
cluster robustness risk. Minimal fix: give the instrument file a predicate matching `check_instrument_facts`
(pod_cgroup present only), or correct claim 7 to state the peer is deliberately over-constrained.

REUSABLE: for any "shared predicate proves waiter ≡ gate" claim over MULTIPLE inputs, check the gate applies
the SAME predicate to EACH input. A gate that checks input A with predicate P and input B with weaker Q,
against a waiter that applies P to both, has a true biconditional only for A. Verify the equivalence test
exercises EVERY file-role, not just the strongest one. The asymmetry is safe only while it fails CLOSED.

RESOLUTION (same session, fix round — verified GENUINELY_FIXED). The fix took the per-role-split path:
a new `is_instrument_bracket_eligible(&HostFacts) = pod_cgroup.present().is_some()` (the EXACT per-sample
demand of the gate's `bracket()` inside `check_instrument_facts`), awaited via a new `--await-observed-instrument`
flag; the runner routes `<key>.jsonl`→`--await-observed` (subject, full 5-cond) and `<key>-peer.jsonl`→
`--await-observed-instrument` (weak), matching the gate's `--host-facts`/`--instrument-facts` role split
exactly. Throttling is CORRECTLY excluded from the instrument predicate (it's a windowed-DELTA property,
unknowable per-sample, and the gate catches it fail-closed). Validated the RIGHT way (rules 2/3): a real-gate
lockstep test feeds curated peers via `--instrument-facts` (valid subject + zeroed throttle so the ONLY
possible refusal is the bracket) and asserts predicate↔gate; a real-`floor`-binary test proves proceed on
an instrument-eligible/subject-ineligible peer, block on the same file under the subject flag, and FAIL-CLOSED
(blocks ≥ half the timeout) on a peer with no pod slice. Bonus: the fix rewrote the shared `scan_for_eligible`
to streaming `BufReader::lines().map_while(Result::ok).filter_map(..ok())` (O(1) mem, short-circuit) — still
fail-closed, and it resolved my prior NOTE-2 (O(filesize) read_to_string per poll). No new hole.
