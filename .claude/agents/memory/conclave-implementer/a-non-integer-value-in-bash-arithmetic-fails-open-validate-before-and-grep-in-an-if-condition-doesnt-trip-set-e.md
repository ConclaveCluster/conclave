# A non-integer value reaching bash `$(( ))` FAILS OPEN — validate it first; and `grep` in an `if` condition is set-e-safe

Two shell fail-modes that bit a gating `require_preflight` in L3.C-4 buckets 2+3 (both security P2s):

**1. FAIL-OPEN: a present-but-malformed value in `$(( ))`.** A gate reads a value from a receipt/JSON,
confirms it is not the sentinel (`!= "none"`), then does `if [ "$((min*2))" -gt "$ceiling" ]; then probe_die; fi`.
If `$ceiling` is a float / string / `"null"` (a corrupted receipt), `$((… ))` is a **bash integer error** ⇒ the
`if` evaluates **FALSE** ⇒ the refuse branch is skipped ⇒ the cell is **ADMITTED**. The gate fails OPEN on
exactly the malformed input it exists to catch (the `[ "null" -gt 0 ]` class). **FIX: validate as a positive
integer BEFORE any arithmetic, fail-CLOSED on malformed** — `printf '%s' "$v" | grep -qE '^[1-9][0-9]*$' ||
probe_die "…not a positive integer…"`. The `|| probe_die` handles the grep exit under `set -e`; do NOT use
`2>/dev/null`/`|| true` (the repo's `l3c_probe_authentication` no-silence lint forbids them, and they'd swallow
the very stderr that is evidence). **Fix EVERY read site**, not just the one flagged — the sibling M4 demand
tooth had the identical gap.

**2. UNGRACEFUL ABORT: a pipeline no-match under `set -euo pipefail`.** `x=$(grep pat file | head -1 | cut …)`
as a TOP-LEVEL assignment: if `grep` finds nothing it exits 1 ⇒ pipefail ⇒ the assignment's exit is 1 ⇒ `set -e`
**aborts the whole script** (fail-closed, but crash-shaped, on a top-level statement). **FIX: run the read inside
an `if`/`&&` condition, where `set -e` (and a grep no-match, and a jq parse error) does NOT fire** —
`elif [ -f "$log" ] && cl=$(grep -m1 -oE 'pat' "$log"); then x="${cl#*=}"`. A no-match leaves `x` empty and the
script continues; the failure is carried by a dedicated verdict, not a crash. `set -e DOES NOT FIRE INSIDE AN
`if` CONDITION` — the load-bearing fact (see `smoke.sh` header).

**Validate by DRY-RUN** ($0, rule 3b): source the real function, feed it `"null"`/`3.5`/`"3947x"` and assert
`exit != 0` (fail-closed); feed a no-match file under `set -euo pipefail` and assert `exit == 0` (no abort).
Related: [[shell-invocations-scanner-only-sees-literal-flag-tokens-on-a-binary-line]].
