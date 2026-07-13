//! `l3c-verify` — the L3.C FAIL-CLOSED AUTHENTICITY GATE (SPEC §8 D16).
//!
//! Usage:
//!
//! ```text
//! l3c-verify --cell <artifact.json> --label-sandbox <runc|gvisor> --label-cpu-limit <max|N.N> \
//!            --label-idle <spin|backoff|none> --label-expect-throttle <yes|no|open> \
//!            --host-facts <hostfacts.json> --expect-cell <name> [--subject-facts <envfacts.json>]
//! ```
//!
//! **Every flag is REQUIRED** (`--subject-facts` excepted: it supplies the SUBJECT's own capture for a
//! two-container cell, where the artifact's emitter is the driver and cannot see the subject's cgroup).
//! Exit ZERO ⇒ **PUBLISH**. Non-zero ⇒ **REFUSE**, printing a line that NAMES each contradicted fact
//! (a refusal nobody can read is a refusal nobody will honour).
//!
//! Nothing here is defaulted or derived. A DERIVED expectation fails closed and is therefore *safe* — but
//! safe is not sufficient: the cpu=2.0 CONTROL cells would then publish only if the runner REMEMBERED to
//! say so. **A gate you can forget to arm is not a gate**, so every cell states what it is FOR, up front.
//!
//! # What it is for
//!
//! The S0.3 lesson generalized (where `/tmp`-on-tmpfs nearly published a RAM number labelled "EBS"):
//!
//! > **An L3.C number that cannot prove it ran under a quota, and actually throttled, is not evidence —
//! > it is a label.**
//!
//! Every cell of the L3.C matrix carries a LABEL (sandbox × cpu-limit × idle) the operator attached, and
//! a MEASUREMENT read from the kernel. This gate holds the two against each other and REFUSES on
//! contradiction. The refusals, and why each is a number that would otherwise be published and believed:
//!
//!  * **the naive-cell trap** — a SPIN-under-quota cell that recorded ZERO throttling. The quota never
//!    bit, so the cell proves nothing about D13 — and yet its curve is perfectly plausible and every
//!    other gate passes it. It would be published as evidence that "spin under a quota is fine", falsely
//!    refuting D13 by way of an instrument that never applied the pressure it claimed to. This is the
//!    single most important refusal here. It is NOT a rule about the number `nr_throttled == 0`: the same
//!    counters under a `backoff` label must PUBLISH, because a parked duty loop that never exhausts its
//!    quota is exactly what D13 predicts. The gate reasons about the LABEL.
//!  * **no quota attached** — the label claims 0.5 CPU and `cpu.max` says `max` (the M5 trap: a kubelet
//!    with `cpuManagerPolicy: static` REMOVES the CFS quota from an integer-limit Guaranteed pod and
//!    hands it exclusive cores; spin then never throttles, and D13 is "refuted" by a cell that was never
//!    under a quota at all). EKS defaults to `none` — but a fail-closed gate VERIFIES BY READBACK.
//!  * **the wrong quota** — the label claims 0.5, the kernel measured 2.0: the reference cell's curve
//!    wearing the constrained cell's label.
//!  * **the wrong sandbox** — a "gVisor" cell that ran on runc, or the reverse. Hypothesis (b) is decided
//!    by comparing gVisor cells against runc cells; if the two are swapped, the comparison says the
//!    opposite of the truth with total confidence.
//!  * **an unmeasured cell** — a `valid:false` run, an empty curve (M2's exact failure mode: under a
//!    0.5-CPU quota every point of a committed high-rate grid is unsustainable), or a SELF-TRUNCATED
//!    cadence run (M7). Not publishable evidence, however authentic the environment.
//!  * **AN ABSENT FACT IS A MISMATCH, NEVER A PASS** — a cell that cannot prove where it ran is refused,
//!    whatever its label.
//!
//! # `--host-facts` is MANDATORY for EVERY cell (the M6 fix)
//!
//! gVisor virtualizes `/proc` and `/sys`, so for a gVisor cell the in-pod capture is **the sandbox
//! reporting its own alibi** — including `Δnr_throttled`, the naive-cell trap's sole evidence. The
//! authoritative facts therefore come from OUTSIDE: a privileged host DaemonSet reads the container's
//! REAL cgroup and, critically, **the runtime handler as containerd reports it** (`runsc` vs `runc`) —
//! the sandbox identity, which is not spoofable from inside the sandbox.
//!
//! And the rule admits NO exception, not even for a runc-labelled cell: sandbox identity can ONLY come
//! from the host, so a cell that merely CLAIMS runc could have run on gVisor and nothing in its own
//! artifact could contradict that. **A gate you can forget to arm is not a gate.**
//!
//! The IN-POD facts stay MANDATORY too, as the DISCLOSED CROSS-CHECK: a cross-check that may be absent
//! is not a cross-check — and requiring both is what keeps `floor`'s capture from being phantom-wired
//! (delete it and NOTHING publishes). Where they diverge, the HOST wins and the divergence is PUBLISHED
//! (`CROSS-CHECK … DIVERGES`), never dropped: it is itself a finding about gVisor's `/proc`
//! virtualization.
//!
//! The in-pod `/proc/version` is a DISCLOSED fact, NEVER the gate's evidence. We could not confirm gVisor
//! even emits a recognisable `gVisor`/`systrap` token there, and betting hypothesis (b) on a gate that
//! cannot tell the two sandboxes apart is exactly the S0.3 failure this slice exists to prevent.

use std::path::{Path, PathBuf};
use std::process::ExitCode;

use conclave_bench::drift::{CpuStatDelta, CurvePoint, EnvFacts, Provenance};
use conclave_bench::env::{label_millicpu, quota_millicpu};
use serde::Deserialize;

/// The two sandbox runtimes the L3.C matrix runs (the label's accepted values).
const SANDBOX_RUNC: &str = "runc";
const SANDBOX_GVISOR: &str = "gvisor";

/// The idle strategies the L3.C matrix runs (the label's accepted values). `none` is a cell with NO duty
/// loop at all — `ring`/`framed`/`tcp` measure a data structure or a transport and never run a node — and
/// it is DESCRIPTIVE, never a bypass: quota, sandbox, cell-binding and measured-something all still apply,
/// and its throttling evidence is held against the same pre-registered expectation as every other cell's.
const IDLE_SPIN: &str = "spin";
const IDLE_BACKOFF: &str = "backoff";
const IDLE_NONE: &str = "none";

/// The token containerd reports as the runtime handler of a gVisor sandbox (`runsc`, or the fully
/// qualified `io.containerd.runsc.v1`). The AUTHORITATIVE sandbox identity — read on the HOST, outside
/// the sandbox, so the thing under test cannot fabricate it.
const RUNSC_HANDLER_MARKER: &str = "runsc";

/// The token containerd reports as the runtime handler of a stock OCI sandbox (`runc`, or the fully
/// qualified `io.containerd.runc.v2`). Matched EXPLICITLY — see [`sandbox_of_handler`]: "anything that is
/// not runsc" is not the same statement as "runc", and treating it that way turned a collector failure
/// into a passing runc cell.
const RUNC_HANDLER_MARKER: &str = "runc";

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let cli = match Cli::parse(&args) {
        Ok(cli) => cli,
        Err(message) => {
            eprintln!("l3c-verify: REFUSE — {message}");
            eprintln!(
                "usage: l3c-verify --cell <artifact.json> --label-sandbox <runc|gvisor> \
                 --label-cpu-limit <max|N.N> --label-idle <spin|backoff|none> \
                 --label-expect-throttle <yes|no|open> --host-facts <hostfacts.json> --expect-cell <name> \
                 [--subject-facts <envfacts.json>]"
            );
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
    let host = match load_host_facts(&cli.host_facts) {
        Ok(host) => host,
        Err(message) => {
            // NEVER a silent fallback to the in-pod capture: the operator asked for the authoritative
            // source, and quietly authenticating the cell against the sandbox's own alibi instead is the
            // exact hole this flag closes.
            eprintln!("l3c-verify: REFUSE — the host facts could not be read: {message}");
            return ExitCode::FAILURE;
        }
    };

    // WHOSE in-pod facts? The SUBJECT's — the cgroup that carried the cell's quota. On a single-container
    // cell that is the emitter's own capture, which lives in the artifact. On the TWO-container session
    // cell the emitter is the DRIVER, in a different (generous) cgroup, so its capture describes the
    // INSTRUMENT and the subject writes its own via `conclave-node --env-out`, supplied here.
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
    let facts = subject_facts.clone().unwrap_or_default();

    // The subject's capture, DISCLOSED against the host's: a divergence is published, never dropped.
    for line in cross_check(&facts, &host) {
        println!("{line}");
    }
    // The INSTRUMENT's cgroup, when the pacer ran in a different one. Disclosed for what it is, and NEVER
    // cross-checked against the subject's host facts.
    if let Some(instrument) = &cell.provenance.instrument_env_facts {
        println!(
            "INSTRUMENT-ENV cpu_max={:?} cpu_stat_delta={:?} (the PACER's cgroup — a DIFFERENT container \
             from the subject; disclosed, never cross-checked against the subject's host facts)",
            instrument.cpu_max, instrument.cpu_stat_delta
        );
    }
    // The kernel witness, RE-DERIVED FROM THE HOST — the only version of it that has any teeth.
    for line in host_witness(&cell, &facts, &host) {
        println!("{line}");
    }
    // D17's memory observable, DISCLOSED — with the honest statement of what it does NOT cover.
    for line in memory_disclosure(&facts, &cli.label) {
        println!("{line}");
    }

    let verdict = verify(&cell, &cli.label, &host, subject_facts.as_ref(), &cli.expect_cell);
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

/// Load the SUBJECT's own environment facts (`conclave-node --env-out`). Unreadable ⇒ REFUSE: the operator
/// asked for the subject's capture, and silently falling back to the instrument's would reintroduce exactly
/// the misattribution this input exists to remove.
fn load_env_facts(path: &Path) -> Result<EnvFacts, String> {
    let text = std::fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))?;
    serde_json::from_str(&text).map_err(|e| format!("{}: {e}", path.display()))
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
    /// `spin` | `backoff` | `none` (a cell with NO duty loop at all — `ring`/`framed`/`tcp`, which
    /// measure a transport or a data structure and never run a node).
    idle: String,
    /// The PRE-REGISTERED throttling expectation. REQUIRED on every cell — see [`Cli::parse`].
    expect_throttle: ExpectThrottle,
}

/// Decide whether the cell may be PUBLISHED, collecting EVERY contradiction (never just the first) so one
/// run names everything an operator has to fix.
///
/// The HOST facts are AUTHORITATIVE throughout — quota, throttling, and sandbox identity are all read
/// from them. The cell's own `env_facts` are required to be PRESENT (an absent fact is a mismatch, and
/// their presence is what keeps `floor`'s capture from being phantom-wired), but they are never the
/// evidence a verdict rests on: inside a gVisor sandbox, they are the sandbox's account of itself.
fn verify(
    cell: &Cell,
    label: &Label,
    host: &HostFacts,
    subject_facts: Option<&EnvFacts>,
    expect_cell: &str,
) -> Verdict {
    let mut refusals: Vec<Refusal> = Vec::new();
    let mut notes: Vec<String> = Vec::new();

    // (0) The two files must describe the SAME RUN. Nothing else binds them: the artifact and the host
    // facts are separate files an operator pairs on the command line, and on a re-run (there WILL be
    // re-runs — a cell is re-run precisely when it was refused) a stale host-facts file left on the node
    // would authenticate run 2's numbers against run 1's environment, silently. "An absent fact is a
    // mismatch" is worth nothing if the fact belongs to a different measurement.
    match host.cell.as_deref() {
        Some(named) if named == expect_cell => {}
        Some(named) => refusals.push(Refusal::new(
            "cell-binding",
            format!(
                "the host facts describe cell {named:?} but this artifact was published as {expect_cell:?}: \
                 these two files are not from the same run, so the environment does not belong to the number \
                 (a stale host-facts file from a previous run of the same cell looks exactly like this)"
            ),
        )),
        None => refusals.push(Refusal::new(
            "cell-binding",
            format!(
                "--expect-cell {expect_cell:?} was given but the host facts name no cell at all: nothing binds \
                 this environment to this measurement"
            ),
        )),
    }

    // (1) An UNMEASURED cell is not evidence, however authentic its environment. Three shapes of it:
    // a sweep whose every offered rate went RUN INVALID (M2), and a cadence run that was SELF-TRUNCATED
    // (M7) — whose `cycle_cost` looks EXACTLY like a healthy cell's, so `valid` is the only thing that
    // can catch it.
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

    // (2) The IN-POD (SUBJECT) facts. They are the disclosed cross-check, and requiring them is what makes
    // `floor`'s capture un-phantomable: delete the capture and a runc cell can never publish.
    //
    // BUT THE REQUIREMENT IS SCOPED TO runc, AND THAT IS NOT A WEAKENING. **gVisor's cgroupfs is v1-only,
    // even on a cgroup-v2 host** (google/gvisor#13007), so our v2 reader honestly finds nothing in a gVisor
    // pod — and a blanket "in-pod facts mandatory" rule would REFUSE ALL 27 gVISOR CELLS, i.e. exactly half
    // the matrix and the entire basis of hypothesis (b). Scoping it keeps every tooth: a gVisor cell STILL
    // cannot publish without HOST facts (they are mandatory for every cell), and its in-pod facts were never
    // evidence in the first place — inside the sandbox they are the sandbox's own alibi. On runc they are
    // real, and there they stay mandatory.
    let facts = subject_facts.cloned().unwrap_or_default();
    if label.sandbox == SANDBOX_RUNC {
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
                         nothing, or never ran). On a two-container cell the subject's capture comes from \
                         `conclave-node --env-out`, NOT from the driver, which sits in a different cgroup"
                    ),
                ));
            }
        }
    } else if facts == EnvFacts::default() {
        // NOT a refusal — a DISCLOSURE. The absence is expected and its cause is known and cited.
        notes.push(
            "NOTE in-pod-facts: this gVisor cell carries no in-pod cgroup facts. EXPECTED — gVisor's cgroupfs \
             is v1-only even on a cgroup-v2 host (google/gvisor#13007), so a v2 reader honestly finds nothing. \
             The cell is authenticated ENTIRELY on the HOST facts, which is the right source anyway: an \
             in-sandbox capture is the sandbox's own alibi."
                .to_string(),
        );
    }

    // (3) The QUOTA the label claims vs the quota the HOST says was attached.
    let labelled_quota = match label_millicpu(&label.cpu_limit) {
        Ok(quota) => quota,
        Err(message) => {
            // Unreachable via `Cli::parse` (which validates the label), but a gate never assumes.
            refusals.push(Refusal::new("quota", message));
            None
        }
    };
    let cpu_max = host.cpu_max.as_str();
    match (quota_millicpu(cpu_max), labelled_quota) {
        (Some(measured), Some(labelled)) if measured != labelled => refusals.push(Refusal::new(
            "quota",
            format!(
                "the label claims cpu={} ({labelled}m) but the HOST measured cpu.max {cpu_max:?} \
                 ({measured}m): this is a different cell's curve wearing this label",
                label.cpu_limit
            ),
        )),
        (None, Some(labelled)) => refusals.push(Refusal::new(
            "quota",
            format!(
                "the label claims cpu={} ({labelled}m) but the HOST measured cpu.max {cpu_max:?} — NO \
                 QUOTA IS ATTACHED (the M5 trap: a kubelet with cpuManagerPolicy: static removes the \
                 quota from an integer-limit Guaranteed pod), so the quota never constrained anything \
                 and the cell proves nothing about D13",
                label.cpu_limit
            ),
        )),
        (Some(measured), None) => refusals.push(Refusal::new(
            "quota",
            format!(
                "the label claims NO quota (max) but the HOST measured cpu.max {cpu_max:?} \
                 ({measured}m): the cell ran constrained"
            ),
        )),
        _ => {}
    }

    // (4) THE THROTTLING EVIDENCE, held against what the cell SAID IT EXPECTED — the pre-registered
    // hypothesis discipline the whole slice runs on, applied to the gate.
    //
    // The naive-cell trap is one direction of it: a cgroup that busy-spins under a real quota and recorded
    // ZERO throttling proves nothing about D13 — the quota never bit — and yet its curve looks perfectly
    // plausible and every other gate passes it.
    //
    // The other direction is where the 2.0-CPU CONTROL lives: it exists so VENUE cost can be separated from
    // QUOTA cost, and it is *supposed* not to throttle — so a rule that refuses every unthrottled spin cell
    // refuses the control and makes the whole matrix uninterpretable. Which cells are controls is something
    // only the operator can declare, so every cell PRE-REGISTERS it (`--label-expect-throttle`).
    //
    // The evidence is the HOST's counters — a sandbox that reported throttling it never suffered would
    // otherwise defeat this refusal simply by lying.
    let delta = host.cpu_stat_delta;
    let throttled = delta.nr_throttled > 0;

    // ★ WHICH LEGITIMATE EXPERIMENT DOES THIS GUARD FORBID? ★ That question decides the asymmetry below,
    // and it is not decoration: the SYMMETRIC version of this rule — refuse any contradiction, both ways —
    // would have THROWN AWAY A D13 REFUTATION as though it were an instrument fault.
    //
    // "This cell did not throttle" has OPPOSITE epistemic status depending on the cell:
    //  * for a SPIN cell it is PHYSICS. A busy-spin loop wants a whole core, so under a tight quota it MUST
    //    throttle; if it did not, the quota never bit and the cell measured nothing. That is the naive-cell
    //    trap, and a contradiction of PHYSICS is a fault ⇒ REFUSE.
    //  * for a BACKOFF cell it is THE HYPOTHESIS ITSELF. D13 *predicts* that a parked loop does not exhaust
    //    its quota — so a backoff cell that DID throttle does not contradict physics, it contradicts D13.
    //    That is a **REFUTATION**, the single most valuable result an experiment can produce, and gating on
    //    it would DELETE it ⇒ DISCLOSE, NEVER REFUSE.
    //
    // Same guard, same wording, opposite epistemic status. Gate only where the expected outcome is physics.
    match label.expect_throttle {
        // PHYSICS: a busy-spin loop wants a whole core, so a TIGHT quota must throttle it. If it did not,
        // the quota never bit and the cell measured nothing — however plausible its curve looks.
        ExpectThrottle::Yes if !throttled => refusals.push(Refusal::new(
            "throttling",
            format!(
                "THE NAIVE-CELL TRAP: this cell pre-registered `--label-expect-throttle yes`, but the HOST \
                 recorded ZERO throttled periods across the window ({} periods elapsed, {} throttled, {} us). \
                 The quota never bit, so the cell proves nothing about D13 — and its curve looks perfectly \
                 plausible, which is exactly why publishing it would be worse than having no gate at all",
                delta.nr_periods, delta.nr_throttled, delta.throttled_usec
            ),
        )),
        // PHYSICS, the other way: one spinning thread cannot exhaust a 2.0 quota. If the CONTROL throttled,
        // something ELSE was in its cgroup — and a contaminated control cannot separate venue from quota.
        ExpectThrottle::No if throttled => refusals.push(Refusal::new(
            "throttling",
            format!(
                "A CONTAMINATED CONTROL: this cell pre-registered `--label-expect-throttle no` (the \
                 unthrottled reference that separates VENUE cost from QUOTA cost), but the HOST recorded {} \
                 throttled periods out of {} ({} us). For a spinning loop under a generous quota, NOT \
                 throttling is PHYSICS — one thread cannot exhaust two CPUs — so this is not a surprising \
                 result, it is a contaminated cgroup: something else was running in it",
                delta.nr_throttled, delta.nr_periods, delta.throttled_usec
            ),
        )),
        // THE QUESTION UNDER TEST. Both outcomes are published; neither is refused. Gating here would
        // delete the answer we came for.
        ExpectThrottle::Open if throttled => notes.push(format!(
            "NOTE throttling: ★ D13 REFUTATION CANDIDATE ★ — this BACKOFF cell was throttled by the HOST ({} \
             of {} periods, {} us). D13 PREDICTS that a parked duty loop does not exhaust its quota, so this \
             observation contradicts THE HYPOTHESIS — not physics. It is DISCLOSED and PUBLISHED, never \
             refused: gating on a surprising result deletes the refutation, which is the most valuable thing \
             an experiment can produce.",
            delta.nr_throttled, delta.nr_periods, delta.throttled_usec
        )),
        ExpectThrottle::Open => notes.push(format!(
            "NOTE throttling: this BACKOFF cell was NOT throttled ({} periods elapsed, none throttled) — the \
             outcome D13 predicts. Recorded as the pre-registered question's answer, not as a pass: the same \
             cell under `spin` would have been the naive-cell trap.",
            delta.nr_periods
        )),
        _ => {}
    }

    // (5) The SANDBOX, from the host's containerd runtime handler and NEVER from an in-pod marker: gVisor
    // virtualizes /proc, so a `/proc/version` token is the sandbox's own alibi — and we could not even
    // confirm gVisor emits one. Hypothesis (b) is decided entirely by which sandbox ran which cell.
    match sandbox_of_handler(&host.runtime_handler) {
        // An UNRECOGNISED handler is not a runc cell — it is a cell whose sandbox we do not know. The
        // collector emits the literal "unknown" when its lookup fails, and reading that as `runc` would let
        // a COLLECTOR FAILURE authenticate every cell in the exact dimension hypothesis (b) rests on.
        None => refusals.push(Refusal::new(
            "sandbox",
            format!(
                "the HOST's containerd runtime_handler is {:?}, which names no sandbox we recognise (expected \
                 a `runc` or `runsc` spelling). The collector reports `unknown` when its lookup fails, so this \
                 is most likely a COLLECTOR FAILURE — and a cell whose sandbox cannot be established cannot be \
                 published, whatever it claims to be",
                host.runtime_handler
            ),
        )),
        Some(measured) if measured != label.sandbox => refusals.push(Refusal::new(
            "sandbox",
            format!(
                "the label claims sandbox={} but the HOST's containerd runtime_handler is {:?} ⇒ {measured} \
                 (authoritative, and not spoofable from inside the sandbox)",
                label.sandbox, host.runtime_handler
            ),
        )),
        Some(_) => {}
    }

    Verdict { refusals, notes }
}

/// What the gate concluded: the CONTRADICTIONS that block publication, and the DISCLOSURES that do not.
///
/// The distinction is load-bearing. An expected absence with a known cause (gVisor's v1-only cgroupfs) is a
/// note; a contradiction between what a cell claims and what the kernel said is a refusal. Collapsing the
/// two either publishes contradictions or refuses the whole gVisor half of the matrix.
struct Verdict {
    /// Every contradiction found (never just the first), so one run names everything to fix.
    refusals: Vec<Refusal>,
    /// Things the operator must SEE but that do not block publication.
    notes: Vec<String>,
}

/// The sandbox a containerd runtime handler names — **or `None` if it names nothing we recognise.**
///
/// FAIL-CLOSED, and this was a live fail-OPEN hole: the collector emits the literal `"unknown"` when its
/// `crictl`/`jq` lookup misses, and a rule of "contains `runsc` ⇒ gVisor, ELSE runc" quietly authenticated
/// that as **runc**. So a COLLECTOR FAILURE would have passed every runc-labelled cell — in the one
/// dimension hypothesis (b) depends on entirely. An unrecognised handler is not a runc cell; it is a cell
/// whose sandbox we do not know, and the gate must say so.
fn sandbox_of_handler(handler: &str) -> Option<&'static str> {
    let handler = handler.to_lowercase();
    // containerd spells the handler either bare (`runc`) or fully qualified (`io.containerd.runsc.v1`),
    // and `crictl inspectp` may report either, so match on the runtime NAME within the string.
    if handler.contains(RUNSC_HANDLER_MARKER) {
        Some(SANDBOX_GVISOR)
    } else if handler.contains(RUNC_HANDLER_MARKER) {
        Some(SANDBOX_RUNC)
    } else {
        None
    }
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
/// evidence therefore covers the RUNC half of the matrix only. A silent `null` would have read as "nothing
/// to report"; it means "we cannot see this here", and those are different facts.
fn memory_disclosure(facts: &EnvFacts, label: &Label) -> Vec<String> {
    let mut lines = vec![format!(
        "MEMORY peak_bytes={} max={} (D17: the subject cgroup's high-water mark against the limit it did \
         not reach)",
        facts
            .memory_peak_bytes
            .map_or_else(|| "null".to_string(), |bytes| bytes.to_string()),
        facts.memory_max.clone().unwrap_or_else(|| "null".to_string())
    )];
    if facts.memory_peak_bytes.is_none() && label.sandbox == SANDBOX_GVISOR {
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

/// The DISCLOSED cross-check lines: every place the sandbox's account of itself DIVERGES from the host's
/// is PUBLISHED. A divergence is not an error to swallow — it is a finding about gVisor's `/proc`
/// virtualization, and the verdict is reached from the host's numbers regardless.
fn cross_check(facts: &EnvFacts, host: &HostFacts) -> Vec<String> {
    let mut lines = Vec::new();
    if facts.cpu_max.as_deref() != Some(host.cpu_max.as_str()) {
        lines.push(format!(
            "CROSS-CHECK fact=cpu_max host={:?} in_pod={:?} DIVERGES",
            host.cpu_max, facts.cpu_max
        ));
    }
    if facts.cpu_stat_delta != Some(host.cpu_stat_delta) {
        lines.push(format!(
            "CROSS-CHECK fact=cpu_stat_delta host={:?} in_pod={:?} DIVERGES",
            host.cpu_stat_delta, facts.cpu_stat_delta
        ));
    }
    // `/proc/version` is a DISCLOSED fact only. It is reported alongside the authoritative handler so a
    // reader can see what the sandbox claimed about its own kernel — never so the gate can act on it.
    if let Some(kernel) = facts.kernel_version.as_deref() {
        lines.push(format!(
            "CROSS-CHECK fact=sandbox host_handler={:?} (authoritative) in_pod_proc_version={kernel:?} \
             (disclosed only)",
            host.runtime_handler
        ));
    }
    lines
}

/// The KERNEL WITNESS, re-derived FROM THE HOST FACTS — and this is the only version of it that has any
/// teeth at all.
///
/// The witness exists to catch a **lying or virtualized wall clock**: the probe's `cycle_cost_ns` divides
/// its own `Instant` by its own iteration count, so a sandbox that misreports time would produce a
/// self-consistent, entirely plausible number. Comparing it against the KERNEL's CPU accounting is
/// supposed to expose that.
///
/// **But `floor` reads `cpu.stat` from `/sys/fs/cgroup` INSIDE the container**, which under gVisor is the
/// sandbox's own virtualized cgroupfs — the very source M6 declared untrustworthy. So the in-pod witness
/// takes BOTH of its terms from the sandbox, and by the cancellation identity
///
/// ```text
/// in_pod_cpu_cycle_cost / cycle_cost  ==  usage_usec(sandbox) / wall_ns(sandbox)
/// ```
///
/// **the sandbox cancels out of the ratio built to catch the sandbox.** The detector was sourced from the
/// thing it was detecting.
///
/// Here the `usage_usec` comes from the HOST's cgroupfs (the collector reads it outside the sandbox) while
/// `wall_ns` still comes from the cell. The two terms now have DIFFERENT SOURCES, so a sandbox clock that
/// disagrees with real CPU accounting finally has somewhere to show up.
///
/// DISCLOSED, NEVER GATED — for the same reason as the identity itself: a gVisor cell that burned more CPU
/// than wall time is the Sentry working on our behalf, which is hypothesis-(b) evidence and the most
/// interesting thing L3.C could bring home. Refusing it would discard the finding.
fn host_witness(cell: &Cell, facts: &EnvFacts, host: &HostFacts) -> Vec<String> {
    // Only a cadence cell carries the iteration count and wall clock the witness divides.
    let (Some(iterations), Some(wall_ns)) = (cell.iterations_nonzero(), cell.wall_ns) else {
        return Vec::new();
    };
    let Some(usage_usec) = host.cpu_stat_delta.usage_usec else {
        return vec![
            "HOST-WITNESS unavailable: the host facts carry no usage_usec, so the kernel-derived cycle_cost \
             cannot be re-derived OUTSIDE the sandbox. The cell's own cpu_cycle_cost_ns is sourced from the \
             sandbox's virtualized cgroupfs and is therefore a CROSS-CHECK, never evidence about the sandbox."
                .to_string(),
        ];
    };

    let cpu_ns = u128::from(usage_usec) * 1000;
    let throttled_ns = u128::from(host.cpu_stat_delta.throttled_usec) * 1000;
    let host_cpu_cycle_cost_ns = (cpu_ns / u128::from(iterations)) as u64;
    let residual = i128::from(wall_ns) - cpu_ns as i128 - throttled_ns as i128;

    let mut lines = vec![format!(
        "HOST-WITNESS metric={} iterations={iterations} wall_ns={wall_ns} \
         host_cpu_cycle_cost_ns={host_cpu_cycle_cost_ns} host_identity_residual_ns={residual} \
         (authoritative: usage_usec read OUTSIDE the sandbox)",
        cell.metric
    )];
    // The in-pod derivation is kept — as a CROSS-CHECK. Where it disagrees with the host's, the sandbox's
    // account of its own CPU is diverging from the kernel's, which is precisely what the witness is for.
    if let (Some(in_pod), Some(in_pod_delta)) = (cell.cpu_cycle_cost_ns, facts.cpu_stat_delta)
        && in_pod != host_cpu_cycle_cost_ns
    {
        lines.push(format!(
            "CROSS-CHECK fact=cpu_cycle_cost_ns host={host_cpu_cycle_cost_ns} in_pod={in_pod} DIVERGES \
             (host usage_usec={usage_usec} vs in-pod usage_usec={:?}) — the sandbox's account of its own \
             CPU disagrees with the kernel's. The HOST figure is the evidence; the in-pod one is the alibi.",
            in_pod_delta.usage_usec
        ));
    }
    lines
}

/// An L3.C cell, in EITHER of the two shapes `floor` writes.
///
/// A SWEEP cell (`RunArtifact`) carries a tail curve; a CADENCE cell (`node-cadence-idle`, DEBT-7's
/// `cycle_cost`) carries an iteration count and no curve at all. Both are L3.C numbers measured under the
/// cell's quota, so the slice's axiom applies to both unchanged — a gate that only understood the curve
/// shape would leave the one number DEBT-7's whole margin rests on as the one number nobody authenticated.
///
/// Deserialized structurally rather than through `drift::load`, which is `RunArtifact`-shaped and would
/// reject a cadence artifact outright.
#[derive(Debug, Deserialize)]
struct Cell {
    /// The metric id (`session-tcp-rt`, `log-apply-rt`, `node-cadence-idle`, …).
    metric: String,
    /// Whether the run itself says it measured what it was asked to.
    valid: bool,
    /// Why not, when `valid` is false (cadence artifacts carry this; a sweep leaves it absent).
    #[serde(default)]
    invalid_reason: Option<String>,
    /// The tail-vs-offered-rate curve — a SWEEP cell's measurement. Absent on a cadence cell.
    ///
    /// TYPED as [`CurvePoint`], never `Vec<serde_json::Value>`. An untyped curve makes the gate count
    /// GARBAGE as evidence: `curve: [null, "not a measurement", {"lol":1}]` would deserialize happily and
    /// read as three data points, so a crafted artifact could walk straight through "the cell measured
    /// something" and PUBLISH. Typed, a malformed curve is a PARSE REFUSAL — the only safe reading of a
    /// file we cannot understand.
    #[serde(default)]
    curve: Vec<CurvePoint>,
    /// Duty-loop iterations — a CADENCE cell's measurement. Absent on a sweep cell.
    #[serde(default)]
    iterations: u64,
    /// The wall window the cadence loop really ran (the witness's other term). Absent on a sweep cell.
    #[serde(default)]
    wall_ns: Option<u64>,
    /// The cell's OWN kernel-derived cycle cost — computed inside the sandbox, so a CROSS-CHECK only.
    #[serde(default)]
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

/// The HOST-side facts a privileged DaemonSet read from OUTSIDE the sandbox (`deploy/l3c/
/// hostfacts-collector.yaml`): the container's REAL cgroup as the host kernel sees it, plus the runtime
/// handler containerd reports for the sandbox.
///
/// The collector polls (a completed pod's cgroup is torn down, so a post-hoc read would race the
/// teardown) and emits the throttling counters ALREADY DIFFERENCED across the window — the same
/// POST-minus-PRE discipline the in-pod capture uses, and for the same reason: a container that throttled
/// during start-up must not look like the quota bit it during the MEASUREMENT.
/// # Every load-bearing field is NON-DEFAULTING, and that is the whole point
///
/// These three fields ARE the gate's evidence, so a `#[serde(default)]` on any of them is a hole in the
/// gate — not a convenience. If `cpu_stat_delta` could quietly default to `None` (it did), then a
/// collector emitting a DIFFERENT SHAPE would deserialize cleanly, the throttling evidence would silently
/// become "absent", and — because the naive-cell trap only consults it on the spin path — every backoff
/// cell would PUBLISH with no throttling evidence whatsoever. The most important refusal in the slice
/// would be structurally unable to fire on real data, while every test stayed green (the tests build the
/// facts BY HAND; the shipping caller was never once executed).
///
/// Non-defaulting, a shape mismatch is a serde error that NAMES THE MISSING KEY, and the gate REFUSES.
#[derive(Debug, Deserialize)]
struct HostFacts {
    /// The runtime handler containerd reports for the pod sandbox (`runc` / `runsc`) — the AUTHORITATIVE
    /// sandbox identity.
    runtime_handler: String,
    /// The container's real `cpu.max` as the HOST kernel sees it.
    cpu_max: String,
    /// The throttling accrued across the measurement window, as the HOST kernel saw it. ALREADY
    /// DIFFERENCED (post minus pre) by the collector — the same discipline the in-pod capture uses, and
    /// for the same reason: a container that throttled during start-up must not look like the quota bit it
    /// during the MEASUREMENT.
    cpu_stat_delta: CpuStatDelta,
    /// Which cell these facts describe. OPTIONAL in the schema, but `--expect-cell` REQUIRES it to be
    /// present and to match: nothing else binds the host facts to the artifact, and on a re-run (there
    /// WILL be re-runs) the gate would otherwise authenticate run 2's numbers against run 1's environment
    /// and never notice.
    #[serde(default)]
    cell: Option<String>,
}

/// Load the host-side facts JSON. A shape mismatch is a REFUSAL that names the missing key — never a
/// silent degradation to "that fact is absent".
fn load_host_facts(path: &Path) -> Result<HostFacts, String> {
    let text = std::fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))?;
    serde_json::from_str(&text).map_err(|e| format!("{}: {e}", path.display()))
}

/// Parsed `l3c-verify` command line.
struct Cli {
    /// The cell artifact to verify.
    cell: PathBuf,
    /// The label the operator attached to it.
    label: Label,
    /// The host-side facts (M6) — REQUIRED, and authoritative.
    host_facts: PathBuf,
    /// The SUBJECT's own in-pod capture (`conclave-node --env-out`), for a two-container cell where the
    /// artifact's emitter is the DRIVER and cannot see the subject's cgroup. Absent ⇒ the artifact's own
    /// `env_facts` are the subject's (a single-container cell, where the emitter IS the subject).
    subject_facts: Option<PathBuf>,
    /// The cell name the host facts must describe (`--expect-cell`). Binds the two files to the SAME run.
    /// REQUIRED — see [`Cli::parse`].
    expect_cell: String,
}

impl Cli {
    /// Parse the command line. Every label flag is REQUIRED and every value is validated: an unlabelled
    /// cell cannot be verified (there is nothing to contradict), DEFAULTING a missing label — "assume
    /// runc" — would silently re-open the exact hole this gate closes, and making `--host-facts` optional
    /// would make the gate FAIL-OPEN by default. A gate you can forget to arm is not a gate.
    fn parse(args: &[String]) -> Result<Cli, String> {
        let mut cell = None;
        let mut sandbox = None;
        let mut cpu_limit = None;
        let mut idle = None;
        let mut expect_throttle = None;
        let mut host_facts = None;
        let mut subject_facts = None;
        let mut expect_cell = None;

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
                "--subject-facts" => subject_facts = Some(PathBuf::from(value)),
                "--expect-cell" => expect_cell = Some(value),
                other => return Err(format!("unexpected argument: {other}")),
            }
            index += 2;
        }

        let sandbox = sandbox.ok_or("--label-sandbox <runc|gvisor> is required")?;
        if sandbox != SANDBOX_RUNC && sandbox != SANDBOX_GVISOR {
            return Err(format!(
                "--label-sandbox must be `{SANDBOX_RUNC}` or `{SANDBOX_GVISOR}`; got {sandbox:?}"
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
        // forget to arm is not a gate. Every cell states what it is FOR, before it is run.
        //
        // Only `yes`/`no`: an unparseable value must never be read as "no expectation", which would
        // silently disarm the naive-cell trap.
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
            // REQUIRED: unbound host facts fail OPEN in the dimension that matters. On a re-run — and a cell
            // is re-run precisely when it was refused — the gate would authenticate THIS run's numbers
            // against LAST run's environment and never notice. The fact is present, authentic, and about
            // something else entirely: a STALE fact defeats "an absent fact is a mismatch".
            expect_cell: expect_cell.ok_or_else(|| {
                "--expect-cell <name> is required (it BINDS the host facts to this artifact's run)".to_string()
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
                .ok_or("--host-facts <hostfacts.json> is required for EVERY cell (an absent fact is a mismatch)")?,
        })
    }
}
