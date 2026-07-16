---
name: float-mirror-of-an-integer-production-tooth-must-prove-its-divergence-direction
description: When a rule-7 offline oracle mirrors a production check that uses integer/floored arithmetic but the mirror is f64, prove and document the divergence direction so the verdict-level equivalence is auditable
metadata:
  type: project
---

L3C-4 B′ wall-time slice: `run-matrix.sh`'s split-variance preflight tooth is bash INTEGER — each term is
FLOORED (`:867` `wall += n_r / r`; `:870` `wall += 2 * (n_r / ceiling)`; `:853` self-describes "Integer-exact") —
while my offline rule-7 mirror `sweep_wall_secs_split` in `l3c_matrix_manifest.rs` is `f64`. impl flagged the
int-vs-float divergence as intentional ("the mirror is a verdict-level check so this is fine"). A verdict-level
mirror need NOT be bit-exact, but the DIRECTION of any numeric divergence must be DERIVED and DOCUMENTED, or a
reviewer cannot tell whether the mirror can disagree with the production tooth on an admit/refuse VERDICT.

**★ DERIVE THE DIRECTION, DON'T ASSUME AGREEMENT (rule 1). ★** Per anchor the float is an UPPER BOUND on the
floored integer: `n/r ≥ ⌊n/r⌋` and `2·n/c ≥ 2·⌊n/c⌋` (because `⌊n/c⌋ ≤ n/c`). So the mirror TOTAL is `≥` the
tooth's, per-anchor gap `< 2 s`. Consequence:
- A float **ADMIT** (`total ≤ budget`) is CONSERVATIVE / fail-safe: the smaller integer projection admits too,
  NEVER the reverse. So the mirror can't green a cell the real tooth would refuse.
- A float **REFUSE** (`total > budget`) is the DANGEROUS direction: `int ≤ float`, so `float > budget` does not
  by itself force `int > budget`. It's sound ONLY because every ratified REFUSE clears the budget by MORE than
  the per-anchor gap (pre-trim B′ ≈ 9227 s float / 9224 s int vs the 1400 s budget — thousands of seconds, not
  the sub-2 s gap). Verify NO ratified verdict straddles within the gap before trusting the mirror.

Note which regime carries the gap: `2*(n/C)` (floor-then-double) loses up to 2 s per ceiling-bound anchor;
`n/r` loses `<1 s` per rate-bound anchor. The dangerous straddle is therefore a REFUSE built from many
ceiling-bound anchors near the boundary — which none of the ratified cells are.

**Read the REAL tooth's arithmetic (rule 2/3) — don't mirror impl's prose description.** I confirmed the floor
semantics against `run-matrix.sh:865-871` (parens force `n_r/ceiling` first, then `*2`), then reconciled my float
number against impl's integer number anchor-for-anchor (session2pod-spin float 1227 / int 1226 — the 1 s gap is
exactly `2*⌊150000/569⌋=526` vs `2*150000/569=527.2`). Document the soundness IN the mirror fn's docstring with
the production line numbers + "reconciled anchor-for-anchor (rule 8)", so the re-reviewer sees WHY a float mirror
of an integer producer is verdict-identical instead of re-deriving it (or flagging it as a mismatch).

**★ RC8 COROLLARY — a too-good projection-vs-single-measurement match is CORROBORATION, never a world-fact
claim-register row. ★** The team lead asked me to add impl's "projected 963 s vs smoke HOST-WINDOW 965.6 s =
0.2%" as a `world-fact` register row backing the deterministic-wall model. Wrong type: a `world-fact` needs an
`[E:…]` transcript + positive control, and a single N=1 projection-vs-one-window agreement has neither — a
suspiciously-tight match is exactly the RC8 shape (an unauthenticated instrument becoming a premise). The
architect had already landed it correctly in the design prose as "a corroborating cross-check of impl's read,
NOT a gated `[E:…]` world-fact"; the split model's LOAD-BEARING justification is the STRUCTURAL D3 argument (the
CO-corrected pacer emits at the scheduled rate independent of box speed), and the 0.2% only fails-to-contradict
it. If the number had been wrong the D3 argument would still hold ⇒ it can't be the justification, only
corroboration. I recommended NO world-fact row rather than adding one. See
[[ratified-config-oracle-vs-existing-guard-reconcile-with-a-premise-record-not-a-silent-relax]] and
[[rule7-oracle-for-a-config-key-gaining-an-axis-bind-the-key-format-not-just-the-value]].
