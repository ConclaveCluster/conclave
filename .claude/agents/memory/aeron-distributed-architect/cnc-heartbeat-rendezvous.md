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
