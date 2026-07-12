When a STRUCTURAL drift oracle's correct-code count is cadence/spin-driven (`≈ window ÷ (cycle_cost ·
CLOCK_REFRESH_CYCLES)`), that count is LOAD- and BOX-sensitive — a faster non-blocking-`recv` duty cycle
fits MORE cadence samples into a fixed idle gap ⇒ MORE reads. The docstring's stated oracle MARGIN must be
computed from the ISOLATED / fast-syscall WORST end, NOT the under-parallel-load figure.

WHY (L3.1b-005, drift reviewer WARNING, measurement-honesty): the ping-pong clock-drift docstring cited
the UNDER-`cargo test --all` count (~0.07/cmd ≈ 280 — node CPU-starved, fewer duty cycles per 100µs gap)
as the "dev macOS box" characteristic ⇒ implied a fat ≈2.5×–7× cushion vs the N/2=2000 budget. But the
reviewer measured the SAME correct code ISOLATED (BusySpin, precise 100µs pace, 4000 cmds) at 1338 reads =
0.335/cmd — only ≈1.5× under budget. The honest range is ~0.10/cmd (~390, parallel load = the gate
condition) to ~0.34/cmd (~1338, isolated = fast-syscall end). Report BOTH ends; state the margin as the
isolated ≈1.5×; and frame the real discriminator as the ≈2× separation from the ≈1.0/cmd (≥ N) per-command
defect, NOT a wide cushion.

The budget placement (N/2) stays CORRECT — it cleanly refutes a per-command read (≥ N) — so the fix is
DOC-ONLY: change no assertion / const / pacing. And the reused byte-identical committed baseline (e.g.
`session-tcp-rt.json`) makes the REUSE honest regardless of the oracle's margin. Lesson: a narrow-but-real
margin honestly disclosed beats a wide margin quoted from the convenient (starved) regime — an
over-favorable figure in a docstring is a measurement-honesty finding just like a fabricated number.
