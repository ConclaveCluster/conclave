//! L3.C-1 — `l3c-verify`, the FAIL-CLOSED AUTHENTICITY GATE. **This is the co-equal oracle of the
//! slice** (SPEC §6: the Step-2 author writes the behavioural test AND the slice's drift/authenticity
//! oracle; the implementer may weaken neither).
//!
//! # What it must refuse, and why refusing is the whole product
//!
//! L3.C-1 lands nothing on a measured path, so it has no tail-percentile budget of its own (asserting a
//! fabricated one would violate D3). Its oracle is the other half of the measure-first spine:
//!
//! > **An L3.C number that cannot prove it ran under a quota, and actually throttled, is not evidence —
//! > it is a label.**
//!
//! `l3c-verify` is the gate that enforces that before any number reaches ENVELOPE §1d. It compares what
//! a cell CLAIMS (its label: sandbox × cpu-limit × idle) against what the kernel SAID (the `env_facts`
//! `floor` stamped into the artifact — see `l3c_provenance_capture.rs`), and REFUSES on contradiction:
//!
//!  * **the naive-cell trap** — a spin-under-quota cell that recorded ZERO throttling. The quota never
//!    bit, so the cell proves nothing about D13 — yet its curve looks perfectly plausible and every
//!    other gate passes it. This is the single most important refusal in the slice.
//!  * **no quota attached** — the label claims 0.5 CPU, `cpu.max` says `max` (the M5 trap: a kubelet
//!    with `cpuManagerPolicy: static` REMOVES the CFS quota from an integer-limit Guaranteed pod).
//!  * **the wrong quota** — the label claims 0.5, the kernel measured 2.0 (a mis-scheduled matrix cell).
//!  * **the wrong sandbox** — a "gVisor" cell measured on runc, or vice versa.
//!  * **an ABSENT fact is a MISMATCH, never a pass** — a cell with no provenance at all is refused, not
//!    waved through.
//!  * **an unmeasured cell** — `valid:false` / an empty curve (exactly M2's failure mode) is not
//!    publishable evidence, however authentic its environment.
//!
//! # Why a rubber-stamp CANNOT pass this file
//!
//! An `l3c-verify` that always returns PASS fails all six refusal tests. An `l3c-verify` that always
//! REFUSES (the lazy way to make the refusals green) fails the three PUBLISH tests — and note the second
//! of those is a cell with ZERO throttling that must still PUBLISH, because it is labelled `backoff`:
//! a parked node that never throttles is the CORRECT, expected result, not a defect. That pair (same
//! zero-throttle counters, opposite verdicts under `spin` vs `backoff`) is the test that forces the gate
//! to actually reason about the label rather than pattern-match on a number.
//!
//! The strongest input in the file is not a fixture at all: `l3c-verify` run against the REAL COMMITTED
//! `session-tcp-rt` baseline — an authentic, hard-won D10 measurement that carries NO environment facts —
//! must REFUSE it. Absence is a mismatch even when the number is real.
//!
//! # The CLI contract
//!
//! ```text
//! l3c-verify --cell <artifact.json> --label-sandbox <runc|gvisor> --label-cpu-limit <max|N.N> \
//!            --label-idle <spin|backoff|none> --label-expect-throttle <yes|no|open> \
//!            --expect-cell <name> --host-facts <json>
//! ```
//! **EVERY flag is REQUIRED.** Exit ZERO ⇒ PUBLISH. Non-zero ⇒ REFUSE, printing a line that NAMES the
//! contradicted fact (a refusal nobody can read is a refusal nobody will honour). Nothing is defaulted and
//! nothing is derived: an unlabelled cell cannot be verified, and **a gate you can forget to arm is not a
//! gate** — see [`l3c_verify_refuses_an_invocation_missing_expect_throttle_or_expect_cell`]. Every test in
//! this file therefore passes the COMPLETE invocation, so the flags can be required without turning the
//! suite green by accident.
//!
//! ## `--label-expect-throttle <yes|no|open>` — GATE ON PHYSICS, NEVER ON THE HYPOTHESIS
//!
//! The cell PRE-REGISTERS its expected outcome, and the gate refuses a CONTRADICTION — **but only where
//! the outcome is PHYSICS.** (CLAUDE.md rule 6. It exists because two successive guards in this slice
//! destroyed the experiments they were protecting.)
//!  * `yes` — throttling is expected physics: a busy-spin loop wants a whole core, so a TIGHT quota MUST
//!    throttle it. Zero throttling ⇒ REFUSE (**the naive-cell trap**: the quota never bit).
//!  * `no` — no throttling is expected physics: a 2.0 quota CANNOT throttle one spinning thread. This is
//!    the UNTHROTTLED CONTROL, the only cell separating VENUE cost from QUOTA cost. Throttling observed ⇒
//!    REFUSE (**a contaminated control is not a control**).
//!  * `open` — **this is the question under test.** D13 *predicts* a parked (backoff) loop does not exhaust
//!    its quota, so a backoff cell that DOES throttle is **D13 REFUTED** — the most valuable result the
//!    matrix can produce. DISCLOSE it loudly; **never gate on it**, or the gate deletes the refutation as
//!    a fault. Permitted ONLY where the answer is genuinely open; **REFUSED for a spin cell**, where the
//!    expectation is physics and `open` would be a back door re-opening the naive-cell trap.
//!
//! ## `--expect-cell <name>`
//!
//! BINDS the host facts to the artifact. Without it, a re-run authenticates this run's numbers against the
//! last run's environment and cannot tell — a STALE fact defeats "an absent fact is a mismatch", because
//! the fact is present, authentic, and about something else entirely.
//!
//! # `--host-facts` — the AUTHORITATIVE fact source (design item 8, the M6 fix)
//!
//! gVisor virtualizes `/proc` and `/sys`, so for a gVisor cell the in-pod capture is THE SANDBOX
//! REPORTING ITS OWN ALIBI — including `Δnr_throttled`, the naive-cell trap's sole evidence. So a
//! privileged DaemonSet reads the container's REAL cgroup from the host and emits:
//!
//! ```json
//! { "runtime_handler": "runsc",              // as containerd reports it — the AUTHORITATIVE sandbox identity
//!   "cpu_max": "50000 100000",
//!   "cpu_stat_delta": { "nr_periods": 298, "nr_throttled": 290, "throttled_usec": 13900000 },
//!   "source": "l3c-host-facts DaemonSet on ip-10-0-1-23", "pod": "l3c-gvisor-cpu0.5-session-spin" }
//! ```
//!
//! RULES:
//!  * **`--host-facts` is REQUIRED for EVERY cell, not just gVisor. Absent ⇒ REFUSE.** Sandbox identity
//!    can ONLY come from the host's containerd `runtime_handler`: we cannot reliably tell runc from gVisor
//!    from INSIDE the sandbox, so an in-pod-only cell of EITHER label is unauthenticatable for sandbox
//!    identity — a *runc*-labelled cell that actually ran on gVisor would sail straight through, and
//!    hypothesis (b) rests entirely on knowing which sandbox ran each cell. This is the gate's own axiom
//!    ("an ABSENT fact is a MISMATCH, never a pass") applied without exception. It is NOT an opt-in flag:
//!    a gate you can forget to arm is not a gate.
//!  * The IN-POD facts stay MANDATORY too. They are the DISCLOSED CROSS-CHECK, and a cross-check that may
//!    be absent is not a cross-check — it is also what keeps `floor`'s capture from being phantom-wired
//!    (delete it and every cell is refused).
//!  * Where both are present the HOST facts are AUTHORITATIVE, and a divergence is PUBLISHED, not dropped
//!    (it is itself a finding about gVisor's `/proc` virtualization).
//!  * The sandbox refusal keys on the HOST's runtime handler and NEVER on `/proc/version` — we could not
//!    confirm gVisor even emits a `gVisor`/`systrap` token there, and betting hypothesis (b) on a gate
//!    that cannot tell the two sandboxes apart is exactly the S0.3 `/tmp`-tmpfs failure. `/proc/version`
//!    (and the systrap platform) stay DISCLOSED facts, never the gate's evidence.
//!
//! COMPILE-RED at HEAD by construction: `env!("CARGO_BIN_EXE_l3c-verify")` does not resolve until the
//! `[[bin]]` target exists. That is the correct red state, not a TODO.

use std::path::{Path, PathBuf};
use std::process::Command;

use conclave_bench::hostfacts::CgroupCounters;

#[path = "common/mod.rs"]
mod common;
#[path = "common/hostfacts.rs"]
mod hostfacts;

use hostfacts::{Host, HostFixture, gvisor, process_tag, unique_tag};

/// The scaffolding sweep every `floor` cell in this file pins (`--n SCAFFOLD_N --rates SCAFFOLD_RATE`).
///
/// The sweep is SCAFFOLDING: this file's subject is that the facts `floor` WRITES are the facts
/// `l3c-verify` READS, and the gate REFUSES a `valid:false` cell — so the cell must SUSTAIN, but nothing
/// reads its curve. At small `n` the sustain slack `(0.0204*n + 1)/R` is dominated by `1/R` (one
/// inter-sample gap): 5 samples at 25 ops/s carries 44 ms of slack in a 200 ms window (measured 0 failures
/// in 12 runs of ring under 12 CPU spinners). The general derivation is in
/// `floor_ring_probe.rs::PIPELINE_RATES`; the same anchor is used across every scaffolding fixture
/// (`l3c_producer_consumer_seam.rs`, `l3c_provenance_capture.rs`). Named consts so a grep for the scaffold
/// anchor finds THIS site too (it was previously inline — FLAKE-006).
const SCAFFOLD_N: &str = "5";
/// The offered rate the scaffolding cell pins. See [`SCAFFOLD_N`].
const SCAFFOLD_RATE: &str = "25";

/// A committed cell fixture.
fn fixture(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures").join(name)
}

/// The HOST FACTS each test asks for, BY NAME — the same names the committed JSON fixtures carried before
/// the R2 schema move (design D1/D2/D3), so every test body below is unchanged and still asks for exactly
/// the environment it always asked for.
///
/// What CHANGED is what a "host fact" IS: a SAMPLE SERIES of the pod's real cgroup, bracketing a window the
/// SUBJECT stamped (D3), built through the REAL SHARED TYPE (`common/hostfacts.rs`) rather than as
/// hand-written JSON. **The numbers each name carries are the SAME numbers its JSON fixture carried** — they
/// are now the WINDOWED DELTA rather than a pre-differenced field the collector was trusted to compute, and
/// every one of them now sits on top of the pod's real BOOT counters (95 throttled periods before the window
/// opened). So each of these tests additionally proves what the R1 P0 got wrong: container start-up decides
/// nothing.
fn host_spec(name: &str) -> Host {
    let counters = |usage_usec, nr_periods, nr_throttled, throttled_usec| CgroupCounters {
        usage_usec,
        nr_periods,
        nr_throttled,
        throttled_usec,
    };
    match name {
        // A real 0.5-CPU quota that really BIT during the window (297 of 301 periods).
        "runc-authentic" => Host::new(
            "runc-cpu0.5-session-spin",
            hostfacts::RUNC,
            "50000 100000",
            counters(9_900_000, 301, 297, 14_500_000),
        ),
        // A real 0.5-CPU quota that never bit — correct for a parked node, the naive-cell trap under `spin`.
        "runc-unthrottled" => Host::new(
            "runc-cpu0.5-session-backoff",
            hostfacts::RUNC,
            "50000 100000",
            counters(19_800_000, 300, 0, 0),
        ),
        // The D13 REFUTATION: a parked loop that exhausted its quota anyway.
        "runc-backoff-throttled" => Host::new(
            "runc-cpu0.5-session-backoff",
            hostfacts::RUNC,
            "50000 100000",
            counters(14_200_000, 300, 214, 8_900_000),
        ),
        // NO QUOTA ATTACHED (the M5 cpuManagerPolicy trap). No quota ⇒ no CFS accounting periods, which is
        // PHYSICS, so the D4 periods tooth correctly does not fire here.
        "runc-no-quota" => Host::new(
            "runc-cpu0.5-session-spin",
            hostfacts::RUNC,
            "max",
            counters(19_800_000, 0, 0, 0),
        ),
        // The 2.0-CPU reference cell's environment (a mis-scheduled 0.5 cell would wear this).
        "runc-quota-two-cpu" => Host::new(
            "runc-cpu2.0-session-spin",
            hostfacts::RUNC,
            "200000 100000",
            counters(9_900_000, 299, 12, 41_000),
        ),
        // The same three, under gVisor: the identity comes from the HOST kernel's exe links.
        "gvisor-authentic" => gvisor(Host::new(
            "gvisor-cpu0.5-session-spin",
            hostfacts::RUNC,
            "50000 100000",
            counters(9_900_000, 298, 290, 13_900_000),
        )),
        "gvisor-no-quota" => gvisor(Host::new(
            "gvisor-cpu0.5-session-spin",
            hostfacts::RUNC,
            "max",
            counters(19_800_000, 0, 0, 0),
        )),
        "gvisor-unthrottled" => gvisor(Host::new(
            "gvisor-cpu0.5-session-spin",
            hostfacts::RUNC,
            "50000 100000",
            counters(19_800_000, 300, 0, 0),
        )),
        other => panic!("no host facts named {other:?}"),
    }
}

/// Run `l3c-verify` with a full label and NO `--host-facts`. Since host facts are REQUIRED for every
/// cell, this form must always REFUSE — it is only used by the tests that pin exactly that.
fn verify_without_host_facts(cell: &Path, sandbox: &str, cpu_limit: &str, idle: &str) -> (bool, String) {
    verify_with_host(cell, sandbox, cpu_limit, idle, None, "yes")
}

/// Run `l3c-verify` with a full label and the authoritative host facts — the normal, complete invocation.
fn verify(
    cell: &Path,
    sandbox: &str,
    cpu_limit: &str,
    idle: &str,
    host: &str,
    expect_throttle: &str,
) -> (bool, String) {
    verify_with_host(cell, sandbox, cpu_limit, idle, Some(host), expect_throttle)
}

/// The complete production invocation. EVERY flag the gate takes is passed EVERY time — there is no
/// "default" arming of a fail-closed gate: a gate you can forget to arm is not a gate. `--expect-cell` and
/// `--expect-pod-uid` are taken from the pod the facts describe, so the binding is real rather than a
/// literal echoed back.
fn verify_with_host(
    cell: &Path,
    sandbox: &str,
    cpu_limit: &str,
    idle: &str,
    host: Option<&str>,
    expect_throttle: &str,
) -> (bool, String) {
    let facts = host.map(|name| {
        let spec = host_spec(name);
        let fixture = HostFixture::new(&unique_tag());
        fixture.write(&spec);
        (fixture, spec)
    });
    let (expect_cell, expect_pod_uid) = facts.as_ref().map_or(
        ("runc-cpu0.5-session-spin", "11111111-2222-3333-4444-555555555555"),
        |(_, spec)| (spec.cell, spec.pod_uid),
    );

    let mut command = Command::new(env!("CARGO_BIN_EXE_l3c-verify"));
    command.args([
        "--cell",
        &cell.to_string_lossy(),
        "--label-sandbox",
        sandbox,
        "--label-cpu-limit",
        cpu_limit,
        "--label-idle",
        idle,
        "--label-expect-throttle",
        expect_throttle,
        "--expect-cell",
        expect_cell,
        "--expect-pod-uid",
        expect_pod_uid,
    ]);
    if let Some((fixture, spec)) = &facts {
        command.args([
            "--host-facts",
            &fixture.facts(spec.cell).to_string_lossy(),
            "--window-marks",
            &fixture.marks().to_string_lossy(),
        ]);
    } else {
        // The marks still exist and are still passed: the ONLY thing missing from this invocation is
        // `--host-facts`, so the refusal it produces cannot be blamed on anything else.
        let fixture = HostFixture::new(&unique_tag());
        fixture.write(&host_spec("runc-authentic"));
        command.args(["--window-marks", &fixture.marks().to_string_lossy()]);
        let output = command.output().expect("l3c-verify binary must be invocable");
        return (
            output.status.success(),
            format!(
                "{}{}",
                String::from_utf8_lossy(&output.stdout),
                String::from_utf8_lossy(&output.stderr)
            ),
        );
    }
    let output = command.output().expect("l3c-verify binary must be invocable");
    (
        output.status.success(),
        format!(
            "{}{}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        ),
    )
}

/// Assert the printed refusal NAMES the contradicted fact (case-insensitively). A gate that refuses
/// everything with one opaque message would pass a bare exit-code check while telling the operator
/// nothing; and a refusal that fired for the WRONG reason would look identical.
fn assert_names(printed: &str, keyword: &str, context: &str) {
    assert!(
        printed.to_lowercase().contains(&keyword.to_lowercase()),
        "the refusal must NAME the contradicted fact ({keyword:?}) so the operator knows what to fix — \
         {context}; printed: {printed}"
    );
}

/// PROVES (PUBLISH, arm 1): an AUTHENTIC spin-under-quota cell — a quota really attached, and the quota
/// really BIT during the sweep (297 throttled periods out of 301) — is published.
///
/// ANTI-FAKE: this is the arm that kills a "refuse everything" gate. It is also the D13 cell L3.C exists
/// to run: spin under a 0.5-CPU quota, throttled, tails in the CFS-period class.
#[test]
fn l3c_verify_publishes_an_authentic_spin_under_quota_cell_that_really_throttled() {
    let (published, printed) = verify(
        &fixture("l3c_cell_spin_throttled.json"),
        "runc",
        "0.5",
        "spin",
        "runc-authentic",
        "yes",
    );
    assert!(
        published,
        "an authentic cell — quota attached (cpu.max 50000 100000 = 0.5), the quota measurably BIT \
         (nr_throttled 297/301 during the sweep), runc kernel, matching label — must PUBLISH (exit 0). \
         A gate that refuses this refuses everything and is not a gate; printed: {printed}"
    );
}

/// PROVES (PUBLISH, arm 2 — the discriminator): a BACKOFF cell that recorded ZERO throttling PUBLISHES.
///
/// This is the same zero-throttle counter set that gets the SPIN cell refused below — and it must be
/// accepted here, because a parked duty loop that never exhausts its quota is the CORRECT result and is
/// precisely what D13 predicts. Refusing it would delete the "Backoff stays ≤ ~1 ms" half of the
/// pre-registered hypothesis.
///
/// ANTI-FAKE: this pins that the gate reasons about the LABEL, not about a number. An implementer who
/// takes the shortcut "refuse any cell with nr_throttled == 0" gets every refusal test green and fails
/// exactly here.
#[test]
fn l3c_verify_publishes_a_backoff_cell_that_never_throttled() {
    let (published, printed) = verify(
        &fixture("l3c_cell_unthrottled.json"),
        "runc",
        "0.5",
        "backoff",
        "runc-unthrottled",
        "open",
    );
    assert!(
        published,
        "a BACKOFF cell under a real 0.5-CPU quota that never throttled must PUBLISH — a parked node not \
         exhausting its quota is the expected D13 result, not a defect. The naive-cell trap applies to \
         SPIN cells only; printed: {printed}"
    );
}

/// PROVES (PUBLISH, arm 3 — and it pins that the gate NEVER keys on `/proc/version`): a gVisor cell whose
/// HOST facts confirm it (`runtime_handler: runsc`, a real quota, real throttling) is PUBLISHED — even
/// though its in-pod `/proc/version` carries NO gVisor token at all and its in-pod counters say it never
/// throttled.
///
/// This is design item 8's whole point. We could not confirm that gVisor even emits a `gVisor`/`systrap`
/// token in `/proc/version`, so the gate's evidence is the HOST's runtime handler as containerd reports
/// it — never an in-pod marker the sandbox controls. The fixture is deliberately the WORST CASE for an
/// in-pod-keyed gate: a stock-looking `Linux version 4.4.0` string and zero throttling. An implementation
/// that still keys the sandbox check on `/proc/version` REFUSES this cell and fails here.
///
/// ANTI-FAKE: it is also the arm that stops "refuse every gVisor cell" from being a passing strategy once
/// host facts are mandatory for gVisor.
#[test]
fn l3c_verify_publishes_a_gvisor_cell_its_host_facts_confirm_even_with_no_proc_version_marker() {
    let (published, printed) = verify_with_host(
        &fixture("l3c_cell_gvisor_unmarked_unthrottled.json"),
        "gvisor",
        "0.5",
        "spin",
        Some("gvisor-authentic"),
        "yes",
    );
    assert!(
        published,
        "a gVisor cell whose HOST facts confirm it (runtime_handler=runsc, cpu.max 50000 100000, \
         nr_throttled 290/298) must PUBLISH — even though its in-pod /proc/version has no gVisor marker \
         and its in-pod counters claim zero throttling. The host facts are AUTHORITATIVE; /proc/version is \
         a DISCLOSED fact, never the gate's evidence (design item 8). A gate still keying on the in-pod \
         marker refuses this and fails; printed: {printed}"
    );
}

/// PROVES (item 8, the DISCLOSED CROSS-CHECK): where the host facts and the in-pod facts DIVERGE, the
/// divergence is PUBLISHED, not silently dropped — it is itself a finding about gVisor's `/proc`
/// virtualization.
///
/// Same cell as above: in-pod counters say `nr_throttled 0`, the host says `290`. The host wins (so the
/// cell publishes), but the contradiction must be surfaced on the gate's output.
///
/// ANTI-FAKE: an implementation that simply IGNORES the in-pod facts whenever host facts are present
/// publishes the cell (passing the test above) but prints no divergence, and fails here. The two tests
/// together force the gate to actually COMPARE the two sources rather than pick one.
#[test]
fn l3c_verify_discloses_a_host_versus_in_pod_fact_divergence_rather_than_dropping_it() {
    let (published, printed) = verify_with_host(
        &fixture("l3c_cell_gvisor_unmarked_unthrottled.json"),
        "gvisor",
        "0.5",
        "spin",
        Some("gvisor-authentic"),
        "yes",
    );
    assert!(published, "the host facts authenticate this cell; printed: {printed}");
    let lower = printed.to_lowercase();
    assert!(
        lower.contains("diverge") || lower.contains("divergence") || lower.contains("cross-check"),
        "a host-vs-in-pod divergence (in-pod nr_throttled 0, host nr_throttled 290) must be DISCLOSED on \
         the gate's output — it is evidence about gVisor's /proc virtualization and must not be silently \
         dropped; printed: {printed}"
    );
}

/// PROVES (**THE NAIVE-CELL TRAP — the most important refusal in this slice**): a SPIN-under-quota cell
/// that recorded ZERO throttling is REFUSED.
///
/// The quota never bit. The cell therefore proves NOTHING about D13 — and yet its curve is perfectly
/// plausible (a clean ~60 µs p99.9), it passes every other gate, and it would be published as evidence
/// that "spin under quota is fine", falsely refuting D13 by way of an instrument that never applied the
/// pressure it claimed to.
///
/// ANTI-FAKE: the fixture is IDENTICAL to the backoff cell that must PUBLISH above, byte for byte, except
/// for the label the operator attached to it. So this refusal cannot be satisfied by any property of the
/// artifact alone — the gate must hold the label and the measurement against each other. That is exactly
/// the discipline the S0.3 `/tmp`-on-tmpfs BLOCKER taught, applied to the quota.
#[test]
fn l3c_verify_refuses_the_naive_cell_trap_a_spin_cell_under_quota_that_never_throttled() {
    let (published, printed) = verify(
        &fixture("l3c_cell_unthrottled.json"),
        "runc",
        "0.5",
        "spin",
        "runc-unthrottled",
        "yes",
    );
    assert!(
        !published,
        "THE NAIVE-CELL TRAP: a spin-under-quota cell with ZERO throttling during the sweep proves \
         nothing — the quota never bit — and must be REFUSED (non-zero exit). Its curve looks perfectly \
         plausible, which is exactly why a gate that publishes it is worse than no gate at all; printed: {printed}"
    );
    assert_names(
        &printed,
        "throttl",
        "a spin-under-quota cell that never throttled must be refused BY NAME",
    );
}

/// PROVES (M5, the vanished quota): a cell whose label claims a CPU limit but whose `cpu.max` says `max`
/// — NO quota attached — is REFUSED.
///
/// This is the trap a kubelet with `cpuManagerPolicy: static` sets: an integer-limit Guaranteed pod gets
/// EXCLUSIVE CORES and the CFS quota is REMOVED. The 1.0 cell silently becomes a pinned, unquota'd box;
/// spin never throttles; D13 is "refuted" by a cell that was never under quota at all. EKS defaults to
/// `none` — but the point of a fail-closed gate is that we VERIFY by readback and never assume.
///
/// ANTI-FAKE: a gate that only checks throttling would pass this cell whenever it happened to throttle
/// for unrelated reasons; a gate that trusts the label passes it always. Only a `cpu.max` readback refuses.
#[test]
fn l3c_verify_refuses_a_quota_labelled_cell_with_no_quota_attached() {
    // A SPIN cell under a tight quota MUST throttle (physics) ⇒ `yes`. A BACKOFF cell's throttling is the
    // HYPOTHESIS ⇒ `open` — never a gated yes/no, or the gate deletes the D13 refutation.
    for (idle, expect) in [("spin", "yes"), ("backoff", "open")] {
        let (published, printed) = verify(
            &fixture("l3c_cell_no_quota.json"),
            "runc",
            "0.5",
            idle,
            "runc-no-quota",
            expect,
        );
        assert!(
            !published,
            "a cell LABELLED cpu=0.5 whose measured cpu.max is `max` has NO QUOTA ATTACHED (the M5 \
             cpuManagerPolicy trap) and must be REFUSED for idle={idle}; printed: {printed}"
        );
        assert_names(&printed, "quota", "no quota attached must be refused BY NAME");
    }
}

/// PROVES (the mis-scheduled cell): a cell whose measured quota CONTRADICTS its labelled quota — label
/// 0.5, kernel says `200000 100000` (= 2.0) — is REFUSED.
///
/// The L3.C matrix runs three cpu-limit cells; publishing the 2.0 reference run under the 0.5 label
/// would put a generously-provisioned curve in the row that is supposed to show the quota's cost. The
/// measurement and the label contradict each other, so the number is not evidence.
///
/// NOTE (test-writer's addition, flagged for the loop): the design doc lists "no quota attached" but not
/// "the WRONG quota". It follows directly from the design's own words — "REFUSES a cell whose measured
/// environment contradicts its label" — and a mis-scheduled cell is a realistic, silent failure of a
/// nine-cell matrix. If the loop rejects the rule, this test is the thing to delete, not the checks above.
#[test]
fn l3c_verify_refuses_a_measured_quota_that_contradicts_the_label() {
    let (published, printed) = verify(
        &fixture("l3c_cell_quota_value_mismatch.json"),
        "runc",
        "0.5",
        "spin",
        "runc-quota-two-cpu",
        "yes",
    );
    assert!(
        !published,
        "a cell labelled cpu=0.5 but measured under `200000 100000` (= 2.0 CPU) must be REFUSED — the \
         curve is real, but it is the reference cell's curve wearing the constrained cell's label; \
         printed: {printed}"
    );
    assert_names(&printed, "quota", "a contradicted quota VALUE must be refused BY NAME");
}

/// PROVES (item 8, the sandbox check keyed on the HOST runtime handler, BOTH directions): a "gVisor" cell
/// whose host facts say the runtime handler was `runc` is REFUSED, and a "runc" cell whose host facts say
/// `runsc` is REFUSED.
///
/// Hypothesis (b) — that gVisor's userspace netstack inflates the syscall-bound tails — is decided by
/// comparing gVisor cells against runc cells. If the two are swapped or mislabelled, the comparison says
/// the opposite of the truth with total confidence. The evidence is the runtime handler as containerd
/// reports it OUTSIDE the sandbox, never a marker the sandbox itself emits.
///
/// ANTI-FAKE: both directions are asserted, so a gate hard-coding one answer fails one of them. Note the
/// first fixture's in-pod `/proc/version` DOES carry a gVisor marker and it is still refused — the in-pod
/// marker is exactly the fabricable fact the gate must not trust.
#[test]
fn l3c_verify_refuses_a_sandbox_label_that_contradicts_the_host_runtime_handler() {
    let (published, printed) = verify_with_host(
        &fixture("l3c_cell_gvisor.json"),
        "gvisor",
        "0.5",
        "spin",
        Some("runc-authentic"),
        "yes",
    );
    assert!(
        !published,
        "a cell LABELLED gvisor whose HOST facts report runtime_handler=runc must be REFUSED — whatever \
         its in-pod /proc/version claims; printed: {printed}"
    );
    assert_names(
        &printed,
        "sandbox",
        "a gvisor label on a runc handler must be refused BY NAME",
    );

    let (published, printed) = verify_with_host(
        &fixture("l3c_cell_spin_throttled.json"),
        "runc",
        "0.5",
        "spin",
        Some("gvisor-authentic"),
        "yes",
    );
    assert!(
        !published,
        "the reverse must refuse too: a cell LABELLED runc whose HOST facts report runtime_handler=runsc \
         must be REFUSED; printed: {printed}"
    );
    assert_names(
        &printed,
        "sandbox",
        "a runc label on a runsc handler must be refused BY NAME",
    );
}

/// PROVES (item 8, as RULED: host facts are MANDATORY for EVERY cell): a cell with NO `--host-facts` is
/// REFUSED — under EITHER label — even though its in-pod facts look flawless.
///
/// For a gVisor cell the in-pod capture is THE SANDBOX REPORTING ITS OWN ALIBI: gVisor virtualizes `/proc`
/// and `/sys`, so `cpu.max`, `cpu.stat` and `/proc/version` are all values the thing under test controls.
/// The missing fact is not merely absent — it is UNTRUSTWORTHY, which is strictly worse.
///
/// And the RUNC arm is not a formality: sandbox identity can only come from the host's containerd
/// `runtime_handler`, so a cell that merely CLAIMS runc, with no host facts, could have run on gVisor and
/// nothing in its own artifact could contradict that. Hypothesis (b) is decided by which sandbox ran which
/// cell, so a cell that cannot prove its sandbox cannot be published — whichever sandbox it claims.
///
/// ANTI-FAKE: both fixtures are the ones whose in-pod facts are PERFECT (quota attached, throttling
/// recorded). A gate that accepts in-pod facts alone publishes them and fails here. Making the flag
/// opt-in (`--require-host-facts`) would be FAIL-OPEN by default — a gate you can forget to arm is not a
/// gate — which is why the rule admits no exception.
#[test]
fn l3c_verify_refuses_any_cell_with_no_host_facts() {
    let (published, printed) = verify_without_host_facts(&fixture("l3c_cell_gvisor.json"), "gvisor", "0.5", "spin");
    assert!(
        !published,
        "a gVisor cell with NO --host-facts must be REFUSED: gVisor virtualizes /proc and /sys, so its \
         in-pod facts are the sandbox's own alibi — including Δnr_throttled, the naive-cell trap's SOLE \
         evidence; printed: {printed}"
    );
    assert_names(
        &printed,
        "host",
        "a gVisor cell missing host facts must be refused BY NAME",
    );

    let (published, printed) =
        verify_without_host_facts(&fixture("l3c_cell_spin_throttled.json"), "runc", "0.5", "spin");
    assert!(
        !published,
        "a RUNC cell with NO --host-facts must ALSO be REFUSED: sandbox identity comes only from the host's \
         containerd runtime_handler, so a cell that merely CLAIMS runc could have run on gVisor and its own \
         artifact could never contradict that. An absent fact is a mismatch — without exception; printed: {printed}"
    );
    assert_names(
        &printed,
        "host",
        "a runc cell missing host facts must be refused BY NAME",
    );
}

/// PROVES (**THE SANDBOX-FABRICATED ALIBI — the reason item 8 exists**): a gVisor cell whose IN-POD facts
/// look perfect but whose HOST facts contradict them is REFUSED. The host is AUTHORITATIVE.
///
/// Two independent contradictions, each fatal on its own:
///  * the host says NO QUOTA WAS ATTACHED (`cpu.max: max`) while the sandbox reported `50000 100000`;
///  * the host says the quota NEVER BIT (`nr_throttled: 0`) while the sandbox reported 290 throttled
///    periods — the naive-cell trap, defeated by a sandbox that simply reports throttling that never
///    happened.
///
/// ANTI-FAKE: `l3c_cell_gvisor.json`'s in-pod facts are flawless, so an implementation that prefers,
/// merges, or merely falls back to the in-pod values publishes both of these. Only one that treats the
/// host facts as AUTHORITATIVE — and refuses on contradiction — passes. This test decides whether the
/// authenticity gate means anything at all for the gVisor half of the matrix.
#[test]
fn l3c_verify_refuses_a_gvisor_cell_whose_host_facts_contradict_its_in_pod_alibi() {
    let (published, printed) = verify_with_host(
        &fixture("l3c_cell_gvisor.json"),
        "gvisor",
        "0.5",
        "spin",
        Some("gvisor-no-quota"),
        "yes",
    );
    assert!(
        !published,
        "the HOST says no quota was ever attached (cpu.max: max) while the sandbox claimed `50000 100000`. \
         The host is AUTHORITATIVE — REFUSE. An implementation that trusts, merges, or falls back to the \
         in-pod value publishes a cell that ran unquota'd under a 0.5-CPU label; printed: {printed}"
    );
    assert_names(&printed, "quota", "a host-contradicted quota must be refused BY NAME");

    let (published, printed) = verify_with_host(
        &fixture("l3c_cell_gvisor.json"),
        "gvisor",
        "0.5",
        "spin",
        Some("gvisor-unthrottled"),
        "yes",
    );
    assert!(
        !published,
        "the HOST says the quota NEVER BIT (nr_throttled 0/300) while the sandbox claimed 290 throttled \
         periods. For a SPIN cell that is the naive-cell trap — and the sandbox's own counters are exactly \
         what cannot be trusted to detect it. REFUSE on the host's evidence; printed: {printed}"
    );
    assert_names(
        &printed,
        "throttl",
        "a host-contradicted throttling claim must be refused BY NAME",
    );
}

/// PROVES (**AN ABSENT FACT IS A MISMATCH, NEVER A PASS** — and it is why `floor`'s capture cannot be
/// phantom-wired): a cell with NO IN-POD environment facts is REFUSED under every label, **even when
/// complete and authentic HOST facts are supplied**.
///
/// This is the test that keeps `floor`'s capture honest now that the host is the authoritative source.
/// The in-pod facts are the DISCLOSED CROSS-CHECK — and a cross-check that may be absent is not a
/// cross-check. If a cell could publish on host facts alone, an implementer could delete the whole
/// `--env-root` capture and every test in `l3c_provenance_capture.rs` would still be the only thing
/// standing in the way. Requiring BOTH sources means: delete `floor`'s capture and NOTHING publishes.
///
/// Two inputs, and the second is the sharp one:
///  * a fixture whose curve is BYTE-IDENTICAL to the authentic spin-throttled cell that PUBLISHES above,
///    differing ONLY in that it carries no `env_facts`. Same numbers, same plausibility, opposite verdict
///    — because evidence is a number PLUS what it can prove about where it came from.
///  * the REAL COMMITTED `session-tcp-rt` baseline: an authentic, expensively-recorded D10 measurement,
///    which carries no environment facts because it predates this slice. It must be REFUSED as an L3.C
///    cell — even with perfect host facts attached. A phantom-wired capture cannot hide.
#[test]
fn l3c_verify_refuses_a_cell_with_no_environment_facts_at_all() {
    for (sandbox, cpu_limit, idle, expect) in [
        ("runc", "0.5", "spin", "yes"),
        ("runc", "0.5", "backoff", "open"),
        ("gvisor", "1.0", "spin", "yes"),
        ("runc", "max", "backoff", "open"),
    ] {
        let (published, printed) = verify(
            &fixture("l3c_cell_no_facts.json"),
            sandbox,
            cpu_limit,
            idle,
            "runc-authentic",
            expect,
        );
        assert!(
            !published,
            "a cell with NO env_facts cannot prove ANYTHING about where it ran, so it must be REFUSED \
             under every label (tried {sandbox}/{cpu_limit}/{idle}) — an absent fact is a mismatch, never \
             a pass. Its curve is identical to the authentic cell that publishes, which is the whole \
             point; printed: {printed}"
        );
    }

    // The un-fakeable input: a REAL committed D10 baseline, authentic in every other way.
    let committed = Path::new(env!("CARGO_MANIFEST_DIR")).join("baselines/session-tcp-rt.json");
    let (published, printed) = verify(&committed, "runc", "0.5", "spin", "runc-authentic", "yes");
    assert!(
        !published,
        "the committed session-tcp-rt baseline is a REAL measurement — and it still must be REFUSED as an \
         L3.C cell, because it carries no environment facts. If `floor`'s provenance capture is ever \
         deleted or phantom-wired, EVERY cell looks like this file and nothing can be published; printed: {printed}"
    );
}

/// PROVES (the DEBT-7 cadence cell is a cell like any other, and the gate authenticates it too): a
/// `node-cadence-idle` artifact — which has NO `curve`, only an iteration rate — is verified by the SAME
/// gate, under the SAME environment rules.
///
/// The `cycle_cost` DEBT-7 consumes is measured INSIDE the quota'd `conclave-node` container, so it is an
/// L3.C number under quota and the slice's axiom applies to it unchanged: a cycle_cost that cannot prove
/// it ran under a quota is not evidence, it is a label. If the gate only understands the tail-curve shape,
/// the one number the whole DEBT-7 margin rests on is the ONE number nobody authenticated.
///
/// Both directions are asserted on the SAME fixture, so the gate must read the cadence cell's facts:
///  * labelled `backoff` ⇒ PUBLISH (a parked duty loop that never exhausts its quota is correct);
///  * labelled `spin` ⇒ REFUSE (zero throttling under a quota with a spinning loop is the naive-cell trap
///    — and a cadence cell is the one place a spinning loop is GUARANTEED to exhaust its quota, so zero
///    throttling there is even more suspicious than in a paced sweep).
///
/// RATIFIED addition (the loop kept it): `cycle_cost` is the one number DEBT-7's entire ≈1.63× margin
/// rests on, and it would otherwise have been the one number nobody authenticated.
#[test]
fn l3c_verify_authenticates_a_cadence_cell_by_the_same_environment_rules() {
    let cadence = fixture("l3c_cell_cadence_unthrottled.json");

    let (published, printed) = verify(&cadence, "runc", "0.5", "backoff", "runc-unthrottled", "open");
    assert!(
        published,
        "a cadence cell (metric node-cadence-idle — an iteration rate, NOT a tail curve) must be verifiable \
         by the same gate: quota attached, and zero throttling is correct for a PARKED duty loop ⇒ PUBLISH. \
         A gate that only understands the curve shape leaves the DEBT-7 cycle_cost — the number the whole \
         ≈1.63× margin rests on — completely unauthenticated; printed: {printed}"
    );

    let (published, printed) = verify(&cadence, "runc", "0.5", "spin", "runc-unthrottled", "yes");
    assert!(
        !published,
        "the SAME cadence cell labelled `spin` must be REFUSED: a busy-spinning duty loop under a 0.5-CPU \
         quota that recorded ZERO throttling is the naive-cell trap in its purest form — the quota never \
         bit, so the cycle_cost it reports is not the quota'd cycle_cost DEBT-7 asked for; printed: {printed}"
    );
}

/// PROVES (**the identity residual is a FINDING, NOT an authenticity failure — do not gate it**): a
/// cadence cell whose `wall ≈ cpu + throttled` identity does NOT close is still PUBLISHED.
///
/// This is a LOCK AGAINST OVER-ZEALOUS GATING, and it protects the most interesting result L3.C could
/// produce. The fixture is a gVisor cell that consumed **28.15 CPU-seconds during a 20-second window** —
/// more CPU than wall time. That is not a defect and not a fabrication: it is the gVisor Sentry burning
/// CPU on our behalf, which is DIRECT hypothesis-(b) evidence and precisely what we went to the pod to
/// see. A gate that refuses a non-closing identity would discard the anomaly as if it were a fault, and
/// the campaign would come home with nothing to say about (b).
///
/// So: the residual is EMITTED, it is stated LOUDLY (asserted in `l3c_cadence_probe.rs`), and it is
/// NEVER gated. The cell's authenticity rests on the SAME rules as every other cell — quota attached,
/// the quota bit, host handler matches the label — all of which this fixture satisfies.
///
/// ANTI-FAKE: an implementer who "helpfully" adds an identity check to the refusal list fails here. The
/// existing refusals are unchanged; this test is what keeps them that way.
#[test]
fn l3c_verify_publishes_a_cadence_cell_whose_wall_cpu_identity_does_not_close() {
    let (published, printed) = verify(
        &fixture("l3c_cell_cadence_identity_open.json"),
        "gvisor",
        "0.5",
        "spin",
        "gvisor-authentic",
        "yes",
    );
    assert!(
        published,
        "a cadence cell whose wall≈cpu+throttled identity does NOT close (28.15 CPU-seconds consumed in a \
         20-second window — the gVisor Sentry burning CPU on our behalf) must still PUBLISH. That residual \
         is hypothesis-(b) EVIDENCE, not an authenticity failure: refusing it would throw away the single \
         most interesting thing the gVisor cells could tell us. The identity is disclosed and shouted \
         about, never gated; printed: {printed}"
    );
}

/// PROVES (**M7 MADE FAIL-CLOSED**): a SELF-TRUNCATED cadence cell is REFUSED — even though its
/// environment is perfectly authentic and its `cycle_cost_ns` looks entirely reasonable.
///
/// This is defense in depth on the trap that would otherwise have silently halved every cadence cell in
/// the matrix: `DEFAULT_SESSION_TIMEOUT` is 10 s, the probe's connection is silent BY DESIGN, so a node
/// left at the default closes its own connection and `--duration 20` measures 10 s. The probe prevents
/// that by construction (`with_timeout` ≫ duration) — but a fix by construction is a fix somebody can
/// silently undo, and `valid` is what makes undoing it LOUD.
///
/// ANTI-FAKE — and this is why the fixture is built the way it is: its `cycle_cost_ns` is **363 ns, the
/// SAME value as the healthy cell**. Truncation does not corrupt the RATE (the probe divides by real
/// elapsed time), so there is NOTHING suspicious about the number itself. No reviewer, and no
/// number-checking gate, would ever catch it. The ONLY thing that separates a 20-second measurement from
/// a 10-second one wearing its label is the `valid` field — defined as `iterations > 0` AND `wall_ns`
/// matching `duration_secs`. A gate that ignores `valid` for cadence cells (or an artifact that defines
/// `valid` as merely "iterations > 0") publishes half a window as if it were whole, and fails here.
///
/// The refusal must NAME the reason — the artifact carries `invalid_reason`, and a bare `false` read a
/// year from now is a mystery, not evidence.
#[test]
fn l3c_verify_refuses_a_self_truncated_cadence_cell() {
    let (published, printed) = verify(
        &fixture("l3c_cell_cadence_truncated.json"),
        "runc",
        "0.5",
        "backoff",
        "runc-unthrottled",
        "open",
    );
    assert!(
        !published,
        "a cadence cell whose run was TRUNCATED (wall_ns 10.0 s against a requested duration_secs 20) must \
         be REFUSED — it is valid:false. Note its cycle_cost_ns is 363 ns, IDENTICAL to the healthy cell: \
         truncation does not corrupt the rate, so nothing about the number looks wrong and no reviewer \
         would catch it. `valid` is the only thing standing between us and publishing half a window as a \
         whole one; printed: {printed}"
    );
    assert!(
        printed.to_lowercase().contains("truncat") || printed.to_lowercase().contains("invalid"),
        "the refusal must NAME why (the artifact carries `invalid_reason`) — a bare `valid:false` read a \
         year from now is a mystery, not evidence; printed: {printed}"
    );
}

/// PROVES (an unmeasured cell is not evidence): a `valid:false` cell with an EMPTY curve is REFUSED even
/// though its environment facts are entirely authentic (a real quota that really throttled).
///
/// This is M2's failure mode made concrete: under a 0.5-CPU quota every point of the committed 500k–2M
/// grid is unsustainable, every rate is `RUN INVALID`, and the cell that comes out has an authentic
/// environment and NO DATA. Publishing it as "the D13 cell" would be the emptiest possible number.
///
/// NOTE (test-writer's addition, flagged for the loop): like the quota-value rule, this is not spelled
/// out in the design doc's refusal list; it is the natural fail-closed reading of "refuse to PUBLISH a
/// cell", and it is the one refusal that catches M2 if the `--rates` fix is ever forgotten on a cell.
#[test]
fn l3c_verify_refuses_an_unmeasured_cell_however_authentic_its_environment() {
    let (published, printed) = verify(
        &fixture("l3c_cell_empty_curve.json"),
        "runc",
        "0.5",
        "spin",
        "runc-authentic",
        "yes",
    );
    assert!(
        !published,
        "a cell whose run is valid:false with an empty curve measured NOTHING (every offered rate went \
         RUN INVALID — M2's exact failure mode) and must be REFUSED, however authentic its environment; \
         printed: {printed}"
    );
}

/// PROVES (fail-closed CLI): `l3c-verify` refuses to run at all without a COMPLETE label, without host
/// facts, or with a file it cannot read.
///
/// An unlabelled cell cannot be verified — there is nothing to contradict. Defaulting a missing label
/// (say, "assume runc") would re-open the exact hole the gate exists to close, silently. And an
/// unreadable `--host-facts` must never degrade to "verify on in-pod facts alone".
///
/// ANTI-FAKE: every case here carries a COMPLETE, valid `--host-facts` except the two that are about host
/// facts themselves — so a refusal cannot be blamed on the missing-host-facts rule and must really be
/// about the defect named. A gate that defaults a missing `--label-sandbox` to `runc` exits ZERO on the
/// first case and fails.
#[test]
fn l3c_verify_fails_closed_on_an_incomplete_label_missing_host_facts_or_an_unreadable_file() {
    let cell = fixture("l3c_cell_spin_throttled.json");
    let cell_arg = cell.to_string_lossy().into_owned();
    let spec = host_spec("runc-authentic");
    let host = HostFixture::new(&unique_tag());
    host.write(&spec);
    let host_arg = host.facts(spec.cell).to_string_lossy().into_owned();
    let marks_arg = host.marks().to_string_lossy().into_owned();
    let missing_cell = fixture("l3c_cell_does_not_exist.json").to_string_lossy().into_owned();
    let missing_host = fixture("l3c_host_does_not_exist.json").to_string_lossy().into_owned();

    // THE COMPLETE INVOCATION, minus exactly ONE thing. **This is a fix, not a refactor:** the old version
    // never passed `--label-expect-throttle` or `--expect-cell` at all, so every case below exited non-zero
    // because of THOSE missing flags — and would have gone on passing even if the defect it names (a
    // defaulted `--label-sandbox`, an unreadable cell) had been silently accepted. A test that refuses for
    // the wrong reason is a test that has stopped guarding anything.
    let full = |cell: &str, sandbox: Option<&str>, cpu: Option<&str>, idle: Option<&str>, host: Option<&str>| {
        let mut args: Vec<String> = vec!["--cell".into(), cell.into()];
        if let Some(v) = sandbox {
            args.push("--label-sandbox".into());
            args.push(v.into());
        }
        if let Some(v) = cpu {
            args.push("--label-cpu-limit".into());
            args.push(v.into());
        }
        if let Some(v) = idle {
            args.push("--label-idle".into());
            args.push(v.into());
        }
        if let Some(v) = host {
            args.push("--host-facts".into());
            args.push(v.into());
        }
        args.push("--label-expect-throttle".into());
        args.push("yes".into());
        args.push("--expect-cell".into());
        args.push(spec.cell.into());
        args.push("--expect-pod-uid".into());
        args.push(spec.pod_uid.into());
        args.push("--window-marks".into());
        args.push(marks_arg.clone());
        args
    };

    let h = Some(host_arg.as_str());

    // POSITIVE CONTROL: the COMPLETE invocation PUBLISHES. Without it, every refusal below would be
    // satisfied by a gate that refuses everything — and by a test whose "complete" invocation was not.
    let complete = full(&cell_arg, Some("runc"), Some("0.5"), Some("spin"), h);
    let output = Command::new(env!("CARGO_BIN_EXE_l3c-verify"))
        .args(&complete)
        .output()
        .expect("l3c-verify binary must be invocable");
    assert!(
        output.status.success(),
        "POSITIVE CONTROL: the complete invocation must PUBLISH this authentic cell, or the refusals below \
         prove nothing (they would all be firing on the SAME missing flag);\n{}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );

    let cases: Vec<(&str, Vec<String>)> = vec![
        (
            "no --label-sandbox",
            full(&cell_arg, None, Some("0.5"), Some("spin"), h),
        ),
        (
            "no --label-cpu-limit",
            full(&cell_arg, Some("runc"), None, Some("spin"), h),
        ),
        ("no --label-idle", full(&cell_arg, Some("runc"), Some("0.5"), None, h)),
        (
            "no --host-facts",
            full(&cell_arg, Some("runc"), Some("0.5"), Some("spin"), None),
        ),
        (
            "unknown sandbox value",
            full(&cell_arg, Some("firecracker"), Some("0.5"), Some("spin"), h),
        ),
        (
            "unreadable cell",
            full(&missing_cell, Some("runc"), Some("0.5"), Some("spin"), h),
        ),
        (
            "unreadable host facts",
            full(
                &cell_arg,
                Some("runc"),
                Some("0.5"),
                Some("spin"),
                Some(missing_host.as_str()),
            ),
        ),
        (
            "no --cell",
            vec![
                "--label-sandbox".into(),
                "runc".into(),
                "--label-cpu-limit".into(),
                "0.5".into(),
                "--label-idle".into(),
                "spin".into(),
                "--host-facts".into(),
                host_arg.clone(),
                "--label-expect-throttle".into(),
                "yes".into(),
                "--expect-cell".into(),
                spec.cell.into(),
                "--expect-pod-uid".into(),
                spec.pod_uid.into(),
                "--window-marks".into(),
                marks_arg.clone(),
            ],
        ),
        (
            "no --window-marks (the SUBJECT's host-observed measurement window)",
            vec![
                "--cell".into(),
                cell_arg.clone(),
                "--label-sandbox".into(),
                "runc".into(),
                "--label-cpu-limit".into(),
                "0.5".into(),
                "--label-idle".into(),
                "spin".into(),
                "--host-facts".into(),
                host_arg.clone(),
                "--label-expect-throttle".into(),
                "yes".into(),
                "--expect-cell".into(),
                spec.cell.into(),
                "--expect-pod-uid".into(),
                spec.pod_uid.into(),
            ],
        ),
    ];

    for (tag, args) in cases {
        let output = Command::new(env!("CARGO_BIN_EXE_l3c-verify"))
            .args(&args)
            .output()
            .expect("l3c-verify binary must be invocable");
        let printed = format!(
            "{}{}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        );
        assert!(
            !output.status.success(),
            "l3c-verify must exit NON-ZERO on `{tag}` — a defaulted label, or a silently skipped host-fact \
             check, re-opens the hole the gate closes; printed: {printed}"
        );
    }
}

/// PROVES (THE PIPELINE, end to end): the artifact `floor` writes from a REAL environment read is the
/// artifact `l3c-verify` consumes — the two halves of the slice are wired to each other, not merely
/// each self-consistent.
///
/// `floor --env-root <fixture>` reads a cgroup tree this test built (a real 0.5-CPU quota, a static
/// `cpu.stat` ⇒ an honest ZERO throttling delta, a runc kernel string), writes its artifact, and
/// `l3c-verify` then reaches the verdicts that follow FROM THOSE FACTS: PUBLISH under a `backoff` label
/// (never throttling is correct for a parked node), REFUSE under a `spin` label (the naive-cell trap),
/// REFUSE under a `gvisor` label (the kernel says otherwise).
///
/// ANTI-FAKE — this is the deliverable test and it cannot be satisfied piecemeal:
///  * a `floor` that never reads the environment produces a factless artifact ⇒ `l3c-verify` refuses
///    even the backoff label ⇒ the PUBLISH arm fails;
///  * a `floor` that stamps canned facts cannot match a quota string this test invented ⇒ arms fail;
///  * an `l3c-verify` that ignores the artifact's facts cannot flip its verdict between the three labels
///    over ONE unchanged file.
///
/// The three verdicts are read off a single `floor` run, so the file, the flags, and the gate must all
/// agree on the same bytes.
#[test]
fn floor_writes_the_facts_l3c_verify_reaches_its_verdict_from() {
    const CELL: &str = "l3c-1-pipeline";
    // Process-scoped for the reason `common/hostfacts.rs::process_tag` states (a package-shared
    // CARGO_TARGET_TMPDIR plus a `remove_dir_all` is a cross-invocation delete race).
    let root = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!("l3c-pipeline-env-{}", process_tag()));
    let _ = std::fs::remove_dir_all(&root);
    let cgroup = root.join("sys/fs/cgroup");
    let proc_dir = root.join("proc");
    std::fs::create_dir_all(&cgroup).unwrap();
    std::fs::create_dir_all(&proc_dir).unwrap();
    std::fs::write(cgroup.join("cpu.max"), "50000 100000\n").unwrap();
    std::fs::write(
        cgroup.join("cpu.stat"),
        "nr_periods 9999\nnr_throttled 4242\nthrottled_usec 7777777\n",
    )
    .unwrap();
    std::fs::write(
        proc_dir.join("version"),
        "Linux version 6.1.176-221.360.amzn2023.aarch64 #1 SMP Wed Jun 4 00:00:00 UTC 2025\n",
    )
    .unwrap();

    // The SUBJECT stamps its own MEASUREMENT WINDOW (design D3) into the shared directory the host-side
    // collector also sees. This is the production wiring of `--mark-window`, exercised through the real
    // binary: if the flag were accepted-and-ignored, `write_around_stamped_marks` below finds no marks and
    // this test dies — and the gate would have had nothing to bracket its counter samples against.
    let host = HostFixture::new(&unique_tag());
    let cell = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!("l3c-pipeline-{}.json", process_tag()));
    let floor_ok = {
        let _serial = common::floor_serial();
        Command::new(env!("CARGO_BIN_EXE_floor"))
            .args([
                "--probe",
                "ring",
                "--out",
                &cell.to_string_lossy(),
                // ★ THE SWEEP IS PINNED, AND AT THIS SITE IT HAS TO BE. ★ The sweep is scaffolding — this
                // test's subject is that the facts `floor` WRITES are the facts `l3c-verify` READS — but the
                // gate REFUSES a `valid:false` cell by that very field, so the three verdicts below can only
                // be reached from a run that SUSTAINED something. Absent `--rates`, `floor` sweeps the ring
                // probe's committed grid, whose lowest rate is 500k: a 4 ms window carrying 83 us of sustain
                // slack, which one scheduler preemption erases (MEASURED: this file failed 1 of 8 runs under
                // 12 CPU spinners on 10 cores). Dropping the exit assertion would NOT help — the failure
                // would simply move to the PUBLISH arm. Routed through the named SCAFFOLD_* consts (FLAKE-006).
                "--n",
                SCAFFOLD_N,
                "--rates",
                SCAFFOLD_RATE,
                "--env-root",
                &root.to_string_lossy(),
                "--mark-window",
                &host.marks().to_string_lossy(),
                "--env-note",
                CELL,
                "--run",
                CELL,
            ])
            .status()
            .expect("floor binary must be invocable")
            .success()
    };
    assert!(
        floor_ok,
        "floor --env-root <fixture> --mark-window <dir> must exit zero"
    );

    // The host's view of the SAME pod, bracketing the window `floor` JUST STAMPED: runc, the same 0.5-CPU
    // quota, and (like the in-pod capture) no throttling during the window — though the pod DID throttle 95
    // periods at boot, before the window opened, which must decide nothing.
    let facts = Host::new(
        CELL,
        hostfacts::RUNC,
        "50000 100000",
        CgroupCounters {
            usage_usec: 19_800_000,
            nr_periods: 200,
            nr_throttled: 0,
            throttled_usec: 0,
        },
    );
    host.write_around_stamped_marks(&facts);

    let run = |sandbox: &str, idle: &str, expect: &str| -> (bool, String) {
        let output = Command::new(env!("CARGO_BIN_EXE_l3c-verify"))
            .args([
                "--cell",
                &cell.to_string_lossy(),
                "--label-sandbox",
                sandbox,
                "--label-cpu-limit",
                "0.5",
                "--label-idle",
                idle,
                "--label-expect-throttle",
                expect,
                "--expect-cell",
                CELL,
                "--expect-pod-uid",
                facts.pod_uid,
                "--host-facts",
                &host.facts(CELL).to_string_lossy(),
                "--window-marks",
                &host.marks().to_string_lossy(),
            ])
            .output()
            .expect("l3c-verify binary must be invocable");
        (
            output.status.success(),
            format!(
                "{}{}",
                String::from_utf8_lossy(&output.stdout),
                String::from_utf8_lossy(&output.stderr)
            ),
        )
    };

    // A parked node that never exhausted its quota: the honest, expected result ⇒ PUBLISH.
    let (published, printed) = run("runc", "backoff", "open");
    assert!(
        published,
        "l3c-verify must PUBLISH the cell floor just wrote under a backoff label — the quota IS attached \
         (floor read `50000 100000` from the tree this test built, and the host agrees) and zero throttling \
         is correct for a parked node. A refusal here means floor never stamped the facts it read; \
         printed: {printed}"
    );

    // The SAME files under a spin label: the quota never bit ⇒ the naive-cell trap ⇒ REFUSE.
    let (published, printed) = run("runc", "spin", "yes");
    assert!(
        !published,
        "the SAME artifact under a spin label must be REFUSED — the cpu.stat delta floor stamped is zero \
         (and the host confirms it), so the quota never bit and the cell proves nothing; printed: {printed}"
    );

    // The SAME files under a gVisor label: the HOST KERNEL's exe links say runc ⇒ REFUSE.
    let (published, printed) = run("gvisor", "backoff", "open");
    assert!(
        !published,
        "the SAME artifact under a gvisor label must be REFUSED — the HOST's /proc/<pid>/exe links resolve \
         to the app binary, not to runsc (the authoritative sandbox identity; the in-pod /proc/version is \
         never the evidence); printed: {printed}"
    );

    // And with NO host facts at all, even the honest backoff cell must be REFUSED — the rule admits no
    // exception, so `floor`'s own output is not self-authenticating.
    let (published, printed) = verify_without_host_facts(&cell, "runc", "0.5", "backoff");
    assert!(
        !published,
        "the cell floor just wrote must be REFUSED without --host-facts: an artifact cannot authenticate \
         its own sandbox from inside the sandbox; printed: {printed}"
    );

    let _ = std::fs::remove_file(&cell);
    let _ = std::fs::remove_dir_all(&root);
}

/// PROVES (**A GATE YOU CAN FORGET TO ARM IS NOT A GATE**): omitting `--label-expect-throttle` or
/// `--expect-cell` is a REFUSAL — never a silent derivation, and never a silent skip.
///
/// Absent the flag the gate COULD derive the expectation (`spin` + a real quota ⇒ expect throttling), and
/// that derivation fails CLOSED — forgetting the flag can only refuse, never publish a bad cell. So it is
/// SAFE. **It is not SUFFICIENT.** The `cpu=2.0` control cells publish only if `run-matrix.sh` remembers
/// to pass `--label-expect-throttle no`, and "the operator must remember" is exactly the property this
/// gate exists to eliminate. A derived default means the matrix has a mode in which it silently loses its
/// controls — and the operator finds out by reading an empty ENVELOPE table, months later.
///
/// `--expect-cell` is worse, because forgetting it fails OPEN in the dimension that matters: the gate
/// authenticates the artifact against whatever host facts it was handed, and on a RE-RUN (there will be
/// re-runs) those are last run's. A STALE fact defeats "an absent fact is a mismatch" — the fact is
/// present, authentic, and about something else entirely.
///
/// ANTI-FAKE: the cell and the host facts here are IMPECCABLE and publish under the complete invocation
/// (asserted first, so a gate that refuses everything cannot pass this test). The ONLY thing wrong with
/// each refusal case is the missing flag.
#[test]
fn l3c_verify_refuses_an_invocation_missing_expect_throttle_or_expect_cell() {
    let cell = fixture("l3c_cell_spin_throttled.json");
    let spec = host_spec("runc-authentic");
    let host = HostFixture::new(&unique_tag());
    host.write(&spec);
    let cell_arg = cell.to_string_lossy().into_owned();
    let host_arg = host.facts(spec.cell).to_string_lossy().into_owned();
    let marks_arg = host.marks().to_string_lossy().into_owned();

    let run = |args: &[&str]| {
        let output = Command::new(env!("CARGO_BIN_EXE_l3c-verify"))
            .args(args)
            .output()
            .expect("l3c-verify binary must be invocable");
        (
            output.status.success(),
            format!(
                "{}{}",
                String::from_utf8_lossy(&output.stdout),
                String::from_utf8_lossy(&output.stderr)
            ),
        )
    };

    let base: Vec<&str> = vec![
        "--cell",
        &cell_arg,
        "--label-sandbox",
        "runc",
        "--label-cpu-limit",
        "0.5",
        "--label-idle",
        "spin",
        "--host-facts",
        &host_arg,
        "--window-marks",
        &marks_arg,
        "--expect-pod-uid",
        spec.pod_uid,
    ];

    // POSITIVE CONTROL: the COMPLETE invocation publishes. Without this, the refusals below would be
    // satisfied by a gate that refuses everything.
    let mut complete = base.clone();
    complete.extend(["--label-expect-throttle", "yes", "--expect-cell", spec.cell]);
    let (published, printed) = run(&complete);
    assert!(
        published,
        "POSITIVE CONTROL: the complete invocation must PUBLISH this authentic cell — otherwise the \
         refusals below prove nothing; printed: {printed}"
    );

    // Missing --label-expect-throttle.
    let mut no_throttle = base.clone();
    no_throttle.extend(["--expect-cell", spec.cell]);
    let (published, printed) = run(&no_throttle);
    assert!(
        !published,
        "omitting --label-expect-throttle must REFUSE. Deriving it (spin + quota ⇒ expect throttling) \
         fails closed and is therefore safe — but it is not sufficient: the cpu=2.0 CONTROL cells then \
         publish only if run-matrix.sh REMEMBERS to pass `no`, and a gate you can forget to arm is not a \
         gate. Every cell must PRE-REGISTER what it is for; printed: {printed}"
    );

    // Missing --expect-cell.
    let mut no_cell = base.clone();
    no_cell.extend(["--label-expect-throttle", "yes"]);
    let (published, printed) = run(&no_cell);
    assert!(
        !published,
        "omitting --expect-cell must REFUSE. Unbound host facts fail OPEN in the dimension that matters: \
         on a re-run the gate authenticates THIS run's numbers against LAST run's environment, and cannot \
         tell. The fact is present, authentic, and about something else entirely — a STALE fact defeats \
         `an absent fact is a mismatch`; printed: {printed}"
    );

    // ★ Missing --expect-pod-uid ★ — and THIS is the one that catches the stale re-run. WRITE THE RATIO:
    // `--expect-cell` compares the cell name against the cell name, on every run, forever; the term that
    // CHANGES on a re-run (the pod UID) appears in neither side of it. A gate you can forget to arm is not a
    // gate — and this is the flag whose absence the R1 gate could not even notice.
    let mut no_uid: Vec<&str> = vec![
        "--cell",
        &cell_arg,
        "--label-sandbox",
        "runc",
        "--label-cpu-limit",
        "0.5",
        "--label-idle",
        "spin",
        "--host-facts",
        &host_arg,
        "--window-marks",
        &marks_arg,
    ];
    no_uid.extend(["--label-expect-throttle", "yes", "--expect-cell", spec.cell]);
    let (published, printed) = run(&no_uid);
    assert!(
        !published,
        "omitting --expect-pod-uid must REFUSE: it is the ONLY flag that binds the facts to THIS RUN; \
         printed: {printed}"
    );
}

/// PROVES (**CLAUDE.md rule 6 — GATE ON PHYSICS, NEVER ON THE HYPOTHESIS**): a BACKOFF cell that DID
/// throttle is PUBLISHED under `--label-expect-throttle open`, and `open` is REFUSED for a SPIN cell.
///
/// This is the third guard in this slice that would have destroyed the experiment it was protecting, and
/// it is the worst of them, because the result it would have destroyed is the most valuable one available:
///
///  * For a **SPIN** cell, throttling under a tight quota is **PHYSICS**. A busy-spin loop wants a whole
///    core; a 0.5 quota MUST throttle it, a 2.0 quota CANNOT. Pre-registering that is honest, and refusing
///    a contradiction is the naive-cell trap doing its job.
///  * For a **BACKOFF** cell, throttling is **THE HYPOTHESIS**. D13 *predicts* a parked loop does not
///    exhaust its quota. **A backoff cell that throttles is D13 REFUTED** — and refutability is the entire
///    reason hypothesis (a) was pre-registered as falsifiable.
///
/// Same guard, same wording, OPPOSITE epistemic status. A symmetric `expect=no` on a backoff cell would
/// have thrown the refutation away as a *fault* — the operator would have read an empty ENVELOPE row and
/// concluded "nothing to report", when what actually happened is that the runtime's core assumption broke
/// and the gate deleted the evidence.
///
/// ANTI-FAKE, and the second arm is what makes `open` safe rather than a hole:
///  * a backoff cell whose host facts show 214/300 throttled periods MUST PUBLISH under `open` — the
///    finding survives, loudly disclosed;
///  * `open` on a SPIN cell MUST be REFUSED — there the expectation is physics, so `open` would be a back
///    door that re-opens the naive-cell trap (label every suspicious spin cell `open` and publish it).
///
/// A gate that accepts `open` everywhere fails the second arm; one that refuses throttled backoff cells
/// fails the first.
#[test]
fn l3c_verify_publishes_a_backoff_cell_that_throttled_and_refuses_open_for_a_spin_cell() {
    // THE D13 REFUTATION: a parked loop that exhausted its quota anyway. It must survive the gate.
    let (published, printed) = verify(
        &fixture("l3c_cell_backoff_throttled.json"),
        "runc",
        "0.5",
        "backoff",
        "runc-backoff-throttled",
        "open",
    );
    assert!(
        published,
        "a BACKOFF cell that THROTTLED (214/300 periods on the host) must PUBLISH under `open`. D13 \
         predicts a parked loop does NOT exhaust its quota, so this cell is the REFUTATION — the single \
         most valuable result the matrix can produce. Gating it (`expect=no` ⇒ refuse on contradiction) \
         deletes the refutation as a fault, and the operator reads an empty row instead of a broken \
         assumption. Gate on PHYSICS, never on the HYPOTHESIS; printed: {printed}"
    );

    // …and `open` must not become a back door for the cells where the expectation IS physics.
    let (published, printed) = verify(
        &fixture("l3c_cell_unthrottled.json"),
        "runc",
        "0.5",
        "spin",
        "runc-unthrottled",
        "open",
    );
    assert!(
        !published,
        "`open` must be REFUSED for a SPIN cell. There, throttling under a tight quota is PHYSICS, not a \
         hypothesis — so `open` is not honesty about an unknown, it is a back door: label every suspicious \
         spin cell `open` and the naive-cell trap never fires again; printed: {printed}"
    );
}
