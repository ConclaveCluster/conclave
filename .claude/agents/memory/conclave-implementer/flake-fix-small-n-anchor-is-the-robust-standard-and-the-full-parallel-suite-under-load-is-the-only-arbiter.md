# Floor-e2e flake fixes: the SMALL-n anchor is the only robust standard, and the FULL PARALLEL SUITE under load is the only arbiter (DEBT-13, supersedes the 10k/2000 loaded-ceiling advice)

Every `floor`-spawning e2e that asserts `success`/`valid` on a real sweep is a parallel-starvation
flake unless its low `--rates` anchor carries enough SUSTAIN SLACK. The sustain check is
`achieved >= 0.98*offered`, i.e. the sweep may overrun the nominal window `n/R` by <= 2.04%; measured
against the last intended send, the absorbable end-of-window stall is `slack = (0.0204*n + 1)/R`, whose
RATIO to the window is `0.0204 + 1/n` — **MAXIMISED at small n** (the `1/n` term is one whole
inter-sample gap). So the robust anchor is SMALL n + LOW R, giving big absolute slack in a SHORT window:
`--n 5 --rates 10` = a 500 ms window with **110 ms** slack; `--rates 25` = 200 ms window / **44 ms**.
This is `floor_ring_probe.rs::PIPELINE_RATES` — the canonical derivation.

**THE OLD "loaded-box low anchor = 10k" AND "shm prepend 2000" ADVICE IS REFUTED.** At `--n 2000` a 10k
anchor is only **4.2 ms** of slack and a 2k anchor **20.9 ms** — both DANGER ZONE. Under a full `just
test` with a 6-CPU-spinner load, `floor_framed` (10k/n2000) recorded `achieved 9192 < 9800` and
`floor_shm` (2k/n2000) `achieved 1864 < 1960` (a 73 ms end-of-window stall). The fix for BOTH was the
same small-n anchor the ring/log probes use: `--rates 10,25[,<unsustainable-high>]`, `N = 5`. A high rate
(e.g. `8000000` / `800000`) is APPENDED where the test asserts the AC7 `RUN INVALID … reason=Unsustainable`
band; it never sustains anywhere, so it keeps the teeth without touching sustain. The busy-spin echo
(shm-echo, tcp-echo, conclave-node BusySpin) is ALWAYS HOT, so a low rate is unambiguously safer there —
there is no cold-peer penalty, only oversubscription of the last sample's completion.

**★ ISOLATED PER-TEST MEASUREMENT UNDER-SAMPLES — it fooled me TWICE and the prior shm memory once. ★**
`floor_framed_run_writes` passed **20/20** isolated under 12 spinners while its SIBLING
`floor_framed_stdout…` (same shared `run_floor`, same bad anchor) flaked in the real suite; `floor_shm`
was recorded "24/24 / 0/10" isolated and still flaked in-suite. A sibling test sharing the anchor flakes
where the one test you looped passed. **THE FULL PARALLEL `just test` UNDER A CPU-SPINNER LOAD IS THE
ONLY AUTHORITATIVE ARBITER** (the suite oversubscribes differently than an isolated loop). Verification
protocol that actually works: (1) fix, (2) measure the WHOLE FILE (not one test) under 12 spinners, (3)
run the full `just test` **3× consecutively** under a spinner — a 2/3 catches what per-test loops miss.
RC8 controls every load run: self-terminating marked spinners (`timeout N yes MARKER`), a POSITIVE
control (`pgrep -f MARKER` + `uptime` load), a TEARDOWN control (== 0 after), never a leaked instrument.

WHEN YOU RE-POINT A COMMITTED-GRID SWEEP ONTO `--rates`, the committed grid loses its only (incidental)
coverage — add a LOAD-INDEPENDENT grid lock (`…_sweeps_the_committed_grid_unchanged_when_rates_is_absent`,
asserts the PRINTED rate LIST as a literal, never the exit code) and REGISTER it in
`deploy/l3c/guard-registry.json` + `guard_registry.rs::DESIGN_RATIFIED_MUST_SURVIVE` (rule 1b). A file that
pins a SINGLE anchor (never the committed grid) loses no coverage and needs no lock. `fdatasync` is the one
floor left sweeping its committed grid directly: its grid already starts at 25 ops/s (**92 ms** slack), so
it is genuinely robust. NOT this class: `l3c_cadence_probe`'s spin-CPU-ratio witness (a rule-6 physics gate
that needs the spin duty to get >= 0.5 core) — external spinners starve it; leave its bound alone.

Files re-pointed at DEBT-13: floor_udp/tcp/session/shm/framed + l3c_session_listen + l3c_pod2pod_geometry;
floor_ring/log were already small-n. See [[shm-floor-echo-is-a-busy-spin-separate-process-so-dev-box-e2e-needs-an-extreme-low-anchor]]
and [[syscall-floor-lowest-rate-headroom-over-loaded-ceiling]] (both carry the refuted anchor). Seen at DEBT-13 (2026-07-14).
