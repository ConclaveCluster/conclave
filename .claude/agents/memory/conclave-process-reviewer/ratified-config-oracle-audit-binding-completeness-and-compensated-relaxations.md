# Auditing a ratified-config slice (rule 7): binding-completeness + compensated relaxations

**Step-4 seat, L3.C-4 BUCKETS 2/3.** When a slice ratifies config values (matrix.json rates/demands) that an
executable oracle must bind (CLAUDE.md rule 7), two audits matter more than "the tests pass":

1. **BINDING-COMPLETENESS — every ratified value has an assertion, and a wrong value cannot pass.** Enumerate
   the design's ratified table, then find the assertion that pins each entry. In L3.C-4: demand ← an
   `assert_eq!(cell.demand_millicores, derived_demand)` where `derived_demand` is a `match (runtime,probe,geometry)`
   (runtime-aware after D9); exact rates ← a `RATIFIED_RATES: &[(&str,&str)]` table asserted `== cell.rates`;
   the C/2 sustainability cap ← `2*min(rates) <= measured_ceiling`; a DROP ← a positive `!any(cell==X)` test
   PLUS the pre-existing legality assertion that would refuse it if re-added (double-guard). A value bound by
   NO assertion is a plan the code needn't implement. **Know each guard's SCOPE:** a `2*min ≤ C` cap fires
   only on a raised MINIMUM (its job — the lowest anchor must sustain); a non-minimum rate error is caught only
   by the exact-rates table. State which guard catches which mutation — do not assume "RED on both".

2. **A RELAXED GUARD MUST BE COMPENSATED, NEVER SILENTLY WEAKENED (rule 1b).** When an assertion is loosened
   (here the sub-floor-anchor guard `backoff||open` → `backoff||open || cpu!="max"`, because BUCKET-2
   MEASUREMENT showed a tight quota pushes the ceiling BELOW the campaign floor, so a quota'd cell's low anchors
   are its ONLY sustainable rates), verify: (a) the docstring records the ORIGINAL premise, WHAT invalidated it,
   and the NEW binding; (b) the newly-admitted domain is bound HARDER elsewhere — every cell that now rides the
   relaxed branch must be pinned by a stronger, exact assertion (here every quota'd non-backoff sweep cell is
   cpu=0.5 AND enumerated in the exact-rates table + the C/2 cap + the venue ceiling tooth). If the relaxed
   branch admits a cell that NOTHING else pins, it IS a silent weakening. Residual: a FUTURE cell added to the
   relaxed branch without a table entry loses the offline check — call it out (rule-7 discipline + the venue
   tooth are the backstop), even if no such cell exists today.

3. **WRITER/READER KEY IDENTITY for a receipt-mediated oracle.** A smoke that WRITES `measured_ceiling` keyed
   `runtime|probe|geometry|cpu` and a `require_preflight` that READS it by the same key must derive every key
   component from the SAME source (both from the matrix cell's fields — `honest_runtime` was just `.runtime`,
   despite the name). A key mismatch makes the lookup silently return `none` ⇒ the tooth SKIPS ⇒ fails open.
   Verify by reading both key constructions, not by trusting the names.

4. **The venue oracle test must SOURCE the real function (rule 3), not mirror it.** `ceiling-preflight.sh`
   sources `require_preflight` from `run-matrix.sh` (its `main` guarded by `[ "${BASH_SOURCE[0]}" = "$0" ]`),
   feeds a synthetic receipt+matrix, isolates the tooth (empty `measured_demand` ⇒ M4 skips), and asserts the
   REFUSE arm NAMES the ceiling (an unreadable refusal is RC8's silence). Confirm both arms branch on the real
   exit code and stderr is never swallowed.
