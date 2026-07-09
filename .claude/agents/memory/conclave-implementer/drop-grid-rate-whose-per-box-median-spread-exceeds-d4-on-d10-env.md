When the first two-stage D10 recording (N=7 boxes × M=3) shows a floor-grid rate whose
PER-BOX MEDIANS span more than D4's 2× across the N boxes, DROP that rate from the emitter
grid const entirely — do not rely on the assembler's "keep only rates every run sustained"
auto-exclusion. Reason: a rate that sits at the ragged sustain edge can still sustain on
enough boxes to survive assembly, yet its committed number is placement/co-tenancy noise, so
a future same-metric candidate diffed against it false-fires D4 on noise, not real drift. It
fails D10's OWN reproducibility bar (not reproducible within D4's 2×), which is a separate,
stricter test than "sustained by every run". Seen at DEBT-1 (2026-07-09): UDP 100k dropped —
per-box medians spanned 15× (12.9–193.7 µs); grid 10k/50k/100k/400k/800k → 10k/50k/400k/800k,
keeping a reproducible sustained band (10k, 50k ~1.3× spread) + the 400k/800k unsustainable
AC7 bracket. Two coupled edits: the grid const AND its load-bearing docstring (FP10 docstring-
code divergence is a finding) — flip "PENDING CLOUD VALIDATION" → VALIDATED and add a
`Nk-was-DROPPED` bullet mirroring ring.rs's 250k-dropped style. The structural floor tests
pin NO specific rate, so this never breaks a gate; the committed *.json keeps its OLD data
until the ORCHESTRATOR re-records on the D10 env with the new grid.
