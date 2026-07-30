# A ratified constant's FLOOR can be gated while the constraint that actually BINDS it is prose — mutate to the OTHER side

L5.1 ratified `HEARTBEAT_INTERVAL = 500 ms` behind an AC5 "the derivation is executable" suite (rule 7).
The suite gates the FLOOR (`I > the 1 ms park cap`) and the RELATION (`T >= I + RTO`, `I < T`). The
constraint the value was actually CHOSEN for is a CEILING, argued only in a doc comment:

> the follower samples on the `CLOCK_REFRESH_CYCLES` cadence, so the beat period it can HOLD is
> `ceil(I / window) x window` — an `I` above one window ALIASES to two. One window is ≈985 ms.

**MEASURED: setting `HEARTBEAT_INTERVAL = 1500 ms` — 3x the ratified value and ABOVE the window — passes the
ENTIRE L5.1 suite, 27/27, zero failures** (`l51_derivation`, `l51_heartbeat_arm`, `l51_progress_timeout`,
`l51_reanchor`, `l51_measured_terms`, `l51_arrival_observation`). Work the schedule: 1.5e9 > 1e6 ✓;
T=4e9 >= 1.5e9+215e6 ✓; I < T ✓; and the end-to-end arm advances its ManualClock BY `HEARTBEAT_INTERVAL`
each step, so it **self-adjusts to any value** and can never see the aliasing. Downstream, the real observed
beat gap becomes `2 windows (send) + 1 window (detector phase) = 3 x 1.32 = 3.96 s`, `+ RTO + 2xRTO = 4.6 s`
against `T = 4 s` ⇒ healthy peers evicted, with nothing red.

**THE METHOD: for every ratified constant, ask which SIDE the oracles constrain, then mutate to the other
one.** A suite full of lower bounds is satisfied by a value of an hour; a suite full of upper bounds by
zero. Here the floor had three guards and the ceiling had none — and the ceiling is the one the derivation
paragraph spends its argument on. One mutant build, one `cargo test`, and the gap is MEASURED instead of
argued.

## The same aliasing arithmetic also refutes the doc's OWN rejection of the alternative

The ceiling implies the beat period is `ceil(I/W) x W`, so **every `I` in `(0, W]` gives the IDENTICAL idle
beat period `W`** — `I = 100 ms` and `I = 500 ms` are behaviourally the same constant on an idle link. That
kills both stated grounds for refusing `I ~ 100 ms`: *"a second heartbeat is due before the first has been
repaired"* (the sender cannot emit one — it only acts at a sample) and *"nine of every ten such frames could
not change any verdict"* (only ONE frame per window is ever produced). The ceiling paragraph refutes the two
bullets above it in the same comment. **When a doc argues a constant from two directions, check whether the
second argument survives the first** — a rule-1 false rationale hides most easily inside a correct one.

Corollary worth keeping: extra beats WITHIN a detector window are not waste. The re-anchor keys on
`arrivals != arrivals_at_window` (ANY arrival), so redundancy inside a window is loss tolerance, not noise —
"could not change a verdict" is backwards as a reason to reject them.
