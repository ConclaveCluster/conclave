# A far-future fixture timestamp silently makes a load-bearing `>= T` clause VACUOUSLY tested

**Step-4 seat, earned on L3.C-4 BUCKET 1 (observed-rendezvous).** When a fix adds a predicate that
conjoins an ELIGIBILITY check with a TIMESTAMP-ORDERING clause — e.g. the symmetric END rendezvous
`await_eligible_sample(..., |s| s.sampled_at_unix_ns >= end_ns && is_bracket_eligible(s))`
(`floor.rs:189`) — check whether the offline fixtures pin the ordering clause or only the eligibility clause.

**The trap:** the L3.C floor-await fixtures stamp every synthetic `HostFacts.sampled_at_unix_ns` at a FIXED
FAR-FUTURE constant (`WINDOW_BEGIN_NS = 2e18` ns ≈ year 2033), while the window MARKS are stamped by the real
`floor` binary at wall-clock `now` (~1.77e18 in 2026). So `sampled_at (2e18) >= end_ns (~1.77e18)` is TRUE for
EVERY fixture sample. The `>= end_ns` conjunct is therefore **vacuously satisfied** — a mutant that DELETES it
(`|s| is_bracket_eligible(s)`) passes all 8 frozen tests, yet that clause is exactly what guarantees the
gate's POST bracket is a post-window sample (drop it and a PRE-window eligible sample satisfies the end await,
re-opening the post-bracket race the mechanism exists to close). The BEGIN await has no timestamp clause, so
it is fully pinned; only the END path carries the untested conjunct — asymmetric, easy to miss.

**Why neither the smoke nor `just ci` catches it:** the design itself notes the post bracket "survives today
by teardown timing, not by construction," so the race it guards is RARE — a regression manifests only when the
rare event coincides, i.e. unreliably. A defensive mechanism whose failure mode is intermittent has NO
deterministic guard unless a test forces the discriminating case.

**How to audit in 2 minutes:** for every `a >= b`/`a <= b` conjunct in a new predicate, find the test fixture
that sets `a` and the code that sets `b`; if `a` is a fixed constant and `b` is `now()`/a live mtime, the
clause is vacuous. The describable mutation (for the orchestrator, since I am read-only): delete the ordering
conjunct and re-run the suite — GREEN ⇒ the clause is untested. The fix: a fixture whose timestamps STRADDLE
the live mark (one eligible sample `< end_ns`, none `>= end_ns`), asserting the await blocks/fails-closed.

General rule: **a conjunction is only tested where at least one case makes each conjunct the DECIDING term.**
An always-true conjunct is decorative in the test even when load-bearing in production. Relates to
[[counting-clock-oracle-verify-the-machinery-is-deleted-not-relocated]] (verify a mechanism's oracle can
actually FIRE for the mutation its message names).
