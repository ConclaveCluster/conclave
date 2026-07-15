# A floor "proceed" test that asserts `ok` (exit code) couples to scaffolding-sweep SUSTAIN — decouple to the real observable, tolerate ONLY `Unsustainable`, and keep the fail-closed pair strict

## The flake (L3C-4 rendezvous suite, found under load)

The rendezvous "proceed" tests run a real framed `floor` sweep after the await, then `assert!(ok)` on floor's
EXIT CODE. But floor exits non-zero if the SWEEP goes `RUN INVALID reason=Unsustainable` — which it does
intermittently under concurrent full-suite CPU contention (DEBT-3/DEBT-13). So the tests flaked ~1/N under
load even though the AWAIT behaviour they prove was fine. The sweep is INFRASTRUCTURE (it exists only to
produce a begin/end window); coupling the assertion to whether it sustains its offered rate is the latent flake.

## The fix (non-weakening — a SHARPENING)

Assert the TRUE observable of "floor proceeded past the await": the `observed-rendezvous satisfied` line, which
floor prints BEFORE the sweep. Concretely, a `assert_rendezvous_proceeded(ok, printed)` that requires: (1) the
satisfied line is present, (2) NO fail-closed refusal, AND (3) **`ok || printed.contains("reason=Unsustainable")`
— tolerate ONLY the orthogonal sweep clip, NEVER a blanket exit-code ignore.** A blanket `drop the ok assertion`
would stop catching a real regression (a post-satisfied panic, a wrong-reason non-zero exit); the narrow
`ok || Unsustainable` keeps those catchable. Pick the scaffold sweep's rate/N for RELIABILITY, not realism — but
decoupling is the durable fix; a lower rate anchor only reduces the clip probability, it doesn't remove the coupling.

Verify under a HARSHER-than-real harness (`for n in 1..16; do (while :; do :; done) &` spinners + the suite,
~14 iters): 0 failures there is a stronger bar than the real `just test` 3× (which under-stresses).

## ★ The proceed/fail-closed PAIRING, and the `"rendezvous"` substring TRAP ★

Decoupling the proceed side is only safe if the fail-closed side stays STRICT — otherwise a false-positive
"satisfied" bug is uncatchable. So the fail-closed tests must assert **NOT-satisfied AND a refusal is emitted.**
TRAP: a bare `printed.contains("rendezvous")` for the refusal is too weak — the `awaiting-rendezvous` line AND
the `observed-rendezvous satisfied` line BOTH carry "rendezvous", so the check passes on a wrong-print. Use a
**REFUSAL-SPECIFIC marker** — a phrase that appears ONLY in the timeout refusal (here `"within the
--await-observed timeout"`, common to phase-1/begin/end refusals) and never in the awaiting/satisfied lines.
Edge case: a test whose BEGIN legitimately satisfies but whose END fails (past-dated fixtures) CAN'T assert
global `!satisfied` — assert the refusal-marker + `!ok` instead (that the begin satisfied is expected).

Related: [[decouple-sustain-fragile-e2e-from-throughput-not-by-weakening]],
[[straddle-fixtures-and-postcondition-pins-when-a-fix-verifies-the-gates-exact-bracket-on-runtime-mtimes]].
