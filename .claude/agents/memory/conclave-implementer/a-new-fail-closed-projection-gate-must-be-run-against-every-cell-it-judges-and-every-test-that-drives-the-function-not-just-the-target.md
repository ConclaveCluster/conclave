# A new fail-closed projection gate: validate it against EVERY input it judges + every test that drives the host function — not just the target case

When adding a fail-closed gate (e.g. a wall-time preflight tooth) to a SHARED function
(`require_preflight` iterates the WHOLE matrix, not the one cell being fixed), the spec's
hand-verification is written for the TARGET case only. Two failure modes bite:

1. **False-positive on a working non-target input.** The B′ wall-time tooth (`Σ n(r)/min(r,C) > threshold`)
   was hand-verified only on B′ (the timeout cell). Computing the projection for ALL gated cells surfaced
   `gvisor-cpu05-session2pod-spin` at ~963 s — a cell that PUBLISHED 9/9 (its curve=[100,250]) — which the
   flat ½ threshold (750) would REFUSE, aborting the whole re-run (preflight is matrix-wide). That forced a
   model change (architect's split-variance: rate-bound anchors `2r≤C` cost `n/r` with NO margin — the pacer
   is a deterministic box-independent clock; ceiling-bound `2r>C` cost `2·n/C` — budget for C halving).
   **Compute the gate over its ENTIRE input set before trusting it; a gate that aborts its own re-run is worse
   than no gate.**

2. **It breaks the host function's own test.** The tooth lives inside `require_preflight`, which
   `ceiling-preflight.sh` drives with SYNTHETIC matrices. Its IDLE-AXIS arm used the OLD 6-anchor backoff grid
   → the new tooth projected ~9542 s → REFUSE → the arm (expecting ADMIT) went RED. Fix: re-anchor the arm's
   grid to the trimmed shape (preserving its real assertion) AND add a dedicated arm for the new tooth
   (REFUSE pre-trim naming the deadline, ADMIT trimmed). **Grep every caller of the shared function and run
   its tests BEFORE assuming green — `cargo test` alone missed a `just check`-only clippy nit too.**

**The positive control that made the number trustworthy (rule 8):** the projection formula was validated by
matching a cell's projected wall to that cell's OWN smoke `HOST-WINDOW observed_ns` (963 vs 965.6 s, 0.2%) —
an independent measured fact, not a fixture. See [[a-detector-sourced-from-the-thing-it-detects-is-not-a-detector]].

Also: shared magic constants that must hold a ratio (pod cap 1500 vs budget 1400=1500−100) go in ONE named
constant used at both sites (`POD_DEADLINE_SECONDS`), never two literals + a comment. And an offline Rust
MIRROR of a shell tooth (tw's `l3c_matrix_manifest.rs`) is a verdict-level check: f64 mirror vs integer
runtime tooth is fine as long as they agree on every ratified ADMIT/REFUSE, which needs checking, not assuming.
