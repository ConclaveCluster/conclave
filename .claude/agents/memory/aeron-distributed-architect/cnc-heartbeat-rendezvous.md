# CnC-heartbeat await, not LoadTestRig warm-up, is the lineage for instrument-observation rendezvous

Consulted at L3.C-4 (2026-07-14) on the smoke's pre-window container-cgroup race (the host collector
observed the subject's container cgroup only AFTER `.sweep-begin` on ~half the cells, a 20 Hz coin flip).

The correct Aeron lineage is `CommonContext.isDriverActive`
(`/Users/andmer/Projects/aeron/aeron-client/src/main/java/io/aeron/CommonContext.java:1016-1050`): a
client REFUSES to proceed until it observes, through the shared CnC file, a fresh heartbeat from its
counterpart — bounded poll, `DriverTimeoutException` on expiry, fail-closed. Principle: never begin work
assuming the counterpart is watching; observe evidence that it is, through the channel it publishes on.

The LoadTestRig warm-up
(`/Users/andmer/Projects/benchmarks/benchmarks-api/src/main/java/io/aeron/benchmarks/LoadTestRig.java:146-154`)
is for JIT/steady-state — a DIFFERENT problem. A warm-up of duration T is open-loop against the observer
and only shrinks the race; it also needs the collector cadence as a copied constant (rule-7 hazard).

Conclave shape recommended: `floor --await-observed <facts-file>` polls the collector's OWN output for a
bracket-eligible sample (one shared predicate in `bench/src/hostfacts.rs`, mirroring the gate's per-sample
pre-bracket requirements) before stamping the window mark; symmetric await after the end mark; gate
unchanged and still authoritative (a bad rendezvous wastes a cell, never publishes falsely).

Related LoadTestRig fact for rate grids: the rig never auto-discovers rate mid-measurement — the operator
fixes rates and an unachieved target is a loud WARNING (`LoadTestRig.java:302`). Maps to: keep the ratified
fixed grid; the smoke is the CALIBRATION phase whose measured ceilings the operator ratifies into
`matrix.json`, bound by a preflight oracle (the M4 pattern applied to rates).

## CORRECTION (2026-07-15, re-smoke cc5b158) — existence-await was NOT sufficient

The design above shipped with a cross-clock-domain bug: floor awaited an eligible sample's EXISTENCE, then
stamped `.sweep-begin` — but the sample's `sampled_at` (collector CLOCK_REALTIME) can exceed the mark's
mtime (kernel coarse clock, lags up to one jiffy) by µs, so the gate's last-≤-begin bracket was the
PREVIOUS, ineligible sample. 4 of 6 re-smoke cells refused. My original claim-register derivation compared
`sampled_at` with `now`, silently assuming `mtime ≈ now` — the unwritten ratio was the wrong clock pair.

The ratified fix: **verify the consumer's own predicate on the consumer's own comparands, and let the mark
chase the evidence** — stamp begin, re-read the mark's mtime via the gate's own helper
(`window_mark_unix_ns`), evaluate the gate's own bracket selection (last-≤-mtime is eligible), and RE-STAMP
+ re-check until it holds. No clock-domain assumption survives; the END await was already correct by this
exact construction (it reads the mark mtime back). General rule: a rendezvous that guards a downstream
check must evaluate THAT CHECK's comparison on THAT CHECK's values — any proxy condition (existence,
"a newer sample", a slack constant) re-encodes a cross-domain skew assumption.
