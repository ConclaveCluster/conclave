//! ★ CLAUDE.md rule 1 / the L3.C measurement-integrity spine ★ — the D16 §1d headline figures were
//! "spot-verified against raw" (an EXHORTATION). This makes them a CHECKED artifact: the test IS the reducer.
//! It parses the COMMITTED per-execution floortxt (`deploy/l3c/evidence/d16-floorlogs/*.floortxt`, 34 cells ×
//! N=3 × M=3 = 306 files), reduces via the SAME D10 two-stage median-of-medians the campaign used (per-replica
//! median over r1-3, then median over n1-3), and asserts the §1d headline differentials.
//!
//! It defends the exact transcription-error class L3.C hit twice — the **1071/1072 ceiling slip** and the
//! **misattributed curve** (a 4-point curve credited to the wrong cell). Each figure is keyed to a SPECIFIC
//! cell + offered rate and reduced from THAT cell's own nine files, so a number copied from the wrong cell, or
//! a hand-typed digit that does not match the data, REDS here — offline, from committed evidence, no cluster.
//!
//! TWO ASSERTION TIERS, deliberately:
//!  * **Headline claims** — the §1d differential RATIOS/bands (deep-park 36×, netstack 67×, in-process ≈1×,
//!    throttle ≥10⁴×). These encode the SCIENCE and are what §1d publishes; robust by construction.
//!  * **Exact recomputed anchors** — a few §1d figures are published as EXACT numbers (the deep-park ceilings
//!    1109 / 40 037 ops/s; the in-process gVisor ring p99 373 ns; the throttle `min`s 265 / 280 ns). On the
//!    FROZEN committed dataset the reduction is DETERMINISTIC (no run-to-run wobble — that concern is about
//!    re-RUNNING the benchmark, not re-reducing fixed files), so these are pinned EXACTLY. A band would NOT
//!    catch a 1071-vs-1072 single-digit slip; an exact anchor does. It is also why the review's one-file
//!    mutation-proof bites only an EXACT anchor: a median-of-nine RESISTS a single doctored file (its
//!    strength), so a wide band cannot red under a one-file change — an exact anchor does.
//!
//! Every anchor below was recomputed from the committed floortxt before it was written — no figure is copied
//! from §1d prose (that is the artifact under test).

use std::collections::HashMap;
use std::path::{Path, PathBuf};

fn floorlogs_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../deploy/l3c/evidence/d16-floorlogs")
}

/// One parsed floortxt: `p99`/`min` (ns) per VALID offered rate, plus the achieved-ops/s at the FIRST RUN
/// INVALID (the sustain ceiling — a backoff/quota'd cell's deep-park or throttle fixed point).
struct Floor {
    valid: HashMap<u64, (u64, u64)>, // offered -> (p99_ns, min_ns)
    ceiling: Option<u64>,            // achieved_ops_per_sec at the first RUN INVALID line
    cadence_cycle_cost: Option<u64>, // cycle_cost_ns from a `CADENCE …` line (the idle-cadence probe)
}

/// Extract a `key=<u64>` from a machine line by EXACT token match (`split_whitespace` + `strip_prefix`), so
/// `p99` never matches `p99_9`/`p99_99`/`p99_999`. `None` if the field is absent — e.g. a `RUN INVALID
/// reason=LostSample` line carries no `achieved_ops_per_sec` (a dropped sample, NOT a sustain ceiling), so it
/// contributes nothing to the ceiling.
fn field_u64_opt(line: &str, key: &str) -> Option<u64> {
    let pat = format!("{key}=");
    line.split_whitespace()
        .find_map(|tok| tok.strip_prefix(&pat))
        .and_then(|v| v.parse().ok())
}

/// Like [`field_u64_opt`] but a machine line that LOST a contract field it must carry is a data defect to
/// surface, not skip.
fn field_u64(line: &str, key: &str) -> u64 {
    field_u64_opt(line, key).unwrap_or_else(|| panic!("machine line missing `{key}=<u64>`:\n{line}"))
}

fn parse_floor(path: &Path) -> Floor {
    let text = std::fs::read_to_string(path)
        .unwrap_or_else(|e| panic!("committed floortxt {} must be readable: {e}", path.display()));
    let mut valid = HashMap::new();
    let mut invalid_achieved: Vec<u64> = Vec::new();
    let mut cadence_cycle_cost = None;
    for line in text.lines() {
        if let Some(rest) = line.strip_prefix("RUN VALID ") {
            valid.insert(
                field_u64(rest, "offered_ops_per_sec"),
                (field_u64(rest, "p99"), field_u64(rest, "min")),
            );
        } else if let Some(rest) = line.strip_prefix("RUN INVALID ") {
            invalid_achieved.extend(field_u64_opt(rest, "achieved_ops_per_sec"));
        } else if let Some(rest) = line.strip_prefix("CADENCE ") {
            // `cycle_cost_ns=` (NOT `cpu_cycle_cost_ns=` — the exact-token match rejects that longer key).
            cadence_cycle_cost = field_u64_opt(rest, "cycle_cost_ns");
        }
    }
    // The ceiling is the achieved-ops/s at the FIRST Unsustainable RUN INVALID (the sustain fixed point);
    // `LostSample` invalids carry no achieved and are skipped, and later invalids are the ladder resetting
    // under load, not the ceiling.
    Floor {
        valid,
        ceiling: invalid_achieved.first().copied(),
        cadence_cycle_cost,
    }
}

/// Median of an odd-or-even slice (all call sites here pass exactly three, so this is `sorted[1]`; the even
/// branch keeps it a total function).
fn median_u64(mut v: Vec<u64>) -> u64 {
    assert!(!v.is_empty(), "median of an empty set");
    v.sort_unstable();
    let n = v.len();
    if n % 2 == 1 {
        v[n / 2]
    } else {
        (v[n / 2 - 1] + v[n / 2]) / 2
    }
}

/// The D10 TWO-STAGE median-of-medians for `cell`: for each replica n∈1..=3, the median over runs r∈1..=3;
/// then the median over the three replica-medians. `extract` pulls the figure out of one file. Panics unless
/// EVERY (n,r) contributed a value — a missing file or a rate that is not VALID in some run makes the
/// recomputation untrustworthy, so it is a loud failure, never a silent reduction over a hole (rule 5:
/// absent ≠ a value).
fn reduce(cell: &str, extract: impl Fn(&Floor) -> Option<u64>) -> u64 {
    let dir = floorlogs_dir();
    let mut replica_medians = Vec::with_capacity(3);
    for n in 1..=3u32 {
        let mut runs = Vec::with_capacity(3);
        for r in 1..=3u32 {
            let path = dir.join(format!("{cell}-n{n}-r{r}.floortxt"));
            let v = extract(&parse_floor(&path)).unwrap_or_else(|| {
                panic!(
                    "{cell}-n{n}-r{r}: the figure is ABSENT (rate not VALID in this run, or no RUN INVALID \
                     line) — the D16 reduction cannot reduce over a hole. A cell that changed its sustained \
                     set is a data change §1d must track."
                )
            });
            runs.push(v);
        }
        replica_medians.push(median_u64(runs));
    }
    median_u64(replica_medians)
}

fn ceiling(cell: &str) -> u64 {
    reduce(cell, |f| f.ceiling)
}
fn p99_at(cell: &str, rate: u64) -> u64 {
    reduce(cell, |f| f.valid.get(&rate).map(|&(p, _)| p))
}
fn min_at(cell: &str, rate: u64) -> u64 {
    reduce(cell, |f| f.valid.get(&rate).map(|&(_, m)| m))
}

// ─────────────────────────────────────────────────────────────────────────────────────────────────────────
// FIGURE 1 — the deep-park ceiling ratio (ENVELOPE §1d point (a)). The L3.C-4 headline; the 1071/1072 slip
// class lived HERE. gVisor's parked node pins ~1/park_max; the matched runc twin is shallow. The RATIO is the
// claim (gVisor-DRIVEN, not runtime-invariant); the two absolutes are the slip-prone exact figures.
// ─────────────────────────────────────────────────────────────────────────────────────────────────────────
const GVISOR_DEEP_PARK_CEILING: u64 = 1109; // §1d (a): "median 1109 (9/9 ∈ [1078…1115])"
const RUNC_BACKOFF_CEILING: u64 = 40_037; // §1d (a): "matched runc twin = 40,037"

#[test]
fn fig1_deep_park_ceiling_ratio_is_gvisor_driven_and_the_absolutes_match_1d() {
    let gv = ceiling("gvisor-cpu05-session2pod-backoff");
    let rc = ceiling("runc-cpu05-session2pod-backoff");

    // EXACT anchors (deterministic on frozen data) — the slip-prone published ops/s.
    assert_eq!(
        gv, GVISOR_DEEP_PARK_CEILING,
        "the reduced gVisor deep-park ceiling must equal §1d's published {GVISOR_DEEP_PARK_CEILING} ops/s \
         (this is the figure with the 1071/1072-slip history — pinned exactly). Recomputed: {gv}."
    );
    assert_eq!(
        rc, RUNC_BACKOFF_CEILING,
        "the reduced runc backoff ceiling must equal §1d's published {RUNC_BACKOFF_CEILING} ops/s. \
         Recomputed: {rc}."
    );

    // HEADLINE claim (the robust differential): the pin is gVisor-driven, not runtime-invariant.
    let ratio = rc as f64 / gv as f64;
    assert!(
        ratio >= 25.0,
        "the deep-park ceiling ratio (runc/gVisor) is the §1d headline (~36×, gVisor-DRIVEN). Recomputed \
         {ratio:.1}× must clear a conservative 25× floor — below it the 'gVisor-driven' claim weakens."
    );
    assert!(
        (1050..=1200).contains(&gv),
        "the gVisor ceiling must sit in the predicted deep-park band [1050,1200] (≈1/park_max): {gv}"
    );
}

// ─────────────────────────────────────────────────────────────────────────────────────────────────────────
// FIGURE 2 — gVisor userspace-netstack TCP p99 inflation (ENVELOPE §1d point (d)). The dominant gVisor cost,
// the D11-named target: a syscall-per-op transport pays the netstack tail, larger than the CFS throttle.
// ─────────────────────────────────────────────────────────────────────────────────────────────────────────
#[test]
fn fig2_gvisor_netstack_inflates_tcp_p99_by_the_1d_multiple() {
    let gv = p99_at("gvisor-cpumax-tcp", 10_000);
    let rc = p99_at("runc-cpumax-tcp", 10_000);
    let ratio = gv as f64 / rc as f64;
    assert!(
        ratio >= 30.0,
        "§1d (d): the gVisor netstack inflates TCP p99 @10k by ~67× (gv {gv} ns vs runc {rc} ns). The \
         recomputed {ratio:.1}× must clear a conservative 30× floor — the netstack-is-the-cost headline. \
         (In-process the SAME runtimes are ≈1× — figure 3 — so this ratio is syscall-confined, not a \
         whole-runtime tax.)"
    );
}

// ─────────────────────────────────────────────────────────────────────────────────────────────────────────
// FIGURE 3 — the in-process control (ENVELOPE §1d point 1): NO gVisor penalty on pure compute. This is the
// LOAD-BEARING control that makes figure 2 mean "netstack", not "gVisor is slow". gVisor is if anything faster.
// (The runc anchor 443 ns is this guard's OWN find: §1d prose first said 434 — the n1-r1 single-file value, NOT
// the D10 median-of-medians — a transcription slip of exactly the class this guard exists for. §1d was
// corrected 434→443 from this reduction; both sides are now pinned exactly.)
// ─────────────────────────────────────────────────────────────────────────────────────────────────────────
const GVISOR_RING_P99_100K_NS: u64 = 373; // §1d point 1: "ring p99 @100k gv 373 ns"
const RUNC_RING_P99_100K_NS: u64 = 443; // §1d point 1 (corrected 434→443): "vs runc 443 ns — median-of-medians"

#[test]
fn fig3_in_process_ring_shows_no_gvisor_penalty_the_control() {
    let gv = p99_at("gvisor-cpumax-ring", 100_000);
    let rc = p99_at("runc-cpumax-ring", 100_000);

    assert_eq!(
        gv, GVISOR_RING_P99_100K_NS,
        "the reduced gVisor in-process ring p99@100k must equal §1d's published {GVISOR_RING_P99_100K_NS} ns \
         (the control anchor). Recomputed: {gv}."
    );
    assert_eq!(
        rc, RUNC_RING_P99_100K_NS,
        "the reduced runc in-process ring p99@100k must equal §1d's corrected {RUNC_RING_P99_100K_NS} ns \
         (median-of-medians, NOT the 434 single-file value the guard caught). Recomputed: {rc}."
    );
    let ratio = gv as f64 / rc as f64;
    assert!(
        (0.5..=1.5).contains(&ratio),
        "§1d point 1: in-process there is NO gVisor penalty — ring p99@100k ratio gv/runc ≈ 0.86× (gv {gv} \
         ns, runc {rc} ns). The recomputed {ratio:.3}× must stay in [0.5,1.5]; a value >1.5 would break the \
         'gVisor's overhead is syscall-confined' control on which figure 2's meaning rests."
    );
}

// ─────────────────────────────────────────────────────────────────────────────────────────────────────────
// FIGURE 4 — a fractional CPU quota converts tail into CFS-throttle stalls (ENVELOPE §1d point 2). The SAME
// in-process ring at cpu=0.5 vs cpu=max: p99 explodes to the throttle timescale while `min` is unchanged — the
// quota does not slow the op, it periodically PARKS the process. Physics, not a defect.
// ─────────────────────────────────────────────────────────────────────────────────────────────────────────
const RUNC_RING_MIN_CPU05_NS: u64 = 265; // §1d point 2: "IDENTICAL min (265 vs 280 ns)"
const RUNC_RING_MIN_CPUMAX_NS: u64 = 280;

#[test]
fn fig4_cpu05_quota_converts_ring_tail_into_a_throttle_stall_with_unchanged_min() {
    let p99_05 = p99_at("runc-cpu05-ring", 100_000);
    let p99_max = p99_at("runc-cpumax-ring", 100_000);
    let min_05 = min_at("runc-cpu05-ring", 100_000);
    let min_max = min_at("runc-cpumax-ring", 100_000);

    let ratio = p99_05 as f64 / p99_max as f64;
    assert!(
        ratio >= 10_000.0,
        "§1d point 2: at cpu=0.5 the ring p99 is ~178,000× the cpu=max p99 (throttle timescale ~{}ms vs \
         ~{}ns). The recomputed {ratio:.0}× must clear a conservative 10,000× floor — the 'quota converts \
         tail into a throttle stall' headline.",
        p99_05 / 1_000_000,
        p99_max
    );
    // The `min` is UNCHANGED — the op is not slowed, the process is periodically parked. Exact §1d anchors.
    assert_eq!(
        min_05, RUNC_RING_MIN_CPU05_NS,
        "§1d point 2 anchors the cpu=0.5 ring `min` at {RUNC_RING_MIN_CPU05_NS} ns. Recomputed: {min_05}."
    );
    assert_eq!(
        min_max, RUNC_RING_MIN_CPUMAX_NS,
        "§1d point 2 anchors the cpu=max ring `min` at {RUNC_RING_MIN_CPUMAX_NS} ns. Recomputed: {min_max}."
    );
    assert!(
        min_05 < 400 && min_max < 400,
        "both `min`s must stay sub-400 ns — the op itself is NOT slowed by the quota; only the tail parks \
         (cpu05 {min_05} ns, cpumax {min_max} ns)"
    );
}

// ─────────────────────────────────────────────────────────────────────────────────────────────────────────
// FIGURE 5 — the DEBT-7 cadence cycle-cost (FIND-4L3C4-2, rule 7). The cadence cells emit a `CADENCE …
// cycle_cost_ns=` machine line that figures 1-4's RUN VALID/INVALID parse ignored, so the ONE measured input
// the whole DEBT-7 resolution rests on — `MEASURED_FASTEST_LEGITIMATE_CYCLE_COST_NS = 320`, hand-transcribed
// into the cadence probe and bound only by a compile-time `320 > 250` ORDERING assert — had no recompute
// oracle. This gives it the same recompute-vs-published bind figures 1-4 have, and makes §1d's "every §1d
// figure is reproducible from the reduction" TRUE (it was an overstatement while the cadence line was unread).
// ─────────────────────────────────────────────────────────────────────────────────────────────────────────
const RUNC_CADENCE_CYCLE_COST_NS: u64 = 320; // D10 reduction of [337,319,320] = 320 = the DEBT-7 constant

#[test]
fn fig5_debt7_cadence_cycle_cost_reduces_to_the_ratified_320ns() {
    let cost = reduce("runc-cpumax-cadence-spin", |f| f.cadence_cycle_cost);
    assert_eq!(
        cost, RUNC_CADENCE_CYCLE_COST_NS,
        "the reduced runc cpu=max spin cadence `cycle_cost_ns` must equal the DEBT-7 ratified \
         {RUNC_CADENCE_CYCLE_COST_NS} ns (`MEASURED_FASTEST_LEGITIMATE_CYCLE_COST_NS` — the single measured \
         input the DEBT-7 resolution rests on, now RECOMPUTED from the committed floortxt, not merely \
         hand-transcribed and bound by a `>250` ordering assert). Recomputed: {cost}."
    );
}
