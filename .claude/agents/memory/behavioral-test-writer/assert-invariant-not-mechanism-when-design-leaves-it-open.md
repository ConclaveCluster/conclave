When a design fixes an INVARIANT ("never a silent pass") but leaves the surfacing
MECHANISM open (e.g. "surface via load / a guard", or an enum with no dedicated
variant for the case — F7's metric-mismatch / invalid-baseline had no DriftVerdict
variant), assert the invariant at the outermost observable boundary (the binary's
exit code: non-zero) rather than picking a library return variant the API may not
have. This stays hard-to-fake (a stub that exits 0 fails) without over-constraining
the implementer to a mechanism the design did not commit to. Flag the
under-specification to the orchestrator too — do not paper it over silently.
