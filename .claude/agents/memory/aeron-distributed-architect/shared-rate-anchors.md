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
