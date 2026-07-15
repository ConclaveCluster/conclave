//! `l3c-verify` — the L3.C FAIL-CLOSED AUTHENTICITY GATE (SPEC §8 D16).
//!
//! Usage:
//!
//! ```text
//! l3c-verify --cell <artifact.json> --host-facts <cell>.jsonl --window-marks <dir> \
//!            --expect-cell <name> --expect-pod-uid <uid> \
//!            --label-sandbox <runc|gvisor> --label-cpu-limit <max|N.N> \
//!            --label-idle <spin|backoff|none> --label-expect-throttle <yes|no|open> \
//!            [--subject-facts <envfacts.json>]
//! ```
//!
//! **Every flag is REQUIRED** (`--subject-facts` excepted: it supplies the SUBJECT's own capture for a
//! two-POD cell, where the artifact's emitter is the driver and cannot see the subject's cgroup).
//! Exit ZERO ⇒ **PUBLISH**. Non-zero ⇒ **REFUSE**, printing a line that NAMES each contradicted fact
//! (a refusal nobody can read is a refusal nobody will honour).
//!
//! # What it is for
//!
//! The S0.3 lesson generalized (where `/tmp`-on-tmpfs nearly published a RAM number labelled "EBS"):
//!
//! > **An L3.C number that cannot prove it ran under a quota, and actually throttled, is not evidence —
//! > it is a label.**
//!
//! Every cell of the L3.C matrix carries a LABEL (sandbox × cpu-limit × idle) the operator attached, and a
//! MEASUREMENT read from the kernel OUTSIDE the sandbox (`l3c-hostfacts`). This gate holds the two against
//! each other and REFUSES on contradiction.
//!
//! # ★ THE DELTA BRACKETS THE MEASUREMENT WINDOW, NOT THE POD ★ (design D3 — the R1 P0)
//!
//! `--host-facts` is a **SAMPLE SERIES** (one `HostFacts` line per pod per poll, ≥10 Hz), and
//! `--window-marks` is the directory the SUBJECT stamped `<cell>.sweep-begin` / `.sweep-end` into. The gate
//! selects the LAST sample at-or-before the begin mark and the FIRST sample at-or-after the end mark,
//! DIFFERENCES them, and **REFUSES if no bracketing pair exists.**
//!
//! **The mark's MTIME is the timestamp — set by the HOST kernel** (through the gofer, under gVisor) — never
//! a timestamp the subject wrote into the file. A sandbox-written timestamp is the sandbox's own account of
//! when it started: the M6 alibi problem in the TIME dimension.
//!
//! Why it is not optional: a pod's counters accrue from POD CREATION — pause setup, image start, dynamic
//! linking, the 64 MiB log allocation, and under gVisor the sentry+gofer boot, which exceeds 50 ms of CPU
//! inside a 100 ms period. **Pod creation is not measurement start.** Reading the pod-LIFETIME counters
//! would make boot throttling decide every verdict: the naive-cell trap becomes a rubber stamp, every
//! unthrottled CONTROL is refused as contaminated, and every backoff cell publishes
//! *"★ D13 REFUTATION CANDIDATE ★"* out of container start-up CPU.
//!
//! # The refusals, and why each is a number that would otherwise be published and believed
//!
//!  * **the naive-cell trap** — a SPIN-under-quota cell whose WINDOW recorded ZERO throttling. The quota
//!    never bit, so the cell proves nothing about D13 — and yet its curve is perfectly plausible. It is NOT
//!    a rule about the number `nr_throttled == 0`: the same counters under a `backoff` label must PUBLISH,
//!    because a parked duty loop that never exhausts its quota is exactly what D13 predicts. The gate
//!    reasons about the LABEL.
//!  * **a window that was never measured** (D4) — a quota IS attached and ZERO CFS periods elapsed across
//!    the window. A fully zeroed counter block is what ANY read failure produces, and it publishes as "the
//!    outcome D13 predicts" on the `open` arm and passes every `no` control.
//!  * **a cell that iterated on no CPU** (D4) — `usage_usec == 0` while the cell measured something is
//!    physically impossible, and it drives the second witness to `0` and the conservation residual to 100 %
//!    of the window — which our own disclosure tells the operator to read as the Sentry burning CPU on our
//!    behalf. A missing field manufacturing the headline finding.
//!  * **the wrong sandbox** — DERIVED from the host kernel's `/proc/<pid>/exe` links (design D5), never
//!    consumed as the producer's conclusion. A producer whose conclusion disagrees with its own evidence is
//!    REFUSED.
//!  * **facts about a DIFFERENT RUN** (design D6) — `--expect-pod-uid`. The cell NAME is invariant across
//!    re-runs, and a cell is re-run precisely when it was refused.
//!  * **a restarted container** — the pod slice SURVIVES a container restart, so the dead attempt's CPU and
//!    throttling are inside the counters this cell publishes.
//!  * **an unmeasured cell** — a `valid:false` run, an empty curve (M2), or a SELF-TRUNCATED cadence run (M7).
//!  * **AN ABSENT FACT IS A MISMATCH, NEVER A PASS** — and `LookupFailed` is not the same fact as
//!    `AbsentByConstruction`. The collector's silence is not evidence.

use std::collections::BTreeSet;
use std::io::BufRead;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use conclave_bench::drift::{CurvePoint, EnvFacts, Provenance};
use conclave_bench::env::{label_millicpu, quota_millicpu};
use conclave_bench::hostfacts::{
    CgroupCounters, CgroupSample, Fact, HOST_FACTS_SCHEMA_VERSION, HostFacts, LABEL_GVISOR, LABEL_RUNC, RestartBracket,
    SandboxBracket, SandboxIdentity, WindowMark, pre_bracket_status, window_mark_unix_ns,
};
use serde::Deserialize;

/// The idle strategies the L3.C matrix runs (the label's accepted values). `none` is a cell with NO duty
/// loop at all — `ring`/`framed`/`tcp` measure a data structure or a transport and never run a node — and
/// it is DESCRIPTIVE, never a bypass: quota, sandbox, cell-binding and measured-something all still apply,
/// and its throttling evidence is held against the same pre-registered expectation as every other cell's.
const IDLE_SPIN: &str = "spin";
const IDLE_BACKOFF: &str = "backoff";
const IDLE_NONE: &str = "none";

/// ★ DEBT-10a ★ The largest bracket SLACK, in whole CFS periods, at which a backoff/`open` cell's throttling
/// disclosure is still trustworthy. ABOVE it the bracket samples sit so far outside the marked window that
/// the windowed delta is not a measurement of the window at all, so the gate REFUSES the cell rather than
/// publish a `SLACK-AMBIGUOUS` note (or a refutation) on a bracket that never bracketed the window —
/// FIND-R2-1's `nr_throttled <= slack_periods` downgrade is only honest while the slack is itself bounded.
///
/// At the ratified ≥10 Hz poll cadence a healthy bracket has ≤1-2 periods of slack. Even a collector degraded
/// to ~1 Hz on each side — the P1-3 self-throttling hazard that inflates `slack_periods` — produces only ~20
/// periods and still legitimately brackets (which FIND-R2-1 discloses as `SLACK-AMBIGUOUS` and PUBLISHES, and
/// `l3c_gate_r2_fixes.rs` pins). 100 periods (10 s of total slack at a 100 ms period) sits an order of
/// magnitude above that yet well below a bracket whose slack rivals the measurement window itself (the
/// shortest L3.C sweep is 20 s / 200 periods) — such a bracket is bracketing the POD, not the window.
const SLACK_CAP_PERIODS: u64 = 100;

/// The usage banner, printed on `--help`/`-h` (stdout, exit 0) and beneath a parse error (stderr, exit 1).
const USAGE: &str = "usage: l3c-verify --cell <artifact.json> --host-facts <cell>.jsonl --window-marks <dir> \
     --expect-cell <name> --expect-pod-uid <uid> --label-sandbox <runc|gvisor> \
     --label-cpu-limit <max|N.N> --label-idle <spin|backoff|none> \
     --label-expect-throttle <yes|no|open> [--subject-facts <envfacts.json>] \
     [--instrument-facts <peer.jsonl>]";

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();

    // ★ FIND-2-1 ★ `--help`/`-h` is a fast-path handled BEFORE the (flag, value) loop: the campaign's
    // pre-flight PROBES the gate's existence with `l3c-verify --help`, and the pair parser reading
    // `args[index + 1]` as a value for `--help` returned `Err("--help requires a value")` ⇒ exit 1 ⇒
    // `set -e` killed the smoke before a single geometry ran, aborting the whole campaign on a healthy gate.
    if args.iter().any(|arg| arg == "--help" || arg == "-h") {
        println!("{USAGE}");
        return ExitCode::SUCCESS;
    }

    let cli = match Cli::parse(&args) {
        Ok(cli) => cli,
        Err(message) => {
            eprintln!("l3c-verify: REFUSE — {message}");
            eprintln!("{USAGE}");
            return ExitCode::FAILURE;
        }
    };

    let cell = match load_cell(&cli.cell) {
        Ok(cell) => cell,
        Err(message) => {
            eprintln!("l3c-verify: REFUSE — the cell could not be read: {message}");
            return ExitCode::FAILURE;
        }
    };
    // ★ THE WINDOW IS RESOLVED FIRST ★ (design L3C-4 BUCKET 4), because the streaming fold needs the
    // begin/end marks to select the bracket EXTREMA in the SAME pass it validates every line. A missing mark
    // is NOT a hard exit here — it is surfaced by `verify` as a `window` refusal in the same position the
    // load-all gate produced it, so the refusal order is unchanged. The mtime is the timestamp, never the
    // file's content (the M6 alibi problem in the TIME dimension).
    let window_result = load_window(&cli.window_marks, &cli.expect_cell);
    let window = window_result.as_ref().ok().copied();

    // A SERIES with a hole in it is a series with a hole in it: ONE unparseable line refuses the file. A
    // skipped line is a hole in the evidence the operator cannot see — and the bracketing pair may be
    // exactly the line that failed. STREAMED in a single O(window) pass (claim 9), never a retained
    // `Vec<HostFacts>` of the whole 63 MB file.
    let subject = match stream_series(
        &cli.host_facts,
        window,
        Some(BindExpect {
            expect_cell: &cli.expect_cell,
            expect_pod_uid: &cli.expect_pod_uid,
        }),
    ) {
        Ok(subject) => subject,
        Err(message) => {
            // NEVER a silent fallback to the in-pod capture: the operator asked for the authoritative
            // source, and quietly authenticating the cell against the sandbox's own alibi instead is the
            // exact hole this flag closes.
            eprintln!("l3c-verify: REFUSE — the host facts could not be read: {message}");
            return ExitCode::FAILURE;
        }
    };

    // WHOSE in-pod facts? The SUBJECT's — the cgroup that carried the cell's quota. On a single-pod cell
    // that is the emitter's own capture, which lives in the artifact. On the TWO-POD session cell the
    // emitter is the DRIVER, in a different (generous) cgroup in a different pod, so its capture describes
    // the INSTRUMENT and the subject writes its own via `conclave-node --env-out`, supplied here.
    //
    // Getting this wrong is not a cosmetic error: cross-checking the driver's container against the node's
    // host facts reports a DIVERGENCE on every session cell — including runc — and our own documentation
    // reads such a divergence as a finding about gVisor's /proc virtualization. It is not a finding. It is
    // a different container.
    let subject_facts = match cli.subject_facts.as_deref().map(load_env_facts) {
        Some(Ok(facts)) => Some(facts),
        Some(Err(message)) => {
            eprintln!("l3c-verify: REFUSE — the subject's env facts could not be read: {message}");
            return ExitCode::FAILURE;
        }
        None => cell.provenance.env_facts.clone(),
    };

    // The PACER's own host-facts series (FIND-2-3). Streamed the same fail-closed way as the subject's (an
    // unreadable instrument series is a REFUSE, never a silent skip of the coordinated-omission check), but
    // WITHOUT a bind fold: the gate never binds the instrument to a cell/UID — it only brackets it against
    // the subject's window to read the pacer's own windowed throttling.
    let instrument = match cli.instrument_facts.as_deref() {
        Some(path) => match stream_series(path, window, None) {
            Ok(series) => Some(series),
            Err(message) => {
                eprintln!("l3c-verify: REFUSE — the pacer's instrument facts could not be read: {message}");
                return ExitCode::FAILURE;
            }
        },
        None => None,
    };

    let verdict = verify(
        &cell,
        &cli,
        &subject,
        window_result,
        subject_facts.as_ref(),
        instrument.as_ref(),
    );
    for note in &verdict.notes {
        println!("{note}");
    }
    if verdict.refusals.is_empty() {
        println!(
            "PUBLISH cell={} metric={} sandbox={} cpu_limit={} idle={}",
            cli.cell.display(),
            cell.metric,
            cli.label.sandbox,
            cli.label.cpu_limit,
            cli.label.idle
        );
        return ExitCode::SUCCESS;
    }
    for refusal in &verdict.refusals {
        eprintln!("l3c-verify: REFUSE {} — {}", refusal.fact, refusal.detail);
    }
    eprintln!(
        "l3c-verify: REFUSE cell={} ({} contradiction(s)) — the measurement contradicts the label, so this \
         number is not evidence",
        cli.cell.display(),
        verdict.refusals.len()
    );
    ExitCode::FAILURE
}

/// One contradiction between what a cell CLAIMS and what the kernel SAID.
struct Refusal {
    /// The contradicted fact, NAMED — an operator who cannot see what to fix will not honour the gate.
    fact: &'static str,
    /// The evidence, in the kernel's own numbers.
    detail: String,
}

impl Refusal {
    fn new(fact: &'static str, detail: String) -> Refusal {
        Refusal { fact, detail }
    }
}

/// What the gate concluded: the CONTRADICTIONS that block publication, and the DISCLOSURES that do not.
///
/// The distinction is load-bearing. An expected absence with a known cause (no container cgroup under
/// runsc) is a note; a contradiction between what a cell claims and what the kernel said is a refusal.
/// Collapsing the two either publishes contradictions or refuses the whole gVisor half of the matrix.
struct Verdict {
    /// Every contradiction found (never just the first), so one run names everything to fix.
    refusals: Vec<Refusal>,
    /// Things the operator must SEE but that do not block publication.
    notes: Vec<String>,
}

/// What the cell PRE-REGISTERED about its own quota pressure — and therefore which contradictions the
/// gate may refuse.
///
/// ★ GATE ON PHYSICS, NEVER ON THE HYPOTHESIS ★ (CLAUDE.md rule 6). Two successive guards in this slice
/// destroyed the very experiments they were protecting: one refused the unthrottled CONTROL, and its
/// "symmetric" replacement would have refused a **D13 REFUTATION** as though it were an instrument fault.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ExpectThrottle {
    /// Throttling is expected PHYSICS: a busy-spin loop wants a whole core, so a tight quota MUST throttle
    /// it. Zero throttling ⇒ REFUSE (the naive-cell trap — the quota never bit).
    Yes,
    /// NOT throttling is expected PHYSICS: a 2.0 quota cannot throttle one spinning thread. This is the
    /// UNTHROTTLED CONTROL, the only cell that separates VENUE cost from QUOTA cost. Throttling ⇒ REFUSE
    /// (a contaminated control is not a control).
    No,
    /// THE QUESTION UNDER TEST. D13 predicts a parked loop does not exhaust its quota, so a backoff cell
    /// that DOES throttle is D13 REFUTED — the most valuable result the matrix can produce. Both outcomes
    /// are DISCLOSED and PUBLISHED; neither is gated, or the gate deletes the answer.
    ///
    /// Permitted ONLY where the answer is genuinely open. REFUSED for a spin cell, where the expectation is
    /// physics and `open` would be a back door: label every suspicious spin cell `open` and the naive-cell
    /// trap never fires again.
    Open,
}

/// The cell's LABEL: what the operator says this cell is.
struct Label {
    /// `runc` | `gvisor`.
    sandbox: String,
    /// `max` (no quota expected) or a decimal CPU count (`0.5`, `1`, `2.0`).
    cpu_limit: String,
    /// `spin` | `backoff` | `none` (a cell with NO duty loop at all).
    idle: String,
    /// The PRE-REGISTERED throttling expectation. REQUIRED on every cell — see [`Cli::parse`].
    expect_throttle: ExpectThrottle,
}

/// The HOST-OBSERVED measurement window: the mtimes the subject's marks carry.
#[derive(Debug, Clone, Copy)]
struct Window {
    /// `<cell>.sweep-begin`'s mtime, in ns since the epoch — set by the HOST kernel.
    begin_ns: u64,
    /// `<cell>.sweep-end`'s mtime, in ns since the epoch — set by the HOST kernel.
    end_ns: u64,
}

/// The two samples that BRACKET the window, and the counters accrued BETWEEN them.
struct Brackets<'a> {
    /// The LAST sample at or before the begin mark.
    before: &'a HostFacts,
    /// The FIRST sample at or after the end mark.
    after: &'a HostFacts,
    /// The pod slice as it stood before the window.
    before_pod: &'a CgroupSample,
    /// The pod slice as it stood after the window.
    after_pod: &'a CgroupSample,
    /// `after - before` — the ONLY counters any verdict is reached from.
    delta: CgroupCounters,
    /// The HOST-observed window the samples bracket — carried so the BRACKETING SLACK (how far the samples
    /// sit outside the window) can be computed in CFS periods (FIND-R2-1).
    window: Window,
}

/// Decide whether the cell may be PUBLISHED, collecting EVERY contradiction (never just the first) so one
/// run names everything an operator has to fix.
///
/// The HOST facts are AUTHORITATIVE throughout — quota, throttling, and sandbox identity are all read from
/// them. The cell's own `env_facts` are required to be PRESENT (an absent fact is a mismatch, and their
/// presence is what keeps `floor`'s capture from being phantom-wired), but they are never the evidence a
/// verdict rests on: inside a gVisor sandbox, they are the sandbox's account of itself.
fn verify(
    cell: &Cell,
    cli: &Cli,
    subject: &StreamedSeries,
    window_result: Result<Window, String>,
    subject_facts: Option<&EnvFacts>,
    instrument: Option<&StreamedSeries>,
) -> Verdict {
    let mut refusals: Vec<Refusal> = Vec::new();
    let mut notes: Vec<String> = Vec::new();
    let label = &cli.label;

    // ── (0) The SERIES itself: it must be about ONE pod, and about THE pod under test. Folded incrementally
    // over the single streaming pass (claim 9), never a retained `Vec<HostFacts>`.
    bind_series_to_the_run(subject, cli, &mut refusals);

    // ── (1) An UNMEASURED cell is not evidence, however authentic its environment. Three shapes of it: a
    // `valid:false` run, a sweep whose every offered rate went RUN INVALID (M2), and a cadence run that was
    // SELF-TRUNCATED (M7) — whose `cycle_cost` looks EXACTLY like a healthy cell's, so `valid` is the only
    // thing that can catch it.
    if !cell.valid {
        refusals.push(Refusal::new(
            "unmeasured",
            format!(
                "the run marked itself INVALID: {}",
                cell.invalid_reason
                    .as_deref()
                    .unwrap_or("(the artifact records no reason)")
            ),
        ));
    } else if !cell.has_measurement() {
        refusals.push(Refusal::new(
            "unmeasured",
            "the cell carries no measurement at all: no curve points and no duty-loop iterations".to_string(),
        ));
    }

    // ── (1b) The MEASURED idle vs the LABELLED idle (Drift L3C-R2-001). A cadence artifact RECORDS the
    // idle strategy its duty loop actually ran; when it does, that record is BOUND to `--label-idle`. A spin
    // cell relabelled `backoff` (which then unlocks `open`) would otherwise disarm the naive-cell trap while
    // appearing covered. A sweep cell carries no measured idle, so nothing is bound there — the field is
    // `Option`, and the binding is scoped to the artifact that actually observed the strategy.
    if let Some(measured_idle) = &cell.idle
        && measured_idle != &label.idle
    {
        refusals.push(Refusal::new(
            "idle",
            format!(
                "the cadence artifact MEASURED idle={measured_idle:?} but the label says idle={:?}: the run's \
                 own record of which idle strategy it ran contradicts the operator's label. A spin cell \
                 relabelled `backoff` would unlock `open` and walk straight past the naive-cell trap, so the \
                 measured idle is BOUND to the label and a mismatch on a cadence artifact is refused",
                label.idle
            ),
        ));
    }

    // ── (2) ★ THE WINDOW ★ (D3). Without a host-observed bracket there is NO delta — and the gate must
    // never fall back to the earliest sample it happens to have, because that fallback IS the R1 P0: the
    // delta silently becomes the pod-LIFETIME absolute and the naive-cell trap becomes a rubber stamp.
    // The window is computed in `main` (BEFORE the stream, so the fold knows begin/end and selects the
    // extrema in one pass); its error is surfaced HERE, in the same position it was before, so the refusal
    // order is unchanged.
    let window = match window_result {
        Ok(window) => Some(window),
        Err(message) => {
            refusals.push(Refusal::new("window", message));
            None
        }
    };
    let brackets =
        window.and_then(
            |window| match brackets_from(subject.before.as_ref(), subject.after.as_ref(), window) {
                Ok(brackets) => {
                    notes.push(disclose_window(&brackets, window, cell));
                    Some(brackets)
                }
                Err(message) => {
                    refusals.push(Refusal::new("window", message));
                    None
                }
            },
        );

    // ── (2b) The PACER (FIND-2-3). If the instrument threw off coordinated omission by throttling across
    // the SAME window, the subject's number is contaminated at the source. Checked here, off the subject's
    // own bracket, so a two-pod cell whose pacer had no headroom is refused rather than silently published.
    if let (Some(window), Some(instrument)) = (window, instrument) {
        check_instrument_facts(instrument, window, &mut refusals);
    }

    let Some(brackets) = brackets else {
        // Nothing downstream can be evaluated: every gated fact is read off the bracket samples, and
        // guessing which samples they would have been is precisely the defect this gate exists to prevent.
        return Verdict { refusals, notes };
    };

    // ── (3) The SANDBOX, DERIVED from the host kernel's exe links (D5) — never consumed as the producer's
    // conclusion. Both bracket samples must agree, and the producer's claim must agree with its own evidence.
    let identity = check_identity(&brackets, label, &mut refusals, &mut notes);

    // ── (4) The facts the gate used to IGNORE (D6). Facts nobody reads are phantom evidence.
    check_restart_count(&brackets, &mut refusals);
    check_runtime_version(&brackets, &mut refusals, &mut notes);
    check_container_cgroup(&brackets, identity, &mut refusals, &mut notes);

    // ── (5) The QUOTA the label claims vs the quota the HOST says was attached to the POD SLICE — the sole
    // enforcement point under runsc (M9: the app container has no cgroup of its own, and its sandbox scope
    // is UNLIMITED; the quota binds only because the scope is a child of the slice).
    let quota = check_quota(&brackets, label, &mut refusals);

    // ── (6) ★ THE PHYSICS TOOTH (D4) ★ — the window must have been a window.
    check_physics(&brackets, cell, quota, &mut refusals);

    // ── (7) THE THROTTLING EVIDENCE, held against what the cell PRE-REGISTERED.
    check_throttling(&brackets, label, &mut refusals, &mut notes);

    // ── (8) The IN-POD (SUBJECT) facts: the disclosed cross-check, and what makes `floor`'s capture
    // un-phantomable (delete the capture and a runc cell can never publish).
    let facts = subject_facts.cloned().unwrap_or_default();
    check_in_pod_facts(&facts, label, &mut refusals, &mut notes);
    notes.extend(cross_check(&facts, &brackets, identity));
    if let Some(instrument) = &cell.provenance.instrument_env_facts {
        notes.push(format!(
            "INSTRUMENT-ENV cpu_max={:?} cpu_stat_delta={:?} (the PACER's cgroup — a DIFFERENT container in \
             a DIFFERENT pod from the subject; disclosed, never cross-checked against the subject's host facts)",
            instrument.cpu_max, instrument.cpu_stat_delta
        ));
    }

    // ── (9) The witnesses and the D16/DEBT-7 disclosures.
    notes.extend(host_witness(cell, &facts, &brackets, label));
    notes.extend(memory_disclosure(&facts, label));

    Verdict { refusals, notes }
}

// ─── (0) The series binds to THE RUN, not to the NAME (design D6) ─────────────────────────────────────

/// Bind the facts to THIS run: the schema they were written in, the CELL they name, and — the only thing
/// that actually changes between two runs of the same cell — **the POD UID**.
///
/// ★ WRITE THE RATIO ★ `--expect-cell` compares `host.cell` against `expect_cell`. **Both sides are the
/// cell name, on every run, forever.** The term that changes on a re-run — the pod UID — appears in
/// NEITHER, so `--expect-cell` is MATHEMATICALLY INVARIANT to the stale-facts error it was documented to
/// catch. It is kept because it still catches a MIS-PAIRED invocation (this artifact against that cell's
/// facts), which is a different error and a real one. **`--expect-pod-uid` is what catches the stale one**,
/// and it is taken from the CLUSTER (`kubectl get pod -o jsonpath='{.metadata.uid}'`), never from the
/// document being authenticated: a check whose expectation is derived from its subject cannot fail.
fn bind_series_to_the_run(subject: &StreamedSeries, cli: &Cli, refusals: &mut Vec<Refusal>) {
    if !subject.non_empty {
        refusals.push(Refusal::new(
            "host-facts",
            "the host-facts series is EMPTY: no sample of this pod's cgroup was ever taken, so there is \
             nothing to bracket the measurement window with"
                .to_string(),
        ));
        return;
    }
    // The bind checks were folded incrementally over the streaming pass — the FIRST offending sample of each
    // kind, and the distinct-pod-UID set — never a retained `Vec<HostFacts>`. The refusals below reconstruct
    // exactly what the load-all `bind_series_to_the_run` produced, in the same order and with the same text.
    let bind = subject
        .bind
        .as_ref()
        .expect("the subject stream always folds bind state");
    if let Some(schema_version) = bind.bad_schema {
        refusals.push(Refusal::new(
            "host-facts",
            format!(
                "the host facts are schema_version {schema_version} and this gate speaks \
                 {HOST_FACTS_SCHEMA_VERSION}: a producer and a consumer that disagree about the SHAPE of the \
                 evidence must fail loudly, because every field below would then be interpreted under the \
                 wrong contract"
            ),
        ));
    }
    if let Some(cell) = &bind.bad_cell {
        refusals.push(Refusal::new(
            "cell-binding",
            format!(
                "the host facts describe cell {:?} but this artifact was published as {:?}: these two files \
                 are not from the same cell at all",
                cell, cli.expect_cell
            ),
        ));
    }

    // A series that mixes TWO PODS' samples is a run-mixer — and a bracketing pair drawn across two pods is
    // a FABRICATED delta. NEVER silently filter it: the honest bracketing pair may be present, so a gate
    // that quietly picks it publishes a number assembled from a file nobody can trust. The distinct set is
    // bounded ([`DISTINCT_UID_CAP`]) — one distinct UID by construction of a per-cell file, two on a mixer.
    if bind.distinct_uids.len() > 1 {
        let uids: Vec<&str> = bind.distinct_uids.iter().map(String::as_str).collect();
        refusals.push(Refusal::new(
            "pod-uid",
            format!(
                "the host-facts series mixes {} DIFFERENT pods ({}): a bracketing pair drawn across two pods \
                 is a fabricated delta. This is exactly what N=3×M=3 produces if /facts/<cell>.* is not \
                 deleted before each cell — nine same-named pods against one cell-keyed file",
                uids.len(),
                uids.join(", ")
            ),
        ));
    }
    if let Some(pod_uid) = &bind.bad_uid {
        refusals.push(Refusal::new(
            "pod-uid",
            format!(
                "the host facts describe pod_uid {:?} but the pod under test is {:?}. The cell NAME still \
                 matches — it always will, on every re-run, forever — so --expect-cell cannot see this. On a \
                 re-run (and a cell is re-run precisely when it was REFUSED) the gate would authenticate THIS \
                 run's numbers against LAST run's environment: the fact is present, authentic, and about \
                 something else entirely",
                pod_uid, cli.expect_pod_uid
            ),
        ));
    }
}

// ─── (2) The window and its brackets (design D3) ──────────────────────────────────────────────────────

/// The HOST-OBSERVED window, from the MTIMES of the marks the subject stamped.
///
/// **The mtime, never the file's content.** The subject writes an EMPTY file; the HOST kernel timestamps
/// it (through the gofer, under gVisor). A timestamp the sandbox wrote INTO the file would be the sandbox's
/// own account of when it started — the M6 alibi problem in the TIME dimension, and it would put the one
/// term that decides which counters belong to the measurement back inside the thing under test.
fn load_window(marks: &Path, cell: &str) -> Result<Window, String> {
    let begin_ns = window_mark_unix_ns(marks, cell, WindowMark::Begin).map_err(|e| {
        format!(
            "the subject stamped NO measurement window: {e}. `floor --mark-window <dir> --run <cell>` \
             touches <dir>/<cell>.sweep-begin before the first offered rate and .sweep-end after the last, \
             and the HOST kernel sets their mtime. Without them NOTHING says which of the pod's counters \
             belong to the measurement, and the delta would silently become a pod-LIFETIME absolute"
        )
    })?;
    let end_ns = window_mark_unix_ns(marks, cell, WindowMark::End)
        .map_err(|e| format!("the subject stamped no END of its measurement window: {e}"))?;
    if end_ns < begin_ns {
        return Err(format!(
            "the measurement window ENDS ({end_ns} ns) before it BEGINS ({begin_ns} ns) — these two marks \
             are not one window"
        ));
    }
    Ok(Window { begin_ns, end_ns })
}

/// ★ THE BRACKETING PAIR ★ — validate the two extrema the STREAMING fold ([`fold_bracket_candidate`])
/// selected: the LAST sample at or before the window opened (max `sampled_at`), and the FIRST at or after it
/// closed (min `sampled_at`). **REFUSE if either does not exist, or carries no pod-cgroup reading.**
///
/// This is the VALIDATION half of the old `bracket()` — split out so the exact refusal messages the gate
/// and its tests depend on are preserved byte-for-byte, while the series itself is streamed and never held
/// in memory (design L3C-4 BUCKET 4, claim 9). A gate that selected by INDEX (`sample[0]`, `sample[len-1]`)
/// gets a plausible answer on a tidy series and the WRONG one on every real series: only the sample
/// TIMESTAMPS against the mark MTIMES say which counters belong to the measurement.
fn brackets_from<'a>(
    before: Option<&'a HostFacts>,
    after: Option<&'a HostFacts>,
    window: Window,
) -> Result<Brackets<'a>, String> {
    let before = before.ok_or_else(|| {
        format!(
            "NO host-facts sample was taken at or before the window opened ({} ns): with no left \
             bracket, no windowed delta exists — and falling back to the earliest sample we happen to \
             have would silently restore the pod-LIFETIME absolute the whole mechanism exists to \
             remove (the collector polls at 10 Hz; a cell with no pre-window sample never had a \
             collector watching it)",
            window.begin_ns
        )
    })?;
    let after = after.ok_or_else(|| {
        format!(
            "NO host-facts sample was taken at or after the window closed ({} ns): half a delta is not a \
             delta, and the LAST sample we happen to have was taken DURING the measurement, not after it",
            window.end_ns
        )
    })?;

    let (Some(before_pod), Some(after_pod)) = (before.pod_cgroup.present(), after.pod_cgroup.present()) else {
        return Err(format!(
            "a bracketing sample carries no POD cgroup reading (before: {}, after: {}) — the pod slice is \
             the SOLE enforcement point under runsc (M9), so a bracket without it has measured nothing. A \
             `lookup-failed` is the collector's silence, not a fact",
            before.pod_cgroup.state(),
            after.pod_cgroup.state()
        ));
    };
    Ok(Brackets {
        before,
        after,
        before_pod,
        after_pod,
        delta: after_pod.cpu_stat.delta(&before_pod.cpu_stat),
        window,
    })
}

/// Fold one sample into the running bracket extrema, ORDER-INDEPENDENTLY — the SELECTION half of the old
/// `bracket()`, as a single-pass fold that retains at most the two current best samples (claim 9).
///
/// The tie-breaking matches the old `filter(..).max_by_key(..)` / `min_by_key(..)` EXACTLY, so an
/// out-of-order series reaches the identical verdict (streaming test 2 guards this):
///  * BEFORE = max `sampled_at ≤ begin`. [`Iterator::max_by_key`] returns the LAST of equal-key elements, so
///    a later sample with an EQUAL timestamp REPLACES the current best ⇒ the guard is `≥`.
///  * AFTER = min `sampled_at ≥ end`. [`Iterator::min_by_key`] returns the FIRST of equal-key elements, so a
///    later sample with an equal timestamp does NOT replace ⇒ the guard is strict `<`.
fn fold_bracket_candidate(
    sample: &HostFacts,
    window: Window,
    before: &mut Option<HostFacts>,
    after: &mut Option<HostFacts>,
) {
    let ts = sample.sampled_at_unix_ns;
    if ts <= window.begin_ns && before.as_ref().is_none_or(|b| ts >= b.sampled_at_unix_ns) {
        *before = Some(sample.clone());
    }
    if ts >= window.end_ns && after.as_ref().is_none_or(|a| ts < a.sampled_at_unix_ns) {
        *after = Some(sample.clone());
    }
}

/// The bracketing SLACK in whole CFS periods: how many accounting periods the bracket extends BEYOND the
/// marked window, `(slack_before_ns + slack_after_ns) / period_ns`.
///
/// The bracket samples are taken OUTSIDE the marked window on each side (the collector polls at ≥10 Hz, so
/// the last pre-window sample and the first post-window sample sit up to a poll interval — and, on a slow
/// collector, more — beyond the marks). CFS periods that elapse in `[before-sample, begin]` or
/// `[end, after-sample]` leak into the windowed delta. `None` when the cell has no CFS period (`cpu.max` =
/// `max`, no quota — there is no accounting period to count slack in).
fn slack_periods(brackets: &Brackets) -> Option<u64> {
    let period_ns = cfs_period_us(&brackets.after_pod.cpu_max)?.checked_mul(1000)?;
    if period_ns == 0 {
        return None;
    }
    let slack_before = brackets
        .window
        .begin_ns
        .saturating_sub(brackets.before.sampled_at_unix_ns);
    let slack_after = brackets.after.sampled_at_unix_ns.saturating_sub(brackets.window.end_ns);
    Some((slack_before + slack_after) / period_ns)
}

/// ★ FIND-2-3 ★ The PACER must have had headroom: REFUSE if its WINDOWED throttling is non-zero.
///
/// The pacer (load generator) busy-spins by design, and an instrument that shares the subject's window and
/// THROTTLES injects coordinated omission straight into the number it is measuring (CLAUDE.md rule 4). "A
/// pacer given headroom does not throttle" is PHYSICS, so this gate forbids no legitimate experiment. It
/// brackets the pacer's OWN series against the SUBJECT's window (the two ran concurrently) and reads the
/// windowed delta — never the pacer's lifetime absolute, which folds in its own boot throttling.
fn check_instrument_facts(instrument: &StreamedSeries, window: Window, refusals: &mut Vec<Refusal>) {
    match brackets_from(instrument.before.as_ref(), instrument.after.as_ref(), window) {
        Ok(brackets) if brackets.delta.nr_throttled > 0 => refusals.push(Refusal::new(
            "instrument-throttled",
            format!(
                "the PACER (the load generator) was THROTTLED {} of {} CFS period(s) ACROSS THE MEASUREMENT \
                 WINDOW ({} us). An instrument that throttles injects coordinated omission straight into the \
                 subject's number (CLAUDE.md rule 4): a pacer given headroom does not throttle, so this is \
                 physics, not a surprising result. Give the pacer more CPU and re-run",
                brackets.delta.nr_throttled, brackets.delta.nr_periods, brackets.delta.throttled_usec
            ),
        )),
        Ok(_) => {}
        Err(message) => refusals.push(Refusal::new(
            "instrument-facts",
            format!(
                "the pacer's host facts could not be windowed, so its non-throttling could not be confirmed: \
                 {message}. The pacer's headroom is a load-bearing assumption of the subject's number, and an \
                 unconfirmed one fails CLOSED"
            ),
        )),
    }
}

/// ★ WRITE THE RATIO ★ (D4). Disclose the accounted window (`nr_periods × period_us`) against the window
/// the HOST actually observed (the two marks' mtimes), the bracketing SLACK, and the pod-LIFETIME absolute
/// beside the windowed delta.
///
/// A host window materially LONGER than the sweep independently catches a lifetime-vs-window bug; materially
/// SHORTER catches a stale or partial fact. Both are DISCLOSED, never gated: the poll cadence and the CFS
/// period quantize this by design, and gating a quantization error would refuse honest cells.
fn disclose_window(brackets: &Brackets, window: Window, cell: &Cell) -> String {
    let observed_ns = window.end_ns.saturating_sub(window.begin_ns);
    let period_us = cfs_period_us(&brackets.after_pod.cpu_max);
    let accounted_ns = period_us.map(|period| u128::from(brackets.delta.nr_periods) * u128::from(period) * 1000);
    format!(
        "HOST-WINDOW begin_ns={} end_ns={} observed_ns={observed_ns} \
         slack_before_ns={} slack_after_ns={} \
         windowed_delta={{periods={},throttled={},throttled_usec={},usage_usec={}}} \
         lifetime_absolute={{periods={},throttled={},throttled_usec={},usage_usec={}}} \
         accounted_ns={} artifact_wall_ns={} \
         (RATIO: nr_periods x period_us against the window the HOST observed. The LIFETIME figures are \
         DISCLOSED and never gated — a large divergence between them and the windowed delta IS the \
         sandbox-boot finding, not an error.)",
        window.begin_ns,
        window.end_ns,
        window.begin_ns.saturating_sub(brackets.before.sampled_at_unix_ns),
        brackets.after.sampled_at_unix_ns.saturating_sub(window.end_ns),
        brackets.delta.nr_periods,
        brackets.delta.nr_throttled,
        brackets.delta.throttled_usec,
        brackets.delta.usage_usec,
        brackets.after_pod.cpu_stat.nr_periods,
        brackets.after_pod.cpu_stat.nr_throttled,
        brackets.after_pod.cpu_stat.throttled_usec,
        brackets.after_pod.cpu_stat.usage_usec,
        accounted_ns.map_or_else(|| "null".to_string(), |ns| ns.to_string()),
        cell.wall_ns.map_or_else(|| "null".to_string(), |ns| ns.to_string()),
    )
}

/// The CFS period (µs) a raw `cpu.max` line encodes: `"50000 100000"` ⇒ `Some(100000)`; `"max"` ⇒ `None`
/// (no quota, so no accounting period to write a ratio against).
fn cfs_period_us(cpu_max: &str) -> Option<u64> {
    let mut fields = cpu_max.split_whitespace();
    let quota = fields.next()?;
    if quota == "max" {
        return None;
    }
    fields.next()?.parse::<u64>().ok().filter(|period| *period > 0)
}

// ─── (3) The sandbox, DERIVED (design D5) ─────────────────────────────────────────────────────────────

/// The sandbox identity, RE-DERIVED by the gate from `sandbox_evidence` — and REFUSED when the producer's
/// own conclusion disagrees with it.
///
/// The gate used to consume the producer's CONCLUSION, which put the classification rule in a shell nobody
/// could test. Now the rule is one tested function ([`derive_sandbox`]) that BOTH halves call, and three
/// things must line up or the cell is refused: the EVIDENCE (the host kernel's exe links), the producer's
/// CLAIM, and the operator's LABEL. `runsc → gvisor` is mapped EXPLICITLY: a naive `host.sandbox !=
/// label.sandbox` refuses all 27 gVisor cells, and the pressure is then to LOOSEN the check — M18 in mirror
/// image.
fn check_identity(
    brackets: &Brackets,
    label: &Label,
    refusals: &mut Vec<Refusal>,
    notes: &mut Vec<String>,
) -> Option<SandboxIdentity> {
    let mut derived: Vec<SandboxIdentity> = Vec::new();
    for (sample, which) in [
        (brackets.before, "the pre-window bracket"),
        (brackets.after, "the post-window bracket"),
    ] {
        // The eligibility half of this check IS `pre_bracket_status(sample).sandbox` — the SINGLE SOURCE the
        // rendezvous waiter (`is_bracket_eligible`) also consults, so the two cannot drift. The LABEL check
        // below is deliberately NOT part of it (a waiter has no label); the messages are formatted from the
        // sample here so they stay byte-identical to the load-all gate.
        let exe_links = || {
            sample
                .sandbox_evidence
                .present()
                .map_or_else(String::new, |e| exe_list(e))
        };
        match pre_bracket_status(sample).sandbox {
            SandboxBracket::EvidenceEmpty => {
                refusals.push(Refusal::new(
                    "sandbox",
                    format!(
                        "{which} carries an EMPTY sandbox_evidence: the identity was concluded from NOTHING. \
                         A null result from a probe that has never produced a positive is not a fact — it is \
                         the probe's SILENCE, and it fails DIRECTIONALLY, toward `it's the default`"
                    ),
                ));
            }
            SandboxBracket::EvidenceUnreadable => {
                refusals.push(Refusal::new(
                    "sandbox",
                    format!(
                        "{which} carries no sandbox evidence at all ({}): the collector could not read the \
                         host kernel's /proc/<pid>/exe links, so NOTHING establishes which sandbox ran this \
                         cell — and hypothesis (b) is decided entirely by that",
                        sample.sandbox_evidence.state()
                    ),
                ));
            }
            SandboxBracket::Unrecognized => {
                refusals.push(Refusal::new(
                    "sandbox",
                    format!(
                        "{which}'s evidence names NO sandbox we recognise (the exe links are {}). An \
                         unrecognisable identity is not a runc cell — it is a cell whose sandbox we do not know, \
                         and a COLLECTOR FAILURE must never authenticate a cell in the one dimension hypothesis \
                         (b) rests on",
                        exe_links()
                    ),
                ));
            }
            // The producer's CLAIM, held against its OWN evidence. `unknown`, `conflict` and anything
            // unrecognised land here too: the claim simply is not the string the evidence derives.
            SandboxBracket::ClaimContradictsEvidence(identity) => {
                refusals.push(Refusal::new(
                    "sandbox",
                    format!(
                        "{which} CLAIMS sandbox={:?}, but its own evidence derives {:?} (the exe links are {}). \
                         The producer's conclusion contradicts the producer's evidence: one of them is not a \
                         measurement, and a gate that consumed the conclusion would have believed it",
                        sample.sandbox,
                        identity.as_str(),
                        exe_links()
                    ),
                ));
            }
            SandboxBracket::Ok(identity) => {
                // `Ok` holds `Runc` or `Runsc` (never `Unknown`), so it always maps to a label.
                let measured = identity
                    .label()
                    .expect("a recognised sandbox identity always has a label");
                if measured != label.sandbox {
                    refusals.push(Refusal::new(
                        "sandbox",
                        format!(
                            "the label claims sandbox={} but {which}'s HOST evidence derives {measured} (producer \
                             conclusion {:?}; exe links {}). The evidence is the host kernel's exe links — a \
                             kernel-maintained dentry link the target cannot set — never a marker the sandbox emits \
                             about itself (`comm` is a 15-char string the process controls, and gVisor's sentry sets \
                             its own to literally `exe`). Hypothesis (b) is decided by comparing gVisor cells against \
                             runc cells: if the two are swapped, the campaign reports the OPPOSITE of the truth with \
                             total confidence",
                            label.sandbox,
                            sample.sandbox,
                            exe_links()
                        ),
                    ));
                    continue;
                }
                derived.push(identity);
            }
        }
    }

    match derived.as_slice() {
        [before, after] if before == after => {
            notes.push(format!(
                "SANDBOX identity={} label={} (DERIVED by this gate from the host kernel's exe links, and \
                 agreed by the producer's own conclusion) platform={} runtime_version={}",
                before.as_str(),
                label.sandbox,
                describe_fact(&brackets.after.sandbox_platform),
                describe_fact(&brackets.after.runtime_version),
            ));
            Some(*before)
        }
        [before, after] => {
            refusals.push(Refusal::new(
                "sandbox",
                format!(
                    "the two bracketing samples derive DIFFERENT sandboxes ({} then {}): a pod cannot change \
                     runtime mid-measurement, so one of these readings is not a reading",
                    before.as_str(),
                    after.as_str()
                ),
            ));
            None
        }
        _ => None,
    }
}

/// The exe links, for a refusal that shows its work.
fn exe_list(evidence: &[conclave_bench::hostfacts::ProcEvidence]) -> String {
    let mut exes: Vec<&str> = evidence.iter().map(|proc| proc.exe.as_str()).collect();
    exes.sort_unstable();
    exes.dedup();
    format!("[{}]", exes.join(", "))
}

/// A fact's value, or the state that stands in place of one — for a DISCLOSURE line.
fn describe_fact(fact: &Fact<String>) -> String {
    match fact {
        Fact::Present(value) => format!("{value:?}"),
        Fact::AbsentByConstruction { why } => format!("absent-by-construction ({why})"),
        Fact::LookupFailed { detail } => format!("lookup-failed ({detail})"),
    }
}

// ─── (4) The facts the gate used to ignore (design D6) ────────────────────────────────────────────────

/// `restart_count` — **the pod slice SURVIVES a container restart.**
///
/// A crashed-and-restarted cell carries the failed attempt's throttling and CPU into its published
/// counters: a positive, plausible, WRONG number that no other check in the gate can see, because the cell
/// name still matches and it is still the same pod. `null`/`lookup-failed` is refused too — *"we could not
/// tell"* is not *"it did not restart"*.
fn check_restart_count(brackets: &Brackets, refusals: &mut Vec<Refusal>) {
    for (sample, which) in [
        (brackets.before, "the pre-window bracket"),
        (brackets.after, "the post-window bracket"),
    ] {
        // The DECISION is `pre_bracket_status(sample).restart` — the SINGLE SOURCE `is_bracket_eligible` also
        // consults; the message is formatted from the sample so it stays byte-identical.
        match pre_bracket_status(sample).restart {
            RestartBracket::ZeroPresent => {}
            RestartBracket::NonZero(restarts) => refusals.push(Refusal::new(
                "restart",
                format!(
                    "the app container RESTARTED {restarts} time(s) by {which}. The pod slice is POD-scoped \
                     and SURVIVES the restart, so the crashed attempt's CPU and throttled periods are inside \
                     the counters this cell publishes — a positive, plausible, WRONG number"
                ),
            )),
            RestartBracket::NotPresent => refusals.push(Refusal::new(
                "restart",
                format!(
                    "{which} carries no restart_count ({}): the collector could not determine whether this \
                     cell restarted, so its counters may contain a dead attempt's CPU. `we could not tell` \
                     is not `it did not restart`",
                    sample.restart_count.state()
                ),
            )),
        }
    }
}

/// `runtime_version` — the runsc build, EXECUTED on the node (`runsc --version`).
///
/// It is the single most important covariate of a gVisor tail number: two cells measured under different
/// sentries are silently incomparable, and the ENVELOPE row that publishes them says nothing about which.
/// A `lookup-failed` here means the node's runsc could not be interrogated at all — which is also the state
/// in which the sandbox identity's own hardening is weakest.
fn check_runtime_version(brackets: &Brackets, refusals: &mut Vec<Refusal>, notes: &mut Vec<String>) {
    match &brackets.after.runtime_version {
        Fact::Present(_) => {}
        state => refusals.push(Refusal::new(
            "runtime_version",
            format!(
                "the host facts carry no runtime_version ({}): the node's `runsc --version` was never READ. \
                 The sentry build is the single most important covariate of a gVisor tail number, and two \
                 cells measured under different sentries are silently incomparable",
                state.state()
            ),
        )),
    }
    // The PLATFORM is DISCLOSED, never gated — see `HostFacts::sandbox_platform`. It is D3 provenance (the
    // installer manifest calls it "a FACT TO RECORD" and nothing ever read it), not D16 gate evidence, and
    // a refusal on it would refuse every cell in a venue where the sandbox does not spell its platform on
    // the command line — which is the DEFAULT case.
    if let Fact::LookupFailed { detail } = &brackets.after.sandbox_platform {
        notes.push(format!(
            "NOTE platform: the gVisor platform could NOT be read off the sandbox's own command line \
             ({detail}). It is recorded as UNREAD rather than as `systrap`: an asserted platform is a \
             FABRICATED PROVENANCE FIELD (D3), the same class of defect as the retracted `exe=/app/floor`. \
             DISCLOSED, never gated."
        ));
    }
}

/// `container_cgroup` — **the one fact whose ABSENCE is itself a measurement, and only under runsc.**
///
/// M9 measured it: under runsc the app container has ZERO cgroups of its own; every process lives in one
/// *unlimited* sandbox scope and the pod slice is the sole enforcement point. So `absent-by-construction` is
/// admissible EXACTLY where physics permits it and nowhere else.
///
/// A `lookup-failed` is refused ALWAYS. It is not the same fact, and a schema that collapsed them would
/// print *"NOT-APPLICABLE (no container cgroup under runsc)"* for a **runc** cell whose lookup merely
/// failed — deleting the runc half's only container-level cross-check WITH A MESSAGE THAT BLAMES gVISOR.
fn check_container_cgroup(
    brackets: &Brackets,
    identity: Option<SandboxIdentity>,
    refusals: &mut Vec<Refusal>,
    notes: &mut Vec<String>,
) {
    for (sample, which) in [
        (brackets.before, "the pre-window bracket"),
        (brackets.after, "the post-window bracket"),
    ] {
        match &sample.container_cgroup {
            Fact::Present(_) => {}
            Fact::AbsentByConstruction { why } => {
                if identity != Some(SandboxIdentity::Runsc) {
                    refusals.push(Refusal::new(
                        "container-cgroup",
                        format!(
                            "{which} says the app container has NO cgroup `absent-by-construction` ({why}) — \
                             but this cell's HOST-DERIVED sandbox is {}, and physics permits that absence ONLY \
                             under runsc (M9). Anywhere else, `the fact is absent by construction` is not a \
                             fact: it is the collector's silence wearing a fact's clothes",
                            identity.map_or("unknown", SandboxIdentity::as_str)
                        ),
                    ));
                }
            }
            Fact::LookupFailed { detail } => refusals.push(Refusal::new(
                "container-cgroup",
                format!(
                    "{which}'s container-cgroup LOOKUP FAILED ({detail}). The collector is the instrument; an \
                     instrument that could not take the reading has not produced a fact, and a failed lookup \
                     is NOT the same fact as a cgroup that does not exist"
                ),
            )),
        }
    }
    if let Fact::AbsentByConstruction { .. } = &brackets.after.container_cgroup {
        notes.push(
            "NOTE container-cgroup: this gVisor cell's app container has NO cgroup of its own — M9, MEASURED \
             (0 matches for the container id; every process lives in ONE unlimited sandbox scope, and the pod \
             slice binds it only because cgroup-v2 quota is hierarchical). It is the FACT, not a hole — and it \
             is why the pod slice is the subject of every gated number here."
                .to_string(),
        );
    }
}

// ─── (5)(6)(7) The quota, the physics, the throttling ────────────────────────────────────────────────

/// The QUOTA the label claims vs the quota the HOST measured on the POD SLICE.
///
/// Returns the measured milli-CPU (`None` ⇒ NO QUOTA ATTACHED — the M5 trap, where a kubelet with
/// `cpuManagerPolicy: static` REMOVES the CFS quota from an integer-limit Guaranteed pod and hands it
/// exclusive cores, so spin never throttles and D13 is "refuted" by a cell that was never under quota).
fn check_quota(brackets: &Brackets, label: &Label, refusals: &mut Vec<Refusal>) -> Option<u64> {
    // A quota that CHANGED across the window is not one quota. (Nothing in Kubernetes does this to a
    // running pod; a reading that says otherwise is a reading of two different cgroups.)
    if brackets.before_pod.cpu_max != brackets.after_pod.cpu_max {
        refusals.push(Refusal::new(
            "quota",
            format!(
                "the pod slice's cpu.max CHANGED across the measurement window ({:?} → {:?}): these two \
                 samples are not two samples of one quota",
                brackets.before_pod.cpu_max, brackets.after_pod.cpu_max
            ),
        ));
    }
    let cpu_max = brackets.after_pod.cpu_max.as_str();
    let measured = quota_millicpu(cpu_max);
    let labelled = match label_millicpu(&label.cpu_limit) {
        Ok(quota) => quota,
        Err(message) => {
            // Unreachable via `Cli::parse` (which validates the label), but a gate never assumes.
            refusals.push(Refusal::new("quota", message));
            None
        }
    };
    match (measured, labelled) {
        (Some(measured), Some(labelled)) if measured != labelled => refusals.push(Refusal::new(
            "quota",
            format!(
                "the label claims cpu={} ({labelled}m) but the HOST measured the POD SLICE's cpu.max as \
                 {cpu_max:?} ({measured}m): this is a different cell's curve wearing this label",
                label.cpu_limit
            ),
        )),
        (None, Some(labelled)) => refusals.push(Refusal::new(
            "quota",
            format!(
                "the label claims cpu={} ({labelled}m) but the HOST measured the POD SLICE's cpu.max as \
                 {cpu_max:?} — NO QUOTA IS ATTACHED (the M5 trap: a kubelet with cpuManagerPolicy: static \
                 removes the quota from an integer-limit Guaranteed pod), so the quota never constrained \
                 anything and the cell proves nothing about D13",
                label.cpu_limit
            ),
        )),
        (Some(measured), None) => refusals.push(Refusal::new(
            "quota",
            format!(
                "the label claims NO quota (max) but the HOST measured the POD SLICE's cpu.max as \
                 {cpu_max:?} ({measured}m): the cell ran constrained"
            ),
        )),
        _ => {}
    }
    measured
}

/// ★ THE PHYSICS TOOTH THAT COSTS NOTHING (design D4) ★
///
/// **A window in which ZERO CFS periods elapsed is a window that was never measured.** A 20–90 s cell at a
/// 100 ms period must show ≥190 elapsed periods, and a cell that produced a curve necessarily had a runnable
/// cgroup — so **this guard forbids no legitimate experiment.** It is PHYSICS, not the hypothesis, and it
/// may therefore gate (CLAUDE.md rule 6).
///
/// It matters because the gate's ENTIRE throttle logic is `delta.nr_throttled > 0`, and a fully ZEROED
/// counter block — *what any read failure produces* — publishes as *"NOT throttled: the outcome D13
/// predicts"* on the `open` arm and passes every `no` control. The rationale that used to excuse this (*"a
/// zeroed counter can only ever make the gate STRICTER"*) is TRUE ONLY of the `yes` arm. **A false rationale
/// is worse than no check: the team then trusts a number nothing is guarding.**
///
/// The same physics kills `usage_usec == 0` on a cell that measured ANYTHING: the loop ran, so the kernel
/// charged it CPU. (The design ratifies this rule for a cadence cell's `iterations`; a SWEEP cell with a
/// curve is the identical physics — it round-tripped millions of times — so it is gated too, and the
/// extension is stated here rather than left as a hole the next reviewer finds.)
fn check_physics(brackets: &Brackets, cell: &Cell, quota: Option<u64>, refusals: &mut Vec<Refusal>) {
    let delta = &brackets.delta;
    if quota.is_some() && delta.nr_periods == 0 {
        refusals.push(Refusal::new(
            "cfs-periods",
            format!(
                "a quota IS attached ({:?}) and ZERO CFS periods elapsed across the measurement window \
                 (nr_periods {} → {}). That is a window that was never measured — and a fully zeroed counter \
                 block is EXACTLY what any read failure produces, which then publishes as `the quota never \
                 bit` on every arm. A 20-90 s cell at a 100 ms period must show >=190 periods",
                brackets.after_pod.cpu_max,
                brackets.before_pod.cpu_stat.nr_periods,
                brackets.after_pod.cpu_stat.nr_periods
            ),
        ));
    }
    // RATIFY(c): the authority for gating `usage_usec == 0` on a cell that measured ANYTHING is D4 — a cell
    // that produced a curve or iterations necessarily ran a runnable cgroup, so the kernel charged it CPU;
    // zero is physically impossible and forbids no legitimate experiment. The design ratifies this for a
    // cadence cell's iterations, and a sweep cell with a curve is the identical physics (it round-tripped
    // millions of times), so the rule extends to it under the same D4 authority.
    if delta.usage_usec == 0 && cell.has_measurement() {
        refusals.push(Refusal::new(
            "cpu-usage",
            format!(
                "the cell MEASURED something ({} curve point(s), {} duty-loop iterations) while the kernel \
                 charged its cgroup ZERO microseconds of CPU across the window (usage_usec {} → {}). That is \
                 physically impossible, so one of the two numbers is not a measurement — and a zero here \
                 publishes `cpu_cycle_cost_ns = 0` as an AUTHORITATIVE WITNESS and drives the conservation \
                 residual to 100% of the window, which the disclosure tells the operator to read as the \
                 gVisor Sentry burning CPU on our behalf. A missing field manufacturing the headline finding",
                cell.curve.len(),
                cell.iterations,
                brackets.before_pod.cpu_stat.usage_usec,
                brackets.after_pod.cpu_stat.usage_usec
            ),
        ));
    }
}

/// THE THROTTLING EVIDENCE, held against what the cell PRE-REGISTERED — the pre-registered-hypothesis
/// discipline the whole slice runs on, applied to the gate.
///
/// ★ WHICH LEGITIMATE EXPERIMENT DOES THIS GUARD FORBID? ★ That question decides the asymmetry below, and
/// it is not decoration: the SYMMETRIC version of this rule — refuse any contradiction, both ways — would
/// have THROWN AWAY A D13 REFUTATION as though it were an instrument fault.
///
/// "This cell did not throttle" has OPPOSITE epistemic status depending on the cell:
///  * for a SPIN cell it is PHYSICS. A busy-spin loop wants a whole core, so under a tight quota it MUST
///    throttle; if it did not, the quota never bit and the cell measured nothing ⇒ REFUSE.
///  * for a BACKOFF cell it is THE HYPOTHESIS ITSELF. D13 *predicts* that a parked loop does not exhaust its
///    quota — so a backoff cell that DID throttle contradicts D13, not physics. That is a **REFUTATION**, the
///    single most valuable result an experiment can produce ⇒ DISCLOSE, NEVER REFUSE.
///
/// The evidence is the HOST's WINDOWED counters — a sandbox that reported throttling it never suffered would
/// otherwise defeat this refusal simply by lying, and a pod that throttled AT BOOT would defeat it simply by
/// starting.
fn check_throttling(brackets: &Brackets, label: &Label, refusals: &mut Vec<Refusal>, notes: &mut Vec<String>) {
    let delta = &brackets.delta;
    let throttled = delta.nr_throttled > 0;
    match label.expect_throttle {
        ExpectThrottle::Yes if !throttled => refusals.push(Refusal::new(
            "throttling",
            format!(
                "THE NAIVE-CELL TRAP: this cell pre-registered `--label-expect-throttle yes`, but across the \
                 MEASUREMENT WINDOW the HOST recorded ZERO throttled periods ({} periods elapsed, {} \
                 throttled, {} us). The quota never bit WHILE THE LOOP RAN, so the cell proves nothing about \
                 D13 — and its curve looks perfectly plausible, which is exactly why publishing it would be \
                 worse than having no gate at all. (The pod's LIFETIME counters show {} throttled periods: \
                 that is the sandbox BOOTING, before the window opened, and it decides nothing here.)",
                delta.nr_periods, delta.nr_throttled, delta.throttled_usec, brackets.after_pod.cpu_stat.nr_throttled
            ),
        )),
        ExpectThrottle::No if throttled => refusals.push(Refusal::new(
            "throttling",
            format!(
                "A CONTAMINATED CONTROL: this cell pre-registered `--label-expect-throttle no` (the \
                 unthrottled reference that separates VENUE cost from QUOTA cost), but across the measurement \
                 window the HOST recorded {} throttled periods out of {} ({} us). For a spinning loop under a \
                 generous quota, NOT throttling is PHYSICS — one thread cannot exhaust two CPUs — so this is \
                 not a surprising result, it is a contaminated cgroup: something else was running in it",
                delta.nr_throttled, delta.nr_periods, delta.throttled_usec
            ),
        )),
        ExpectThrottle::Open if throttled => {
            // ★ FIND-R2-1 ★ The bracket extends beyond the marked window by the SLACK on each side, and CFS
            // periods in that slack leak into the delta. A refutation asserts throttling DURING the window;
            // when the whole windowed count could sit in the slack, that assertion is a FABRICATED D13
            // refutation — the single most valuable result the campaign can produce, faked out of
            // non-measurement throttling. Downgrade it to SLACK-AMBIGUOUS; window-INTERNAL throttling
            // (beyond the slack) STILL prints the refutation.
            let slack = slack_periods(brackets);
            // ★ DEBT-10a ★ THE SLACK CAP. FIND-R2-1's downgrade (`nr_throttled <= slack_periods` ⇒
            // SLACK-AMBIGUOUS) is only trustworthy while `slack_periods` is itself bounded: it is UN-CAPPED,
            // and P1-3 lets a self-throttling collector inflate it without bound, laundering a GENUINE
            // window-internal refutation into a disclosed note on a bracket that never bracketed the window.
            // Above the cap the bracket sits so far outside the marks that the whole windowed delta is
            // untrustworthy — so REFUSE the cell (before the downgrade), rather than publish EITHER a
            // SLACK-AMBIGUOUS note or a refutation off it. A fabricated D13 non-refutation is exactly as
            // corrosive as a fabricated one; both replace evidence with a plausible number nothing guards.
            if slack.is_some_and(|slack| slack > SLACK_CAP_PERIODS) {
                refusals.push(Refusal::new(
                    "window-slack",
                    format!(
                        "the bracket's total slack is {} CFS period(s), beyond the cap of {SLACK_CAP_PERIODS} \
                         — its samples sit so far OUTSIDE the marked window that the windowed delta is not a \
                         measurement of the window at all: this BACKOFF cell's {} throttled period(s) could \
                         sit anywhere in that slack, so a SLACK-AMBIGUOUS note (or a refutation) here would \
                         launder an untrustworthy bracket as a disclosed result. A collector that throttles \
                         (P1-3) inflates this slack without bound; re-run with a collector polling at the \
                         ratified >=10 Hz so the bracket actually brackets the window",
                        slack.unwrap_or(0),
                        delta.nr_throttled
                    ),
                ));
            } else if slack.is_some_and(|slack| delta.nr_throttled <= slack) {
                notes.push(format!(
                    "NOTE throttling: SLACK-AMBIGUOUS — this BACKOFF cell recorded {} throttled period(s) \
                     across the bracket, but the bracket extends {} CFS period(s) BEYOND the marked window \
                     (slack_before + slack_after), so the throttling CANNOT be attributed to the measurement \
                     window — it may sit entirely in the bracketing slack. A D13 refutation requires \
                     throttling WITHIN the window; this is DISCLOSED, not asserted as one.",
                    delta.nr_throttled,
                    slack.unwrap_or(0)
                ));
            } else {
                notes.push(format!(
                    "NOTE throttling: ★ D13 REFUTATION CANDIDATE ★ — this BACKOFF cell was throttled by the \
                     HOST DURING ITS MEASUREMENT WINDOW ({} of {} periods, {} us; beyond the {} \
                     bracketing-slack period(s)). D13 PREDICTS that a parked duty loop does not exhaust its \
                     quota, so this observation contradicts THE HYPOTHESIS — not physics. It is DISCLOSED and \
                     PUBLISHED, never refused: gating on a surprising result deletes the refutation, which is \
                     the most valuable thing an experiment can produce.",
                    delta.nr_throttled,
                    delta.nr_periods,
                    delta.throttled_usec,
                    slack.map_or_else(|| "0 (no CFS period)".to_string(), |slack| slack.to_string())
                ));
            }
        }
        ExpectThrottle::Open => notes.push(format!(
            "NOTE throttling: this BACKOFF cell was NOT throttled across its measurement window ({} periods \
             elapsed, none throttled) — the outcome D13 predicts. Recorded as the pre-registered question's \
             answer, not as a pass: the same cell under `spin` would have been the naive-cell trap.",
            delta.nr_periods
        )),
        _ => {}
    }
}

// ─── (8) The in-pod cross-check — LIKE WITH LIKE (design D11) ─────────────────────────────────────────

/// The IN-POD (SUBJECT) facts. They are the disclosed cross-check, and requiring them is what makes
/// `floor`'s capture un-phantomable: delete the capture and a runc cell can never publish.
///
/// THE REQUIREMENT IS SCOPED TO runc, AND THAT IS NOT A WEAKENING. gVisor's cgroupfs is v1-only even on a
/// cgroup-v2 host (google/gvisor#13007), so our v2 reader honestly finds nothing in a gVisor pod — and a
/// blanket rule would REFUSE ALL 27 gVISOR CELLS, i.e. exactly half the matrix and the entire basis of
/// hypothesis (b). Scoping it keeps every tooth: a gVisor cell STILL cannot publish without HOST facts (they
/// are mandatory for every cell), and its in-pod facts were never evidence in the first place.
fn check_in_pod_facts(facts: &EnvFacts, label: &Label, refusals: &mut Vec<Refusal>, notes: &mut Vec<String>) {
    if label.sandbox == LABEL_RUNC {
        for (name, present) in [
            ("cpu.max", facts.cpu_max.is_some()),
            ("cpu.stat delta", facts.cpu_stat_delta.is_some()),
            ("/proc/version", facts.kernel_version.is_some()),
        ] {
            if !present {
                refusals.push(Refusal::new(
                    "in-pod-facts",
                    format!(
                        "the cell carries no in-pod {name} from the SUBJECT's cgroup: it cannot prove where it \
                         ran (an ABSENT fact is a MISMATCH, never a pass — the environment capture found \
                         nothing, or never ran). On a two-POD cell the subject's capture comes from \
                         `conclave-node --env-out`, NOT from the driver, which sits in a different cgroup in a \
                         different pod"
                    ),
                ));
            }
        }
    } else if facts == &EnvFacts::default() {
        // NOT a refusal — a DISCLOSURE. The absence is expected and its cause is known and cited.
        notes.push(
            "NOTE in-pod-facts: this gVisor cell carries no in-pod cgroup facts. EXPECTED — gVisor's cgroupfs \
             is v1-only even on a cgroup-v2 host (google/gvisor#13007), so a v2 reader honestly finds nothing. \
             The cell is authenticated ENTIRELY on the HOST facts, which is the right source anyway: an \
             in-sandbox capture is the sandbox's own alibi."
                .to_string(),
        );
    }
}

/// The DISCLOSED cross-check — **and it compares LIKE WITH LIKE, or it says that it cannot** (design D11).
///
/// `floor --env-root` reads the CONTAINER's cgroupfs. The host's like-for-like comparand is therefore the
/// CONTAINER's cgroup, not the pod slice: the pod slice holds the pause container as well, and under gVisor
/// the sentry and the gofer — **a different subject entirely.** Comparing the cell's own capture against the
/// pod slice and calling the difference a DIVERGENCE would publish a systematic mis-attribution as if it
/// were a finding about the sandbox.
///
/// So: under runc, the container cgroup exists and the comparison is real. Under runsc it does NOT exist
/// (M9), and the honest disclosure is that there is NO comparand — stated, never silently dropped, because
/// the relationship between the sandbox's account of itself and the host's is exactly what M6 is about.
fn cross_check(facts: &EnvFacts, brackets: &Brackets, identity: Option<SandboxIdentity>) -> Vec<String> {
    let mut lines = Vec::new();
    match (
        brackets.before.container_cgroup.present(),
        brackets.after.container_cgroup.present(),
    ) {
        (Some(before), Some(after)) => {
            let host_delta = after.cpu_stat.delta(&before.cpu_stat);
            let agrees = facts.cpu_max.as_deref() == Some(after.cpu_max.as_str());
            lines.push(format!(
                "CROSS-CHECK fact=cpu_max comparand=host-CONTAINER-cgroup host={:?} in_pod={:?} {}",
                after.cpu_max,
                facts.cpu_max,
                if agrees { "AGREES" } else { "DIVERGES" }
            ));
            let in_pod = facts.cpu_stat_delta;
            let same = in_pod.is_some_and(|delta| {
                delta.nr_periods == host_delta.nr_periods
                    && delta.nr_throttled == host_delta.nr_throttled
                    && delta.throttled_usec == host_delta.throttled_usec
            });
            lines.push(format!(
                "CROSS-CHECK fact=cpu_stat_delta comparand=host-CONTAINER-cgroup host={{periods={},throttled={},\
                 throttled_usec={},usage_usec={}}} in_pod={:?} {} (LIKE WITH LIKE: the cell's own capture reads \
                 the CONTAINER's cgroupfs, so the container's cgroup — not the pod slice — is its comparand. \
                 The HOST figure is the evidence; the in-pod one is the alibi.)",
                host_delta.nr_periods,
                host_delta.nr_throttled,
                host_delta.throttled_usec,
                host_delta.usage_usec,
                in_pod,
                if same { "AGREES" } else { "DIVERGES" }
            ));
        }
        _ => {
            lines.push(format!(
                "CROSS-CHECK fact=cpu_stat_delta comparand=NONE — this cell's app container has NO cgroup of \
                 its own ({}), so the in-pod capture has NO LIKE-FOR-LIKE host comparand. It DIVERGES BY \
                 CONSTRUCTION from the pod slice, which is a DIFFERENT SUBJECT: the slice contains the pause \
                 container and, under gVisor, the sentry and the gofer. in_pod={:?} host_POD_SLICE={{periods={},\
                 throttled={},throttled_usec={},usage_usec={}}} — the divergence is DISCLOSED and is NOT a \
                 finding about the sandbox's /proc: it is the arithmetic of comparing two different cgroups. \
                 The verdict above rests on the POD SLICE alone (M9: it is the sole enforcement point).",
                identity.map_or("identity unknown", |identity| match identity {
                    SandboxIdentity::Runsc => "runsc — M9, MEASURED: zero cgroups for the app container",
                    _ => "the collector could not read it",
                }),
                facts.cpu_stat_delta,
                brackets.delta.nr_periods,
                brackets.delta.nr_throttled,
                brackets.delta.throttled_usec,
                brackets.delta.usage_usec,
            ));
        }
    }
    // `/proc/version` is a DISCLOSED fact only. It is reported alongside the authoritative identity so a
    // reader can see what the sandbox claimed about its own kernel — never so the gate can act on it.
    if let Some(kernel) = facts.kernel_version.as_deref() {
        lines.push(format!(
            "CROSS-CHECK fact=sandbox host_identity={:?} (authoritative, derived from the host kernel's exe \
             links) in_pod_proc_version={kernel:?} (disclosed only)",
            identity.map_or("unknown", SandboxIdentity::as_str)
        ));
    }
    lines
}

// ─── (9) The witnesses (design D10 / D11) ─────────────────────────────────────────────────────────────

/// The KERNEL WITNESS, re-derived FROM THE HOST FACTS — and the two numbers that must NOT be confused
/// (design D11).
///
/// The cell's own `cpu_cycle_cost_ns` is SELF-witnessed: `floor` reads `cpu.stat` from `/sys/fs/cgroup`
/// INSIDE the container, which under gVisor is the sandbox's own virtualized cgroupfs. Both of its terms
/// come from the sandbox, so by the cancellation identity
/// `in_pod_cpu_cycle_cost / cycle_cost == usage_usec(sandbox) / wall_ns(sandbox)` **the sandbox cancels out
/// of the ratio built to catch the sandbox.** Here `usage_usec` comes from the HOST's cgroupfs instead.
///
/// # ★ RETRACTED: this does NOT catch a lying or virtualized wall clock. ★
///
/// The previous docstring claimed it did. Under a POD-LEVEL numerator that includes the sentry and the
/// gofer, **a lying clock and an honest sentry are INDISTINGUISHABLE** — both inflate `cpu_ns / wall_ns` in
/// exactly the same way, and nothing in this arithmetic can separate them. The claim is withdrawn.
///
/// # One field, TWO consumers, OPPOSITE requirements (D11)
///
///  * **D16 WANTS the sentry's CPU** — it IS the cost of running under gVisor. That is `pod_cpu_*` below.
///  * **DEBT-7 MUST NOT HAVE IT** — it needs the NODE's duty-loop cost. Its coefficient comes from the
///    **`runc`, `cpumax`, `spin` cadence cell**: unquota'd, single-threaded, sentry-free. Never from a
///    gVisor cell's `pod_cpu_cycle_cost_ns`, which would overstate it by the whole sentry tax.
///
/// # `identity_closes` is a SINGLE-THREADED property (D10)
///
/// `wall ≈ cpu + throttled` holds for ONE thread. A gVisor pod slice holds ~10 runsc threads, so `cpu` can
/// legitimately be 1.5–2× `wall` and the residual goes to ≈ −100 % on EVERY gVisor cell — which our own
/// disclosure tells the operator to read as steal. So the residual is published ONLY for a single-threaded
/// subject (runc + spin). For everything else we publish `cpu_amplification = cpu_ns / wall_ns` instead: >1
/// means the sandbox burned CPU IN PARALLEL on our behalf — a direct, kernel-attested quantification of the
/// sentry's CPU tax, measured from an angle nothing else in the matrix reaches. **DISCLOSED, never gated.**
fn host_witness(cell: &Cell, facts: &EnvFacts, brackets: &Brackets, label: &Label) -> Vec<String> {
    // Only a cadence cell carries the iteration count and the wall clock the witness divides.
    let (Some(iterations), Some(wall_ns)) = (cell.iterations_nonzero(), cell.wall_ns) else {
        return Vec::new();
    };

    let cpu_ns = u128::from(brackets.delta.usage_usec) * 1000;
    let throttled_ns = u128::from(brackets.delta.throttled_usec) * 1000;
    let pod_cpu_cycle_cost_ns = (cpu_ns / u128::from(iterations)) as u64;

    // ★ DRIFT-002 ★ The prose branches on the SANDBOX: on a gVisor cell the pod-slice CPU includes the
    // sentry+gofer, so it is NOT DEBT-7's coefficient. On a RUNC cell there IS no sentry — the pod slice
    // adds only the ~0-CPU pause container — so the pod-slice CPU ≈ the node's own duty-loop cost, and on
    // the runc/cpumax/spin coefficient cell it ≈ IS DEBT-7's coefficient. Saying "sentry+gofer INCLUDED …
    // NOT DEBT-7's coefficient" on a runc cell describes a sentry that is not there.
    let witness_prose = if label.sandbox == LABEL_RUNC {
        "no sentry — the pod slice adds only the ~0-CPU pause container to the node's own CPU, so this ≈ \
         the node's duty-loop cost, read OUTSIDE the sandbox. On the unquota'd runc/cpumax/spin cell this ≈ \
         IS DEBT-7's coefficient."
    } else {
        "the D16 COST: the pod slice's CPU, SENTRY AND GOFER INCLUDED, over the measurement window, read \
         OUTSIDE the sandbox. **This is NOT DEBT-7's coefficient** — DEBT-7 needs the node's own duty-loop \
         cost, and takes it from the runc/cpumax/spin cadence cell, which is unquota'd, single-threaded and \
         sentry-free."
    };
    let mut lines = vec![format!(
        "HOST-WITNESS metric={} iterations={iterations} wall_ns={wall_ns} pod_cpu_ns={cpu_ns} \
         pod_cpu_cycle_cost_ns={pod_cpu_cycle_cost_ns} ({witness_prose})",
        cell.metric
    )];

    // D10: the conservation identity is a SINGLE-THREADED property. Publish it only where the subject is
    // one thread; elsewhere publish the amplification, which is what a multi-threaded sandbox actually says.
    if label.sandbox == LABEL_RUNC && label.idle == IDLE_SPIN {
        let residual = i128::from(wall_ns) - cpu_ns as i128 - throttled_ns as i128;
        let tolerance = i128::from(wall_ns) * 5 / 100;
        lines.push(format!(
            "HOST-IDENTITY residual_ns={residual} closes={} (wall - cpu - throttled, over the HOST's windowed \
             counters. Published ONLY for a SINGLE-THREADED subject — runc + spin — because the identity is a \
             one-thread property: a gVisor pod slice holds ~10 runsc threads, where a NEGATIVE residual is \
             physics, not steal. DISCLOSED, never gated.)",
            residual.abs() <= tolerance
        ));
    } else {
        // Integer-exact (x1000), never an f64: an evidence line in this repo is compared, quoted and
        // re-derived, and a float in it is a float somebody will read as authoritative.
        let amplification_x1000 = if wall_ns == 0 {
            0
        } else {
            (cpu_ns * 1000 / u128::from(wall_ns)) as u64
        };
        lines.push(format!(
            "HOST-AMPLIFICATION cpu_amplification_x1000={amplification_x1000} (= pod_cpu_ns / wall_ns, scaled \
             by 1000: {amplification_x1000} means {}.{:03}x. ABOVE 1.000x, the sandbox burned CPU IN PARALLEL \
             on our behalf — a kernel-attested measure of the SENTRY's CPU tax, and hypothesis (b) measured \
             from an angle nothing else in the matrix reaches. Published INSTEAD of the conservation residual, \
             which is a single-threaded property and would read as -100% steal on every gVisor cell. \
             DISCLOSED, never gated.)",
            amplification_x1000 / 1000,
            amplification_x1000 % 1000
        ));
    }

    // The in-pod derivation is kept as a DISCLOSED CROSS-CHECK. Where it disagrees with the host's, the
    // sandbox's account of its own CPU is diverging from the kernel's — which is what the witness is for.
    if let (Some(in_pod), Some(in_pod_delta)) = (cell.cpu_cycle_cost_ns, facts.cpu_stat_delta)
        && in_pod != pod_cpu_cycle_cost_ns
    {
        lines.push(format!(
            "CROSS-CHECK fact=cpu_cycle_cost_ns host_pod_level={pod_cpu_cycle_cost_ns} in_pod={in_pod} \
             DIVERGES (host pod-slice usage_usec={} vs in-pod usage_usec={:?}) — the sandbox's account of its \
             own CPU disagrees with the kernel's. NOTE these two are NOT like-for-like (the pod slice includes \
             the sentry), so the divergence is expected under gVisor and is itself the D16 cost.",
            brackets.delta.usage_usec, in_pod_delta.usage_usec
        ));
    }
    lines
}

/// **D17's memory observable, DISCLOSED — and the honest statement of what it does NOT cover.**
///
/// "The runtime bends but never breaks under load" includes *no unbounded memory*, and the cgroup's own
/// high-water mark (`memory.peak`, read against the `memory.max` it did not reach) is what turns that from
/// an assertion into a kernel-attested fact. It is captured and serialized — but a fact nobody prints is a
/// fact nobody checks, so the gate says it out loud.
///
/// And it states the GAP rather than letting a reader infer coverage we do not have: **gVisor's cgroupfs is
/// v1-only even on a cgroup-v2 host, so `memory.peak` does not exist in any gVisor cell.** D17's memory
/// evidence therefore covers the RUNC half of the matrix only.
fn memory_disclosure(facts: &EnvFacts, label: &Label) -> Vec<String> {
    let mut lines = vec![format!(
        "MEMORY peak_bytes={} max={} (D17: the subject cgroup's high-water mark against the limit it did \
         not reach)",
        facts
            .memory_peak_bytes
            .map_or_else(|| "null".to_string(), |bytes| bytes.to_string()),
        facts.memory_max.clone().unwrap_or_else(|| "null".to_string())
    )];
    if facts.memory_peak_bytes.is_none() && label.sandbox == LABEL_GVISOR {
        lines.push(
            "NOTE memory: `memory.peak` is ABSENT for this gVisor cell, and that is EXPECTED — gVisor's \
             cgroupfs is v1-only even on a cgroup-v2 host (google/gvisor#13007), so the v2 file does not \
             exist. **D17's memory evidence therefore covers the runc half of the matrix ONLY.** This is a \
             disclosed GAP in coverage, not a measurement of zero."
                .to_string(),
        );
    }
    lines
}

// ─── The inputs ───────────────────────────────────────────────────────────────────────────────────────

/// An L3.C cell, in EITHER of the two shapes `floor` writes.
///
/// A SWEEP cell (`RunArtifact`) carries a tail curve; a CADENCE cell (`node-cadence-idle`, DEBT-7's
/// `cycle_cost`) carries an iteration count and no curve at all. Both are L3.C numbers measured under the
/// cell's quota, so the slice's axiom applies to both unchanged.
///
/// **`#[serde(default)]` appears ONLY on the two fields where it does real work** — `curve` (absent on a
/// cadence artifact) and `iterations` (absent on a sweep). On an `Option<T>` it is a **NO-OP**: a missing
/// key deserializes to `Ok(None)` with or without it, which is exactly why the HOST-facts evidence schema
/// uses non-`Option` tagged enums instead ([`conclave_bench::hostfacts::Fact`]). Leaving the attribute on an
/// `Option` would advertise a guarantee it does not provide.
#[derive(Debug, Deserialize)]
struct Cell {
    /// The metric id (`session-tcp-rt`, `log-apply-rt`, `node-cadence-idle`, …).
    metric: String,
    /// Whether the run itself says it measured what it was asked to.
    valid: bool,
    /// Why not, when `valid` is false (cadence artifacts carry this; a sweep leaves it absent).
    invalid_reason: Option<String>,
    /// The idle strategy the run's duty loop ACTUALLY ran under — a CADENCE artifact records it
    /// (`spin` | `backoff`); a SWEEP cell does not measure it, so it is absent there. When PRESENT it is
    /// BOUND to `--label-idle` (Drift L3C-R2-001): a spin cell relabelled `backoff` would otherwise unlock
    /// `open` and walk past the naive-cell trap. `Option`, so this additive field is not a hard refusal on
    /// a sweep artifact that never carried it.
    idle: Option<String>,
    /// The tail-vs-offered-rate curve — a SWEEP cell's measurement. Absent on a cadence cell.
    ///
    /// TYPED as [`CurvePoint`], never `Vec<serde_json::Value>`. An untyped curve makes the gate count
    /// GARBAGE as evidence: `curve: [null, "not a measurement", {"lol":1}]` would deserialize happily and
    /// read as three data points, so a crafted artifact could walk straight through "the cell measured
    /// something" and PUBLISH. Typed, a malformed curve is a PARSE REFUSAL — the only safe reading of a
    /// file we cannot understand.
    #[serde(default)]
    curve: Vec<CurvePoint>,
    /// Duty-loop iterations — a CADENCE cell's measurement. Absent on a sweep cell, where it defaults to 0
    /// and `has_measurement` then rests on the curve. A cadence artifact that LOST this field defaults to 0
    /// too — and is refused as UNMEASURED, which is the fail-closed direction.
    #[serde(default)]
    iterations: u64,
    /// The wall window the cadence loop really ran (the witness's other term). Absent on a sweep cell.
    wall_ns: Option<u64>,
    /// The cell's OWN kernel-derived cycle cost — computed inside the sandbox, so a CROSS-CHECK only.
    cpu_cycle_cost_ns: Option<u64>,
    /// Where/how/which run produced this, including the in-pod `env_facts`.
    provenance: Provenance,
}

impl Cell {
    /// Whether the cell carries any measurement at all: curve points (a sweep) or duty-loop iterations
    /// (a cadence run). Shape-agnostic on purpose — the rule is "a cell must have measured something",
    /// not "a cell must be one of these two metric names".
    fn has_measurement(&self) -> bool {
        !self.curve.is_empty() || self.iterations > 0
    }

    /// The iteration count, when there is one to divide by.
    fn iterations_nonzero(&self) -> Option<u64> {
        (self.iterations > 0).then_some(self.iterations)
    }
}

/// Load a cell artifact. An unreadable / unparseable file is a REFUSAL, never a pass.
fn load_cell(path: &Path) -> Result<Cell, String> {
    let text = std::fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))?;
    serde_json::from_str(&text).map_err(|e| format!("{}: {e}", path.display()))
}

/// Load the SUBJECT's own environment facts (`conclave-node --env-out`). Unreadable ⇒ REFUSE: the operator
/// asked for the subject's capture, and silently falling back to the instrument's would reintroduce exactly
/// the misattribution this input exists to remove.
fn load_env_facts(path: &Path) -> Result<EnvFacts, String> {
    let text = std::fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))?;
    serde_json::from_str(&text).map_err(|e| format!("{}: {e}", path.display()))
}

/// The most distinct pod UIDs the run-mixer refusal retains for its message (design L3C-4 BUCKET 4). A
/// per-cell facts file carries ONE pod UID by construction, a run-mixer TWO, so this cap is never reached in
/// practice; it only bounds the memory a pathological many-UID file could otherwise cost — the refusal still
/// fires (`len() > 1`) whatever the true count, so nothing that matters is lost.
const DISTINCT_UID_CAP: usize = 8;

/// The SINGLE-PASS FOLD over a host-facts SAMPLE SERIES (claim 9) — everything a verdict reads off the
/// series, retained in O(window) memory instead of a `Vec<HostFacts>` of the whole 63 MB file.
///
/// A verdict reads the series in exactly two ways: [`bind_series_to_the_run`] (per-sample: schema, cell,
/// pod-UID), and the two bracket EXTREMA (`before`/`after`). Both are folded here, so the file is READ to
/// EOF (the pod-UID-mixing and cell-binding refusals need every line — the win is not-RETAINING, not
/// not-READING) while only ≤2 samples are ever held.
#[derive(Default)]
struct StreamedSeries {
    /// Whether ANY non-empty line was seen (the old `series.is_empty()` — an EMPTY series is refused).
    non_empty: bool,
    /// The running best-BEFORE bracket (max `sampled_at ≤ begin`), when a window was supplied.
    before: Option<HostFacts>,
    /// The running best-AFTER bracket (min `sampled_at ≥ end`), when a window was supplied.
    after: Option<HostFacts>,
    /// The folded bind-check state — `Some` for the SUBJECT series, `None` for the instrument series (which
    /// the gate never binds to a cell/UID; it only brackets it against the subject's window).
    bind: Option<BindFold>,
}

/// The incrementally-folded inputs to [`bind_series_to_the_run`] — the FIRST offending sample of each kind
/// (matching the old `.find()` / `break`), and the bounded distinct-pod-UID set (the mixer check).
#[derive(Default)]
struct BindFold {
    /// The `schema_version` of the FIRST sample that disagreed with this gate's.
    bad_schema: Option<u32>,
    /// The `cell` of the FIRST sample naming a different cell than `--expect-cell`.
    bad_cell: Option<String>,
    /// The distinct pod UIDs seen, bounded at [`DISTINCT_UID_CAP`].
    distinct_uids: BTreeSet<String>,
    /// The `pod_uid` of the FIRST sample not matching `--expect-pod-uid`.
    bad_uid: Option<String>,
}

/// The expectations the SUBJECT series is bound to (`--expect-cell` / `--expect-pod-uid`).
struct BindExpect<'a> {
    expect_cell: &'a str,
    expect_pod_uid: &'a str,
}

/// Stream a host-facts SAMPLE SERIES (JSON Lines, appended by `l3c-hostfacts` at ≥10 Hz) in ONE pass,
/// folding everything a verdict needs and retaining ≤2 samples (design L3C-4 BUCKET 4 — the 63 MB series
/// blew the collector's Guaranteed 128 MiB and OOM-killed the cell; `read_to_string` + `Vec<HostFacts>` is
/// O(series), this is O(window)).
///
/// **EVERY line must parse.** A line the gate cannot understand is a HOLE in the evidence the operator
/// cannot see — and the bracketing pair may be exactly the line that failed. There is no "skip the bad line"
/// mode: an unparseable fact fails CLOSED exactly like an absent one, with the SAME 1-based file-line
/// message the load-all gate printed. `window` drives the bracket fold; `bind` (subject only) the bind fold.
fn stream_series(path: &Path, window: Option<Window>, bind: Option<BindExpect>) -> Result<StreamedSeries, String> {
    let file = std::fs::File::open(path).map_err(|e| format!("{}: {e}", path.display()))?;
    let reader = std::io::BufReader::new(file);
    let mut streamed = StreamedSeries {
        bind: bind.as_ref().map(|_| BindFold::default()),
        ..StreamedSeries::default()
    };
    for (index, line) in reader.lines().enumerate() {
        let line = line.map_err(|e| format!("{}: {e}", path.display()))?;
        if line.trim().is_empty() {
            continue;
        }
        let sample: HostFacts = serde_json::from_str(&line).map_err(|e| {
            format!(
                "{}: line {} is not a HostFacts sample: {}. An unparseable fact must fail CLOSED exactly \
                 like an absent one — a `serde(default)`-ed field would have turned this schema mismatch \
                 into a silent `None`, and the most important refusal in the slice would have been \
                 structurally unable to fire on real data",
                path.display(),
                index + 1,
                parse_reason(&e)
            )
        })?;
        streamed.non_empty = true;
        if let (Some(expect), Some(fold)) = (bind.as_ref(), streamed.bind.as_mut()) {
            fold_bind(&sample, expect, fold);
        }
        if let Some(window) = window {
            fold_bracket_candidate(&sample, window, &mut streamed.before, &mut streamed.after);
        }
    }
    Ok(streamed)
}

/// Fold one sample's bind-check facts into `fold`: capture the FIRST schema/cell/UID violation (matching the
/// old `break`/`.find()`), and the distinct pod UID (bounded). Reads every sample, so a violation deep past
/// the brackets is still caught (streaming test 4).
fn fold_bind(sample: &HostFacts, expect: &BindExpect, fold: &mut BindFold) {
    if fold.bad_schema.is_none() && sample.schema_version != HOST_FACTS_SCHEMA_VERSION {
        fold.bad_schema = Some(sample.schema_version);
    }
    if fold.bad_cell.is_none() && sample.cell != expect.expect_cell {
        fold.bad_cell = Some(sample.cell.clone());
    }
    if fold.distinct_uids.len() < DISTINCT_UID_CAP && !fold.distinct_uids.contains(&sample.pod_uid) {
        fold.distinct_uids.insert(sample.pod_uid.clone());
    }
    if fold.bad_uid.is_none() && sample.pod_uid != expect.expect_pod_uid {
        fold.bad_uid = Some(sample.pod_uid.clone());
    }
}

/// A serde error's REASON, without its `" at line L column C"` suffix.
///
/// This is a series of JSON LINES: the gate already names the line it failed on (it counts them itself),
/// and the BYTE COLUMN of a 2 kB single-line JSON object tells an operator nothing they can act on. It is
/// noise in an evidence-bearing refusal — and noise in the form of ARBITRARY DIGITS, which is worse than
/// useless: this suite's assertions read the gate's output, and one of them (`the second witness is
/// host-derived`) proves the gate never prints the in-pod-derived `179` ns witness. A column number that
/// happens to be 179 is not a witness, but nothing downstream can tell the difference. So the refusal
/// carries the reason, the file and the line — and no incidental digits.
fn parse_reason(error: &serde_json::Error) -> String {
    let text = error.to_string();
    text.split(" at line ").next().unwrap_or(&text).to_string()
}

/// Parsed `l3c-verify` command line.
struct Cli {
    /// The cell artifact to verify.
    cell: PathBuf,
    /// The label the operator attached to it.
    label: Label,
    /// The host-side fact SERIES (M6) — REQUIRED, and authoritative.
    host_facts: PathBuf,
    /// The directory the SUBJECT stamped its window marks into (design D3) — REQUIRED.
    window_marks: PathBuf,
    /// The SUBJECT's own in-pod capture (`conclave-node --env-out`), for a two-POD cell where the artifact's
    /// emitter is the DRIVER and cannot see the subject's cgroup. Absent ⇒ the artifact's own `env_facts`
    /// are the subject's (a single-pod cell, where the emitter IS the subject).
    subject_facts: Option<PathBuf>,
    /// The PACER's own host-facts series (`<pacer-cell>.jsonl`), for a two-POD cell (FIND-2-3). The pacer
    /// (load generator) busy-spins by design; if IT throttled across the window, coordinated omission was
    /// injected straight into the number being measured (CLAUDE.md rule 4). Absent ⇒ no pacer to check
    /// (a single-pod cell). When present, its WINDOWED throttling must be zero, or the cell is refused.
    instrument_facts: Option<PathBuf>,
    /// The cell name the host facts must describe, and the key the window marks are named after. REQUIRED.
    expect_cell: String,
    /// **The POD UID the host facts must describe** (design D6) — REQUIRED, and taken from the CLUSTER
    /// (`kubectl get pod -o jsonpath='{.metadata.uid}'`), never from the document being authenticated.
    expect_pod_uid: String,
}

impl Cli {
    /// Parse the command line. Every flag is REQUIRED and every value is validated: an unlabelled cell
    /// cannot be verified (there is nothing to contradict), DEFAULTING a missing label — "assume runc" —
    /// would silently re-open the exact hole this gate closes, and making `--host-facts` optional would make
    /// the gate FAIL-OPEN by default. **A gate you can forget to arm is not a gate.**
    fn parse(args: &[String]) -> Result<Cli, String> {
        let mut cell = None;
        let mut sandbox = None;
        let mut cpu_limit = None;
        let mut idle = None;
        let mut expect_throttle = None;
        let mut host_facts = None;
        let mut window_marks = None;
        let mut subject_facts = None;
        let mut instrument_facts = None;
        let mut expect_cell = None;
        let mut expect_pod_uid = None;

        let mut index = 0;
        while index < args.len() {
            let flag = args[index].as_str();
            let value = args
                .get(index + 1)
                .ok_or_else(|| format!("{flag} requires a value"))?
                .clone();
            match flag {
                "--cell" => cell = Some(PathBuf::from(value)),
                "--label-sandbox" => sandbox = Some(value),
                "--label-cpu-limit" => cpu_limit = Some(value),
                "--label-idle" => idle = Some(value),
                "--label-expect-throttle" => expect_throttle = Some(value),
                "--host-facts" => host_facts = Some(PathBuf::from(value)),
                "--window-marks" => window_marks = Some(PathBuf::from(value)),
                "--subject-facts" => subject_facts = Some(PathBuf::from(value)),
                "--instrument-facts" => instrument_facts = Some(PathBuf::from(value)),
                "--expect-cell" => expect_cell = Some(value),
                "--expect-pod-uid" => expect_pod_uid = Some(value),
                other => return Err(format!("unexpected argument: {other}")),
            }
            index += 2;
        }

        let sandbox = sandbox.ok_or("--label-sandbox <runc|gvisor> is required")?;
        if sandbox != LABEL_RUNC && sandbox != LABEL_GVISOR {
            return Err(format!(
                "--label-sandbox must be `{LABEL_RUNC}` or `{LABEL_GVISOR}`; got {sandbox:?}"
            ));
        }
        let idle = idle.ok_or("--label-idle <spin|backoff|none> is required")?;
        if idle != IDLE_SPIN && idle != IDLE_BACKOFF && idle != IDLE_NONE {
            return Err(format!(
                "--label-idle must be `{IDLE_SPIN}`, `{IDLE_BACKOFF}` or `{IDLE_NONE}` (a cell with NO duty \
                 loop — ring/framed/tcp measure a transport or a data structure and never run a node); got \
                 {idle:?}"
            ));
        }
        // The PRE-REGISTERED throttling expectation. REQUIRED, and it is not ceremony: DERIVING it (spin +
        // quota ⇒ expect throttling) fails closed and is therefore safe — but it is not sufficient, because
        // the cpu=2.0 CONTROL cells then publish only if the runner REMEMBERS to say so. A gate you can
        // forget to arm is not a gate.
        let expect_throttle = match expect_throttle.as_deref().ok_or(
            "--label-expect-throttle <yes|no|open> is required (every cell PRE-REGISTERS its expected outcome)",
        )? {
            "yes" => ExpectThrottle::Yes,
            "no" => ExpectThrottle::No,
            "open" => ExpectThrottle::Open,
            other => {
                return Err(format!(
                    "--label-expect-throttle must be `yes` (throttling is expected physics), `no` (the \
                     unthrottled CONTROL) or `open` (the question under test); got {other:?}"
                ));
            }
        };
        // `open` is REFUSED where the expectation is PHYSICS. For a spin cell, throttling under a tight
        // quota is not an open question — so `open` there is not honesty about an unknown, it is a BACK DOOR:
        // label every suspicious spin cell `open` and the naive-cell trap never fires again.
        if expect_throttle == ExpectThrottle::Open && idle != IDLE_BACKOFF {
            return Err(format!(
                "--label-expect-throttle open is only permitted for a `backoff` cell, where D13's prediction \
                 is the QUESTION UNDER TEST. This cell is `{idle}`, where the expected outcome is PHYSICS (a \
                 busy-spinning cgroup under a tight quota must throttle) — and `open` there is a back door \
                 that disarms the naive-cell trap for every cell it is applied to"
            ));
        }
        let cpu_limit = cpu_limit.ok_or("--label-cpu-limit <max|N.N> is required")?;
        // Validate the shape NOW (fail-closed CLI), so an unparseable limit can never be silently treated
        // as "no quota expected".
        label_millicpu(&cpu_limit)?;

        Ok(Cli {
            cell: cell.ok_or("--cell <artifact.json> is required")?,
            subject_facts,
            instrument_facts,
            // REQUIRED: unbound host facts fail OPEN in the dimension that matters. `--expect-cell` binds
            // the FILE PAIR (this artifact against that cell's facts) and names the window marks; it is
            // MATHEMATICALLY INVARIANT to a stale re-run, because both sides are the cell name on every run
            // forever — which is what `--expect-pod-uid` is for.
            expect_cell: expect_cell.ok_or_else(|| {
                "--expect-cell <name> is required (it names the window marks and pairs the two files)".to_string()
            })?,
            expect_pod_uid: expect_pod_uid.ok_or_else(|| {
                "--expect-pod-uid <uid> is required (it BINDS the host facts to THIS RUN — the cell name \
                 cannot: it is invariant across re-runs, and a cell is re-run precisely when it was refused. \
                 A gate you can forget to arm is not a gate)"
                    .to_string()
            })?,
            label: Label {
                sandbox,
                cpu_limit,
                idle,
                expect_throttle,
            },
            // The host facts are the authoritative source of the sandbox identity, and no cell of EITHER
            // label can prove its sandbox from inside itself.
            host_facts: host_facts
                .ok_or("--host-facts <cell>.jsonl is required for EVERY cell (an absent fact is a mismatch)")?,
            window_marks: window_marks.ok_or(
                "--window-marks <dir> is required (the HOST-OBSERVED measurement window: without it the \
                 counter delta silently becomes a pod-LIFETIME absolute, and the naive-cell trap becomes a \
                 rubber stamp)",
            )?,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use conclave_bench::hostfacts::ProcEvidence;

    /// One pacer poll: a runc pod whose pod slice carries `nr_throttled` throttled periods.
    fn pacer_sample(sampled_at_unix_ns: u64, nr_throttled: u64) -> HostFacts {
        HostFacts {
            schema_version: HOST_FACTS_SCHEMA_VERSION,
            sampled_at_unix_ns,
            cell: "driver".to_string(),
            pod_name: "l3c-driver".to_string(),
            pod_uid: "pacer-uid".to_string(),
            pod_namespace: "default".to_string(),
            sandbox: "runc".to_string(),
            sandbox_evidence: Fact::Present(vec![ProcEvidence {
                pid: 1,
                exe: "/usr/local/bin/floor".to_string(),
                cmdline: Vec::new(),
            }]),
            runtime_version: Fact::Present("runsc version release-20250107.0".to_string()),
            sandbox_platform: Fact::AbsentByConstruction {
                why: "not sandboxed".to_string(),
            },
            restart_count: Fact::Present(0),
            pod_cgroup: Fact::Present(CgroupSample {
                path: "sys/fs/cgroup/kubepods.slice/kubepods-pod_pacer.slice".to_string(),
                cpu_max: "200000 100000".to_string(),
                cpu_stat: CgroupCounters {
                    usage_usec: 10_000_000,
                    nr_periods: 200,
                    nr_throttled,
                    throttled_usec: nr_throttled * 1000,
                },
            }),
            container_cgroup: Fact::AbsentByConstruction {
                why: "not needed for this check".to_string(),
            },
        }
    }

    /// Fold in-memory samples into a [`StreamedSeries`] (bracket extrema only) — the instrument series the
    /// gate now consumes as a streamed fold rather than a `Vec<HostFacts>`.
    fn streamed_instrument(samples: &[HostFacts], window: Window) -> StreamedSeries {
        let mut streamed = StreamedSeries::default();
        for sample in samples {
            streamed.non_empty = true;
            fold_bracket_candidate(sample, window, &mut streamed.before, &mut streamed.after);
        }
        streamed
    }

    /// PROVES (**FIND-2-3**): a pacer whose WINDOWED throttling is ZERO passes; one that throttled DURING the
    /// window is REFUSED, off the WINDOWED delta (never the pacer's lifetime absolute, which folds in boot).
    #[test]
    fn instrument_facts_refuse_a_throttled_pacer_and_pass_one_with_headroom() {
        let window = Window {
            begin_ns: 1_000_000_000,
            end_ns: 2_000_000_000,
        };

        // Headroom: the throttle counter DID NOT MOVE across the window ⇒ windowed delta 0 ⇒ PASS. (The
        // absolute is non-zero — boot — so this also proves the check reads the delta, not the lifetime.)
        let clean = streamed_instrument(
            &[
                pacer_sample(window.begin_ns - 100, 5),
                pacer_sample(window.end_ns + 100, 5),
            ],
            window,
        );
        let mut refusals = Vec::new();
        check_instrument_facts(&clean, window, &mut refusals);
        assert!(
            refusals.is_empty(),
            "a pacer whose WINDOWED throttle delta is zero must PASS (its 5 lifetime-throttled periods are \
             boot): {:?}",
            refusals.iter().map(|r| r.fact).collect::<Vec<_>>()
        );

        // The pacer throttled 37 periods DURING the window ⇒ coordinated omission ⇒ REFUSE.
        let throttled = streamed_instrument(
            &[
                pacer_sample(window.begin_ns - 100, 5),
                pacer_sample(window.end_ns + 100, 42),
            ],
            window,
        );
        let mut refusals = Vec::new();
        check_instrument_facts(&throttled, window, &mut refusals);
        assert_eq!(refusals.len(), 1, "a throttled pacer must produce exactly one refusal");
        assert_eq!(refusals[0].fact, "instrument-throttled");
    }
}
