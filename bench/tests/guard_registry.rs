//! L3.C-3 R2 policy mechanism **M3 — THE GUARD REGISTRY.** Makes CLAUDE.md rule 1b (mechanism deletion) a
//! MECHANISM instead of an exhortation.
//!
//! > The list of tests that MUST survive a schema move already exists — **in prose**, at
//! > `L3C-3-DESIGN-R2.md` ("Tests that MUST survive the schema move"). Prose is not enforced: a reviewer can
//! > delete a guard test and its prose row in two separate commits, or delete the test and forget the row,
//! > and nothing goes red. **A guard you can silently delete is not a guard.**
//!
//! So the list is committed as DATA — `deploy/l3c/guard-registry.json`, one `{test, hazard}` row per guard —
//! and this file asserts (a) every registered guard still EXISTS as a `#[test]` anywhere under
//! `bench/{tests,src}` or `conclave-core/{tests,src}` (the four trees `test_source_dirs` walks — the scope
//! was widened past `bench/tests/` when guards started living in `conclave-core/tests` and in `#[cfg(test)]`
//! modules under `src`),
//! and (b) the registry COVERS every guard the design ratified as must-survive. Deleting a guard now
//! requires deleting its registry row: a diff a reviewer sees, with the HAZARD it was protecting written
//! right next to it.
//!
//! This file was written RED-by-construction, before **`deploy/l3c/guard-registry.json`** existed: the
//! registry was the deliverable. It SHIPPED at L3.C-3 and has grown every slice since (21 rows as of
//! L4.1b). The file stays green only while every named guard is a real `#[test]` — which is the whole
//! mechanism, and the reason the note is kept in the past tense rather than deleted.
//!
//! ANTI-FAKE:
//!  * an empty or partial registry fails arm (b): the registry is held against the DESIGN's ratified list,
//!    not against whatever the suite happens to contain, so it cannot be a mirror of a hollowed-out suite;
//!  * a registry row whose test was deleted fails arm (a) — which is the whole point;
//!  * the `#[test]` check requires the `#[test]` ATTRIBUTE, not merely a function of that name, so renaming a
//!    guard into a plain helper does not satisfy its row.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use serde::Deserialize;

/// One committed guard: the test that must survive, and the hazard it protects against.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct Guard {
    /// The `#[test]` function name that MUST exist anywhere under the four trees `test_source_dirs`
    /// walks: `bench/{tests,src}` and `conclave-core/{tests,src}`.
    test: String,
    /// WHAT deleting this guard would re-open — the load-bearing half of the row, so a deletion diff carries
    /// its own justification-shaped hole.
    hazard: String,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct Registry {
    guards: Vec<Guard>,
}

/// The ratified must-survive list, from TWO sources: the 6 guards `L3C-3-DESIGN-R2.md` ("Tests that MUST
/// survive the schema move") names verbatim, PLUS the 3 load-independent grid-lock safeguards ratified by
/// the flake-fix slice (see the DEBT-11 revision) as a deliberate widening of the registry to must-survive
/// TEST COVERAGE (not just the L3.C measurement guards). The registry is held against THIS list — the
/// ratified contract — so a registry that drops a mandated guard fails, exactly like the matrix manifest is
/// held against the design rather than against the runner. The provenance of each block is stated below;
/// the DEBT-11 rows are NOT in the old design doc and must not be back-fitted into it.
const DESIGN_RATIFIED_MUST_SURVIVE: &[&str] = &[
    "l3c_verify_refuses_a_sandbox_label_that_contradicts_the_host_runtime_handler",
    "l3c_verify_refuses_host_facts_it_cannot_fully_parse",
    "the_gate_consumes_the_collectors_real_output_and_reads_the_evidence_in_it",
    "l3c_verify_publishes_the_unthrottled_control_and_refuses_a_contaminated_one",
    "the_second_witness_is_host_derived_and_absent_is_not_zero",
    "l3c_verify_refuses_any_cell_with_no_host_facts",
    // The three committed-grid LOAD-INDEPENDENT LOCKS. Registered when the DEBT-3 prong-3 revision
    // (2026-07-14) re-pointed every timing-sensitive `floor` E2E test off the committed grid onto a pinned
    // `--rates` anchor: those tests were the only thing that had ever swept the committed ring/log/framed
    // grids, so each grid is now guarded ONLY by its lock. The revision's entire premise is that coverage
    // came back STRONGER — a silently-deletable lock evaporates it and leaves a committed D10 baseline
    // guarded by nothing while `just ci` still looks green. They belong on the DESIGN list, not merely in the
    // registry, or arm (b) is a mirror: without this, a reviewer could delete a lock AND its registry row in
    // one commit and nothing would go red (FIND-5). The widening of this list's scope to "must-survive
    // safeguards" (beyond the L3.C measurement guards) is deliberate and orchestrator-ratified.
    "floor_log_sweeps_the_committed_grid_unchanged_when_rates_is_absent",
    "floor_sweeps_the_committed_grid_unchanged_when_rates_is_absent",
    "floor_framed_sweeps_the_committed_grid_unchanged_when_rates_is_absent",
    // The FOUR MORE committed-grid LOAD-INDEPENDENT LOCKS added when DEBT-13 completed the DEBT-11
    // "adopt the framed pattern REPO-WIDE" claim. Every floor-spawning E2E that asserts success on a real
    // sweep was measured flaking IN-BINARY under load (udp 8/10, tcp 10/10, session 9/10, shm's 2k anchor
    // failing a full `just test` under 6 CPU spinners with a 73 ms end-of-window stall), so each was
    // re-pointed onto the same small-`n` `--rates` anchor ring/log use (44-110 ms of sustain slack, the
    // ratio `0.0204 + 1/n` maximised at small n). Each now depends on the lock below to guard its committed
    // grid; delete a lock and that grid's D10 baseline is guarded by nothing. (`floor_framed` and
    // `l3c_pod2pod_geometry`/`l3c_session_listen` were re-pointed in the same slice: framed's anchor was
    // already off the committed grid so its existing lock still guards it; the two L3.C files pin a SINGLE
    // anchor, never the committed grid, so no lock is lost. `fdatasync`'s committed grid already starts at
    // 25 ops/s — a 92 ms slack — and was measured robust, so it keeps sweeping its grid directly.)
    "floor_udp_sweeps_the_committed_grid_unchanged_when_rates_is_absent",
    "floor_tcp_sweeps_the_committed_grid_unchanged_when_rates_is_absent",
    "floor_session_sweeps_the_committed_grid_unchanged_when_rates_is_absent",
    "floor_shm_sweeps_the_committed_grid_unchanged_when_rates_is_absent",
    // The L4.1b **D21 rule-7 oracle** — the FIRST registered guard that lives in `conclave-core/tests/`
    // rather than `bench/tests/` (see `test_source_dirs`). It is registered because it is the ONLY
    // executable mechanism binding a FROZEN SPEC row to the shipped code: D21 said follower-apply is off
    // the measured ack leg, the code has always said otherwise, and `just ci` was green through the whole
    // divergence. Both L4.1b governance errors (D21 and D22) were the same mechanism — a design-doc
    // inference that travelled into a frozen row as prose with nothing checking it — so this row is what
    // makes the mechanism's removal a reviewable diff instead of a one-line deletion.
    "the_ack_frontier_equals_the_applied_frontier_at_every_byte_prefix",
    // The REMAINING L4.1b guards (FIND-12-3, completed at FIND-14-2). The slice registered SEVEN rows —
    // eight with the cell-2 relay added at FIND-14-2 — and put only ONE on
    // this list, which left the others with just half of rule 1b's protection: registry-only rows can
    // be deleted TOGETHER WITH their row in a single commit and nothing goes red — verbatim the hazard the
    // DEBT-3 block above states as its own reason for existing. Each is the SOLE cover for its property,
    // and each is invisible to every other test in the suite:
    //  * the WILDCARD refusal on `conclave-follower`, the only listener in this tree that applies
    //    attacker-supplied bytes to replicated state (SPEC §7). Deleting the guard left `just ci` fully
    //    green before this test existed.
    //  * the ack's MONOTONICITY clause — the only arm that reds on a rewinding ack, and only because it
    //    keeps the stream going PAST the rewind (a bare rewind is absorbed by the rig's `.max()` clamp).
    //  * the FIFO PRE-TOUCH — deleting it changes no behaviour at all; only a fault-counter measurement
    //    can see the ~0.59 %-of-samples minor faults it puts back on the offer path.
    //  * the three-way `512` warmup bind, whose absence lets the launcher's $0 pre-flight and box A's
    //    own refusal compute different requirements — a burnt paid cell.
    //  * the per-connection LIVENESS bound, the `--follower-peer` geometry refusal, and the cell-2
    //    driver's metric/report relay: each fails only on a real campaign, never in the suite.
    "the_follower_peer_refuses_every_wildcard_listen_address",
    "an_ack_that_rewinds_below_the_observed_durable_frontier_fails_the_link_closed",
    "the_pending_fifo_is_pre_touched_so_the_offer_path_never_faults",
    "the_ratified_floor_warmup_is_the_same_number_in_all_three_places",
    "a_connected_but_silent_leader_fails_the_connection_closed_at_the_idle_deadline",
    "the_follower_peer_flag_is_refused_by_every_geometry_that_would_ignore_it",
    // The seventh property the block above ENUMERATES — "the cell-2 driver's metric/report relay" — which
    // the first pass named and then did not register (FIND-14-2). It is the sole cover for the relay
    // through the REAL binaries: the same loopback invocation recording `session-tcp-repl-loopback-rt`
    // WITH `--follower-peer` and `session-tcp-rt` WITHOUT it, plus the child's `REPL …` report whose
    // `follower_durable > 0` is cell 2's RC8 positive control.
    "the_cell_two_driver_derives_its_metric_and_relays_the_leader_childs_report",
];

/// Every directory a registered guard may live in.
///
/// `bench/tests/` was the whole world while the registry held only measurement-instrument and
/// committed-grid guards. L4.1b registers the **D21 rule-7 oracle**, which necessarily lives in
/// `conclave-core/tests/` — it binds a frozen SPEC row to the RUNTIME crate's own follower, and moving it
/// into `bench/` to satisfy a scanner would put the assertion somewhere its subject is a dependency
/// rather than the code under test. So the scan covers BOTH trees: arm (a) asks "does this guard still
/// exist as a `#[test]`", and that question is about the repo, not about one directory.
fn test_source_dirs() -> Vec<PathBuf> {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    vec![
        root.join("tests"),
        root.join("../conclave-core/tests"),
        // …and the CRATE SOURCES, for `#[cfg(test)]` unit tests. Widened a second time (L4.1b FIND-2-4):
        // some guards can only live beside the code they bind — the box-B peer's liveness bound is a
        // private harness function, and pinning it through the BINARY would mean either a two-minute test
        // or a flag invented purely for testing. A registry that could not see a unit test would silently
        // exclude that whole class from rule 1b's protection.
        root.join("src"),
        root.join("../conclave-core/src"),
    ]
}

fn registry_path() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../deploy/l3c/guard-registry.json")
}

/// Load the committed registry, failing LOUDLY (RED) if it is not there — the registry IS the deliverable.
fn registry() -> Registry {
    let path = registry_path();
    let text = std::fs::read_to_string(&path).unwrap_or_else(|e| {
        panic!(
            "the guard registry {} must be committed: {e}\n\n\
             M3 (CLAUDE.md rule 1b): the `Tests that MUST survive the schema move` list lives ONLY as prose \
             in L3C-3-DESIGN-R2.md, so a guard can be deleted with nothing going red. Commit the list as \
             DATA — an array of {{\"test\": <fn name>, \"hazard\": <what its deletion re-opens>}} — so that \
             deleting a guard REQUIRES deleting its row, a diff a reviewer sees. At minimum it must carry \
             every row in DESIGN_RATIFIED_MUST_SURVIVE.",
            path.display()
        )
    });
    serde_json::from_str(&text).unwrap_or_else(|e| {
        panic!(
            "{} must be an object {{\"guards\":[{{\"test\":…,\"hazard\":…}}]}}: {e}",
            path.display()
        )
    })
}

/// Every `#[test]` function name declared anywhere under the [`test_source_dirs`].
///
/// A name qualifies ONLY if the `#[test]` ATTRIBUTE precedes the `fn` (walking back over attribute / doc /
/// blank lines): a plain helper named like a guard does not satisfy a registry row, so a guard cannot be
/// "kept" by demoting it to a no-op function.
fn all_test_fn_names() -> BTreeSet<String> {
    let mut names = BTreeSet::new();
    for dir in test_source_dirs() {
        collect_test_fns(&dir, &mut names);
    }
    names
}

fn collect_test_fns(dir: &Path, names: &mut BTreeSet<String>) {
    let entries = std::fs::read_dir(dir).unwrap_or_else(|e| panic!("{} must be readable: {e}", dir.display()));
    for entry in entries {
        let path = entry.expect("dir entry").path();
        if path.is_dir() {
            collect_test_fns(&path, names);
        } else if path.extension().is_some_and(|ext| ext == "rs") {
            let text =
                std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("{} must be readable: {e}", path.display()));
            let lines: Vec<&str> = text.lines().collect();
            for (index, line) in lines.iter().enumerate() {
                let trimmed = line.trim_start();
                let Some(rest) = trimmed.strip_prefix("fn ") else {
                    continue;
                };
                let name: String = rest.chars().take_while(|c| c.is_alphanumeric() || *c == '_').collect();
                if name.is_empty() {
                    continue;
                }
                if test_attribute_precedes(&lines, index) {
                    names.insert(name);
                }
            }
        }
    }
}

/// Whether a `#[test]` attribute sits above `fn_index`, across the attribute / doc-comment / blank preamble.
fn test_attribute_precedes(lines: &[&str], fn_index: usize) -> bool {
    for line in lines[..fn_index].iter().rev() {
        let trimmed = line.trim();
        if trimmed == "#[test]" {
            return true;
        }
        let is_preamble =
            trimmed.is_empty() || trimmed.starts_with("#[") || trimmed.starts_with("#![") || trimmed.starts_with("//");
        if !is_preamble {
            return false;
        }
    }
    false
}

/// PROVES (**M3 arm (a) — mechanism deletion is now a mechanism**): every guard the registry names still
/// exists as a `#[test]` under one of the four trees `test_source_dirs` walks (`bench/{tests,src}`,
/// `conclave-core/{tests,src}`). Delete a guard and its row must go too, or this fails.
#[test]
fn every_registered_guard_still_exists_as_a_test() {
    let registry = registry();
    assert!(
        !registry.guards.is_empty(),
        "the guard registry is EMPTY — a registry that guards nothing guards nothing"
    );
    let present = all_test_fn_names();

    let mut seen: BTreeSet<&str> = BTreeSet::new();
    let mut missing: Vec<String> = Vec::new();
    for guard in &registry.guards {
        assert!(
            !guard.hazard.trim().is_empty(),
            "the guard `{}` has an EMPTY hazard — the whole point of the row is that its deletion diff \
             carries the hazard it re-opens, in words a reviewer reads",
            guard.test
        );
        assert!(
            seen.insert(guard.test.as_str()),
            "the guard `{}` appears twice in the registry — a guard is one row",
            guard.test
        );
        if !present.contains(&guard.test) {
            missing.push(guard.test.clone());
        }
    }
    assert!(
        missing.is_empty(),
        "these registered guards no longer exist as a `#[test]` anywhere under bench/ or conclave-core/ — a guard was deleted \
         WITHOUT deleting its registry row (or was demoted to a non-`#[test]` helper), which is exactly the \
         silent mechanism-deletion M3 exists to make visible:\n  {}",
        missing.join("\n  ")
    );
}

/// PROVES (**M3 arm (b) — the registry is held against the DESIGN, not the suite**): every guard the design
/// ratified as must-survive is in the registry. Without this, arm (a) is a mirror — a registry that echoes a
/// hollowed-out suite would pass it.
#[test]
fn the_registry_covers_every_guard_the_design_ratified_as_must_survive() {
    let registry = registry();
    let registered: BTreeSet<&str> = registry.guards.iter().map(|g| g.test.as_str()).collect();

    let mut missing: Vec<&str> = DESIGN_RATIFIED_MUST_SURVIVE
        .iter()
        .copied()
        .filter(|name| !registered.contains(name))
        .collect();
    missing.sort_unstable();
    assert!(
        missing.is_empty(),
        "the guard registry is missing guards L3C-3-DESIGN-R2.md ratified as MUST-SURVIVE. A registry that \
         does not carry the design's own list is a mirror of whatever the suite happens to contain — commit \
         a row (test + hazard) for each:\n  {}",
        missing.join("\n  ")
    );
}
