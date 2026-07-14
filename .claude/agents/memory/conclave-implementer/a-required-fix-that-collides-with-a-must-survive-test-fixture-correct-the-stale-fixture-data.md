# A required fix can collide with a must-survive test's stale FIXTURE — correct the fixture DATA, never weaken the fix

A newly-pinned production fix (an oracle says X) can be LOGICALLY CONTRADICTED by an older must-survive
test that encoded the OLD buggy scenario in its fixture. At L3.C-3 R2, DRIFT-001 ("bind a cadence
artifact's measured `idle` to `--label-idle`; oracle E pins REFUSE on mismatch") collided with a
must-survive test that authenticated the fixture `l3c_cell_cadence_unthrottled.json` — carrying
`idle:"spin"` — under `--label-idle backoff` and asserted PUBLISH. The new oracle and the old test are
contradictory on the IDENTICAL scenario, so no implementation of the fix can satisfy both.

Resolution: the two sibling fixtures MUST differ in the bound field, and the stale one's data was wrong.
The must-survive test's own DOCSTRING said arm 1 authenticates it AS a backoff (parked) cell, so the
fixture's `idle:"spin"` was the bug the fix exposed. Correct the FIXTURE DATA (`spin`→`backoff`, and the
provenance `environment` string to match) so it agrees with its consuming test's documented intent —
this is "fix the test infrastructure to align with correct production code", NOT weakening the fix or the
test's assertions. Grep every consumer of a shared fixture first (there was exactly one), and flag the
edit prominently since it is a second test-tree change beyond an explicitly authorized one.
