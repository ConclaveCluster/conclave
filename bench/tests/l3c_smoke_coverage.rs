//! L3.C-3 R2 — **THE SMOKE-COVERAGE ORACLE (P1-5).** Binds `smoke.sh`'s `SMOKE_CELLS` to a COVERAGE RULE
//! computed from `matrix.json`, so the smoke's "all four geometries" claim cannot be a hand-written lie.
//!
//! > `SMOKE_CELLS` was a hand-written string of two geometries × two runtimes, all cpu=0.5/Guaranteed. It
//! > never exercised Burstable (`cpu: max` — the P0-1 finder path), the single-pod session template, or the
//! > inverted-role `tcp-pod2pod` geometry, and **every P0/P1 the R2 board found hid in exactly the tuples it
//! > omitted.** That is RC7 inside the file written to close RC7 — a coverage claim that reads as coverage.
//!
//! # The rule
//!
//! The smoke must run **at least one cell per distinct `(geometry, pod-template, QoS-class, runtime)` tuple
//! present in `matrix.json`.** Each dimension is load-bearing:
//!  * **QoS-class** (`Burstable` for `cpu: max`, else `Guaranteed`) — a Burstable pod's slice lives under
//!    `kubepods-burstable.slice/` and is found by a DIFFERENT path (P0-1); the old smoke was all Guaranteed.
//!  * **pod-template** — `single` (`pod-single.yaml`), `session-1pod` (`pod-session.yaml`, the runc geometry
//!    control), `session-2pod` (driver=`floor --listen`, subject=`conclave-node --connect`) and `tcp-pod2pod`
//!    (peer=`tcp-echo --listen`, subject=`floor --peer` — the INVERTED role that has NEVER run) exercise
//!    materially different `execute_one` paths (which pod sweeps, which facts are read).
//!  * **runtime** — hypothesis (b) is decided by comparing runc and gVisor.
//!
//! # Anti-fake
//!  * the rule is computed from `matrix.json` in Rust, NOT read back from the smoke — a deficient
//!    `SMOKE_CELLS` fails, it cannot be a mirror of itself;
//!  * every smoke cell must EXIST in the ratified matrix (a typo fails), so the coverage it claims is real;
//!  * the cells the boards named explicitly (DEBT-7's coefficient, the single-pod session template, the
//!    inverted-role geometry, and FIND-4.7-2's worst-case D13 backoff cell) are asserted by name — the tuple
//!    rule forces their TUPLES, this pins the exact cells the boards required.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use serde::Deserialize;

/// One ratified cell — only the fields the coverage tuple needs. (No `deny_unknown_fields`: the matrix's
/// other fields are the manifest oracle's business, not this one's.)
#[derive(Debug, Clone, Deserialize)]
struct Cell {
    cell: String,
    runtime: String,
    cpu: String,
    probe: String,
    geometry: String,
    /// `spin` | `backoff` | `none` — the NODE's duty-loop strategy. **FIND-4.7-2:** carried in the coverage
    /// tuple so the smoke cannot be blind to the very axis D16 exists to measure. The old tuple omitted it,
    /// so the smoke exercised ZERO backoff cells and the D13 parked-loop arm first ran on the paid cluster.
    idle: String,
}

#[derive(Debug, Deserialize)]
struct Manifest {
    cells: Vec<Cell>,
}

/// The cells the review boards named as MUST-ADD by name. The R2 board (P1-5): DEBT-7's coefficient
/// (Burstable cadence), the single-pod session template, and the inverted-role pod-to-pod geometry that had
/// never run. The FIND-4.7-2 board: `gvisor-cpu05-session2pod-backoff` — the WORST-CASE D13 backoff cell
/// (tight quota + gVisor's userspace netstack + a parked node). The idle-carrying tuple rule forces SOME
/// backoff cell per tuple, but not this specific worst case; the board named it, so it is pinned here.
const REQUIRED_SMOKE_CELLS: &[&str] = &[
    "runc-cpumax-cadence-spin",
    "runc-cpu05-session1pod-spin",
    "runc-cpu05-tcp-pod2pod",
    "gvisor-cpu05-session2pod-backoff",
];

fn deploy_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../deploy/l3c")
}

fn manifest() -> Manifest {
    let path = deploy_dir().join("matrix.json");
    let text = std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("{} must be readable: {e}", path.display()));
    serde_json::from_str(&text).unwrap_or_else(|e| panic!("{} must parse: {e}", path.display()))
}

/// The pod-template a cell renders through — a function of `(probe, geometry)`, matching `run-matrix.sh`'s
/// `render_subject`/`render_peer` dispatch. Distinguishes the session and tcp-pod2pod two-pod ROLES, which
/// use different peer commands and a different `floor_pod`.
fn pod_template(probe: &str, geometry: &str) -> &'static str {
    match (probe, geometry) {
        ("session", "single-pod") => "session-1pod",
        ("session", "two-pod") => "session-2pod",
        ("tcp-pod2pod", _) => "tcp-pod2pod",
        (_, "single-pod") => "single",
        (probe, geometry) => panic!(
            "unexpected (probe={probe:?}, geometry={geometry:?}): a two-pod cell that is neither `session` \
             nor `tcp-pod2pod` has no rendering template — the matrix should not contain one"
        ),
    }
}

/// The QoS class the kubelet assigns: a `cpu: max` cell has no CPU limit ⇒ Burstable; every quota'd cell is
/// Guaranteed (requests == limits).
fn qos_class(cpu: &str) -> &'static str {
    if cpu == "max" { "Burstable" } else { "Guaranteed" }
}

/// The coverage tuple `(geometry, pod-template, QoS-class, runtime, idle)`, as one canonical string.
///
/// **FIND-4.7-2 added the `idle` dimension.** A backoff cell PARKS the node (`thread::sleep`, not woken by an
/// arriving frame) — a materially different runtime behaviour that can make every offered rate Unsustainable
/// ⇒ an empty curve ⇒ the gate refuses ⇒ the cell publishes nothing. That outcome is invisible to a tuple
/// that folds spin, backoff and none together, and it is exactly the class the R1 campaign discovered EMPTY
/// ~5 h and one cluster in. Carrying the raw `idle` value forces one smoke cell per distinct idle behaviour.
fn tuple_of(cell: &Cell) -> String {
    format!(
        "{}|{}|{}|{}|{}",
        cell.geometry,
        pod_template(&cell.probe, &cell.geometry),
        qos_class(&cell.cpu),
        cell.runtime,
        cell.idle
    )
}

/// Join backslash-continued shell lines into ONE logical line (so a multi-line `SMOKE_CELLS="\ … \ …"` reads
/// as one). Mirrors `shell_invocations.rs`'s helper.
fn logical_lines(text: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut current = String::new();
    for line in text.lines() {
        let stripped = line.strip_suffix('\\');
        current.push_str(stripped.unwrap_or(line));
        current.push(' ');
        if stripped.is_none() {
            out.push(std::mem::take(&mut current));
        }
    }
    if !current.trim().is_empty() {
        out.push(current);
    }
    out
}

/// The cells `smoke.sh` will actually run, parsed from its `SMOKE_CELLS="…"` assignment.
fn smoke_cells() -> Vec<String> {
    let path = deploy_dir().join("smoke.sh");
    let text = std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("{} must be readable: {e}", path.display()));
    for line in logical_lines(&text) {
        let trimmed = line.trim_start();
        if !trimmed.starts_with("SMOKE_CELLS=") {
            continue;
        }
        // The value is between the first and the next double-quote.
        let after_eq = trimmed.split_once('=').map_or("", |(_, rest)| rest);
        let value = after_eq
            .split('"')
            .nth(1)
            .unwrap_or_else(|| panic!("SMOKE_CELLS assignment is not a double-quoted string: {trimmed}"));
        return value.split_whitespace().map(str::to_string).collect();
    }
    panic!(
        "no `SMOKE_CELLS=\"…\"` assignment found in {} — the smoke MUST declare, on one (possibly \
         backslash-continued) line, the cells it runs, so this oracle can bind it to the coverage rule",
        path.display()
    );
}

/// PROVES (**P1-5 — the smoke covers every ratified `(geometry, pod-template, QoS, runtime)` tuple**): every
/// distinct tuple in `matrix.json` is exercised by at least one cell the smoke actually runs.
///
/// RC7 MADE UN-REPEATABLE: the previous smoke's coverage was a hand-written string that omitted Burstable,
/// the single-pod session template, and `tcp-pod2pod`, and P0-1/P0-2/P1-4 all hid in the omitted tuples. This
/// derives the required tuples from the matrix in Rust, so a deficient list fails offline — before a dollar.
#[test]
fn the_smoke_covers_every_ratified_geometry_pod_template_qos_runtime_tuple() {
    let manifest = manifest();
    let by_name: BTreeMap<&str, &Cell> = manifest.cells.iter().map(|c| (c.cell.as_str(), c)).collect();

    let all_tuples: BTreeSet<String> = manifest.cells.iter().map(tuple_of).collect();
    assert!(
        !all_tuples.is_empty(),
        "the ratified matrix has no cells — there is nothing for the smoke to cover"
    );

    let smoke = smoke_cells();
    assert!(
        !smoke.is_empty(),
        "SMOKE_CELLS is empty — the smoke would run no cells and cover nothing"
    );

    // Every smoke cell must be a REAL ratified cell: a typo covers a tuple that does not exist.
    let mut unknown: Vec<&String> = smoke.iter().filter(|c| !by_name.contains_key(c.as_str())).collect();
    unknown.sort();
    assert!(
        unknown.is_empty(),
        "these SMOKE_CELLS are not in matrix.json (a typo'd cell name claims coverage it cannot deliver):\n  \
         {}",
        unknown.iter().map(|c| c.as_str()).collect::<Vec<_>>().join("\n  ")
    );

    let covered: BTreeSet<String> = smoke.iter().map(|c| tuple_of(by_name[c.as_str()])).collect();
    let mut missing: Vec<&String> = all_tuples.difference(&covered).collect();
    missing.sort();
    assert!(
        missing.is_empty(),
        "these ratified (geometry|pod-template|QoS|runtime) tuples are covered by NO smoke cell — the smoke \
         would validate the pipeline for a geometry the matrix runs but the smoke never crossed, which is \
         exactly how every R2 P0/P1 hid from the previous hand-written SMOKE_CELLS (P1-5 / RC7):\n  {}",
        missing.iter().map(|t| t.as_str()).collect::<Vec<_>>().join("\n  ")
    );
}

/// PROVES (**the cells the boards named explicitly are in the smoke**): the tuple rule above forces each of
/// their TUPLES, but the boards named these exact cells for reasons the tuple does not capture —
/// `runc-cpumax-cadence-spin` IS DEBT-7's coefficient cell, `runc-cpu05-session1pod-spin` is the single-pod
/// session control template, `runc-cpu05-tcp-pod2pod` is the inverted-role geometry that had never run, and
/// `gvisor-cpu05-session2pod-backoff` is the WORST-CASE D13 backoff cell (FIND-4.7-2) — the tuple rule forces
/// some backoff cell per tuple, but not this specific tight-quota gVisor-netstack parked-node one.
#[test]
fn the_smoke_runs_the_cells_the_r2_board_named_by_name() {
    let smoke: BTreeSet<String> = smoke_cells().into_iter().collect();
    let mut missing: Vec<&str> = REQUIRED_SMOKE_CELLS
        .iter()
        .copied()
        .filter(|c| !smoke.contains(*c))
        .collect();
    missing.sort_unstable();
    assert!(
        missing.is_empty(),
        "the review boards named these cells as MUST-ADD to the smoke, and they are absent from \
         SMOKE_CELLS:\n  {}\n(runc-cpumax-cadence-spin = DEBT-7's coefficient; runc-cpu05-session1pod-spin = \
         the single-pod session template; runc-cpu05-tcp-pod2pod = the inverted-role geometry that had never \
         run; gvisor-cpu05-session2pod-backoff = FIND-4.7-2's worst-case D13 backoff arm.)",
        missing.join("\n  ")
    );
}
