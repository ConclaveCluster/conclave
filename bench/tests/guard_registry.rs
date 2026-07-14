//! L3.C-3 R2 policy mechanism **M3 — THE GUARD REGISTRY.** Makes CLAUDE.md rule 1b (mechanism deletion) a
//! MECHANISM instead of an exhortation.
//!
//! > The list of tests that MUST survive a schema move already exists — **in prose**, at
//! > `L3C-3-DESIGN-R2.md` ("Tests that MUST survive the schema move"). Prose is not enforced: a reviewer can
//! > delete a guard test and its prose row in two separate commits, or delete the test and forget the row,
//! > and nothing goes red. **A guard you can silently delete is not a guard.**
//!
//! So the list is committed as DATA — `deploy/l3c/guard-registry.json`, one `{test, hazard}` row per guard —
//! and this file asserts (a) every registered guard still EXISTS as a `#[test]` somewhere in `bench/tests/`,
//! and (b) the registry COVERS every guard the design ratified as must-survive. Deleting a guard now
//! requires deleting its registry row: a diff a reviewer sees, with the HAZARD it was protecting written
//! right next to it.
//!
//! RED at HEAD by construction: **`deploy/l3c/guard-registry.json` does not exist yet.** The registry is the
//! deliverable; the implementer commits it (with, at minimum, the design's ratified rows), and this file
//! goes green only when it does — and stays green only while every named guard is a real `#[test]`.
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
    /// The `#[test]` function name that MUST exist somewhere in `bench/tests/`.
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

/// The guards `L3C-3-DESIGN-R2.md` ("Tests that MUST survive the schema move") names, verbatim. The registry
/// is held against THIS list — the ratified contract — so a registry that drops a design-mandated guard
/// fails, exactly like the matrix manifest is held against the design rather than against the runner.
const DESIGN_RATIFIED_MUST_SURVIVE: &[&str] = &[
    "l3c_verify_refuses_a_sandbox_label_that_contradicts_the_host_runtime_handler",
    "l3c_verify_refuses_host_facts_it_cannot_fully_parse",
    "the_gate_consumes_the_collectors_real_output_and_reads_the_evidence_in_it",
    "l3c_verify_publishes_the_unthrottled_control_and_refuses_a_contaminated_one",
    "the_second_witness_is_host_derived_and_absent_is_not_zero",
    "l3c_verify_refuses_any_cell_with_no_host_facts",
];

fn tests_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests")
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

/// Every `#[test]` function name declared anywhere under `bench/tests/`.
///
/// A name qualifies ONLY if the `#[test]` ATTRIBUTE precedes the `fn` (walking back over attribute / doc /
/// blank lines): a plain helper named like a guard does not satisfy a registry row, so a guard cannot be
/// "kept" by demoting it to a no-op function.
fn all_test_fn_names() -> BTreeSet<String> {
    let mut names = BTreeSet::new();
    collect_test_fns(&tests_dir(), &mut names);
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
/// exists as a `#[test]` in `bench/tests/`. Delete a guard and its row must go too, or this fails.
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
        "these registered guards no longer exist as a `#[test]` in bench/tests/ — a guard was deleted \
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
