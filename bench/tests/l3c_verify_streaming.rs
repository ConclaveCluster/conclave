//! L3.C-4 BUCKET 4 — `l3c-verify` must STREAM its host-facts series (claim 9 of the fix register).
//!
//! # The defect this file pins the fix against
//!
//! `load_series` (`l3c-verify.rs`) does `read_to_string` + `Vec<HostFacts>`. On the real 63 MB /
//! 14.8k-line gVisor+quota backoff sweep it blows the collector pod's **Guaranteed 128 MiB** limit → the
//! pod is OOMKilled (exit 137) and the cell's `verify.txt` is just `command terminated with exit code 137`.
//! The 128 MiB limit is CORRECT (CLAUDE.md rule 4 — the instrument must not perturb the node it measures)
//! and STAYS. The gate must become O(1)-in-series-length: a single-pass fold that retains ≤2 `HostFacts`
//! (the running best-before / best-after brackets) plus the current line.
//!
//! # What a streaming refactor is allowed to change — and what it is NOT
//!
//! It may change WHAT IS RETAINED. It may **NOT** change the ANSWER (claim 9: the brackets are
//! order-independent extrema — `max_by_key`/`min_by_key` — so a single-pass fold that tracks extrema and
//! folds the binding checks incrementally yields the identical `(bracket, bindings)` ⇒ the identical
//! verdict), and it may **NOT** stop READING before EOF (the pod-uid-mixing and cell-binding refusals need
//! every line; the win is not-RETAINING, not not-READING).
//!
//! Each test below therefore pins one invariant a wrong or lazy fold would break, and states the RATIO —
//! *"which wrong implementation does this specific assertion kill?"*:
//!
//!  1. [`streaming_gate_gives_the_identical_verdict_on_a_small_and_a_hundred_thousand_line_series`] — a
//!     fold that changes the answer at scale (a different bracket, a truncated read) is killed: small and
//!     large series with IDENTICAL in-window content and brackets must produce the identical verdict, exit
//!     code and windowed delta.
//!  2. [`streaming_gate_brackets_by_extrema_not_first_crossing_so_line_order_cannot_change_the_verdict`] —
//!     a fold that tracks FIRST-CROSSING / LAST-QUALIFYING instead of EXTREMA is killed: an out-of-order
//!     series (a sample whose timestamp precedes its predecessor) must reach the SAME verdict as its
//!     in-order twin, because `bracket()` is order-independent.
//!  3. [`streaming_gate_fails_closed_with_the_same_line_numbered_refusal_on_a_malformed_line_deep_in_the_series`]
//!     — a fold that silently SKIPS a bad line, or STOPS at the brackets, or renumbers lines is killed: one
//!     malformed line deep past the brackets must still refuse, naming that exact 1-based file line.
//!  4. [`streaming_gate_reads_to_eof_and_refuses_a_pod_uid_mixed_late_in_the_series`] /
//!     [`streaming_gate_reads_to_eof_and_refuses_a_cell_binding_violation_late_in_the_series`] — a fold that
//!     EARLY-EXITS once both brackets are found is killed: a run-mixer / cell-binding violation appended
//!     AFTER both brackets must still be refused (proving the fold reads to EOF).
//!  5. [`streaming_gate_publishes_a_series_larger_than_a_tight_address_space_cap`] — THE NEW PROPERTY.
//!     Under a `RLIMIT_AS` cap SMALLER than the series, a load-everything gate cannot allocate the whole-file
//!     String ⇒ graceful `ENOMEM` ⇒ it REFUSES (exit 1); an O(window) streaming fold reads line-by-line and
//!     PUBLISHES. The discriminator is PUBLISH-vs-REFUSE, NOT signal-vs-code: `RLIMIT_AS` surfaces as a
//!     recoverable `io::Error(OutOfMemory)`, not a SIGABRT (confirmed on a real `rust:1.96.1` Linux run —
//!     the earlier signal-death premise was toolchain-false). Linux-only, a compiling no-op elsewhere. The
//!     production `exit 137` (cgroup OOM-killer SIGKILL under a 128 MiB cgroup memory limit) is a DIFFERENT
//!     mechanism and is the design's in-collector VENUE assertion's job, not this offline test.
//!
//! # WHEN-RED CALENDAR (honest — only ONE of these bites the UNMODIFIED load-all gate today)
//!
//! Tests 1–4 are **behaviour-PRESERVATION** guards: the current load-all gate already gives the right
//! answer (it just holds the whole file in memory), so they PASS today and gain their teeth against a WRONG
//! streaming fold introduced by the refactor. Test 5 is the **NEW property**: it FAILS today against the
//! load-all gate (which hits `ENOMEM` under the address-space cap and REFUSES) and PASSES only once the fold
//! is O(window).
//! A preservation guard that failed against correct current behaviour would be a bad test; forcing it red
//! would be dishonest. The refactor's contract is *"5 goes green WITHOUT any of 1–4 going red"*.
//!
//! # Not a mirror (CLAUDE.md rule 3)
//!
//! The synthetic series is built through the REAL shared type (`conclave_bench::hostfacts::HostFacts`) and
//! serialized with the REAL serializer, so its bytes are exactly what `l3c-hostfacts` emits for the same
//! field values — never a hand-invented shape the real gate would reject. The `--cell` artifact is the
//! committed `l3c_cell_gvisor_unmarked_unthrottled.json` (an existing published-proven fixture), and the
//! whole thing runs the REAL `l3c-verify` binary end to end.

use std::fs::{self, File, FileTimes};
use std::io::{BufWriter, Write};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::{Duration, UNIX_EPOCH};

// Included for `process_tag` alone — the one place this suite's "a scratch root must be unique per
// INVOCATION, and digit-free" rule is implemented; duplicating the encoder is how two would diverge.
#[path = "common/hostfacts.rs"]
mod hostfacts;

use conclave_bench::hostfacts::{
    CgroupCounters, CgroupSample, Fact, HOST_FACTS_SCHEMA_VERSION, HostFacts, ProcEvidence, WindowMark,
    window_mark_path,
};

// ─── The fixed, absolute window (mirrors common/hostfacts.rs so every printed number is deterministic) ──

/// The instant the measurement window OPENS (ns since the epoch). Fixed, so the gate's disclosed numbers
/// (the window, the slack, the windowed delta) are deterministic and comparable across two invocations.
const WINDOW_BEGIN_NS: u64 = 2_000_000_000_000_000_000;
/// How long the window lasts (20 s — the shortest L3.C sweep).
const WINDOW_LEN_NS: u64 = 20_000_000_000;
/// When the window CLOSES.
const WINDOW_END_NS: u64 = WINDOW_BEGIN_NS + WINDOW_LEN_NS;
/// How far outside the window each bracketing sample sits (1 s ⇒ 20 CFS periods of slack, well under the
/// gate's 100-period cap; the cell is `spin`/`yes` anyway, where the cap does not apply).
const SLACK_NS: u64 = 1_000_000_000;

/// The cell under test. The window marks are keyed on it, and `--expect-cell` binds the series to it.
const CELL: &str = "gvisor-cpu05-session-spin";
/// The pod UID `--expect-pod-uid` binds the facts to THIS run with.
const POD_UID: &str = "aaaaaaaa-bbbb-cccc-dddd-eeeeeeeeeeee";
/// A DIFFERENT pod UID, for the run-mixer test (a bracketing pair drawn across two pods is a fabricated
/// delta, so the gate must refuse it).
const OTHER_POD_UID: &str = "ffffffff-0000-1111-2222-333333333333";
/// A DIFFERENT cell name, for the cell-binding test (two files that are not from the same cell at all).
const OTHER_CELL: &str = "gvisor-cpu05-session-backoff";

// ─── The bracketing counters (chosen so the delta shows real throttling ⇒ a `spin`/`yes` cell PUBLISHES) ─

/// The pod-slice `cpu.stat` at the BEFORE bracket: pod boot only (95 of the first 100 periods throttled,
/// before the duty loop started). The gate reads the WINDOWED DELTA, so this boot throttling decides
/// nothing.
const BEFORE: CgroupCounters = CgroupCounters {
    usage_usec: 5_000_000,
    nr_periods: 100,
    nr_throttled: 95,
    throttled_usec: 4_500_000,
};
/// The pod-slice `cpu.stat` at the AFTER bracket: boot + the window's own accrual. The gated delta is
/// `AFTER - BEFORE = {usage 9_900_000, periods 298, throttled 290, throttled_usec 13_900_000}` — throttled,
/// so a `spin`/`yes` cell publishes and the naive-cell trap does not fire.
const AFTER: CgroupCounters = CgroupCounters {
    usage_usec: 14_900_000,
    nr_periods: 398,
    nr_throttled: 385,
    throttled_usec: 18_400_000,
};
/// An IN-WINDOW filler sample's counters. Fillers are neither `<= begin` nor `>= end`, so `bracket()`
/// never selects them — their exact values do not affect the verdict; they exist to make the series long.
const MID: CgroupCounters = CgroupCounters {
    usage_usec: 10_000_000,
    nr_periods: 250,
    nr_throttled: 200,
    throttled_usec: 9_000_000,
};
/// A PRE-WINDOW DECOY (a smaller timestamp than the true before-bracket). Its `nr_throttled` EQUALS
/// `AFTER`'s, so if a fold wrongly picked it as the before-bracket the windowed `nr_throttled` delta would
/// be `385 - 385 = 0` and the cell would be REFUSED as the naive-cell trap. The correct extremum
/// (`BEFORE`, throttled 95) gives a delta of 290 and PUBLISHES.
const EARLY_DECOY: CgroupCounters = CgroupCounters {
    usage_usec: 1_000_000,
    nr_periods: 20,
    nr_throttled: 385,
    throttled_usec: 1_000_000,
};
/// A POST-WINDOW DECOY (a larger timestamp than the true after-bracket). Its `nr_throttled` EQUALS
/// `BEFORE`'s, so if a fold wrongly picked it as the after-bracket the windowed delta would be
/// `95 - 95 = 0` ⇒ REFUSE. The correct extremum (`AFTER`) gives 290 ⇒ PUBLISH.
const FAR_DECOY: CgroupCounters = CgroupCounters {
    usage_usec: 15_000_000,
    nr_periods: 400,
    nr_throttled: 95,
    throttled_usec: 5_000_000,
};

/// The exact windowed-delta throttle token a CORRECTLY-bracketed series produces (`AFTER - BEFORE`, 385-95).
/// A fold that picked a decoy would print `throttled=0` instead.
const CORRECT_THROTTLE_TOKEN: &str = "throttled=290";

/// Fillers in the small arm of the behavioural-equivalence test.
const SMALL_FILLERS: u64 = 200;
/// Fillers in the large arm (the design's "≥100k lines"). The whole point of test 1 is that the answer is
/// invariant to this count.
const LARGE_FILLERS: u64 = 100_000;
/// Fillers before the deep violation in the read-to-EOF / fail-closed-parse tests. The teeth are POSITIONAL
/// (the violation sits far past the brackets), not size-based, so this stays cheap.
const DEEP_FILLERS: u64 = 3_000;

// ─── The synthetic producer output (the REAL type, the REAL serializer) ────────────────────────────────

/// One resolved-runsc steady-state sample, mirroring `l3c-hostfacts`'s output byte-for-byte for these field
/// values. `sandbox_evidence` carries runsc exe links so the gate DERIVES `runsc` (⇒ label `gvisor`); the
/// app container is `absent-by-construction` (M9); `restart_count` is 0; the runtime version is present.
fn sample(cell: &str, pod_uid: &str, sampled_at_unix_ns: u64, cpu_stat: CgroupCounters) -> HostFacts {
    HostFacts {
        schema_version: HOST_FACTS_SCHEMA_VERSION,
        sampled_at_unix_ns,
        cell: cell.to_string(),
        pod_name: format!("l3c-{cell}"),
        pod_uid: pod_uid.to_string(),
        pod_namespace: "default".to_string(),
        sandbox: "runsc".to_string(),
        sandbox_evidence: Fact::Present(vec![
            ProcEvidence {
                pid: 30296,
                exe: "/usr/local/bin/runsc".to_string(),
                cmdline: vec![
                    "runsc".to_string(),
                    "--root=/run/containerd/runsc/k8s.io".to_string(),
                    "--platform=systrap".to_string(),
                ],
            },
            ProcEvidence {
                pid: 30310,
                exe: "/usr/local/bin/runsc".to_string(),
                cmdline: vec!["runsc".to_string(), "gofer".to_string()],
            },
        ]),
        runtime_version: Fact::Present("runsc version release-20260706.0".to_string()),
        sandbox_platform: Fact::Present("systrap".to_string()),
        restart_count: Fact::Present(0),
        pod_cgroup: Fact::Present(CgroupSample {
            path: format!(
                "sys/fs/cgroup/kubepods.slice/kubepods-pod{}.slice",
                pod_uid.replace('-', "_")
            ),
            cpu_max: "50000 100000".to_string(),
            cpu_stat,
        }),
        container_cgroup: Fact::AbsentByConstruction {
            why: "no cgroup directory for the container id exists under the pod slice (0 matches) — M9".to_string(),
        },
    }
}

/// Serialize one sample to a single JSONL line (with its terminating newline).
fn jsonl(sample: &HostFacts) -> String {
    let mut line = serde_json::to_string(sample).expect("a HostFacts must serialize");
    line.push('\n');
    line
}

/// Write one sample's JSONL line to `w`, returning the number of bytes written.
fn write_line(w: &mut impl Write, sample: &HostFacts) -> usize {
    let line = jsonl(sample);
    w.write_all(line.as_bytes()).expect("write a series line");
    line.len()
}

/// Stream a CANONICAL series to `path`: the before bracket, the after bracket, then `fillers` in-window
/// samples — never holding more than one line in the test process's own memory (so the TEST cannot OOM
/// while building the LARGE arm). Every arm with the same brackets yields the same verdict, whatever
/// `fillers` is.
fn write_canonical_series(path: &Path, cell: &str, pod_uid: &str, fillers: u64) {
    let mut w = BufWriter::new(File::create(path).expect("create the series file"));
    write_line(&mut w, &sample(cell, pod_uid, WINDOW_BEGIN_NS - SLACK_NS, BEFORE));
    write_line(&mut w, &sample(cell, pod_uid, WINDOW_END_NS + SLACK_NS, AFTER));
    let mut ts = WINDOW_BEGIN_NS + 1;
    for _ in 0..fillers {
        write_line(&mut w, &sample(cell, pod_uid, ts, MID));
        ts += 1000;
        if ts >= WINDOW_END_NS {
            ts = WINDOW_BEGIN_NS + 1; // wrap: duplicate in-window timestamps are fine (never brackets)
        }
    }
    w.flush().expect("flush the series file");
}

// ─── The fixture: a temp dir with pinned window marks and a facts file ─────────────────────────────────

/// A throwaway per-test tree under `CARGO_TARGET_TMPDIR`, cleaned up on drop.
struct Fixture {
    root: PathBuf,
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.root);
    }
}

impl Fixture {
    fn new(tag: &str) -> Fixture {
        static NEXT: AtomicU32 = AtomicU32::new(0);
        let n = NEXT.fetch_add(1, Ordering::Relaxed);
        // `n` is a PROCESS-LOCAL counter restarting at 0 in every process, so it makes this root unique
        // among THIS process's fixtures and nothing more; the pid supplies the per-INVOCATION uniqueness
        // that the package-shared CARGO_TARGET_TMPDIR plus the `remove_dir_all` below actually require.
        let root = PathBuf::from(env!("CARGO_TARGET_TMPDIR"))
            .join(format!("l3c-verify-streaming-{}-{tag}-{n}", hostfacts::process_tag()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(root.join("marks")).expect("create the marks dir");
        fs::create_dir_all(root.join("facts")).expect("create the facts dir");
        Fixture { root }
    }

    fn marks(&self) -> PathBuf {
        self.root.join("marks")
    }

    fn facts(&self, name: &str) -> PathBuf {
        self.root.join("facts").join(format!("{name}.jsonl"))
    }

    /// Stamp `<cell>.sweep-begin` / `.sweep-end` with pinned mtimes — the gate reads the MTIME (set by the
    /// host kernel), never the file's content.
    fn stamp_marks(&self, cell: &str) {
        stamp(&self.marks(), cell, WindowMark::Begin, WINDOW_BEGIN_NS);
        stamp(&self.marks(), cell, WindowMark::End, WINDOW_END_NS);
    }
}

/// Touch a window mark and PIN its mtime to `unix_ns` (`File::set_times`, std since 1.75 — the same
/// mechanism `common/hostfacts.rs` uses).
fn stamp(marks: &Path, cell: &str, mark: WindowMark, unix_ns: u64) {
    let path = window_mark_path(marks, cell, mark);
    let file = File::create(&path).expect("create the window mark");
    let when = UNIX_EPOCH + Duration::from_nanos(unix_ns);
    file.set_times(FileTimes::new().set_accessed(when).set_modified(when))
        .expect("pin the window mark's mtime — the gate reads the MTIME, not the file's contents");
}

// ─── Driving the REAL gate ─────────────────────────────────────────────────────────────────────────────

/// The committed `--cell` artifact: a gVisor `session-tcp-rt` sweep the existing suite proves PUBLISHES
/// under `gvisor / 0.5 / spin / yes` when its host facts confirm throttling. The cell's NAME is carried
/// entirely by the host series and the marks, so reusing this artifact isolates the SERIES as the variable.
fn cell_fixture() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/l3c_cell_gvisor_unmarked_unthrottled.json")
}

/// Run the real `l3c-verify` against a facts series, returning `(exit code, published?, stdout+stderr)`.
/// The label is the publishing combination (`gvisor / 0.5 / spin / yes`); only the SERIES varies.
fn run_gate(facts: &Path, marks: &Path, expect_cell: &str, expect_pod_uid: &str) -> (Option<i32>, bool, String) {
    let cell_s = cell_fixture().to_string_lossy().into_owned();
    let facts_s = facts.to_string_lossy().into_owned();
    let marks_s = marks.to_string_lossy().into_owned();
    let output = Command::new(env!("CARGO_BIN_EXE_l3c-verify"))
        .args([
            "--cell",
            cell_s.as_str(),
            "--label-sandbox",
            "gvisor",
            "--label-cpu-limit",
            "0.5",
            "--label-idle",
            "spin",
            "--label-expect-throttle",
            "yes",
            "--expect-cell",
            expect_cell,
            "--expect-pod-uid",
            expect_pod_uid,
            "--host-facts",
            facts_s.as_str(),
            "--window-marks",
            marks_s.as_str(),
        ])
        .output()
        .expect("the l3c-verify binary must be invocable");
    let combined = format!(
        "{}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    (output.status.code(), output.status.success(), combined)
}

/// Extract the gate's disclosed `windowed_delta={...}` block from its output. This block is pure numbers
/// (no paths), so it is comparable across two invocations and is exactly the counter delta a verdict rests
/// on — the strongest single witness that two runs bracketed the SAME pair of samples.
fn windowed_delta(output: &str) -> String {
    const KEY: &str = "windowed_delta=";
    let start = output
        .find(KEY)
        .unwrap_or_else(|| panic!("the gate must DISCLOSE its windowed_delta; got:\n{output}"));
    let rest = &output[start + KEY.len()..];
    assert!(
        rest.starts_with('{'),
        "windowed_delta must be a {{...}} block; got:\n{output}"
    );
    let end = rest.find('}').expect("the windowed_delta block must close");
    rest[..=end].to_string()
}

// ─── (1) Behavioural equivalence: streaming must not change the answer at scale ─────────────────────────

/// PROVES (claim 9): a SMALL series and a ≥100k-line LARGE series with IDENTICAL in-window content and
/// IDENTICAL brackets produce the IDENTICAL verdict, exit code, publish decision and windowed delta.
///
/// RATIO — kills: any fold whose answer DEPENDS ON SERIES LENGTH. A streaming pass that dropped/aggregated
/// samples differently at scale, or that truncated its read, or that computed the delta from a
/// running-last-seen sample instead of the extrema, would produce a different `windowed_delta` on the large
/// arm. Load-all and a CORRECT streaming fold agree here; only a broken fold differs. (Preservation guard:
/// green today, teeth against a wrong refactor.)
#[test]
fn streaming_gate_gives_the_identical_verdict_on_a_small_and_a_hundred_thousand_line_series() {
    let small = Fixture::new("equiv-small");
    small.stamp_marks(CELL);
    write_canonical_series(&small.facts(CELL), CELL, POD_UID, SMALL_FILLERS);
    let (small_code, small_pub, small_out) = run_gate(&small.facts(CELL), &small.marks(), CELL, POD_UID);

    let large = Fixture::new("equiv-large");
    large.stamp_marks(CELL);
    write_canonical_series(&large.facts(CELL), CELL, POD_UID, LARGE_FILLERS);
    let (large_code, large_pub, large_out) = run_gate(&large.facts(CELL), &large.marks(), CELL, POD_UID);

    assert!(
        small_pub,
        "the small canonical series (throttled 0.5-CPU gVisor spin cell) must PUBLISH — the equivalence \
         claim is meaningless if the baseline arm does not reach a real verdict; printed:\n{small_out}"
    );
    assert_eq!(
        small_code, large_code,
        "streaming must not change the EXIT CODE with series length.\nsmall({SMALL_FILLERS} fillers):\n\
         {small_out}\nlarge({LARGE_FILLERS} fillers):\n{large_out}"
    );
    assert_eq!(
        small_pub, large_pub,
        "streaming must not change the PUBLISH/REFUSE decision with series length"
    );
    assert_eq!(
        windowed_delta(&small_out),
        windowed_delta(&large_out),
        "streaming must bracket the SAME pair of samples regardless of how many in-window fillers sit \
         between them, so the windowed delta is byte-identical"
    );
    assert!(
        small_out.contains("PUBLISH cell=") && large_out.contains("PUBLISH cell="),
        "both arms must reach the same PUBLISH verdict line"
    );
}

// ─── (2) Extrema, not first-crossing: line order cannot change the verdict ─────────────────────────────

/// PROVES (claim 9, order-independence): an OUT-OF-ORDER series (a sample whose timestamp is EARLIER than
/// its predecessor, on BOTH sides of the window) reaches the SAME PUBLISH verdict as its in-order twin,
/// because `bracket()` selects the LAST `<= begin` and FIRST `>= end` by TIMESTAMP EXTREMA, not by file
/// position.
///
/// RATIO — kills: a fold that tracks FIRST-CROSSING or LAST-QUALIFYING instead of extrema. The file emits,
/// pre-window, the TRUE bracket (`BEFORE`, ts=begin-1s) BEFORE a smaller-timestamp decoy (`EARLY_DECOY`,
/// ts=begin-3s); post-window it emits a larger-timestamp decoy (`FAR_DECOY`, ts=end+3s) BEFORE the TRUE
/// bracket (`AFTER`, ts=end+1s). A `keep-last-qualifying` fold overwrites the before-bracket with the decoy;
/// a `keep-first-crossing` fold grabs the far decoy as the after-bracket. Either wrong pick makes the
/// windowed `nr_throttled` delta `0` (the decoys are tuned to that) ⇒ the cell REFUSES as the naive-cell
/// trap. `max_by_key`/`min_by_key` pick the true brackets ⇒ delta 290 ⇒ PUBLISH.
#[test]
fn streaming_gate_brackets_by_extrema_not_first_crossing_so_line_order_cannot_change_the_verdict() {
    let f = Fixture::new("out-of-order");
    f.stamp_marks(CELL);
    let mut w = BufWriter::new(File::create(f.facts(CELL)).expect("create series"));
    // Pre-window, OUT OF ORDER: the TRUE before-bracket (max ts <= begin) first, a smaller-ts decoy second.
    write_line(&mut w, &sample(CELL, POD_UID, WINDOW_BEGIN_NS - SLACK_NS, BEFORE));
    write_line(
        &mut w,
        &sample(CELL, POD_UID, WINDOW_BEGIN_NS - 3 * SLACK_NS, EARLY_DECOY),
    );
    // A few in-window fillers.
    let mut ts = WINDOW_BEGIN_NS + 1;
    for _ in 0..50 {
        write_line(&mut w, &sample(CELL, POD_UID, ts, MID));
        ts += 1000;
    }
    // Post-window, OUT OF ORDER: a larger-ts decoy first, the TRUE after-bracket (min ts >= end) second.
    write_line(&mut w, &sample(CELL, POD_UID, WINDOW_END_NS + 3 * SLACK_NS, FAR_DECOY));
    write_line(&mut w, &sample(CELL, POD_UID, WINDOW_END_NS + SLACK_NS, AFTER));
    w.flush().expect("flush");

    let (_code, published, out) = run_gate(&f.facts(CELL), &f.marks(), CELL, POD_UID);
    assert!(
        published,
        "the gate brackets by TIMESTAMP EXTREMA, so file ORDER cannot change the verdict — this \
         out-of-order series must PUBLISH exactly as its in-order twin. A fold that tracks first-crossing / \
         last-qualifying picks a decoy and REFUSES; printed:\n{out}"
    );
    assert!(
        windowed_delta(&out).contains(CORRECT_THROTTLE_TOKEN),
        "the windowed delta must be AFTER-minus-BEFORE over the TRUE brackets ({CORRECT_THROTTLE_TOKEN}); a \
         decoy pick would read throttled=0. printed:\n{out}"
    );
}

// ─── (3) Fail-closed parse preserved: one malformed line, same line-numbered refusal ───────────────────

/// PROVES: a single malformed line DEEP past the brackets still REFUSES the whole series, naming the EXACT
/// 1-based FILE line — the same message `load_series` prints today.
///
/// RATIO — kills three wrong folds at once: (a) one that SILENTLY SKIPS an unparseable line (it would
/// publish); (b) one that STOPS reading once both brackets are found at lines 1–2 (it never reaches the bad
/// line and publishes); (c) one that renumbers lines relative to the window rather than the file (it names
/// the wrong line). The malformed line is placed after `DEEP_FILLERS` valid in-window lines, far past the
/// brackets.
#[test]
fn streaming_gate_fails_closed_with_the_same_line_numbered_refusal_on_a_malformed_line_deep_in_the_series() {
    let f = Fixture::new("malformed");
    f.stamp_marks(CELL);
    let mut w = BufWriter::new(File::create(f.facts(CELL)).expect("create series"));
    // Brackets at lines 1 and 2.
    write_line(&mut w, &sample(CELL, POD_UID, WINDOW_BEGIN_NS - SLACK_NS, BEFORE));
    write_line(&mut w, &sample(CELL, POD_UID, WINDOW_END_NS + SLACK_NS, AFTER));
    let mut line_no: u64 = 2;
    let mut ts = WINDOW_BEGIN_NS + 1;
    for _ in 0..DEEP_FILLERS {
        write_line(&mut w, &sample(CELL, POD_UID, ts, MID));
        line_no += 1;
        ts += 1000;
    }
    // The malformed line — valid JSON, but not a HostFacts (missing every required field). DEEP past the
    // brackets.
    w.write_all(b"{\"schema_version\":1,\"not_a_hostfacts\":true}\n")
        .expect("write bad line");
    line_no += 1;
    let bad_line = line_no;
    // More valid lines after it, so a correct stream fails AT the bad line, not at EOF.
    for _ in 0..50 {
        write_line(&mut w, &sample(CELL, POD_UID, ts, MID));
        ts += 1000;
    }
    w.flush().expect("flush");

    let (code, published, out) = run_gate(&f.facts(CELL), &f.marks(), CELL, POD_UID);
    assert!(
        !published,
        "a series with one unparseable line must FAIL CLOSED — an unparseable fact fails exactly like an \
         absent one, never a silent skip; printed:\n{out}"
    );
    assert_eq!(
        code,
        Some(1),
        "a clean refusal exits 1 (not a signal or another code); printed:\n{out}"
    );
    assert!(
        out.contains(&format!("line {bad_line} is not a HostFacts sample")),
        "the refusal must NAME the exact 1-based FILE line of the malformed sample (line {bad_line}), the \
         same message load_series prints today — a hole in the evidence the operator cannot see is the \
         defect the whole schema exists to prevent; printed:\n{out}"
    );
}

// ─── (4) Reads to EOF: a violation past both brackets is still refused ──────────────────────────────────

/// PROVES: a run-mixer (a sample with a DIFFERENT pod UID) appended AFTER both brackets is still REFUSED —
/// the fold reads the whole file, not just until the brackets are located.
///
/// RATIO — kills: a fold that EARLY-EXITS once both brackets are found (a plausible "optimisation" the
/// design explicitly forbids: *the win is not-RETAINING, not not-READING*). The base series PUBLISHES on
/// its own; the mixer is placed in-window and deep, so an early-exit fold never sees it and publishes a
/// FABRICATED-delta cell, while a full read sees two pod UIDs and refuses.
#[test]
fn streaming_gate_reads_to_eof_and_refuses_a_pod_uid_mixed_late_in_the_series() {
    let f = Fixture::new("mix-uid");
    f.stamp_marks(CELL);
    let mut w = BufWriter::new(File::create(f.facts(CELL)).expect("create series"));
    write_line(&mut w, &sample(CELL, POD_UID, WINDOW_BEGIN_NS - SLACK_NS, BEFORE));
    write_line(&mut w, &sample(CELL, POD_UID, WINDOW_END_NS + SLACK_NS, AFTER));
    let mut ts = WINDOW_BEGIN_NS + 1;
    for _ in 0..DEEP_FILLERS {
        write_line(&mut w, &sample(CELL, POD_UID, ts, MID));
        ts += 1000;
    }
    // The run-mixer: a DIFFERENT pod UID, in-window (never a bracket), DEEP past both brackets.
    write_line(&mut w, &sample(CELL, OTHER_POD_UID, WINDOW_BEGIN_NS + 5_000_000, MID));
    w.flush().expect("flush");

    let (code, published, out) = run_gate(&f.facts(CELL), &f.marks(), CELL, POD_UID);
    assert!(
        !published,
        "a series mixing two pod UIDs is a fabricated delta and must be REFUSED even when the mixer sits \
         far past the brackets — proving the fold reads to EOF; printed:\n{out}"
    );
    assert_eq!(code, Some(1), "a clean refusal exits 1; printed:\n{out}");
    assert!(
        out.to_lowercase().contains("pod-uid"),
        "the refusal must NAME the pod-uid contradiction; printed:\n{out}"
    );
}

/// PROVES the same read-to-EOF property via a cell-binding violation: a sample naming a DIFFERENT cell,
/// appended after both brackets, is still refused.
///
/// RATIO — kills the same early-exit fold from a second angle (cell-binding, not pod-uid), so a fold that
/// happened to keep scanning UIDs but stopped scanning cell names is still caught.
#[test]
fn streaming_gate_reads_to_eof_and_refuses_a_cell_binding_violation_late_in_the_series() {
    let f = Fixture::new("mix-cell");
    f.stamp_marks(CELL);
    let mut w = BufWriter::new(File::create(f.facts(CELL)).expect("create series"));
    write_line(&mut w, &sample(CELL, POD_UID, WINDOW_BEGIN_NS - SLACK_NS, BEFORE));
    write_line(&mut w, &sample(CELL, POD_UID, WINDOW_END_NS + SLACK_NS, AFTER));
    let mut ts = WINDOW_BEGIN_NS + 1;
    for _ in 0..DEEP_FILLERS {
        write_line(&mut w, &sample(CELL, POD_UID, ts, MID));
        ts += 1000;
    }
    // A sample from a DIFFERENT cell (same pod UID, so ONLY cell-binding trips), in-window and deep.
    write_line(&mut w, &sample(OTHER_CELL, POD_UID, WINDOW_BEGIN_NS + 5_000_000, MID));
    w.flush().expect("flush");

    let (code, published, out) = run_gate(&f.facts(CELL), &f.marks(), CELL, POD_UID);
    assert!(
        !published,
        "a series carrying a sample from a DIFFERENT cell must be REFUSED even when it sits far past the \
         brackets — proving the fold reads to EOF; printed:\n{out}"
    );
    assert_eq!(code, Some(1), "a clean refusal exits 1; printed:\n{out}");
    assert!(
        out.to_lowercase().contains("cell-binding"),
        "the refusal must NAME the cell-binding contradiction; printed:\n{out}"
    );
}

// ─── (5) THE NEW PROPERTY: bounded memory — must still PUBLISH under a cap smaller than the series ──────

/// PROVES (the bucket-4 property, and the ONLY test here that bites the load-all gate today): under an
/// address-space cap SMALLER than the series, the gate still reaches the PUBLISH verdict — a load-everything
/// gate cannot, and refuses.
///
/// # The discriminator is PUBLISH-vs-REFUSE, NOT signal-vs-code — and here is why (confirmed on Linux)
///
/// `RLIMIT_AS` is ENFORCED, but Rust's allocator handles it GRACEFULLY: under the cap `malloc`/`mmap` return
/// `ENOMEM`, which `read_to_string` surfaces as a **recoverable `io::Error(OutOfMemory)`** — NOT a SIGABRT.
/// So the load-all gate's `load_series` gets that `Err`, prints `REFUSE — the host facts could not be read:
/// … out of memory`, and exits 1. A signal-vs-code test (`status.code().is_some()`) is therefore SATISFIED
/// by that exit-1 refusal and PASSES against load-all — a false test. (This premise was toolchain-false and
/// only a real `rust:1.96.1` Linux run caught it — CLAUDE.md rule 3b: confirm red-at-HEAD on the real
/// platform.) The correct discriminator is the VERDICT: the huge series is a valid PUBLISHING cell (the same
/// fixture tests 1–4 publish), so
///  * load-all under the cap ⇒ whole-file String won't allocate ⇒ ENOMEM ⇒ **REFUSE / exit 1** (RED at HEAD);
///  * an O(window) streaming fold reads line-by-line under the cap ⇒ **PUBLISH / exit 0** (green only after
///    the fix).
///
/// RATIO — kills: any gate that loads the whole series into memory. It CANNOT be satisfied by "load it all
/// anyway", which is the exact regression this bucket removes.
///
/// # What this test does and does NOT model
///
/// `RLIMIT_AS` models memory-BOUNDEDNESS (graceful `ENOMEM`), so the offline discriminator is
/// publish-vs-refuse. The PRODUCTION defect is `exit 137` — the cgroup OOM-killer's SIGKILL under a 128 MiB
/// **cgroup memory** limit (physical-memory pressure, no graceful `ENOMEM`). Reproducing THAT is the DESIGN's
/// bucket-4 VENUE assertion (the re-smoke generates a long synthetic series inside the collector under its
/// own 128 MiB and asserts NOT exit 137, size-independent), NOT this offline test.
///
/// Two RC8 controls keep the instrument honest:
///  * POSITIVE CONTROL — a SMALL series under the SAME cap must PUBLISH, proving the cap permits real work
///    (not so tight the binary cannot run). If this fails, the cap is wrong, not the gate.
///  * SIZE PRECONDITION — the huge series is asserted to exceed the cap, so a publish cannot be an accident
///    of a too-small file.
///
/// Linux-only: `RLIMIT_AS` is the mechanism that models a per-process memory cap, and the venue is
/// Linux/EKS. On other platforms this is a compiling no-op (a macOS dev box cannot impose the same cap).
#[test]
fn streaming_gate_publishes_a_series_larger_than_a_tight_address_space_cap() {
    #[cfg(not(target_os = "linux"))]
    {
        eprintln!(
            "l3c_verify_streaming: the bounded-memory RLIMIT_AS test is Linux-only (the L3.C venue is \
             Linux/EKS); skipped on this platform"
        );
    }

    #[cfg(target_os = "linux")]
    {
        use std::os::unix::process::CommandExt;

        // 256 MiB. Comfortably above a single-threaded Rust binary's baseline address space (tens of MiB)
        // plus an O(window) fold's few MiB, and well below the huge series' raw byte length below — so a
        // streaming fold PUBLISHES while a load-all `read_to_string` (which needs a contiguous String ≥ the
        // file size) hits ENOMEM and refuses.
        const RLIMIT_AS_BYTES: u64 = 256 * 1024 * 1024;
        // 350 MiB > the cap: `read_to_string` alone cannot fit, independent of realloc doubling.
        const HUGE_TARGET_BYTES: u64 = 350 * 1024 * 1024;

        /// Run the gate with `RLIMIT_AS` set on the child before exec, returning its combined stdout+stderr.
        /// The output is tiny either way (a verdict line + notes on publish, or one REFUSE line on ENOMEM) —
        /// the gate never echoes the input — so capturing it is safe even for the huge series.
        fn run_under_rlimit(
            facts: &Path,
            marks: &Path,
            expect_cell: &str,
            expect_pod_uid: &str,
            rlimit_bytes: u64,
        ) -> String {
            let cell_s = cell_fixture().to_string_lossy().into_owned();
            let facts_s = facts.to_string_lossy().into_owned();
            let marks_s = marks.to_string_lossy().into_owned();
            let mut cmd = Command::new(env!("CARGO_BIN_EXE_l3c-verify"));
            cmd.args([
                "--cell",
                cell_s.as_str(),
                "--label-sandbox",
                "gvisor",
                "--label-cpu-limit",
                "0.5",
                "--label-idle",
                "spin",
                "--label-expect-throttle",
                "yes",
                "--expect-cell",
                expect_cell,
                "--expect-pod-uid",
                expect_pod_uid,
                "--host-facts",
                facts_s.as_str(),
                "--window-marks",
                marks_s.as_str(),
            ]);
            // SAFETY: `setrlimit` is async-signal-safe and touches only the forked child, before exec.
            unsafe {
                cmd.pre_exec(move || {
                    let limit = libc::rlimit {
                        rlim_cur: rlimit_bytes as libc::rlim_t,
                        rlim_max: rlimit_bytes as libc::rlim_t,
                    };
                    if libc::setrlimit(libc::RLIMIT_AS, &limit) != 0 {
                        return Err(std::io::Error::last_os_error());
                    }
                    Ok(())
                });
            }
            let output = cmd.output().expect("spawn l3c-verify under an address-space rlimit");
            format!(
                "{}{}",
                String::from_utf8_lossy(&output.stdout),
                String::from_utf8_lossy(&output.stderr)
            )
        }

        /// Stream a huge canonical series until the file is at least `target_bytes`, returning the bytes
        /// written. Never holds more than one line in the test process.
        fn write_huge_series(path: &Path, cell: &str, pod_uid: &str, target_bytes: u64) -> u64 {
            let mut w = BufWriter::new(File::create(path).expect("create the huge series"));
            let mut written = 0u64;
            written += write_line(&mut w, &sample(cell, pod_uid, WINDOW_BEGIN_NS - SLACK_NS, BEFORE)) as u64;
            written += write_line(&mut w, &sample(cell, pod_uid, WINDOW_END_NS + SLACK_NS, AFTER)) as u64;
            let mut ts = WINDOW_BEGIN_NS + 1;
            while written < target_bytes {
                written += write_line(&mut w, &sample(cell, pod_uid, ts, MID)) as u64;
                ts += 1000;
                if ts >= WINDOW_END_NS {
                    ts = WINDOW_BEGIN_NS + 1;
                }
            }
            w.flush().expect("flush the huge series");
            written
        }

        let f = Fixture::new("rlimit");
        f.stamp_marks(CELL);

        // POSITIVE CONTROL: a small series under the SAME cap must PUBLISH.
        let small = f.facts("small");
        write_canonical_series(&small, CELL, POD_UID, 500);
        let control_out = run_under_rlimit(&small, &f.marks(), CELL, POD_UID, RLIMIT_AS_BYTES);
        assert!(
            control_out.contains("PUBLISH cell="),
            "POSITIVE CONTROL: a SMALL series under a {} MiB address-space cap must PUBLISH — proving the cap \
             permits real work (not so tight the binary cannot run). If this fails the cap is wrong, not the \
             gate (RC8: authenticate the instrument). printed:\n{control_out}",
            RLIMIT_AS_BYTES >> 20
        );

        // THE BITE: a series whose raw bytes exceed the cap.
        let huge = f.facts("huge");
        let bytes = write_huge_series(&huge, CELL, POD_UID, HUGE_TARGET_BYTES);
        assert!(
            bytes > RLIMIT_AS_BYTES,
            "the huge series ({bytes} bytes) must exceed the {} byte cap, or a publish proves nothing",
            RLIMIT_AS_BYTES
        );
        let huge_out = run_under_rlimit(&huge, &f.marks(), CELL, POD_UID, RLIMIT_AS_BYTES);
        assert!(
            huge_out.contains("PUBLISH cell="),
            "BOUNDED MEMORY: the gate must PUBLISH a {} MiB series under a {} MiB address-space cap. A \
             load-everything gate (`read_to_string` + Vec<HostFacts>) cannot allocate the whole-file String \
             under the cap ⇒ graceful ENOMEM ⇒ REFUSE / exit 1 (RED at HEAD); a single-pass O(window) fold \
             reads line-by-line under the cap ⇒ PUBLISH. NOTE: RLIMIT_AS models memory-BOUNDEDNESS (graceful \
             ENOMEM), so the discriminator here is publish-vs-refuse — the production exit-137 (the cgroup \
             OOM-killer's SIGKILL under a 128 MiB cgroup memory limit) is the VENUE assertion's job, not this \
             offline test. printed:\n{huge_out}",
            HUGE_TARGET_BYTES >> 20,
            RLIMIT_AS_BYTES >> 20
        );
    }
}
