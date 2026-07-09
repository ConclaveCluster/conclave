When tuning a fixed offered-rate grid for a measured floor probe, the committed
baseline's `max_throughput_hz` (= the highest RELIABLY-sustained grid rate) must be
chosen to EXCLUDE the marginal near-ceiling zone where sustain flips valid/invalid
run-to-run on a non-isolated box. Reason: a future same-metric candidate diffed
against that baseline false-regresses on D4 throughput (a marginal rate that
sustained at record time but not at compare time reads as a >20% drop). On the S0.1
darwin dev box the in-process rtrb SPSC ring round-trip is ~300–700ns; it reliably
sustains ≤1 MHz at n≥2000 but the back-to-back ceiling (~1.6–3 MHz) is noisy, so the
grid jumps 1 MHz → 4 MHz (reliably unsustainable) rather than probing 2 MHz (flaky).
The pre-written floor tests were written to be robust to this — they pin STRUCTURAL
invariants (curve non-empty/ascending/tail-ordered, ≥1 sustained rate ⇒ exit 0,
max_throughput == curve.last().rate) but NO specific latency/throughput value — so
grid marginality never breaks a gate; it only degrades baseline quality. Verify grid
stability by running `floor` ~8× before committing the baseline. Seen at S0.1.
