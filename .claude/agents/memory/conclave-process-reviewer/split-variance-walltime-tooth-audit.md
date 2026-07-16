# Auditing a split-variance wall-time / timeout-projection preflight tooth (L3C-4 B′ MATRIX TIMEOUT)

**Step-4 seat.** A cell timed out 9/9 because DEBT-4's `n = min(SAMPLES, max(50k, 30·r))` assumes
`achieved ≈ offered`; a ceiling-pinned (deep-park) cell serves at `achieved ≈ C ≪ r`, so wall/point =
`n/C`, and the high anchors blew the 1500 s pod cap. The fix adds a preflight tooth projecting sweep
wall and refusing if it exceeds the deadline. How to audit that class of tooth:

1. **HAND-CHECK EVERY GATED CELL AGAINST THE LIVE RECEIPT — the tooth is matrix-wide.** `require_preflight`
   iterates `jq '.cells[]'` (NOT the `--only-cell`-filtered enumeration), so even a one-cell re-run gates
   ALL cells. Read `measured_ceiling` out of `deploy/l3c/smoke-results/preflight-ok.json` (gitignored —
   a LOCAL artifact, not committed) and compute the projection for each quota'd sweep cell. A single
   false-positive REFUSE aborts the whole re-run. The tightest is rarely the target cell: here it was
   `gvisor-cpu05-session2pod-spin` at 1226 s vs a 1400 s budget (174 s margin), not the trimmed B′ (570 s).
2. **THE PARTITION MUST BE CONTINUOUS AND CONSERVATIVE.** Split at `2r ≤ C` (≡ `r ≤ C/2`): rate-bound
   `n/r` (no margin, deterministic pacing), else ceiling-bound `2·n/C`. At the boundary `r = C/2` both
   charges equal `2n/C` (no discontinuity to game). For `r ∈ (C/2, C]` the ceiling charge `2n/C` EXCEEDS
   the rate charge `n/r` (ratio `2r/C > 1`) — over-charging = the SAFE direction (prevents timeout
   false-negatives). Verify the model is self-consistent with its own "C may halve" premise: a rate-bound
   `r ≤ C/2` still sustains even if the true ceiling is `C/2`.
3. **SHELL-INT vs RUST-FLOAT: prove VERDICT agreement, not value equality.** Shell uses integer
   `2*(n/C)` (truncates the `/C` first — a few s LOW per rate, toward admit); the Rust oracle mirror uses
   `2.0*n/c`. The partition `2r ≤ C` (shell) and `r ≤ c/2` (Rust integer div) are ALGEBRAICALLY IDENTICAL
   for all C (checked odd/even). With wide margins (REFUSE case 9224≫1400; ADMIT cases ≤1226) truncation
   flips nothing. Don't demand exact equality — demand the verdict matches.
4. **FAIL-CLOSED order:** malformed/non-integer C must be refused BEFORE the division (it was — the
   `grep '^[1-9]'` on ceiling precedes the tooth). Non-integer rate refused inside the loop. `ceiling=none`
   ⇒ `continue` (skip both teeth) — the M4 skip-if-unmeasured pattern, which means the tooth's protection
   is NARROWER than "every timeout-prone cell": a deep-park cell in a NON-SMOKE_CELL class (no measured
   ceiling) is unguarded. Confirm empirically those cells published (here `gvisor-cpu1-session2pod-backoff`
   carries the 100000 anchor but ran 9/9 — cpu=1 does not deep-park); the pod cap fail-fasts the rest.
5. **The 3 mutation-proofs must each BITE a NAMED mutation:** treat-all-as-rate-bound reds the
   trimmed/pre-trim proof; a flat-½ threshold reds the deterministic-heavy proof (spin `100,250,5000`
   lands in the (750,1400] disagreement zone by design); dropping the 2× reds the ceiling-heavy proof
   (`[10000,20000]@1109` = 1623 with 2×, 811 without). The Rust proofs hard-code the grids, so the
   RATIFIED_RATES⟷matrix.json exact-match test is the SEPARATE binding that reds on a matrix.json revert.

**Two residual couplings worth a NOTE on this class:** (a) the shell hard-codes DEBT-4's `50000`/`30`
as literals — nothing binds them to `harness.rs` `SAMPLE_FLOOR`/`MAX_MEASURE_SECONDS` (the Rust mirror
uses the real `samples_for_rate`, so only the SHELL can silently drift). (b) A new `POD_DEADLINE_SECONDS`
var DRYs the cap site and the budget in the shell, but the Rust oracle hard-codes `1500` with a STALE
`:571 … 1500 Succeeded` doc-comment (the refactor moved it to `:601` reading the var). Line-ref + literal
staleness in a comment written in the SAME slice is the recurring docstring-fidelity nit.
