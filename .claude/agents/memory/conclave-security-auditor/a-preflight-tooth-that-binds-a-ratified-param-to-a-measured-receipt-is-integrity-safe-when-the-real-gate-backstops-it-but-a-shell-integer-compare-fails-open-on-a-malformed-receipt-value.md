# A preflight "tooth" that binds a ratified matrix parameter to a smoke-MEASURED receipt fact (the M4 / ceiling family) is integrity-safe ONLY because the real gate backstops it (the tooth just saves cluster time, never publishes) — but two recurring gaps: (1) a shell `[ "$int" -gt "$receipt_value" ]` FAILS OPEN (admits) on a malformed/non-integer receipt value via the `[ "null" -gt 0 ]` integer-error + set-e-exempt-in-if-condition, and (2) a tooth "binds" a param only if its LOOKUP KEY equals the RECORDING key — verify they are the same field, or the check is a phantom.

L3C-4 BUCKETS 2+3 (2026-07-15, uncommitted). `run-matrix.sh require_preflight` gained a CEILING tooth
(mirror of the M4 demand tooth): REFUSE a quota'd cell unless `2×min(rates) ≤ measured_ceiling[class]`,
where the ceiling is smoke-recorded per `runtime|probe|geometry|cpu`. Clean — no P0/P1, two P2 NOTEs.

WHY IT IS INTEGRITY-SAFE (the load-bearing property): the tooth is a FAIL-FAST preflight, NOT the authority.
An over-anchor cell it wrongly admits produces an EMPTY curve, which the l3c-verify GATE (sole authority)
refuses (`valid:false` / `!has_measurement()` ⇒ REFUSE unmeasured). And the smoke's own GATED
`curve_nonempty_at_low_anchor_<cell>` verdict fails the preflight for smoke cells. So skip-unmeasured (a
class with no recorded ceiling ⇒ `// "none"` ⇒ continue, like M4) and even a FORGED inflated ceiling can
only WASTE a cell, never PUBLISH one falsely. The receipt is trusted by file-integrity + `.image == $IMAGE`
digest match — the same trust boundary as matrix.json/run-matrix.sh, no new surface. THE REUSABLE TEST for
any preflight tooth: "if this refusal never fired, could a WRONG NUMBER get PUBLISHED?" If the gate still
refuses ⇒ the tooth is an optimization, downgrade the severity of its holes to backstopped-NOTE.

NOTE-1 (P2, defense-in-depth — the shell fail-open): `ceiling=$(jq -r '.measured_ceiling[$c] // "none"')`
then `[ "$ceiling" = "none" ] && continue` handles ABSENT, but a PRESENT-but-MALFORMED value (a float,
string, or literal `"null"` from a corrupted receipt) reaches `[ "$((min*2))" -gt "$ceiling" ]` = the exact
`[ "null" -gt 0 ]` bash integer-error the smoke's OWN header warns about (a prior smoke manufactured "M9 IS
LIVE" from this). The `[` exits 2 in an `if` CONDITION (set -e EXEMPT there) ⇒ then-branch skipped ⇒ cell
ADMITTED = FAIL-OPEN. Not reachable via the honest pipeline (the smoke write-guards with
`grep -qE '^[1-9][0-9]*$'`) and gate-backstopped, so not exploitable — but it does not fail closed. FIX:
re-validate the receipt value is a positive integer on READ (mirror the write-side grep) and `probe_die` on
malformed. M4 shares the gap through a DIFFERENT mechanism: `$((measured*4))` coerces a non-int to 0 (unset
var in arithmetic) ⇒ `[ declared*5 -lt 0 ]` false ⇒ also admits. RULE: a shell numeric gate that reads a
value from a file MUST assert the value's SHAPE before the compare; `-gt` errors-to-admit, `$(())` coerces-
to-0, both fail OPEN.

NOTE-2 (P2, robustness, FAIL-CLOSED): `ceiling=$(grep -oE 'X=[0-9]+' failed.log | head -1 | cut …)` at top
level (non-`local`) under `set -euo pipefail` — a grep-NO-MATCH ⇒ pipefail ⇒ set -e ABORTS the smoke
(fail-closed: no receipt ⇒ refuse, but ungraceful). `var=$(cmd)` fires set -e on a failing cmd UNLESS it is
`local var=$(cmd)` (the builtin masks it). Capture-then-test to record no value gracefully.

PHANTOM-CHECK DISCIPLINE (why the tooth actually binds): the RECORDING keys on `honest_runtime|probe|geometry|cpu`
and the TOOTH looks up `runtime|probe|geometry|cpu`; confirmed `honest_runtime = jq -r '.runtime'` = the same
matrix field the tooth reads, so the keys MATCH and the check is real. If a recording key and a lookup key
differ by even one field, EVERY lookup misses ⇒ `// "none"` ⇒ the tooth silently gates nothing (rule 7 / rule 1
phantom). ALWAYS diff the two key expressions.

MATRIX RATIFICATION (bucket 3): a demand bump 1000→1750 (M4-mandated: 1000 understated the measured 1722,
which M4 refuses) STRENGTHENS the `no ⇒ demand ≤ 0.5×quota` proof (higher demand is harder to fit) — the safe
direction — and correctly makes gvisor-cpu3 ILLEGAL (1750×2>3000) ⇒ DROP it (oracle working, not softened).
Verify a DROP does not remove a needed control (gVisor's unthrottled control survives as the cpu:max cadence
cell) and a same-tier sibling that STAYS is still legal (runc-cpu3 keeps demand 1000 — runc has NO sentry tax,
correctly NOT bumped — so 1000 ≤ 1500 holds). Related: [[a-load-all-to-streaming-gate-refactor-is-integrity-safe-iff-the-fold-replicates-max-min-by-key-tiebreak-reads-to-eof-fails-closed-per-line-and-a-bounded-set-only-bounds-memory-never-the-check]].
