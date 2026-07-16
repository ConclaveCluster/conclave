# A cross-arm comparison exists only at SHARED VALID rates — ratify anchors pairwise, never per-arm

L3.C-4 ratification (2026-07-15). When a quota/runtime axis moves one arm's sustainable ceiling BELOW the
other arm's lowest grid point, choosing that arm's anchors in isolation (all below its ceiling) silently
deletes the comparison the matrix exists for: gvisor-cpu05-tcp's valid points {500,1000,2000} shared ZERO
rates with runc-cpu05-tcp's committed grid {5000..100000} — hypothesis (b)'s central quota'd tail delta
would not have existed at any offered rate. The fix is pairwise: the faster arm ADDS the slower arm's
sustained anchors (add-only; never remove ratified rates).

Ratified derivation rule for a ceiling-limited cell: sustained anchors ≤ C/2 of the smoke-measured ceiling
(never 0.8-0.9×C — N=1 ceilings vary across boxes), plus exactly ONE above-ceiling anchor whose
RUN-INVALID achieved figure re-measures the ceiling per replica for free (harness.rs Unsustainable records
achieved). Bound by a preflight tooth: `2 × min(rates) ≤ measured C`, integer-exact, M4-style,
skip-if-unmeasured. Shared VALUES across sibling geometries beat per-cell C-derived precision.

Also learned: cadence cells never sweep the grid (`--duration`, no `--rates` — run-matrix.sh floor_command);
a probe absent from SMOKE_CELLS (ring, folded under tcp's coverage tuple) has NO ceiling transcript, so its
sustainability is a rule-8-unbacked inference — buy a cheap low insurance anchor instead of trusting it.

## The wall-time corollary (matrix run 1, 2026-07-16): n = offered×30 assumes achieved ≈ offered

DEBT-4's per-rate sample budget (n = min(SAMPLES, max(50k, offered×30))) gives a ~30 s window ONLY when the
cell sustains the offered rate. On a ceiling-pinned cell, wall per point = n / C — so an above-ceiling
anchor's wall time scales with OFFERED, not with 30 s: the gVisor deep-park cell (C≈1072) needed ~82 min
for the full matrix grid against a 25-min pod cap, failing 9/9 deterministically. The smoke never saw it
because it exports a SAMPLES=200k ceiling (a different wall-profile than the matrix's 3M — a calibration/
measurement mismatch; the reconstruction 1001 s ≈ the observed 16.3-min smoke window authenticated the
model). Mechanized fix: a wall-time preflight tooth — Σ n(r_i)/min(r_i, C) ≤ ½×pod_cap from the receipt's
ceiling, offline. Grid fix: the "exactly ONE above-ceiling anchor" rule must be applied to EVERY
ceiling-pinned cell (the failed cell had four grandfathered above-ceiling anchors — four redundant,
expensive measurements of the same C). Never fix such a timeout by raising the cap: rates far above C
produce queue-growth numbers, not tail evidence.

### Addendum (same day): the zero-RUN-lines phantom + the lossless bail

The "subject crawled at <33/s" inference drawn from zero RUN lines was WRONG: floor's RUN lines are
DEFERRED NOTES — `run_probe` returns a ready-to-print line per rate (harness.rs:230) and floor prints the
batch only after the whole sweep (floor.rs:676) — so a mid-sweep SIGKILL erases all progress evidence even
when most points completed. (Not stdout buffering; Rust's LineWriter flushes println! lines.) Lesson: a
rate-line's ABSENCE means "the sweep did not COMPLETE", never "this point did not complete" — check WHEN
an instrument emits before inferring from its silence.

Future floor slice (demand-gated, PLAN row): (1) stream each RUN line as its rate completes; (2) the
LOSSLESS early bail for unsustainable rates — stop when elapsed > 1.0204×(n/R) + 1/R, the maximum legal
completion time, past which no future behavior can change the verdict. Provably zero effect on sustainable
runs and committed baselines; shortens the achieved-at-invalid window (disclosed). Heuristic bails
(achieved < offered/2 after X%) are REJECTED — they can misclassify a marginally-sustainable run that
would have recovered, deleting a valid tail point.

### The split-variance refinement (the tooth's ½ false-positive, same campaign)

A flat safety factor on projected wall time misfires because the projection has TWO components with
opposite variance: a SUSTAINED anchor's wall is n/R — set by the open-loop pacing clock, box-INDEPENDENT
(validated at 0.2% model error) — while a ceiling-bound point's wall is n/C, stretching ∝ 1/C on a slower
box. Apply the margin only where the variance lives:
`Σ_{r ≤ C/2} n(r)/r + 2×Σ_{r > C/2} n(r)/C ≤ cap − overhead`. The r ≤ C/2 classification reuses the
anchor rule's own variance envelope (sustained anchors are ratified ≤ C/2 precisely so a 2× ceiling
collapse cannot unseat them), so the ceiling tooth and the wall tooth share ONE variance model. A flat ½
refuses healthy pacing-heavy grids (false positive); a flat 80% "calibrated to what worked" admits
ceiling-heavy grids that double on a slow box (false negative). Never tune the constant to observations —
derive the boundary from why each second of wall exists.
