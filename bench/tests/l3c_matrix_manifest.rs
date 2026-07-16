//! L3.C-3 — **THE RATIFIED-PARAMETER ORACLE** (design D8; CLAUDE.md measurement-integrity rule 7).
//!
//! > **★ A RATIFIED `PLAN.md` PARAMETER MUST BE ASSERTED BY AN EXECUTABLE ORACLE. ★**
//! > The drift gate binds performance; the tests bind behaviour; **NOTHING bound a ratified PLAN decision
//! > to the artifact meant to implement it.** PLAN ratified an N=3×M=3 reduction; the runner did N=1, and
//! > silently dropped a whole ratified cell. ***"The plan says X" and "the code does X" are TWO DIFFERENT
//! > FACTS — until something checks them against each other, only one of them is true.***
//!
//! RC7 is STILL LIVE after two review rounds. `run-matrix.sh` runs each cell **exactly once**, and every
//! one of these is RATIFIED and UNIMPLEMENTED:
//!  * **N=3 pods × M=3 runs** — `cluster.yaml` already provisions 3 measured nodes. **DEBT-7 cannot close
//!    on a single draw from a lottery S0.4 measured at 5.35× spread.**
//!  * **`tcp-pod2pod-rt`** — does not exist. *Renaming a layer cell is not running a floor cell*: the
//!    two-pod session LAYER would have no same-geometry FLOOR to stand on (the L1/L2/L3.1a gating
//!    discipline).
//!  * **the cpu=3 headroom tier** — never generated. The runner's own `case` has a dead `3` branch **that
//!    reads as coverage.**
//!  * **the `cpumax` cadence cell** — no unquota'd cell exists (tiers are 2/1/0.5), so **no cell supplies
//!    DEBT-7's coefficient**, which must be the UNQUOTA'D, CPU-derived spin `cycle_cost_ns`.
//!  * **M20's drop of the tight-quota in-process cells** — `log-backoff@0.5` is still generated: an
//!    independent second route to a fabricated D13 refutation.
//!
//! # The contract
//!
//! ```text
//! deploy/l3c/matrix.json          the RATIFIED matrix: replicas × runs × cells (the PLAN, machine-readable)
//! deploy/l3c/run-matrix.sh --list-cells
//!                                 the runner's OWN enumeration: one JSON object per PLANNED EXECUTION
//!                                 (cell × replica × run) on stdout, exit 0, WITHOUT a cluster, an image,
//!                                 or kubectl — a pure enumeration cannot need any of them.
//! ```
//! **Anything emitted-and-not-ratified, or ratified-and-not-emitted, FAILS `just test`.**
//!
//! # Why a manifest alone would be worthless
//!
//! A manifest committed to match whatever the runner happens to emit is a mirror, and this file would then
//! prove that the runner agrees with itself. So the manifest must ALSO satisfy, on its own, every ratified
//! parameter the design names — the N, the tiers, the geometries, the controls, the drops, and D9's
//! demand-vs-quota rule for a gated pre-registration. **The two halves are checked against the DESIGN, and
//! then against each other.**

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::process::Command;

use conclave_bench::env::label_millicpu;
use conclave_bench::harness::samples_for_rate;
use serde::Deserialize;

/// The RATIFIED matrix — the PLAN, in a form an oracle can read.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct Manifest {
    /// N — measured pods per cell (D8: three, one per measured node in `cluster.yaml`).
    replicas: u32,
    /// M — runs per pod (D8: three; the D10 two-stage median-of-medians shape).
    runs: u32,
    /// The two-pod peer/driver's CPU request+limit, as a k8s millicpu string (`"2000m"`). RATIFIED
    /// (FIND-2-4): the busy-spinning pacer is the INSTRUMENT, and CLAUDE.md rule 4 demands ≥2× its ~1-core
    /// demand for a "will not throttle" claim. `run-matrix.sh` READS this, so the plan and the code cannot
    /// diverge (CLAUDE.md rule 7).
    driver_cpu: String,
    cells: Vec<Cell>,
}

/// One ratified cell. Every field is load-bearing for at least one refusal or one attribution.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
struct Cell {
    cell: String,
    /// `runc` | `gvisor` — the label the gate authenticates against the host kernel's exe links.
    runtime: String,
    /// `max` | `3` | `2` | `1` | `0.5` — the label the gate authenticates against `cpu.max`.
    cpu: String,
    /// `ring` | `framed` | `tcp` | `log` | `session` | `cadence` | `tcp-pod2pod`.
    probe: String,
    /// The metric id the artifact carries. **THE DIFFER KEYS ON `metric`** — a pod-to-pod path recorded
    /// under the loopback baseline's id (`session-tcp-rt`) would be diffed against a curve from a
    /// different geometry.
    metric: String,
    /// `spin` | `backoff` | `none` — the NODE's duty-loop strategy (descriptive provenance).
    idle: String,
    /// `yes` | `no` | `open` — the cell's PRE-REGISTERED outcome. **Gate only where it is PHYSICS.**
    expect_throttle: String,
    /// The cell's CPU demand, in milli-cores, read from the code (D9). The harness pacer busy-spins IN THE
    /// SAME THREAD as `round_trip()`, so `ring`/`framed`/`tcp`/a session driver demand ≈1 core; `cadence`
    /// ≈1 core; `log` spawns the node duty loop ⇒ **≈2 cores.**
    demand_millicores: u64,
    /// `single-pod` | `two-pod`.
    geometry: String,
    /// FIND-4.7-3: an OPTIONAL per-cell offered-rate grid (comma-separated ops/sec, like `--rates`), used by
    /// `run-matrix.sh`'s `floor_command` INSTEAD OF the global grid when present. Absent ⇒ the global grid.
    /// The 4 `cpu: max` ring/log cells add `500000` so their curves share an anchor with their committed D10
    /// baselines; the escape hatch of FIND-4.7-2 rides the same field for a LOWER anchor on session cells.
    /// A ratified PLAN parameter — asserted against what the runner RENDERS below (CLAUDE.md rule 7).
    #[serde(default)]
    rates: Option<String>,
}

/// One PLANNED EXECUTION the runner enumerates: a cell, at a replica, at a run.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
struct Execution {
    #[serde(flatten)]
    cell: Cell,
    /// 1..=N.
    replica: u32,
    /// 1..=M.
    run: u32,
}

impl Execution {
    /// A canonical, sortable key — every field, so a difference in ANY of them is a difference. `rates` is
    /// included so a ratified per-cell grid emitted-but-not-ratified (or the reverse) is a key mismatch.
    fn key(&self) -> String {
        let c = &self.cell;
        format!(
            "{}|{}|{}|{}|{}|{}|{}|{}|{}|rates={:?}|replica={}|run={}",
            c.cell,
            c.runtime,
            c.cpu,
            c.probe,
            c.metric,
            c.idle,
            c.expect_throttle,
            c.demand_millicores,
            c.geometry,
            c.rates,
            self.replica,
            self.run
        )
    }
}

fn deploy_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../deploy/l3c")
}

fn manifest() -> Manifest {
    let path = deploy_dir().join("matrix.json");
    let text = std::fs::read_to_string(&path).unwrap_or_else(|e| {
        panic!(
            "the RATIFIED matrix manifest {} must be committed: {e}\n\n\
             CLAUDE.md rule 7 — a ratified PLAN parameter must be asserted by an EXECUTABLE ORACLE. Without \
             this file, `the plan says N=3×M=3` and `the runner does N=3×M=3` are two different facts and \
             only one of them is checked. The last time they diverged, the runner did N=1 and silently \
             dropped a whole ratified cell — and nothing anywhere went red.",
            path.display()
        )
    });
    serde_json::from_str(&text).unwrap_or_else(|e| panic!("{} must parse as the ratified matrix: {e}", path.display()))
}

/// Runs `run-matrix.sh --list-cells` offline (no cluster, no image, no kubectl), optionally under an
/// `--only-cell <name>` filter, returning the RAW process result — so a caller can assert BOTH the success
/// path (parsed executions) and the fail-closed path (a name that matches no cell must exit non-zero, never
/// silently enumerate nothing). `--only-cell` composes with `--list-cells` at any position.
fn list_cells_raw(only_cell: Option<&str>) -> std::process::Output {
    let script = deploy_dir().join("run-matrix.sh");
    let mut cmd = Command::new("bash");
    cmd.arg(&script).arg("--list-cells").env_remove("IMAGE");
    if let Some(name) = only_cell {
        cmd.arg("--only-cell").arg(name);
    }
    cmd.output().expect("bash must be invocable")
}

/// Parse `--list-cells` stdout — one planned execution as JSON per non-empty line.
fn parse_executions(stdout: &[u8]) -> Vec<Execution> {
    String::from_utf8_lossy(stdout)
        .lines()
        .filter(|line| !line.trim().is_empty())
        .map(|line| {
            serde_json::from_str(line).unwrap_or_else(|e| {
                panic!(
                    "every line of `--list-cells` must be ONE planned execution as JSON, carrying the same \
                     fields as the ratified manifest plus `replica` and `run`: {e}\nline: {line}"
                )
            })
        })
        .collect()
}

/// The runner's OWN enumeration of what it will execute. Pure: no cluster, no image, no kubectl.
fn enumerated() -> Vec<Execution> {
    let output = list_cells_raw(None);
    let printed = format!(
        "{}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(
        output.status.success(),
        "`run-matrix.sh --list-cells` must exit ZERO and print its planned executions — WITHOUT a cluster, \
         WITHOUT an IMAGE, and WITHOUT kubectl. An enumeration that needs a paid-for cluster to answer `what \
         will you run?` cannot be checked against the plan before the money is spent, which is precisely when \
         checking it is worth anything;\nprinted: {printed}"
    );
    parse_executions(&output.stdout)
}

/// PROVES (**★ CLAUDE.md rule 7 ★**): the runner's ENUMERATED CELL LIST equals the RATIFIED list, exactly —
/// same cells, same parameters, same N, same M. Anything emitted-and-not-ratified, or
/// ratified-and-not-emitted, FAILS.
///
/// P0 MADE UN-REPEATABLE (process P0-7/P0-8, RC7, live through TWO review rounds): PLAN ratified N=3×M=3;
/// `run-matrix.sh` runs each cell EXACTLY ONCE. It also silently drops the ratified `tcp-pod2pod-rt` floor
/// cell and the ratified cpu=3 headroom tier — whose dead `case` branch **reads as coverage**. Nothing in
/// the repo compares the plan to the runner, so the divergence was invisible for two rounds. **DEBT-7 cannot
/// close on a single draw from a lottery S0.4 measured at 5.35× spread.**
///
/// ANTI-FAKE: the equality is a MULTISET over every field of every planned execution, including `replica`
/// and `run` — so N=1 emits 1/9 of the lines and fails on 8 missing executions per cell; a renamed metric
/// fails; a mis-registered `expect_throttle` fails. And the manifest cannot simply be written to match a
/// deficient runner, because the companion test below holds the MANIFEST against the DESIGN.
#[test]
fn the_runners_enumerated_cell_list_equals_the_ratified_matrix_manifest() {
    let manifest = manifest();
    let mut ratified: Vec<String> = Vec::new();
    for cell in &manifest.cells {
        for replica in 1..=manifest.replicas {
            for run in 1..=manifest.runs {
                ratified.push(
                    Execution {
                        cell: cell.clone(),
                        replica,
                        run,
                    }
                    .key(),
                );
            }
        }
    }
    let mut emitted: Vec<String> = enumerated().iter().map(Execution::key).collect();
    ratified.sort();
    emitted.sort();

    let missing: Vec<&String> = ratified.iter().filter(|k| !emitted.contains(k)).collect();
    let extra: Vec<&String> = emitted.iter().filter(|k| !ratified.contains(k)).collect();
    assert!(
        missing.is_empty() && extra.is_empty(),
        "the runner's enumeration must EQUAL the ratified matrix.\n\n\
         RATIFIED but NOT EMITTED ({} — the runner will not run these; the last time this happened it was \
         N=3×M=3 reduced to N=1, a whole ratified cell, and the cpu=3 tier whose dead `case` branch read as \
         coverage):\n  {}\n\n\
         EMITTED but NOT RATIFIED ({} — the runner will spend cluster time on cells nobody approved, and \
         M20's ratified DROP of the tight-quota in-process cells is exactly this shape):\n  {}\n\n\
         `the plan says X` and `the code does X` are TWO DIFFERENT FACTS.",
        missing.len(),
        missing.iter().map(|k| k.as_str()).collect::<Vec<_>>().join("\n  "),
        extra.len(),
        extra.iter().map(|k| k.as_str()).collect::<Vec<_>>().join("\n  ")
    );
    assert!(
        !ratified.is_empty(),
        "an empty matrix trivially equals an empty enumeration — the manifest must ratify some cells"
    );
}

/// PROVES (FIND-1): the `--only-cell <name>` targeted-re-run filter (task #76) selects EXACTLY that cell's
/// planned executions and FAILS CLOSED on an unknown name — offline, over the SAME `enumerate_executions` a
/// `--run` uses, so a broken filter is caught before a paid DEBT-7 re-run mis-targets or silently measures
/// nothing. Nothing else tested this path.
///
/// ANTI-FAKE — a stub or a regressed filter cannot pass:
///  * (a) A filter that IGNORED the name (no-op) emits the whole 306-row matrix ⇒ the `== per_cell` check
///    reds; one that COLLAPSED the N×M fan-out emits `< 9` ⇒ also reds.
///  * (b) A filter that silently NO-OPPED on an unknown name (enumerated zero, exit 0) is the M2 empty-run
///    defect ⇒ the non-zero-exit + `matches no cell` check reds it. A typo must be a STOP, not a no-op.
///  * (c) The union of every single-cell filter must RECONSTRUCT the unfiltered enumeration byte-for-byte
///    (multiset of FULL execution keys) ⇒ the filter PARTITIONS the matrix: no cell dropped, duplicated, or
///    mutated. A filter that pinned one cell, or leaked a neighbour, breaks the reconstruction.
#[test]
fn the_only_cell_filter_selects_exactly_that_cells_executions_and_fails_closed_on_an_unknown_name() {
    let manifest = manifest();
    let per_cell = (manifest.replicas * manifest.runs) as usize;

    // (a) + (c): every ratified cell, filtered, yields EXACTLY its own N×M executions, and the union across
    // all cells reconstructs the unfiltered enumeration.
    let mut reconstructed: Vec<String> = Vec::new();
    for cell in &manifest.cells {
        let out = list_cells_raw(Some(&cell.cell));
        assert!(
            out.status.success(),
            "`--list-cells --only-cell {}` must exit ZERO for a RATIFIED cell (offline, no cluster):\n{}{}",
            cell.cell,
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr)
        );
        let execs = parse_executions(&out.stdout);
        assert_eq!(
            execs.len(),
            per_cell,
            "`--only-cell {}` must enumerate EXACTLY replicas×runs = {per_cell} executions — a filter that \
             emitted the whole matrix (ignored the name) or fewer than N×M (collapsed the fan-out) is the \
             defect this guards; got {}",
            cell.cell,
            execs.len()
        );
        for e in &execs {
            assert_eq!(
                e.cell.cell, cell.cell,
                "`--only-cell {}` emitted an execution for a DIFFERENT cell `{}` — the filter selected the \
                 wrong rows",
                cell.cell, e.cell.cell
            );
        }
        reconstructed.extend(execs.iter().map(Execution::key));
    }
    reconstructed.sort();
    let mut unfiltered: Vec<String> = enumerated().iter().map(Execution::key).collect();
    unfiltered.sort();
    assert_eq!(
        reconstructed, unfiltered,
        "the union of every single-cell `--only-cell` enumeration must be BYTE-IDENTICAL (multiset of full \
         execution keys) to the unfiltered `--list-cells` — the filter must PARTITION the matrix, never drop, \
         duplicate, or mutate an execution"
    );

    // (b) FAIL-CLOSED: a name in NO cell must ABORT non-zero and NAME the miss — never enumerate zero
    // executions and silently measure nothing on a paid re-run (the M2 empty-run defect; a typo is a stop).
    let bogus = "no-such-cell-xyz";
    assert!(
        !manifest.cells.iter().any(|c| c.cell == bogus),
        "test bug: the bogus name accidentally matches a real cell"
    );
    let out = list_cells_raw(Some(bogus));
    assert!(
        !out.status.success(),
        "`--only-cell {bogus}` (a name in NO cell) must EXIT NON-ZERO — a targeted re-run against a typo that \
         enumerated zero executions would measure nothing while looking like success (M2 empty-run)"
    );
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(
        stderr.contains("matches no cell"),
        "the refusal must NAME the failure (`… matches no cell …`) so the operator sees a typo, not a silent \
         empty run; stderr: {stderr}"
    );
}

/// PROVES (**the manifest is held against the DESIGN, not against the runner**): every ratified parameter
/// the R2 design names is present in the matrix, and every pre-registration it contains is PHYSICS.
///
/// P0 MADE UN-REPEATABLE: without this, the equality test above is a MIRROR — commit a manifest that echoes
/// today's deficient runner and both halves agree, forever, about the wrong matrix. **A manifest checked
/// only against the artifact it was written from validates nothing** (CLAUDE.md rule 3, applied to a plan
/// instead of a schema).
///
/// The ratified parameters, each traced to the design:
///  * **N=3 × M=3** (D8) — DEBT-7 cannot close on a single draw.
///  * **the cpu=3 headroom tier** (D8, M11/M20) — two-thread probes (`log`, every session cell) demand ≈2
///    cores, so at cpu=2 the `expect=no` CONTROL sits EXACTLY ON THE BOUNDARY and is refused as CONTAMINATED.
///  * **an unquota'd `cpumax` spin cadence cell, per runtime** (D8/D11) — DEBT-7's coefficient must be the
///    UNQUOTA'D, CPU-derived spin `cycle_cost_ns`; no cell in the current matrix supplies it.
///  * **a `tcp-pod2pod-rt` FLOOR cell** (D7/D8) — *renaming a layer cell is not running a floor cell.* The
///    pod2pod LAYER needs a same-geometry FLOOR to stand on.
///  * **the two-pod session geometry, and the runc SINGLE-POD GEOMETRY CONTROL at the same quota** (D7) —
///    M9 kills the in-pod two-container geometry only under gVisor. Moving EVERY session cell to two pods
///    makes runc-vs-gVisor clean by making **pod-vs-ruler unattributable**: the CNI/veth hop is worth
///    ~10–30 µs and **its coefficient does not transfer across sandboxes** (under gVisor the packet goes
///    through the sentry's userspace netstack). With the control, `(runc 2-pod) − (runc 1-pod)` MEASURES the
///    CNI hop and `(gvisor 2-pod) − (runc 2-pod)` is a CLEAN sandbox delta. **The confound is removed, not
///    moved.**
///  * **M20's drop of `log` at the tight quota** — an independent second route to a fabricated D13 refutation.
///  * **D9's demand rule** — `yes ⇒ demand ≥ 1.5× quota`, `no ⇒ demand ≤ 0.5× quota`. Everything measured to
///    date is at demand = 2× quota; **the 1.0 boundary has never been measured.** A cpu=1 spin cell demands
///    exactly its quota — the CFS accounting boundary, where zero throttled periods is perfectly valid — and
///    the runner today pre-registers it `yes`, so the gate refuses it as THE NAIVE-CELL TRAP. `open` is
///    forbidden for spin. **The operator's only escape is to lie.**
///  * **backoff ⇒ `open`, always** (CLAUDE.md rule 6) — a parked loop's CPU demand IS D13's question, so it
///    is not a physical constant that may be pre-registered and gated. Gating it deletes the refutation.
#[test]
fn the_ratified_matrix_satisfies_every_parameter_the_design_ratified() {
    let manifest = manifest();
    let cells = &manifest.cells;

    assert_eq!(
        (manifest.replicas, manifest.runs),
        (3, 3),
        "D8 ratified N=3 pods × M=3 runs (cluster.yaml already provisions 3 measured nodes). DEBT-7 cannot \
         close on a SINGLE DRAW from a lottery S0.4 measured at 5.35× spread."
    );

    // ── FIND-2-4: THE DRIVER (the instrument) IS NOT EXEMPT FROM ITS OWN RULE. The busy-spinning pacer
    //    demands ~1 core; CLAUDE.md rule 4 needs ≥2× that for a "will not throttle" claim (1.5× was the
    //    original slip). It must ALSO be schedulable beside the largest co-scheduled subject on one node.
    let driver_mc = manifest
        .driver_cpu
        .strip_suffix('m')
        .and_then(|n| n.parse::<u64>().ok())
        .unwrap_or_else(|| {
            panic!(
                "driver_cpu must be a k8s millicpu string like \"2000m\"; got {:?}",
                manifest.driver_cpu
            )
        });
    const PACER_DEMAND_MC: u64 = 1000; // the harness pacer busy-spins one thread ⇒ ~1 core (D9).
    assert!(
        driver_mc >= 2 * PACER_DEMAND_MC,
        "driver_cpu = {} mc is LESS than 2× the ~{PACER_DEMAND_MC} mc pacer demand. The two-pod driver holds \
         the busy-spinning pacer, and a cell's instrument-integrity evidence is the answer to `did the PACER \
         itself throttle and manufacture this curve?`. CLAUDE.md rule 4 demands the instrument have HEADROOM \
         its own rule enforces on every other cell — 1.5× (the original value) is NOT 2×.",
        driver_mc
    );
    // Schedulability: the driver co-schedules with the two-pod SUBJECT on ONE node (anti-affinity forbids any
    // OTHER cell). The subject's request is its quota (Guaranteed) or its declared demand (a `cpu: max`
    // Burstable subject requests `demand_millicores`).
    let largest_two_pod_subject_mc = cells
        .iter()
        .filter(|c| c.geometry == "two-pod")
        .map(|c| match label_millicpu(&c.cpu) {
            Ok(Some(q)) => q,
            _ => c.demand_millicores, // `cpu: max` ⇒ Burstable ⇒ the pod requests its declared demand
        })
        .max()
        .expect("the matrix ratifies at least one two-pod cell");
    const NODE_ALLOCATABLE_MC: u64 = 3695; // c7g.xlarge (4 vCPU) minus kube/system reservations.
    assert!(
        driver_mc + largest_two_pod_subject_mc <= NODE_ALLOCATABLE_MC,
        "driver_cpu ({driver_mc} mc) + the largest two-pod subject request ({largest_two_pod_subject_mc} mc) \
         = {} mc exceeds a c7g.xlarge's ~{NODE_ALLOCATABLE_MC} mc allocatable. Both halves land on ONE node \
         (nodeSelector + anti-affinity); a driver that cannot be co-scheduled deadlocks the cell.",
        driver_mc + largest_two_pod_subject_mc
    );

    let mut names: Vec<&str> = cells.iter().map(|c| c.cell.as_str()).collect();
    names.sort_unstable();
    let unique = {
        let mut n = names.clone();
        n.dedup();
        n.len()
    };
    assert_eq!(
        unique,
        names.len(),
        "cell names must be unique — they key the facts file"
    );

    for cell in cells {
        let name = &cell.cell;
        assert!(
            ["runc", "gvisor"].contains(&cell.runtime.as_str()),
            "{name}: runtime must be runc|gvisor"
        );
        assert!(
            ["single-pod", "two-pod"].contains(&cell.geometry.as_str()),
            "{name}: geometry must be single-pod|two-pod"
        );
        assert!(
            ["spin", "backoff", "none"].contains(&cell.idle.as_str()),
            "{name}: idle must be spin|backoff|none"
        );
        assert!(
            !cell.metric.is_empty(),
            "{name}: a cell with no metric cannot be diffed"
        );
        assert!(
            cell.demand_millicores > 0,
            "{name}: a cell must DECLARE its CPU demand in milli-cores (D9) — the pre-registration is only \
             physics if the demand is known"
        );
        let quota = label_millicpu(&cell.cpu)
            .unwrap_or_else(|e| panic!("{name}: cpu must be `max` or a decimal CPU count: {e}"));

        // ★ THE DEMAND IS DERIVED FROM THE CODE — it is not a free declaration. ★
        //
        // Otherwise D9's rule below is trivially satisfiable by LYING: declare demand=2000 for a cpu=1 spin
        // cell and its `yes` pre-registration passes, while the cell still sits exactly on the CFS
        // accounting boundary and will be refused as the naive-cell trap — after the cluster is paid for.
        // The design reads the demand off the source: **the harness pacer busy-spins IN THE SAME THREAD as
        // `round_trip()`**, so a sweep probe wants ~1 core; `log` additionally spawns the node duty loop
        // (2 cores); a SINGLE-POD session cell holds the busy-spinning driver AND the node duty loop in one
        // cgroup (2 cores), while a TWO-POD session cell's measured pod holds only the node (1 core).
        // ★ BUCKET 3 (D9 RUNTIME-AWARE, L3C-4) ★ The derivation key is `(runtime, probe, geometry)`: gVisor's
        // SENTRY runs on the POD SLICE, so a gVisor CADENCE cell's real pod-slice demand carries the sentry tax
        // D9's single-thread model OMITS. The smoke MEASURED 1722 mc for the gVisor cadence class (runc 932),
        // ratified to 1750 (M4 headroom — tolerates a re-measure up to 2187). Only the cadence class was
        // measured, so every OTHER gVisor probe stays at the runc-derived demand (M4 skips the unmeasured
        // classes — direction-safe, since an under-declared demand only endangers `no`-with-quota cells). This
        // is the CONSEQUENCE that makes `gvisor-cpu3-cadence-spin` illegal (2×1750 > 3000) — see the drop test.
        //
        // ★ THE RATIO ★ A gVisor cadence cell left at 1000 mc FAILS this equality (1000 ≠ 1750) — and that is
        // the rule-7 bind that makes the M4 preflight refusal REAL: the smoke measured 1722 mc, and
        // `require_preflight` refuses the matrix when a declared demand is <0.8× the measured one (1000 <
        // 0.8×1722). Binding the ORACLE to 1750 here means the offline test and the venue tooth agree.
        let derived_demand = match (cell.runtime.as_str(), cell.probe.as_str(), cell.geometry.as_str()) {
            ("gvisor", "cadence", _) => 1750,
            (_, "log", _) => 2000,
            (_, "session", "single-pod") => 2000,
            (_, "session", "two-pod") => 1000,
            (_, "ring" | "framed" | "tcp" | "cadence" | "tcp-pod2pod", _) => 1000,
            (_, probe, _) => panic!(
                "{name}: unknown probe {probe:?}. A cell's CPU demand must be DERIVED FROM THE CODE and \
                 written into the design (D9) before the cell can pre-register anything — a demand nobody \
                 derived is a demand somebody guessed, and the pre-registration it justifies is not physics."
            ),
        };
        assert_eq!(
            cell.demand_millicores, derived_demand,
            "{name}: declared demand {} mc ≠ the demand DERIVED FROM THE CODE ({derived_demand} mc) for a \
             {}/{} cell. D9's `yes ⇒ demand ≥ 1.5× quota` rule is only a physics test if the demand is a \
             FACT about the binary; a freely-declared demand makes it a formality that any cell can pass by \
             writing a bigger number.",
            cell.demand_millicores, cell.probe, cell.geometry
        );

        match (cell.idle.as_str(), cell.expect_throttle.as_str()) {
            // ★ CLAUDE.md rule 6. A parked loop's demand is THE HYPOTHESIS, not a constant.
            ("backoff", "open") => {}
            ("backoff", other) => panic!(
                "{name}: a BACKOFF cell must pre-register `open`, not {other:?}. D13 PREDICTS a parked loop \
                 does not exhaust its quota — so a backoff cell that throttles is **D13 REFUTED**, the single \
                 most valuable result this matrix can produce. Gating it (`no` ⇒ refuse on contradiction) \
                 deletes the refutation as a fault, and the operator reads an empty ENVELOPE row and \
                 concludes `nothing to report` when the runtime's core assumption just broke."
            ),
            (_, "open") => panic!(
                "{name}: `open` is FORBIDDEN for a spin/none cell. There the expectation is PHYSICS (a \
                 busy-spin loop wants a whole core), so `open` is not honesty about an unknown — it is a BACK \
                 DOOR: label every suspicious spin cell `open` and the naive-cell trap never fires again."
            ),
            (_, "yes") => {
                let quota = quota.unwrap_or_else(|| {
                    panic!("{name}: an UNQUOTA'D cell cannot be throttled — it must pre-register `no`")
                });
                assert!(
                    cell.demand_millicores * 2 >= quota * 3,
                    "{name}: D9 — `yes` may only be pre-registered where throttling is PHYSICS: demand \
                     ({} mc) ≥ 1.5 × quota ({quota} mc). This cell sits at or below the CFS accounting \
                     BOUNDARY, where zero throttled periods is perfectly valid — the gate then refuses it as \
                     THE NAIVE-CELL TRAP, `open` is forbidden for spin, and **the operator's only escape is \
                     to lie.** Everything measured to date (docker 100/100; M9 284/296) is at demand = 2× \
                     quota; the 1.0 boundary has NEVER been measured.",
                    cell.demand_millicores
                );
            }
            (_, "no") => match quota {
                None => {} // no quota attached ⇒ nothing can throttle. Physics.
                Some(quota) => assert!(
                    cell.demand_millicores * 2 <= quota,
                    "{name}: D9 — `no` may only be pre-registered where NOT throttling is PHYSICS: demand \
                     ({} mc) ≤ 0.5 × quota ({quota} mc). A control that sits on the boundary is not a \
                     control: it will be refused as CONTAMINATED the first time the box breathes on it.",
                    cell.demand_millicores
                ),
            },
            (_, other) => panic!("{name}: expect_throttle must be yes|no|open, got {other:?}"),
        }

        if quota.is_none() {
            assert_eq!(
                cell.expect_throttle, "no",
                "{name}: a cell with NO QUOTA cannot throttle — it must pre-register `no`"
            );
        }
    }

    // ── The cpu=3 HEADROOM TIER (M11/M20): the runner's own `case` has a dead `3` branch that READS AS
    //    COVERAGE. Two-thread probes demand ≈2 cores, so at cpu=2 the `no` control sits on the boundary.
    assert!(
        cells.iter().any(|c| c.cpu == "3"),
        "the ratified cpu=3 HEADROOM TIER is missing. `log` and every session cell demand ≈2 cores (the \
         pacer busy-spins in the same thread as round_trip(); `log` additionally spawns the node duty loop), \
         so at cpu=2 the `expect=no` CONTROL sits EXACTLY on the CFS accounting boundary and will be refused \
         as CONTAMINATED. The runner's `case` already has a dead `3` branch — it reads as coverage and \
         generates nothing."
    );

    // ── DEBT-7's coefficient: the UNQUOTA'D, spin, cadence cell. Per runtime (D8), consumed for runc (D11).
    for runtime in ["runc", "gvisor"] {
        assert!(
            cells
                .iter()
                .any(|c| { c.runtime == runtime && c.cpu == "max" && c.probe == "cadence" && c.idle == "spin" }),
            "the ratified `{runtime}-cpumax-cadence-spin` cell is missing. The matrix's tiers are 2/1/0.5, so \
             NO CELL IS UNQUOTA'D — and DEBT-7's coefficient must be the UNQUOTA'D, CPU-derived spin \
             `cycle_cost_ns` (D11: quota'd, sentry-inclusive pod CPU publishes 3.26× where the truth is \
             1.63×). ~40 s of cluster time, zero code change."
        );
    }

    // ── The pod2pod FLOOR. *Renaming a layer cell is not running a floor cell.*
    assert!(
        cells.iter().any(|c| c.metric == "tcp-pod2pod-rt"),
        "the ratified `tcp-pod2pod-rt` FLOOR cell is missing. `TcpProbe` has NO external-peer mode — it binds \
         127.0.0.1:0 and spawns its echo child locally — so this cell does not exist and cannot be conjured \
         by renaming the session LAYER cell. Without it the pod2pod layer has no same-geometry floor to stand \
         on, which is the L1/L2/L3.1a gating discipline."
    );

    // ── The session geometry, and the CONTROL that makes it attributable (D7).
    for cell in cells.iter().filter(|c| c.probe == "session") {
        match cell.geometry.as_str() {
            "two-pod" => assert_eq!(
                cell.metric, "session-pod2pod-rt",
                "{}: a POD-TO-POD path must NOT be recorded under `session-tcp-rt` — that is the committed \
                 LOOPBACK baseline's id, and **the differ keys on `metric`**. It would be diffed against a \
                 curve from a different geometry.",
                cell.cell
            ),
            "single-pod" => assert_eq!(
                cell.metric, "session-tcp-rt",
                "{}: a single-pod session cell is the loopback geometry — the committed baseline's id.",
                cell.cell
            ),
            other => panic!("{}: unknown geometry {other:?}", cell.cell),
        }
    }
    assert!(
        cells
            .iter()
            .filter(|c| c.probe == "session" && c.runtime == "gvisor")
            .all(|c| c.geometry == "two-pod"),
        "every gVisor SESSION cell must be TWO PODS (M9, measured): under runsc a driver + node in one pod \
         land in ONE unlimited sandbox scope under ONE shared pod quota. The driver's CPU would silently eat \
         the node's budget AND the pacer itself would throttle — injecting coordinated omission directly into \
         the instrument. Those cells would have published confident, wrong numbers."
    );
    let two_pod_runc_quotas: Vec<&str> = cells
        .iter()
        .filter(|c| c.probe == "session" && c.runtime == "runc" && c.geometry == "two-pod")
        .map(|c| c.cpu.as_str())
        .collect();
    assert!(
        !two_pod_runc_quotas.is_empty(),
        "at least one runc TWO-POD session cell must exist, or `(gvisor 2-pod) − (runc 2-pod)` — the clean \
         sandbox delta — cannot be formed at all"
    );
    for quota in two_pod_runc_quotas {
        assert!(
            cells.iter().any(|c| {
                c.probe == "session" && c.runtime == "runc" && c.geometry == "single-pod" && c.cpu == quota
            }),
            "★ THE GEOMETRY CONTROL ★ — a runc SINGLE-POD session cell is missing at cpu={quota}, where a runc \
             TWO-POD session cell exists. M9 kills the one-pod geometry only under gVisor. Moving every \
             session cell to two pods makes runc-vs-gVisor clean by making POD-vs-RULER unattributable: the \
             CNI/veth hop is worth ~10–30 µs and its coefficient DOES NOT TRANSFER ACROSS SANDBOXES (under \
             gVisor the packet goes through the sentry's userspace netstack). With the control, \
             `(runc 2-pod) − (runc 1-pod)` MEASURES the CNI hop and `(gvisor 2-pod) − (runc 2-pod)` is a CLEAN \
             sandbox delta. Cost: 3 cells. The confound is REMOVED, not MOVED."
        );
    }

    // ── M20: the tight-quota in-process cells are RATIFIED DROPPED.
    let tight_log: Vec<&str> = cells
        .iter()
        .filter(|c| c.probe == "log" && label_millicpu(&c.cpu).ok().flatten().is_some_and(|q| q <= 1000))
        .map(|c| c.cell.as_str())
        .collect();
    assert!(
        tight_log.is_empty(),
        "M20 ratified the DROP of the tight-quota in-process cells, and these are still ratified in the \
         manifest: {tight_log:?}. The `log` probe spawns the node duty loop IN THE SAME CGROUP as the \
         busy-spinning pacer (demand ≈2 cores), so under a ≤1.0 quota the PACER throttles — coordinated \
         omission injected directly into the instrument — and a backoff cell that 'throttled' is then an \
         independent SECOND route to a fabricated D13 refutation."
    );

    // ── Every cell must be reachable by the gate's own vocabulary (a cell nobody can verify is not a cell).
    let by_runtime: BTreeMap<&str, usize> = cells.iter().fold(BTreeMap::new(), |mut acc, c| {
        *acc.entry(c.runtime.as_str()).or_default() += 1;
        acc
    });
    assert!(
        by_runtime.get("runc").copied().unwrap_or_default() > 0
            && by_runtime.get("gvisor").copied().unwrap_or_default() > 0,
        "the matrix must contain BOTH runtimes — hypothesis (b) is decided by comparing them: {by_runtime:?}"
    );
}

/// The global default grid `run-matrix.sh` sweeps when a cell declares no `rates` of its own.
const GLOBAL_DEFAULT_RATES: &str = "5000,10000,50000,100000";

/// Every `.yaml` the runner rendered for one execution key, concatenated (subject + peer). Exactly ONE
/// `floor` command lives across the pair, so a single `--rates` token appears.
fn rendered_manifests_for(dir: &Path, key: &str) -> String {
    let mut text = String::new();
    for suffix in [".subject.yaml", ".peer.yaml"] {
        if let Ok(t) = std::fs::read_to_string(dir.join(format!("{key}{suffix}"))) {
            text.push_str(&t);
        }
    }
    text
}

/// PROVES (**★ CLAUDE.md rule 7 / FIND-4.7-3 ★**): the runner actually RENDERS each cell's ratified
/// per-cell `rates` into the `floor` command it will RUN — not merely echoes it in `--list-cells`.
///
/// `--list-cells` reflects `matrix.json` by construction, so the equality test above proves the enumeration
/// CARRIES the field; it does NOT prove the runner USES it. This renders the actual manifests (pure — no
/// cluster, no image, no kubectl) and asserts the `floor` command a cell will sweep with carries EXACTLY its
/// effective grid: its own `rates` when the matrix ratified one, else the global default. *"The plan says a
/// cell sweeps grid X" and "the runner sweeps grid X" are two different facts* — this checks them against
/// each other, so a per-cell grid that never reaches `floor_command` cannot pass as an enforced parameter.
///
/// ANTI-FAKE: it also asserts the two CONVERSES — (1) the `500000` anchor (present ONLY in a per-cell grid;
/// the global default stops at 100000) NEVER reaches a quota'd cell (`500000` under a ≤1.0-CPU quota is
/// Unsustainable by construction — the M2 defect that produced the low grid); and (2) a SUB-FLOOR anchor
/// (below the `5000` campaign floor) reaches ONLY a `backoff`/`open` cell (B′ parked-node insurance) OR a
/// QUOTA'D cell (`cpu != "max"`). Both would otherwise come back as an empty curve on the paid cluster; here
/// they fail offline.
///
/// ★ RULE 1b — WHY THE SUB-FLOOR GUARD WAS RELAXED (L3C-4 BUCKET 2, operator-approved). ★
///  * (a) ORIGINAL premise: "a sub-floor anchor is the D13 parked-node insurance, `backoff`/`open` ONLY — a
///    spin/none cell has no parked node, so a rate below the campaign floor there is nonsense."
///  * (b) What CHANGED: BUCKET 2's MEASUREMENT invalidated that premise for QUOTA'D cells. A tight quota plus
///    the gVisor netstack can push a cell's sustainable ceiling BELOW the campaign floor (gVisor cpu=0.5
///    session C≈558; tcp C≈3947), so its low anchors are the ONLY sustainable rates — not a fake.
///  * (c) The NEW, TIGHTER binding: the low-anchor domain is now bound harder than this guard ever bound it —
///    by the CEILING-PREFLIGHT TOOTH (`2×min(rates) ≤ C` vs the smoke-measured ceiling —
///    `the_ceiling_preflight_tooth_…` + the offline `every_ratified_gvisor_cpu05_lowest_anchor_…`) and by the
///    exact-rates table (`the_bucket2_bucket3_ratified_rates_…`), which together pin every quota'd sweep
///    cell's anchors to the DESIGN and to the MEASURED ceilings.
///  * (d) The `cpu: max` restriction STAYS: an unquota'd spin/none cell has a high ceiling, so a sub-floor
///    anchor there is still nonsense and is still refused.
#[test]
fn the_runner_renders_each_cells_ratified_per_cell_rates_into_its_floor_command() {
    let manifest = manifest();
    let dir = std::env::temp_dir().join(format!("l3c-render-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);

    let script = deploy_dir().join("run-matrix.sh");
    let output = Command::new("bash")
        .arg(&script)
        .arg("--render-manifests")
        .arg(&dir)
        .env_remove("IMAGE")
        .env_remove("RATES")
        .output()
        .expect("bash must be invocable");
    assert!(
        output.status.success(),
        "`run-matrix.sh --render-manifests` must succeed (pure: no cluster, no image, no kubectl):\n{}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );

    for cell in &manifest.cells {
        // `cadence` sweeps no rates (it uses `--duration`), so it carries no `--rates` to check.
        if cell.probe == "cadence" {
            continue;
        }
        let key = format!("{}-n1-r1", cell.cell);
        let rendered = rendered_manifests_for(&dir, &key);
        assert!(
            !rendered.is_empty(),
            "no manifest was rendered for {key} — the runner did not enumerate a cell the matrix ratifies"
        );
        let expected = cell.rates.clone().unwrap_or_else(|| GLOBAL_DEFAULT_RATES.to_string());
        assert!(
            rendered.contains(&format!("--rates {expected}")),
            "cell `{}` must render `--rates {expected}` into its floor command (its ratified per-cell grid \
             when it has one, else the global default), but did not. A per-cell `rates` that `--list-cells` \
             echoes but `floor_command` never uses is an UNENFORCED plan parameter (rule 7).\nrendered:\n{rendered}",
            cell.cell
        );
        // ANTI-FAKE / M2: the 500k anchor may ride ONLY a `cpu: max` (Burstable, unquota'd) cell.
        if rendered.contains("500000") {
            assert_eq!(
                cell.cpu, "max",
                "cell `{}` renders the 500000 anchor but is NOT `cpu: max` — 500k under a quota is \
                 Unsustainable by construction (the M2 defect), so a per-cell grid with 500k must never reach \
                 a quota'd cell",
                cell.cell
            );
        }
        // ANTI-FAKE (B′ + BUCKET 2): a SUB-CAMPAIGN-FLOOR anchor (< 5000) is legitimate in exactly two cases —
        // (i) a `backoff`/`open` cell, where it is the D13 PARKED-NODE insurance, and (ii) a QUOTA'D cell
        // (`cpu != "max"`), where a tight quota can push the sustainable ceiling BELOW the campaign floor
        // (gVisor cpu=0.5 session C≈558), making the low anchors the ONLY sustainable rates (BUCKET 2). On a
        // cpu:max spin/none cell it is still nonsense (high ceiling ⇒ a low point just inflates cost), so the
        // cpu:max restriction stays — see the rule-1b record in this test's docstring. The `2×min ≤ C`
        // relationship is bound by the ceiling-preflight tooth, not here.
        for rate in expected.split(',').filter_map(|r| r.trim().parse::<u64>().ok()) {
            if rate < 5000 {
                assert!(
                    cell.idle == "backoff" || cell.expect_throttle == "open" || cell.cpu != "max",
                    "cell `{}` renders the sub-floor anchor {rate} but is an UNQUOTA'D (`cpu: max`) spin/none \
                     cell — a rate below the campaign floor (5000) belongs on a `backoff`/`open` cell (B′ \
                     parked-node insurance) or a QUOTA'D cell (whose ceiling a tight quota can push below the \
                     floor, BUCKET 2). On an unquota'd high-ceiling cell it is nonsense — a slow low point that \
                     inflates the matrix cost for nothing.",
                    cell.cell
                );
            }
        }
    }

    let _ = std::fs::remove_dir_all(&dir);
}

// ─── BUCKET 2 / BUCKET 3 (L3C-4) — the smoke-calibrated anchors, the runtime-aware demand, the drop ────

/// The RATIFIED per-cell rate grids (L3C-4-FIX-DESIGN "★ RATIFIED #2/#3 VALUES ★" table). Every entry is a
/// rule-7 ratified parameter: the smoke MEASURED the gVisor cpu=0.5 ceilings and the operator ratified these
/// anchors from them, so matrix.json must carry them EXACTLY — not a free grid the runner happens to echo.
const RATIFIED_RATES: &[(&str, &str)] = &[
    ("gvisor-cpu05-tcp", "500,1000,2000,5000"),
    ("gvisor-cpu05-tcp-pod2pod", "500,1000,2000,5000"),
    ("gvisor-cpu05-session2pod-spin", "100,250,5000"),
    // ★ L3C-4 ceiling-fix RE-ANCHOR — the GATED backoff cells (in SMOKE_CELLS) carry a 250 lowest; the UNGATED
    // ones keep 500. ★ AUTHENTICATED from the b821849 raw floor.logs ([E:smoke-06]; design § THE gVISOR DEEP-PARK
    // CEILING): the ~1072 backoff ceiling is gVisor-DRIVEN DEEP-PARK (C ≈ 1/park_max), STABLE across both smokes
    // — a ~36× CROSS-RUNTIME split (runc cpu05 two-pod backoff is SHALLOW C ≈ 38,741; runc cpu1 one-pod ≈ 52,644;
    // SAME quota+geometry+idle, only the runtime differs). It is NOT bistable and NOT a ~45× same-cell swing —
    // that was a MISATTRIBUTION (the 4-point curve belongs to a DIFFERENT cell), now a DISCLOSED OPEN HYPOTHESIS:
    // never observed, never asserted. ★ ONE UNIFORM RE-ANCHOR RULE (PREFLIGHT MEMBERSHIP): every gated backoff
    // cell carries a 250-lowest — cross-runtime COMPARABILITY where a twin exists, OPEN-HYPOTHESIS INSURANCE
    // everywhere. ★
    //  * `gvisor-cpu05-session2pod-backoff` — the 250 LOWEST is REAL deep-park margin (2×500 = 1000 vs C ≈ 1072
    //    is only ~7%, no margin), AND the grid is TRIMMED to `250,500,5000` — ONE above-ceiling anchor, the
    //    bucket-2 rule its spin sibling `100,250,5000` already followed. The pre-trim FOUR above-ceiling anchors
    //    (10000/50000/100000) are CEILING-BOUND at the deep-park C, so the sweep ran ~82 min and TIMED OUT the
    //    1500 s pod (the B′ MATRIX TIMEOUT, FACT B — 9/9 died); post-trim ≈ 570 s ≪ 1500. See the split-variance
    //    oracle (`the_split_variance_tooth_admits_the_trimmed_b_prime_grid_but_refuses_the_pre_trim`) below.
    //  * `runc-cpu05-session2pod-backoff` — LEG 1 (comparability): shares its low anchors `250,500,5000` with the
    //    (now-trimmed) gVisor twin, so the ~36× runtime split is measured on IDENTICAL inputs. Its own ceiling is
    //    shallow (~38,741) so its high anchors are cheap (fit in time) — it keeps the full grid; not deep-park
    //    margin.
    //  * `runc-cpu1-session1pod-backoff` — LEG 2 ALONE (insurance, LOAD-BEARING, not a hedge): its comparability
    //    leg is VACUOUS — single-pod session is runc-only (M9), no gVisor twin, and the quota-matched
    //    `runc-cpu1-session2pod-backoff` kept 500. Since bistability is a DISCLOSED OPEN HYPOTHESIS, a runc
    //    deep-park draw is NOT ruled out (~3 shallow draws ≠ proof of impossibility); a future deep-park draw
    //    records C ≈ 1072 and a 500-lowest is back at ~7% — the exact false-refusal Option 1 prevents. Without
    //    leg 2, this cell's 250 is unjustified.
    //  * The `cpu1-session2pod` pair (`runc` + `gvisor`) is NOT in SMOKE_CELLS ⇒ no measured ceiling ⇒ the
    //    preflight's skip-if-unmeasured never touches them ⇒ they KEEP 500 (which sustained twice — the B′
    //    result), bound in the render/enumeration tests, not in this ceiling-anchored table.
    // Each gated cell is gated against its OWN idle-keyed `…|backoff` slot, never the spin `…|spin`=558.
    // (gVisor B′ is TRIMMED to 250,500,5000 — the B′ MATRIX TIMEOUT fix; the runc twins keep the full grid.)
    ("gvisor-cpu05-session2pod-backoff", "250,500,5000"),
    ("gvisor-cpu05-ring", "1000,5000,10000,50000,100000"),
    ("runc-cpu05-ring", "1000,5000,10000,50000,100000"),
    ("runc-cpu05-tcp", "500,1000,2000,5000,10000,50000,100000"),
    ("runc-cpu05-tcp-pod2pod", "500,1000,2000,5000,10000,50000,100000"),
    ("runc-cpu05-session2pod-spin", "250,5000,10000,50000,100000"),
    // The other two GATED backoff cells (in SMOKE_CELLS), per the UNIFORM 250-lowest rule above: `runc-cpu05` on
    // LEG 1 (cross-runtime comparability with its gVisor twin) and `runc-cpu1-session1pod` on LEG 2 ALONE
    // (open-hypothesis insurance — no gVisor twin, single-pod session is runc-only per M9). The ungated
    // `runc-cpu1-session2pod-backoff` + `gvisor-cpu1-session2pod-backoff` KEEP 500 (not in SMOKE_CELLS) and are
    // deliberately NOT here.
    ("runc-cpu05-session2pod-backoff", "250,500,5000,10000,50000,100000"),
    ("runc-cpu1-session1pod-backoff", "250,500,5000,10000,50000,100000"),
];

/// The gVisor cpu=0.5 per-(class, IDLE) ceilings the SMOKE MEASURED as STABLE achieved-at-invalid figures
/// (`max(achieved_ops_per_sec over RUN INVALID)`, L3C-4 #70; the `*.failed.log` RUN INVALID achieved, claims
/// 1-3, smoke f3f2e98). Keyed BY CELL NAME (which carries the idle axis), so these are the SPIN/tcp `…|spin` /
/// `…|none` slots — DISTINCT from any `…|backoff` slot (the L3C-4 idle-key fix; the offline mirror of
/// `require_preflight`'s now idle-keyed `runtime|probe|geometry|cpu|IDLE` ceiling tooth). ★ The BACKOFF ceiling
/// is DELIBERATELY ABSENT here: it is RUNTIME-SPLIT (gVisor deep-park ~1072 vs runc shallow ~38-52k, a ~36×
/// cross-runtime gap — [E:smoke-06]; design § THE gVISOR DEEP-PARK CEILING), and the gVisor deep-park value is a
/// DISCLOSED gVisor-driven finding (not runtime-independent, and NOT the refuted "bistability" swing) — not a
/// ratified constant, so hardcoding it would fabricate a fixed ceiling. The backoff cell's soundness is asserted
/// STRUCTURALLY instead — see `the_backoff_session_cell_resolves_its_own_idle_keyed_ceiling_slot_not_the_spins`.
/// This mirror checks the ratified anchors against the STABLE spin/tcp ceilings only.
const GVISOR_CPU05_CEILINGS: &[(&str, u64)] = &[
    ("gvisor-cpu05-tcp", 3947),
    ("gvisor-cpu05-tcp-pod2pod", 4642),
    ("gvisor-cpu05-session2pod-spin", 558),
];

/// The campaign's offered-rate floor (below it a rate is a below-ceiling sustainability anchor or B′ parked
/// insurance, never a mainline point). Mirrors the `5000` the render guard uses.
const CAMPAIGN_FLOOR: u64 = 5000;

/// The matrix's per-cell sample ceiling (`--n`) — `run-matrix.sh:75` `SAMPLES="${SAMPLES:-3000000}"`.
const MATRIX_SAMPLES: u64 = 3_000_000;

/// The floor-sweep pod's wall-clock cap — `run-matrix.sh:601` `wait_pod_phase … "$POD_DEADLINE_SECONDS"
/// Succeeded`, whose value flows from the shared `POD_DEADLINE_SECONDS` (`:81`, default 1500 — the literal is
/// no longer beside the tooth, so the cap and the budget it feeds cannot drift). A cell whose sweep exceeds
/// this TIMES OUT (the B′ FACT B: all 9 runs died).
const POD_SWEEP_CAP_SECS: u64 = 1500;

/// The gVisor cpu=0.5 session2pod BACKOFF deep-park ceiling C (design § THE B′ MATRIX TIMEOUT / FACT B,
/// [E:smoke-06]): the parked node cannot answer faster than ~1109 ops/s, so a high OFFERED rate's ACHIEVED rate
/// is capped at C — the CEILING-BOUND regime the split model charges at `2×n(r)/C`. (The exact draw varies
/// ~1071-1109 between N=1 smokes; the verdicts below hold across that whole range by wide margins — C is a
/// comparand for a TIME budget, not a gated tail, so its N=1 wobble is immaterial.)
const GVISOR_DEEP_PARK_CEILING: u64 = 1109;

/// The sweep-time tooth's BUDGET: the pod cap minus a ~100 s fixed overhead (pod schedule + image start +
/// connect), per the architect's split-variance model. `run-matrix.sh`'s tooth REFUSES a cell whose modelled
/// sweep exceeds this.
const SWEEP_BUDGET_SECS: f64 = POD_SWEEP_CAP_SECS as f64 - 100.0;

/// The SPLIT-VARIANCE modelled sweep seconds for `grid` at ceiling `c` (design § THE B′ MATRIX TIMEOUT, the
/// architect's model that replaced the mis-modelled flat ½ tooth):
///  * a RATE-BOUND anchor (`r ≤ c/2`) paces DETERMINISTICALLY at `n(r)/r` — NO margin (the pacer sets the rate).
///  * a CEILING-BOUND anchor (`r > c/2`) is charged `2 × n(r)/c` — the 2× is the variance margin (the deep-park
///    ceiling can HALVE between N=1 runs, so budget for the worse draw).
///
/// `n(r)` is the DEBT-4 per-rate budget `samples_for_rate(r, MATRIX_SAMPLES)`. This is the arithmetic
/// `run-matrix.sh`'s sweep-time preflight tooth enforces (`run-matrix.sh:867` `wall += n_r / r`,
/// `:870` `wall += 2 * (n_r / ceiling)`); the tests below are its OFFLINE mirror.
///
/// INT-vs-FLOAT (verdict-level, not bit-exact): the runtime tooth is bash INTEGER — each term is FLOORED
/// (`:853` self-describes as "Integer-exact") — while this mirror is `f64`. Per anchor the float is an
/// UPPER BOUND on the integer (`n/r ≥ ⌊n/r⌋`; `2·n/c ≥ 2·⌊n/c⌋` since `⌊n/c⌋ ≤ n/c`), so their per-anchor
/// gap is `< 2 s` and the mirror's TOTAL is `≥` the tooth's. Hence a float ADMIT (`≤ budget`) is
/// CONSERVATIVE — the smaller integer projection admits too, never the reverse — and every REFUSE asserted
/// below clears the budget by thousands of seconds (pre-trim B′ ≈ 9227 s float / 9224 s int vs the 1400 s
/// budget), far past that sub-2 s/anchor gap. So the verdict is identical on every ratified cell; the
/// integer projection was reconciled anchor-for-anchor with the tooth's author (rule 8).
fn sweep_wall_secs_split(grid: &[u64], c: u64) -> f64 {
    grid.iter()
        .map(|&r| {
            let n = samples_for_rate(r, MATRIX_SAMPLES) as f64;
            if r <= c / 2 {
                n / r as f64 // rate-bound: deterministic pacing, no margin.
            } else {
                2.0 * n / c as f64 // ceiling-bound: 2× variance margin (C may halve).
            }
        })
        .sum()
}

/// Parse a `rates` CSV into ascending `u64`s (panics on a malformed grid — a ratified grid must be numbers).
fn parse_rates(name: &str, csv: &str) -> Vec<u64> {
    csv.split(',')
        .map(|r| {
            r.trim()
                .parse::<u64>()
                .unwrap_or_else(|e| panic!("{name}: rate {r:?} is not a u64: {e}"))
        })
        .collect()
}

/// The cells whose `rates` I look up by name.
fn cells_by_name(m: &Manifest) -> BTreeMap<&str, &Cell> {
    m.cells.iter().map(|c| (c.cell.as_str(), c)).collect()
}

/// PROVES the BUCKET 2/3 anchors in matrix.json EXACTLY equal the ratified design table (rule 7). A
/// smoke-calibrated anchor is a ratified parameter; a matrix that drifts from the table is a plan the code no
/// longer implements.
///
/// ★ THE RATIO ★ A single wrong rate (a dropped `500`, a `250` that became `500`) turns this RED. This binds
/// the DESIGN's numbers to the artifact — the existing render test only proves matrix.json agrees with the
/// runner, which is a mirror if nothing checks matrix.json against the design.
#[test]
fn the_bucket2_bucket3_ratified_rates_equal_the_design_table() {
    let m = manifest();
    let by_name = cells_by_name(&m);
    for (name, rates) in RATIFIED_RATES {
        let cell = by_name
            .get(name)
            .unwrap_or_else(|| panic!("the ratified cell `{name}` is missing from matrix.json"));
        assert_eq!(
            cell.rates.as_deref(),
            Some(*rates),
            "cell `{name}`: rates must EXACTLY match the L3C-4 ratified table (`{rates}`). The smoke-calibrated \
             anchors are a rule-7 ratified parameter (the operator ratified them from the measured ceilings), \
             not a grid the runner may carry freely."
        );
    }
}

/// PROVES every gVisor cpu=0.5 SWEEP cell carries the one above-ceiling RECORD anchor (`max(rates) ≥ 5000`) —
/// the design's disclosed anchor whose achieved throughput IS the measured ceiling (the D4 throughput half +
/// the D17 shed record).
///
/// ★ THE RATIO ★ A gVisor cpu=0.5 sweep cell whose grid tops out below 5000 has NO above-ceiling anchor, so
/// the campaign records no ceiling for it ⇒ RED.
#[test]
fn every_gvisor_cpu05_sweep_cell_carries_the_above_ceiling_record_anchor() {
    let m = manifest();
    for c in &m.cells {
        if c.runtime == "gvisor" && c.cpu == "0.5" && c.probe != "cadence" {
            let rates = c.rates.as_deref().unwrap_or_else(|| {
                panic!(
                    "gVisor cpu=0.5 sweep cell `{}` must carry a ratified per-cell grid",
                    c.cell
                )
            });
            let max = *parse_rates(&c.cell, rates).iter().max().expect("a grid is non-empty");
            assert!(
                max >= CAMPAIGN_FLOOR,
                "cell `{}`: max(rates)={max} < {CAMPAIGN_FLOOR} — every gVisor cpu=0.5 sweep cell must carry \
                 the ONE above-ceiling record anchor (≥{CAMPAIGN_FLOOR}), whose achieved throughput IS the \
                 measured ceiling (D4 throughput + the D17 shed record).",
                c.cell
            );
        }
    }
}

/// PROVES (the OFFLINE ceiling tooth, rule 3b) each ratified gVisor cpu=0.5 anchor sits at or below HALF its
/// class's SMOKE-MEASURED ceiling: `2 × min(rates) ≤ C`. This is the SAME inequality `require_preflight` will
/// enforce at re-smoke, checked here offline against the measured ceilings (claim 11) — so a boundary anchor
/// that would flake on the paid cluster fails here first.
///
/// ★ THE RATIO ★ If a ratified low anchor exceeded C/2 (e.g. session-spin's min at 500 > 558/2=279), the box's
/// N=1 ceiling variance would make it Unsustainable and the curve would come back empty ⇒ RED. This is why
/// the design rejected 500 for the spin cell and chose 100/250.
#[test]
fn every_ratified_gvisor_cpu05_lowest_anchor_stays_at_or_below_half_the_measured_ceiling() {
    let m = manifest();
    let by_name = cells_by_name(&m);
    for (name, ceiling) in GVISOR_CPU05_CEILINGS {
        let cell = by_name
            .get(name)
            .unwrap_or_else(|| panic!("the ceiling-bound cell `{name}` is missing from matrix.json"));
        let rates = cell
            .rates
            .as_deref()
            .unwrap_or_else(|| panic!("cell `{name}` must carry its ratified grid for the ceiling check"));
        let min = *parse_rates(name, rates).iter().min().expect("a grid is non-empty");
        assert!(
            2 * min <= *ceiling,
            "cell `{name}`: 2 × min(rates) = {} exceeds the smoke-measured ceiling C = {ceiling}. The lowest \
             anchor sits above C/2, so under N=1 cross-box ceiling variance it will go Unsustainable and the \
             curve comes back EMPTY — `require_preflight` will REFUSE it at re-smoke. Ratified anchors are \
             capped at C/2 for exactly this reason.",
            2 * min
        );
    }
}

/// PROVES the BUCKET 3 consequence: `gvisor-cpu3-cadence-spin` is DROPPED, and `runc-cpu3-cadence-spin`
/// REMAINS to carry the cpu=3 headroom tier.
///
/// With the runtime-aware demand (1750 mc), the gVisor cpu=3 cadence cell is ILLEGAL — `no ⇒ demand ≤
/// 0.5×quota` gives 2×1750 = 3500 > 3000, unschedulable at the 2× margin on a 4-vCPU node (the disclosed gap:
/// "does quota ATTACHMENT alone cost under gVisor when not binding?" — unanswerable here, needs quota ≥3500m).
/// The runc cadence cells stay at 1000 mc (measured 932), so the runc cpu=3 cell is legal and KEEPS the tier.
///
/// ★ THE RATIO ★ If the gVisor cell were left in, the runtime-aware demand (1750) would make the existing D9
/// `no`-legality assertion refuse it (3500 > 3000) — this test makes the DROP a positive requirement so the
/// cell cannot be re-added, and confirms the cpu=3 tier still stands on the runc cell alone.
#[test]
fn the_gvisor_cpu3_cadence_cell_is_dropped_and_the_runc_cpu3_tier_remains() {
    let m = manifest();
    assert!(
        !m.cells.iter().any(|c| c.cell == "gvisor-cpu3-cadence-spin"),
        "gvisor-cpu3-cadence-spin must be DROPPED (BUCKET 3): with the runtime-aware demand of 1750 mc, \
         2×1750 = 3500 > 3000 = its cpu=3 quota, so `no ⇒ demand ≤ 0.5×quota` is violated and the cell is \
         illegal. Do NOT soften the 2× rule to keep it (rule 1b) — the covariate is a disclosed gap."
    );
    assert!(
        m.cells.iter().any(|c| c.cell == "runc-cpu3-cadence-spin"),
        "runc-cpu3-cadence-spin must REMAIN: runc cadence stays 1000 mc (measured 932; 2×1000 ≤ 3000 ✓), so \
         it is legal and carries the cpu=3 HEADROOM TIER after the gVisor cpu=3 drop."
    );
    assert!(
        m.cells.iter().any(|c| c.cpu == "3"),
        "the cpu=3 headroom tier must SURVIVE the gVisor drop — runc-cpu3-cadence-spin carries it, so the \
         existing `any(cpu==3)` tier assertion is still satisfied by the runc cell alone."
    );
}

/// PROVES the CEILING-PREFLIGHT tooth (BUCKET 2, the M4 mirror / rule 7) is wired and correct OFFLINE: the
/// REAL `require_preflight` REFUSES a quota'd cell whose `2 × min(rates)` exceeds its class's smoke-measured
/// ceiling C and ACCEPTS one at or below it. Executes the self-checking `ceiling-preflight.sh`, which SOURCES
/// the real `require_preflight` from `run-matrix.sh` and drives it with a synthetic receipt + matrix — rule 3
/// (the real function on real bytes, not a re-implemented mirror), the pattern of `l3c_smoke_windowed_field`.
///
/// ★ THE RATIO ★ A regression that drops the ceiling tooth, or changes the receipt field (`measured_ceiling`)
/// or the class key (`runtime|probe|geometry|cpu`) so the lookup silently misses, makes the REFUSE arm ACCEPT
/// ⇒ the script exits non-zero ⇒ this test goes RED. The offline mirror above binds the COMMITTED anchors to
/// the KNOWN ceilings; this binds the RUNTIME tooth to WHATEVER ceiling the next smoke measures.
#[test]
fn the_ceiling_preflight_tooth_refuses_a_lowest_anchor_above_half_the_measured_ceiling() {
    let script = deploy_dir().join("tests/ceiling-preflight.sh");
    let output = Command::new("bash")
        .arg(&script)
        .output()
        .expect("bash must be invocable to run the ceiling-preflight proof");
    let printed = format!(
        "{}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(
        output.status.success(),
        "the ceiling-preflight tooth proof ({}) must exit 0. It SOURCES the real `require_preflight` and \
         proves the CEILING tooth REFUSES a cell whose `2 × min(rates)` exceeds its class's smoke-measured \
         ceiling and ACCEPTS one at or below it. A non-zero exit means the tooth regressed, or the receipt \
         schema (`measured_ceiling`, keyed `runtime|probe|geometry|cpu|idle`) drifted so the lookup misses and \
         a below-ceiling-unsustainable grid would sail onto the paid cluster and come back EMPTY.\n{printed}",
        script.display()
    );
}

/// PROVES (rule 7, the L3C-4 IDLE-KEY) — INDEPENDENT of impl's `ceiling-preflight.sh`: the ceiling class key is
/// IDLE-KEYED in BOTH the smoke RECORD (`smoke.sh`) and the run-matrix LOOKUP (`require_preflight`'s `qclass`),
/// while the M4 DEMAND key stays 3-part `runtime|probe|geometry`. This binds the ratified KEY FORMAT to the
/// committed harness by reading its source directly — the offline complement to the behavioral idle-axis arm in
/// `ceiling-preflight.sh` (which the test above runs). The two together are belt-and-suspenders: a structural
/// bind here + a behavioral revert-trap there.
///
/// ★ THE RATIO ★ The whole L3C-4 ceiling fix is: the gVisor BACKOFF cell's sustainable ceiling (gVisor-driven
/// deep-park ~1072, [E:smoke-06]) is NOT its SPIN ceiling (558) — so the ceiling class MUST include the idle
/// axis, or the spin 558 gates the backoff cell and its re-anchored grid comes back EMPTY (the M2 defect). Drop
/// `|${idle}` from
/// `qclass` (the revert) and clause (1) RED-s. The record key must match the lookup key or the lookup silently
/// misses (`// "none"` ⇒ SKIP ⇒ admit, RC8) — clause (2). And idle-keying the DEMAND key (the opposite
/// over-correction — demand is measured ONCE per class, not per idle) RED-s clause (3): the ratified asymmetry.
#[test]
fn the_ceiling_class_key_is_idle_keyed_in_record_and_lookup_but_the_demand_key_is_not() {
    let run_matrix =
        std::fs::read_to_string(deploy_dir().join("run-matrix.sh")).expect("run-matrix.sh must be committed");
    let smoke = std::fs::read_to_string(deploy_dir().join("smoke.sh")).expect("smoke.sh must be committed");
    // Normalize whitespace so the bind is robust to reformatting but exact on the key COMPONENTS.
    let squash = |s: &str| s.chars().filter(|c| !c.is_whitespace()).collect::<String>();
    let run_matrix_sq = squash(&run_matrix);
    let smoke_sq = squash(&smoke);

    // (1) LOOKUP — require_preflight's `qclass` is idle-keyed (`runtime|probe|geometry|cpu|idle`).
    assert!(
        run_matrix_sq.contains(r#"qclass="${runtime}|${probe}|${geometry}|${cpu}|${idle}""#),
        "run-matrix.sh's require_preflight must build the ceiling class key IDLE-KEYED \
         (`runtime|probe|geometry|cpu|idle`), or the spin ceiling (558) gates the backoff cell (2×500 > 558) — \
         the M2 defect the L3C-4 idle-key fix removed. Found qclass line: {:?}",
        run_matrix.lines().map(str::trim).find(|l| l.contains("qclass="))
    );

    // (2) RECORD — smoke.sh writes the measured ceiling under the SAME idle-keyed class (`…|cpu|idle`), so the
    //     lookup finds it. A record/lookup key mismatch ⇒ `// "none"` ⇒ SKIP ⇒ admit (RC8: an absent slot must
    //     never read as "no ceiling to enforce").
    assert!(
        smoke_sq.contains(r#"|${probe}|${geometry}|${cpu}|${idle}""#),
        "smoke.sh must RECORD the ceiling under the SAME idle-keyed class (`…|cpu|idle`) require_preflight reads \
         — else the lookup misses and the ceiling gate silently skips."
    );

    // (3) DEMAND — the M4 demand key stays 3-part `runtime|probe|geometry` (the ratified asymmetry: demand is
    //     measured ONCE per class, not per idle). The trailing `"` after `${geometry}` disambiguates it from the
    //     5-part ceiling key (whose `${geometry}` is followed by `|${cpu}`).
    assert!(
        smoke_sq.contains(r#"class="${honest_runtime}|${probe}|${geometry}""#),
        "smoke.sh's M4 DEMAND key must stay 3-part `runtime|probe|geometry` (NOT idle-keyed) — the ratified \
         asymmetry. Idle-keying it fragments the demand slots so the demand lookup misses."
    );
}

/// PROVES (rule 7, the L3C-4 IDLE-KEY consequence — the VALUE-FREE structural bind, endorsed by impl): the
/// gVisor cpu=0.5 session2pod SPIN and BACKOFF cells resolve to DISTINCT idle-keyed ceiling classes
/// (`runtime|probe|geometry|cpu|idle`), so `require_preflight` gates the backoff cell against its OWN
/// `…|backoff` ceiling, NEVER the spin's `…|spin` (558) that refused its old 500 anchor.
///
/// ★ WHY STRUCTURE, NOT VALUE ★ The backoff ceiling is RUNTIME-SPLIT — gVisor-driven deep-park ~1072 vs runc
/// shallow ~38-52k, a ~36× cross-runtime gap ([E:smoke-06]; design § THE gVISOR DEEP-PARK CEILING) — and the
/// gVisor deep-park value is a DISCLOSED finding (not the refuted "bistability" swing, not a runtime-independent
/// constant), so it is NOT a ratified value to hardcode. The SOUND, smoke- and load-invariant thing to bind is
/// that the two cells key to DIFFERENT slots. Drop the idle axis from the class key and both collapse to
/// `…|0.5` ⇒ the spin ceiling gates the backoff cell again (the M2 defect) — which
/// `the_ceiling_class_key_is_idle_keyed_…` above independently RED-s.
#[test]
fn the_backoff_session_cell_resolves_its_own_idle_keyed_ceiling_slot_not_the_spins() {
    let m = manifest();
    let by_name = cells_by_name(&m);
    // The idle-keyed ceiling class key EXACTLY as require_preflight builds `qclass` (runtime|probe|geometry|cpu|idle).
    let qclass = |c: &Cell| format!("{}|{}|{}|{}|{}", c.runtime, c.probe, c.geometry, c.cpu, c.idle);
    let spin = by_name
        .get("gvisor-cpu05-session2pod-spin")
        .expect("the gVisor cpu=0.5 session2pod SPIN cell must exist in matrix.json");
    let backoff = by_name
        .get("gvisor-cpu05-session2pod-backoff")
        .expect("the gVisor cpu=0.5 session2pod BACKOFF cell must exist in matrix.json");
    let spin_key = qclass(spin);
    let backoff_key = qclass(backoff);
    assert!(
        spin_key.ends_with("|spin"),
        "the spin cell's idle-keyed ceiling class must end `|spin`: {spin_key}"
    );
    assert!(
        backoff_key.ends_with("|backoff"),
        "the backoff cell's idle-keyed ceiling class must end `|backoff`: {backoff_key}"
    );
    assert_ne!(
        spin_key, backoff_key,
        "the SPIN and BACKOFF session cells of the same (runtime,probe,geometry,cpu) MUST resolve to DISTINCT \
         idle-keyed ceiling classes — else the spin ceiling (558) gates the backoff cell (2×500 > 558), the M2 \
         defect the L3C-4 idle-key fix removed. They share everything but idle, so ONLY the idle axis in the \
         class key keeps them apart."
    );
}

/// PROVES (rule 7, the L3C-4 B′ MATRIX TIMEOUT fix — the OFFLINE MIRROR of run-matrix.sh's SPLIT-VARIANCE
/// sweep-time preflight tooth): under the gVisor deep-park ceiling, the TRIMMED gVisor backoff grid
/// `[250,500,5000]` sweeps within the budget, while the PRE-TRIM 6-anchor grid blows ~6× past it — so the tooth
/// that refuses the pre-trim grid is arithmetically REAL, and the trim is arithmetically NECESSARY.
///
/// ★ THE RATIO ★ In the split model a CEILING-BOUND anchor (`r > C/2`, here every rate ≥ 5000 at C≈1109) is
/// charged `2×n(r)/C` — the pre-trim grid's 100000 anchor ALONE is `2×samples_for_rate(100000,3M)/1109 =
/// 2×3_000_000/1109 ≈ 5410 s`, already ~4× the 1400 s budget (the B′ 82-minute timeout, FACT B — 9/9 runs died).
/// The trim to the ratified `[250,500,5000]` (one above-ceiling anchor — the bucket-2 rule its spin sibling
/// `100,250,5000` already followed) brings it to ≈ 570 s ≤ 1400. The exact-match `RATIFIED_RATES` test binds the
/// CELL to the trimmed grid; THIS binds the ARITHMETIC that makes the trim mandatory.
#[test]
fn the_split_variance_tooth_admits_the_trimmed_b_prime_grid_but_refuses_the_pre_trim() {
    let trimmed: &[u64] = &[250, 500, 5000];
    let trimmed_secs = sweep_wall_secs_split(trimmed, GVISOR_DEEP_PARK_CEILING);
    assert!(
        trimmed_secs <= SWEEP_BUDGET_SECS,
        "the TRIMMED gVisor backoff grid {trimmed:?} must ADMIT (split-model sweep ≤ {SWEEP_BUDGET_SECS} s) at \
         the deep-park ceiling {GVISOR_DEEP_PARK_CEILING}: {trimmed_secs:.0} s. If this reds, the trim no longer \
         fits and the B′ cell times out on the paid cluster again."
    );

    let pre_trim: &[u64] = &[250, 500, 5000, 10000, 50000, 100000];
    let pre_trim_secs = sweep_wall_secs_split(pre_trim, GVISOR_DEEP_PARK_CEILING);
    assert!(
        pre_trim_secs > SWEEP_BUDGET_SECS,
        "the PRE-TRIM 6-anchor grid {pre_trim:?} must be REFUSED (split-model sweep > {SWEEP_BUDGET_SECS} s) at \
         the deep-park ceiling — else the trim is not load-bearing. {pre_trim_secs:.0} s (the 100000 anchor's \
         ceiling-bound charge 2×n/C ≈ 5410 s alone exceeds the budget — the B′ 82-minute timeout, FACT B)."
    );
}

/// PROVES (mutation-proof 2, architect-specified): a DETERMINISTIC-HEAVY grid ADMITS even when its total is
/// ABOVE ½×cap — pinning the split model against a regression to a FLAT ½ threshold (the false positive the
/// split fixes: a flat ½ tooth would wrongly refuse a fast, rate-bound-dominated cell that needs no trim).
///
/// ★ THE RATIO ★ The spin sibling `100,250,5000` at its own ceiling C≈569: `100` and `250` are RATE-BOUND
/// (`≤ C/2`), charged deterministically at `n(r)/r` with NO margin (500 s + 200 s); only `5000` is ceiling-bound
/// (`2×n/C ≈ 527 s`). Total ≈ 1228 s — comfortably ADMITTED (≤ 1400) yet ABOVE ½×cap (750). A flat-½ tooth would
/// REFUSE it; the split does not. (C≈569 is the ~558-569 spin ceiling; the verdict holds across that range.)
#[test]
fn a_deterministic_heavy_grid_admits_above_half_the_cap_pinning_the_split_against_a_flat_threshold() {
    const SPIN_CEILING: u64 = 569;
    let grid: &[u64] = &[100, 250, 5000];
    let secs = sweep_wall_secs_split(grid, SPIN_CEILING);
    let half_cap = POD_SWEEP_CAP_SECS as f64 / 2.0;
    assert!(
        secs > half_cap,
        "the deterministic-heavy fixture {grid:?}@C={SPIN_CEILING} must exceed ½×cap ({half_cap} s) to pin the \
         split — else it does not exercise the case a flat-½ threshold gets WRONG: {secs:.0} s"
    );
    assert!(
        secs <= SWEEP_BUDGET_SECS,
        "a DETERMINISTIC-HEAVY grid {grid:?}@C={SPIN_CEILING} must ADMIT (≤ {SWEEP_BUDGET_SECS} s) even though it \
         is above ½×cap: {secs:.0} s. A regression to a flat ½×cap threshold would WRONGLY REFUSE it — the false \
         positive the split-variance tooth fixes (session2pod-spin needs NO trim)."
    );
}

/// PROVES (mutation-proof 3, architect-specified): a CEILING-HEAVY grid whose VARIANCE-CHARGED (`2×n(r)/C`) sum
/// alone exceeds the budget is REFUSED — pinning the ceiling-bound leg's 2× variance margin. A regression that
/// dropped the 2× (charged `n(r)/C`) would halve this sum and WRONGLY ADMIT.
///
/// ★ THE RATIO ★ `[10000,20000]` at C≈1109: both are ceiling-bound (`> C/2`), charged `2×n/C` = 2×300000/1109 +
/// 2×600000/1109 ≈ 541 + 1082 = 1623 s > 1400 — REFUSE. Without the 2× it is ≈ 811 s ≤ 1400 — a false ADMIT. So
/// this fixture is the pin for the variance factor the deep-park regime requires.
#[test]
fn a_ceiling_heavy_grid_whose_variance_charged_sum_exceeds_the_budget_is_refused() {
    let grid: &[u64] = &[10000, 20000];
    let secs = sweep_wall_secs_split(grid, GVISOR_DEEP_PARK_CEILING);
    assert!(
        secs > SWEEP_BUDGET_SECS,
        "a CEILING-HEAVY grid {grid:?}@C={GVISOR_DEEP_PARK_CEILING} whose 2×n(r)/C variance charge alone exceeds \
         the budget must be REFUSED (> {SWEEP_BUDGET_SECS} s): {secs:.0} s. If the 2× variance factor were dropped \
         (n/C), this would be ~811 s and WRONGLY ADMIT — so this pins the ceiling-bound leg."
    );
}

/// Extracts the integer of a bash `name=<digits>` assignment from `src`. A `$name` REFERENCE has no `=`
/// after the name so it is never matched; a `name=$var` form has no digit after `=` so it is skipped. Panics
/// unless EXACTLY one numeric assignment exists (a second would be an ambiguity we refuse rather than guess).
fn parse_shell_uint_assign(src: &str, name: &str) -> u64 {
    let needle = format!("{name}=");
    let mut found: Vec<u64> = Vec::new();
    let mut rest = src;
    while let Some(pos) = rest.find(&needle) {
        let after = &rest[pos + needle.len()..];
        let digits: String = after.chars().take_while(|c| c.is_ascii_digit()).collect();
        if !digits.is_empty() {
            found.push(digits.parse().expect("a run of ASCII digits parses as u64"));
        }
        rest = after;
    }
    assert_eq!(
        found.len(),
        1,
        "expected EXACTLY one numeric `{name}=<digits>` assignment in run-matrix.sh, found {found:?}"
    );
    found[0]
}

/// PROVES (FIND-2, DEBT-4 anti-drift): the wall-time tooth in `run-matrix.sh` recomputes `n(r)` INLINE (bash
/// cannot call Rust), hard-coding `sample_floor=50000` and `max_measure_seconds=30` at `:856` as copies of
/// the harness `SAMPLE_FLOOR` / `MAX_MEASURE_SECONDS`. If either DRIFTS, the fail-closed B′ budget mis-sizes
/// every `n(r)` — wrong but still green. This binds the shell literals to the ACTUAL function the runtime
/// uses.
///
/// The harness consts are PRIVATE, so we derive them BEHAVIORALLY from the pub `samples_for_rate` (rule 3 —
/// bind the real producer, not a source literal that could itself drift from the formula):
///  * `samples_for_rate(1, u64::MAX)` = `max(SAMPLE_FLOOR, 1×MMS)` = `SAMPLE_FLOOR` (`1×MMS ≪ floor`).
///  * `samples_for_rate(R, u64::MAX)/R` = `MAX_MEASURE_SECONDS` for an `R` whose `R×MMS` clears the floor
///    (`100000×30 = 3_000_000 ≫ 50_000`) and is uncapped (ceiling `u64::MAX`).
///
/// ANTI-FAKE: change EITHER shell literal and this reds NAMING the drifted constant; because the RHS reads
/// the live `samples_for_rate`, a change to the Rust formula the shell did not mirror also reds.
#[test]
fn the_shell_wall_time_tooth_debt4_literals_equal_the_harness_sample_constants() {
    let sample_floor = samples_for_rate(1, u64::MAX);
    let per_rate = 100_000u64;
    let max_measure_seconds = samples_for_rate(per_rate, u64::MAX) / per_rate;

    let script = std::fs::read_to_string(deploy_dir().join("run-matrix.sh")).expect("run-matrix.sh must be committed");
    let shell_floor = parse_shell_uint_assign(&script, "sample_floor");
    let shell_mms = parse_shell_uint_assign(&script, "max_measure_seconds");

    assert_eq!(
        shell_floor, sample_floor,
        "run-matrix.sh's inline `sample_floor` ({shell_floor}) must EQUAL the harness SAMPLE_FLOOR \
         ({sample_floor}) it copies — a DEBT-4 drift here mis-sizes every n(r) and the whole B′ wall-time \
         budget, fail-closed but WRONG, while looking green"
    );
    assert_eq!(
        shell_mms, max_measure_seconds,
        "run-matrix.sh's inline `max_measure_seconds` ({shell_mms}) must EQUAL the harness MAX_MEASURE_SECONDS \
         ({max_measure_seconds}) it copies — the same DEBT-4 mis-calibration hazard"
    );
}
