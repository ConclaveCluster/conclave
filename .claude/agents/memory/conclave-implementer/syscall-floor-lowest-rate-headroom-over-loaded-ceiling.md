> **⚠️ CORRECTED at DEBT-13 (2026-07-14): the "10k loaded-box anchor" recommended below is REFUTED for
> the E2E pipeline tests.** At `--n 2000` a 10k anchor is only 4.2 ms of slack — the DANGER ZONE — and it
> flaked in a full `just test` under a 6-CPU-spinner load (udp 8/10, tcp 10/10, session 9/10, framed's
> 10k anchor `achieved 9192 < 9800`). The robust standard is the SMALL-`n` anchor `--rates 10,25` at
> `N=5` (44-110 ms slack; the ratio `0.0204 + 1/n` is maximised at small n), not 10k at N=2000. The
> "headroom over the LOADED ceiling, reproduce the load to verify" discipline below is still right; the
> specific 10k value is not. See [[flake-fix-small-n-anchor-is-the-robust-standard-and-the-full-parallel-suite-under-load-is-the-only-arbiter]].

For a SYSCALL-driven floor probe (e.g. UDP-loopback, S0.2), the sustain-check ceiling
on the darwin dev box COLLAPSES under parallel `just test` load, and the lowest grid
rate must have large headroom over the LOADED ceiling, not the idle one. Measured at
S0.2: macOS UDP loopback round-trip min ~12-13µs → idle ceiling ~60k round-trips/sec,
but when the whole suite runs while all cores are busy the achieved ceiling drops to
~25-30k. A lowest rate of 25k (chosen against the idle ceiling) FLAKED the e2e floor
tests — the engine's sustain check needs achieved >= 98% of offered, and under load
achieved dipped to ~24k (96%). Fix: set the lowest rate ~2.5x below the LOADED ceiling
(10k), which held across a heavy 12x concurrent-suite soak with zero misses. Verify by
REPRODUCING the load (background CPU burners + a 12x concurrent `cargo test` loop), NOT
a single idle run — a single run passes and hides the flake. This is distinct from the
S0.1 ring note (marginal TOP throughput): here it is the LOWEST rate that must clear a
load-depressed floor, because the e2e success test requires the curve be non-empty.
The design anticipated this ("if the estimate's lowest rate is marginal, LOWER it") and
the pre-written floor tests pin only STRUCTURAL invariants + `success` (curve non-empty),
never a latency value, so lowering the rate never touches an assertion. Seen at S0.2.
