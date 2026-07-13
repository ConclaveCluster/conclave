# DEBT-7 / L3.C-1: `CLOCK_REFRESH_CYCLES` cancels from the cross-check AND from the margin — so the cross-check's blindness to it is HARMLESS. Do not re-derive this.

`floor --probe cadence` measures `cycle_cost = wall/(clock_reads·K)`, K=`CLOCK_REFRESH_CYCLES`=1024. It was
cross-validated against MY DEBT-6 two-window solve (`c_mine = 1/(r_i·K)`, r_i = 2.69 reads/ms ⇒ ~363 ns).
The lead asked: is the agreement CIRCULAR? Apply the rule (write the ratio; whatever cancels is the blind spot):

    c_probe / c_mine  =  r_i / r_probe          ← K CANCELS

**Blind spot = K, and the whole "one read per 1024 cycles" model.** Both would agree just as well if K were
really 512 (both wrong by 2×, in perfect agreement).

**BUT THE BLINDNESS IS HARMLESS, and this is the load-bearing insight:** DEBT-7's margin is ALSO K-invariant.
`r_crit = 1000 reads / 228.786 ms = 4.371 reads/ms` ⇒ `c_crit = 1/(4.371·K) = 223.4 ns` (that is where the
"~223 ns" false-FAIL threshold comes from — it was DERIVED with the same K). So

    margin = c_meas / c_crit  =  r_crit / r_meas          ← K CANCELS AGAIN

A wrong K moves the measured cycle_cost and the 223 ns threshold by the SAME factor. **The margin is a pure
ratio of READ RATES**, and both instruments measure read rates directly. ⇒ ≈1.63× stands.

**WHAT THE AGREEMENT GENUINELY PROVES (the surviving term):** the idle READ RATE, obtained two ways sharing
NO arithmetic (2×2 solve vs one division), NO load condition (live paced client vs no client + silent socket),
NO process topology, NO counting-clock impl (bare `fetch_add` vs one that also reads a real `Instant`). It
WOULD catch a wrong loop: a socketless loop spins ~15–20 ns/cycle ⇒ ~50–65 reads/ms ⇒ **20× off, not 2%**.
NOTE THE INVERSION the lead made twice: he credited wrong-loop-catching to the KERNEL CPU WITNESS (where it is
arithmetically ABSENT — shared `iterations` denominator) and doubted it in the CROSS-DERIVATION (where it is REAL).

**THE KERNEL WITNESS IS NOT A THIRD HANDLE ON `cycle_cost`.** `c_cpu = usage_usec·1000/iterations` shares the
ENTIRE denominator (`clock_reads·K`) with `c_wall`. It replaces only the NUMERATOR ⇒ it is a statement about
TIME ACCOUNTING, never about the read count / K / which loop. Its real value (measured: Docker `--cpus=0.5`,
identity closed to 0.018%) is that it pins the WALL NUMERATOR as uncontaminated — the ONE thing the
cross-derivation cannot rule out, since both derivations share the same box's wall clock. **Complementary:
cross-derivation pins the DENOMINATOR, kernel witness pins the NUMERATOR. Neither can do the other's job.**

**P1 I RAISED — THE QUOTA'D CELL OVERSTATES THE MARGIN ~2×, UNSAFE DIRECTION.** Under a 0.5 quota the
WALL-derived cycle_cost is inflated by throttle stalls (~726 vs ~363 ns). Reading the 0.5-CPU cell's
`cycle_cost_ns` against the 223 ns threshold yields ~3.3× instead of 1.63× — from an authentic, gate-approved,
plausible-looking artifact. **DEBT-7's binding coefficient is the FASTEST cycle_cost: unquota'd, isolated, spin**
(a slower loop reads the clock less often ⇒ smaller residual ⇒ safer). Free falsifiable prediction on the pod:
under quota `c_cpu` should come BACK to ~363 ns (per-iteration CPU cost is quota-invariant); if it does not,
something neither check caught is wrong.

Measured live (dev macOS, release `floor`): 375/388/382 ns under foreign load; 363 ns clean — all 1.6–1.7× above
223 ns. `iterations = clock_reads × K` is EXACT for a stronger reason than the docs give: `run()` checks `stop`
IMMEDIATELY after `on_cycle`, so read k fires at iteration k·1024 and the loop exits on THAT iteration — exact at
the boundary, not merely "no keepalive arrives".
See [[debt6-self-calibrating-guard-must-be-optimized-over-the-joint-region-not-the-nominal-point]].
