# Registering a must-survive guard that lives OUTSIDE `bench/tests/` requires widening the registry scanner

`bench/tests/guard_registry.rs` (CLAUDE.md rule 1b's mechanism) collected `#[test]` names from
`bench/tests/` ONLY. Every registered guard happened to live there, so the limit was invisible — until
L4.1b's **D21 rule-7 oracle**, which necessarily lives in `conclave-core/tests/` (it binds a frozen SPEC
row to the RUNTIME crate's follower; moving it into `bench/` would put the assertion somewhere its subject
is a dependency rather than the code under test).

Adding the registry row alone makes arm (a) — *"every registered guard still exists as a `#[test]`"* —
FAIL, and the AC8 test that demands the row makes not adding it fail too. Two pre-written tests in
apparent conflict; the resolution is the standing rule: **fix the test INFRASTRUCTURE, never degrade the
production/governance change to fit its limitation.** So `tests_dir()` becomes `test_source_dirs()`
returning both `bench/tests/` and `conclave-core/tests/`, and `all_test_fn_names` folds over them.

This is a STRENGTHENING, not a relaxation: arm (a) asks "does this guard still exist in the repo", and
that question was never about one directory. Arm (b) (the registry must COVER the design-ratified list) is
untouched, and the new name goes on that list too — otherwise a reviewer could delete the guard AND its
row in one commit with nothing going red (the FIND-5 mirror hazard).

Related: [[a-required-fix-that-collides-with-a-must-survive-test-fixture-correct-the-stale-fixture-data]].
