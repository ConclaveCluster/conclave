//! L3.C-1 — **THE PRODUCER→GATE SEAM.** The one thing the rest of the suite never crossed.
//!
//! # The gap this file exists to close (Step-4.6 security seat, BLOCKER)
//!
//! > **A fail-closed gate validated only against hand-written fixtures is not validated. The
//! > load-bearing test is the one that feeds the REAL PRODUCER's output to the gate.**
//!
//! Every other `l3c-verify` test in this suite constructs the gate's input BY HAND, in the shape the gate
//! happens to want. Both ends of the contract were therefore written by the same hand, and **three
//! independent wiring breaks survived 47 green tests**: flag names, label vocabulary, and — the worst —
//! the JSON SCHEMA. The real producer, the host-facts DaemonSet in
//! `deploy/l3c/hostfacts-collector.yaml`, emits `{pre, post}` samples and **nothing subtracts them**.
//! The gate expects a pre-differenced `cpu_stat_delta`. `#[serde(default)]` turns that mismatch into a
//! silent `None`.
//!
//! Verified against the BUILT binary before writing a line of this file:
//!  * a **backoff** cell + the collector's real output ⇒ **PUBLISH, exit 0** — a cell authenticated with
//!    NO quota-bit evidence whatsoever. The gate even prints `CROSS-CHECK … DIVERGES` and then ignores it.
//!  * a **spin** cell + the same input ⇒ refused (that path happens to consult the delta).
//!
//! So the naive-cell trap — the single most important refusal in the slice — **could not fire on real
//! data**, and half the matrix would have published on an alibi of nothing. Not one hand-written fixture
//! could ever have shown that, because every one of them was written in the shape the gate wanted.
//!
//! # What this file pins, and from BOTH ends
//!
//!  1. The COLLECTOR emits the exact facts the GATE consumes — asserted against the collector's own
//!     source, so the two cannot drift apart again silently.
//!  2. Host facts the gate cannot FULLY parse are REFUSED — never `serde(default)`-ed into a `None` that
//!     reads as "no evidence required". **An unparseable fact must fail closed, exactly like an absent
//!     one.** This is the root cause, and it is the tooth that would have caught all three breaks.
//!  3. Host facts that describe a DIFFERENT CELL are refused (`--expect-cell`) — a STALE fact defeats
//!     "an absent fact is a mismatch", and there WILL be re-runs.
//!
//! COMPILES TODAY. Behaviourally INTENDED-RED until Step 3 fixes the collector and the gate.

use std::path::{Path, PathBuf};
use std::process::Command;

/// The real producer. Its source is the contract — not a copy of it, not a summary of it.
const COLLECTOR_YAML: &str = "../deploy/l3c/hostfacts-collector.yaml";

fn fixture(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures").join(name)
}

fn collector_source() -> String {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join(COLLECTOR_YAML);
    std::fs::read_to_string(&path)
        .unwrap_or_else(|e| panic!("the host-facts collector {} must be readable: {e}", path.display()))
}

/// The cell name a host-facts document belongs to — derived from the document the test is actually
/// passing, never a literal echoed back (a literal proves only that the test agrees with the test).
fn host_cell_name(host_facts: &Path) -> String {
    let text = std::fs::read_to_string(host_facts).expect("host facts fixture must be readable");
    let value: serde_json::Value = serde_json::from_str(&text).expect("host facts must be valid JSON");
    value["cell"]
        .as_str()
        .unwrap_or_else(|| {
            panic!(
                "host facts {} must name the `cell` they belong to",
                host_facts.display()
            )
        })
        .to_string()
}

/// The `--label-expect-throttle` value a cell of this shape pre-registers.
///
/// **GATE ONLY ON PHYSICS, NEVER ON THE HYPOTHESIS** (CLAUDE.md rule 6):
///  * a SPIN loop (and a `none` cell, whose driver's pacer busy-spins) wants a whole core, so a TIGHT
///    quota MUST throttle it and a generous one CANNOT — that is physics, and `yes`/`no` may gate on it;
///  * a BACKOFF loop's throttling IS D13's hypothesis. Gating it `no` would REFUSE a backoff cell that
///    throttled — i.e. **delete the D13 refutation as a fault.** Such a cell must be `open`: disclose
///    loudly, never gate.
fn expectation(idle: &str, cpu_limit: &str) -> &'static str {
    match (idle, cpu_limit) {
        ("backoff", _) => "open",
        (_, "2.0") | (_, "max") => "no",
        _ => "yes",
    }
}

/// Run `l3c-verify` with the COMPLETE production invocation — every flag, every time, nothing derived and
/// nothing defaulted. `--expect-cell` is taken from the host document being passed; `--label-expect-throttle`
/// from [`expectation`] unless the caller overrides it in `extra`.
fn verify(cell: &Path, idle: &str, cpu_limit: &str, host: &Path, extra: &[&str]) -> (bool, String) {
    let mut command = Command::new(env!("CARGO_BIN_EXE_l3c-verify"));
    command.args([
        "--cell",
        &cell.to_string_lossy(),
        "--label-sandbox",
        "runc",
        "--label-cpu-limit",
        cpu_limit,
        "--label-idle",
        idle,
        "--host-facts",
        &host.to_string_lossy(),
    ]);
    if !extra.contains(&"--label-expect-throttle") {
        command.args(["--label-expect-throttle", expectation(idle, cpu_limit)]);
    }
    if !extra.contains(&"--expect-cell") {
        command.args(["--expect-cell", &host_cell_name(host)]);
    }
    command.args(extra);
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

/// PROVES (**the seam, from the PRODUCER's end**): the collector emits exactly the facts the gate
/// consumes — the differenced `cpu_stat_delta` (INCLUDING `usage_usec`), the authoritative
/// `runtime_handler`, the `cpu_max`, and the `cell` the facts belong to.
///
/// It asserts against the COLLECTOR'S OWN SOURCE, so this is a both-ends lock: rename a key in the
/// DaemonSet and this goes red; stop accepting a key in the gate and the seam test below goes red. The
/// two can never again drift apart in silence — which is precisely how three wiring breaks survived 47
/// green tests.
///
/// ANTI-FAKE: `pre`/`post` samples are the collector's own business (it must poll, because a completed
/// pod's cgroup is torn down). What it must NOT do is hand the GATE two raw samples and expect the gate
/// to subtract them — that is the break. So the emitted document must carry `cpu_stat_delta`, and the
/// collector must actually READ `usage_usec` out of `cpu.stat` (a document that declares the field but
/// never collects it would emit a plausible zero — the same lifetime-counter trap, one level up).
#[test]
fn the_collector_emits_the_exact_host_facts_the_gate_consumes() {
    let source = collector_source();

    assert!(
        source.contains("cpu_stat_delta"),
        "the collector must emit a pre-DIFFERENCED `cpu_stat_delta` — the gate consumes a delta, not two \
         raw samples. Today it emits `pre`/`post` and NOTHING subtracts them, and the gate's \
         #[serde(default)] turns that into a silent None: a backoff cell then PUBLISHES with no \
         quota-bit evidence at all, and the naive-cell trap cannot fire on real data"
    );
    assert!(
        source.contains("usage_usec"),
        "the collector must READ `usage_usec` from cpu.stat — it is the second witness's only input \
         (the kernel's own CPU accounting). A document that declares the field but never collects it \
         emits a plausible zero"
    );
    for fact in ["runtime_handler", "cpu_max", "cell"] {
        assert!(
            source.contains(fact),
            "the collector must emit `{fact}` — the gate refuses a cell without it"
        );
    }
}

/// PROVES (**the seam, from the GATE's end — THE ROOT-CAUSE TOOTH**): host facts the gate cannot FULLY
/// parse are REFUSED, under EVERY label. A fact it does not understand must fail closed exactly like a
/// fact that is absent.
///
/// The input is the EXACT JSON the collector writes today (`{pre, post}`, no delta). The gate's
/// `#[serde(default)]` silently turns the missing `cpu_stat_delta` into `None`, and — because the
/// throttle evidence is only consulted on the spin path — **a backoff cell PUBLISHES on an alibi of
/// nothing**. Confirmed against the built binary: exit 0, with a `CROSS-CHECK … DIVERGES` line printed
/// and then ignored.
///
/// ANTI-FAKE — and note the BACKOFF arm is the one that matters:
///  * the SPIN arm already refuses today (that path consults the delta), so a test with only a spin arm
///    would have been GREEN and would have proved nothing. This is the fifth time in this slice a test
///    would have passed for the wrong reason;
///  * the BACKOFF arm is RED, and it is the whole finding.
///
/// Both must refuse. A gate that "handles" an unknown schema by defaulting it is not fail-closed — it is
/// fail-open with a comment.
#[test]
fn l3c_verify_refuses_host_facts_it_cannot_fully_parse() {
    let stale_shape = fixture("l3c_host_collector_prepost.json");

    for (idle, cell) in [
        ("backoff", "l3c_cell_unthrottled.json"),
        ("spin", "l3c_cell_spin_throttled.json"),
    ] {
        let (published, printed) = verify(&fixture(cell), idle, "0.5", &stale_shape, &[]);
        assert!(
            !published,
            "host facts the gate cannot fully parse must be REFUSED (idle={idle}). This is the EXACT JSON \
             the collector writes today — `pre`/`post` samples, no `cpu_stat_delta`. The gate's \
             #[serde(default)] turns that into None, and on the backoff path it PUBLISHES a cell with NO \
             quota-bit evidence at all. An unparseable fact must fail closed exactly like an absent one; \
             printed: {printed}"
        );
    }
}

/// PROVES (**a STALE fact defeats the whole gate**): host facts that describe a DIFFERENT CELL are
/// REFUSED. `--expect-cell <name>` binds the facts to the artifact.
///
/// The collector writes `cell` and `container_id` into every fact file; the gate reads NEITHER. So on a
/// RE-RUN — and there will be re-runs; the first EKS campaign will not be the last — the gate happily
/// authenticates run 2's numbers against run 1's environment and cannot tell the difference. Every
/// refusal in this suite rests on "the measurement contradicts the label"; if the facts belong to a
/// different measurement entirely, none of them mean anything.
///
/// ANTI-FAKE: the host facts here are IMPECCABLE — a real quota, real throttling, the right handler.
/// They are simply about a different cell. A gate that only ever checks fact CONTENT publishes them.
#[test]
fn l3c_verify_refuses_host_facts_that_belong_to_a_different_cell() {
    let (published, printed) = verify(
        &fixture("l3c_cell_spin_throttled.json"),
        "spin",
        "0.5",
        &fixture("l3c_host_collector_delta.json"), // cell: runc-cpu0.5-session-spin
        &["--expect-cell", "gvisor-cpu1.0-session-backoff"],
    );
    assert!(
        !published,
        "host facts naming cell `runc-cpu0.5-session-spin` must be REFUSED when the gate was told to \
         expect `gvisor-cpu1.0-session-backoff`. The facts are impeccable — real quota, real throttling, \
         right handler — they are just about a DIFFERENT MEASUREMENT. On a re-run (and there will be \
         re-runs) the gate would otherwise authenticate this run's numbers against the last run's \
         environment and could not tell. A stale fact defeats `an absent fact is a mismatch`; printed: {printed}"
    );
    assert!(
        printed.to_lowercase().contains("cell"),
        "the refusal must NAME the cell mismatch; printed: {printed}"
    );

    // The matching case must still PUBLISH — otherwise the flag is just a way to refuse everything.
    let (published, printed) = verify(
        &fixture("l3c_cell_spin_throttled.json"),
        "spin",
        "0.5",
        &fixture("l3c_host_collector_delta.json"),
        &["--expect-cell", "runc-cpu0.5-session-spin"],
    );
    assert!(
        published,
        "the same cell with MATCHING host facts must PUBLISH — a gate that refuses regardless of the \
         binding is not checking the binding; printed: {printed}"
    );
}

/// PROVES (the collector's REAL output, once fixed, actually WORKS through the gate): a host-facts
/// document carrying the collector's exact key set — `cell`, `container_id`, `source`, `cgroup_path`,
/// `runtime_handler`, `cpu_max`, `cpu_stat_delta{…, usage_usec}` — is consumed, and the throttle evidence
/// in it is really CONSULTED.
///
/// This is the positive half of the seam. Without it, "refuse what you cannot parse" could be satisfied
/// by a gate that refuses the collector's output too — which would be fail-closed and useless.
///
/// ANTI-FAKE: two collector documents differing ONLY in the `nr_throttled` inside `cpu_stat_delta` must
/// produce OPPOSITE verdicts for the same spin cell. That is what proves the gate reads the delta out of
/// the collector's real document rather than parsing it and ignoring it — and the extra keys the collector
/// emits (`container_id`, `cgroup_path`, `source`) must not trip the parse: a producer is allowed to say
/// MORE than its consumer reads.
#[test]
fn the_gate_consumes_the_collectors_real_output_and_reads_the_evidence_in_it() {
    let cell = fixture("l3c_cell_spin_throttled.json");

    let (published, printed) = verify(
        &cell,
        "spin",
        "0.5",
        &fixture("l3c_host_collector_delta.json"), // host: the quota BIT (297/301 throttled)
        &[],
    );
    assert!(
        published,
        "the collector's REAL output — every key it emits, including the ones the gate does not consume — \
         must parse and PUBLISH an authentic cell. A producer may say MORE than its consumer reads. If \
         this refuses, the gate is fail-closed against its own producer and nothing can ever ship; \
         printed: {printed}"
    );

    let (published, printed) = verify(
        &cell,
        "spin",
        "0.5",
        &fixture("l3c_host_collector_delta_unthrottled.json"), // host: the quota NEVER bit
        &[],
    );
    assert!(
        !published,
        "…and the evidence INSIDE that document must really be CONSULTED. The only difference between \
         this host document and the one above is `nr_throttled` (0 instead of 297). Same cell, same \
         label, opposite verdict — the naive-cell trap must fire from the collector's OWN delta. If this \
         publishes, the gate parsed the document and then ignored what it said; printed: {printed}"
    );
}

/// PROVES (**P0 — THE GATE KILLS ITS OWN CONTROL CELL**): the cpu=2.0 UNTHROTTLED CONTROL publishes, and
/// a CONTAMINATED control is refused. `--label-expect-throttle <yes|no>` pre-registers what the cell is
/// FOR, and the gate refuses a CONTRADICTION — symmetrically.
///
/// The bug this closes, verified against the built binary: the naive-cell trap refuses ANY spin cell that
/// recorded zero throttling. But **cpu=2.0 IS the unthrottled control** — it was added to the matrix
/// deliberately so that it would NOT throttle, because it is the only thing that separates VENUE cost
/// (the container itself) from QUOTA cost (the CFS limit). Every 2.0-CPU spin cell would have died, and
/// with them the control that makes the entire matrix interpretable. The safety check ate the experiment.
///
/// The fix makes the gate STRONGER, not weaker, because it is symmetric:
///  * `expect=yes` + zero throttling ⇒ REFUSE. The naive-cell trap: the quota never bit, the cell proves
///    nothing, and its curve looks perfectly plausible.
///  * `expect=no` + throttling observed ⇒ REFUSE. **The control was CONTAMINATED.** Something throttled a
///    cell that was supposed to be free to run, so it is not a control — and using it to subtract venue
///    cost from quota cost would silently corrupt every comparison in the matrix. This direction is new,
///    and it is the one nobody would have thought to add.
///  * agreement ⇒ PUBLISH.
///
/// ANTI-FAKE: all three arms use the SAME 2.0-CPU cell artifact; only the host evidence and the
/// pre-registered expectation move. A gate that hard-codes "zero throttling is always suspicious" fails
/// the control arm; a gate that hard-codes "2.0 cells are exempt" fails the contaminated arm. Only one
/// that actually compares the expectation against the measurement passes both.
#[test]
fn l3c_verify_publishes_the_unthrottled_control_and_refuses_a_contaminated_one() {
    let control = fixture("l3c_cell_control_2cpu.json");

    // (a) THE CONTROL, doing exactly what a control is for: 2.0 CPU, spin, and it never throttled.
    let (published, printed) = verify(
        &control,
        "spin",
        "2.0",
        &fixture("l3c_host_control_2cpu_clean.json"),
        &["--label-expect-throttle", "no"],
    );
    assert!(
        published,
        "THE UNTHROTTLED CONTROL MUST PUBLISH. cpu=2.0 exists precisely so it will NOT throttle — it is \
         what separates VENUE cost from QUOTA cost, and without it the matrix cannot be interpreted at \
         all. Today the naive-cell trap refuses every spin cell with zero throttling, so it kills the very \
         control the experiment depends on: the safety check eats the experiment; printed: {printed}"
    );

    // (b) THE CONTAMINATED CONTROL — the new direction. It was supposed to run free; something throttled it.
    let (published, printed) = verify(
        &control,
        "spin",
        "2.0",
        &fixture("l3c_host_control_2cpu_contaminated.json"),
        &["--label-expect-throttle", "no"],
    );
    assert!(
        !published,
        "a CONTAMINATED control must be REFUSED: this cell pre-registered `expect-throttle no`, and the \
         host observed 37 throttled periods. Something took CPU from a cell that was supposed to run \
         free, so it is NOT a control — and subtracting venue cost using it would silently corrupt every \
         comparison in the matrix. A gate that only ever asks `did it throttle when it should have?` \
         never asks the mirror question; printed: {printed}"
    );
    assert!(
        printed.to_lowercase().contains("throttl"),
        "the refusal must NAME the contaminated throttling; printed: {printed}"
    );

    // (c) The naive-cell trap itself, now stated as a pre-registered expectation rather than a guess.
    let (published, printed) = verify(
        &fixture("l3c_cell_unthrottled.json"),
        "spin",
        "0.5",
        &fixture("l3c_host_collector_delta_unthrottled.json"),
        &["--label-expect-throttle", "yes"],
    );
    assert!(
        !published,
        "and the original trap must still fire: a 0.5-CPU spin cell that pre-registered `expect-throttle \
         yes` and recorded ZERO throttling is refused — the quota never bit; printed: {printed}"
    );
}

/// PROVES (**a junk curve is not a measurement**): a cell whose curve elements are not curve points is
/// REFUSED at PARSE — not counted as evidence.
///
/// The security seat made the gate PUBLISH `curve: [null, "not a measurement", {"lol": 1}]`, because the
/// curve was typed `Vec<serde_json::Value>` and "has a measurement" meant `!curve.is_empty()`. Three
/// junk elements counted as three data points and the cell exited 0. Everything else about that cell can
/// be impeccable — real quota, real throttling, right sandbox — and it still contains NO DATA.
///
/// ANTI-FAKE: this fixture is byte-identical to the authentic publishing cell except for the curve, so
/// nothing but the curve can be responsible for the refusal. `!curve.is_empty()` is exactly the check
/// that fails here — length is not a measure of meaning.
#[test]
fn l3c_verify_refuses_a_cell_whose_curve_is_not_a_measurement() {
    let (published, printed) = verify(
        &fixture("l3c_cell_junk_curve.json"),
        "spin",
        "0.5",
        &fixture("l3c_host_collector_delta.json"),
        &[],
    );
    assert!(
        !published,
        "a curve of `[null, \"not a measurement\", {{\"lol\": 1}}]` is not three data points — it is no \
         data at all, and the cell must be REFUSED at parse. A gate whose measurement test is \
         `!curve.is_empty()` counts junk as evidence: length is not a measure of meaning; printed: {printed}"
    );
}

/// PROVES (**`--label-idle none` is a LABEL, not a BYPASS**): the 18 ring/framed/tcp cells have no duty
/// loop, so spin-vs-park is meaningless for them — but every OTHER check must still run at full strength.
///
/// This is the shape of hole that a new enum value quietly opens: `none` is added so the throttle trap
/// can be skipped, and the quota check, the sandbox check and the measurement check get skipped with it,
/// because they all live behind the same match arm. Then a third of the matrix is authenticated by a
/// label that means "don't look".
///
/// ANTI-FAKE, three arms, each a different check:
///  * NO QUOTA ATTACHED under `none` ⇒ still REFUSE (the M5 trap does not care about duty loops);
///  * a SANDBOX MISMATCH under `none` ⇒ still REFUSE (hypothesis (b) needs the sandbox identity of EVERY
///    cell, including the ring cells that isolate the syscall-free control);
///  * an authentic `none` cell ⇒ PUBLISH (otherwise `none` is just a way to refuse everything).
#[test]
fn l3c_verify_treats_label_idle_none_as_a_label_not_a_bypass() {
    let ring = fixture("l3c_cell_ring_no_idle.json");

    let (published, printed) = verify(&ring, "none", "0.5", &fixture("l3c_host_collector_delta.json"), &[]);
    assert!(
        published,
        "an authentic ring cell (no duty loop ⇒ `--label-idle none`) must PUBLISH — the spin-vs-park trap \
         does not apply to a probe that has no duty loop; printed: {printed}"
    );

    let (published, printed) = verify(&ring, "none", "0.5", &fixture("l3c_host_runc_no_quota.json"), &[]);
    assert!(
        !published,
        "`none` must not switch off the QUOTA check: a cell labelled cpu=0.5 whose host cpu.max is `max` \
         has no quota attached (the M5 trap) and must be REFUSED whatever its idle strategy. `none` means \
         `this probe has no duty loop`, not `do not look`; printed: {printed}"
    );

    let (published, printed) = verify(&ring, "none", "0.5", &fixture("l3c_host_runsc_authentic.json"), &[]);
    assert!(
        !published,
        "`none` must not switch off the SANDBOX check either: this cell is labelled runc and the host \
         reports runtime_handler=runsc. Hypothesis (b) is decided by knowing which sandbox ran EVERY cell \
         — including the ring cells, which are the syscall-free control for exactly that comparison; \
         printed: {printed}"
    );
}

/// PROVES (**P2-8 — the coverage hole that hid a fabricated finding**): the second witness is derived from
/// the **HOST's** `usage_usec`, never the pod's — and the gate can tell **"the kernel said ZERO"** from
/// **"the kernel said NOTHING."**
///
/// Two distinct holes, one test:
///
/// **(1) HOST-DERIVED, NEVER POD-SUBSTITUTED.** The in-pod `usage_usec` was read from inside the sandbox,
/// so for a gVisor cell it is the alibi again — and it CANCELS as evidence. The witness must be
/// re-derived from the host's figure. The two fixtures here are rigged so the arithmetic tells them apart:
/// the host's 19 800 000 µs over 55 091 200 iterations derives **359 ns**; the pod's 9 900 000 µs derives
/// **179 ns**. A gate that quietly falls back to the pod's number prints 179 and fails. Nothing but the
/// arithmetic can produce 359 — it cannot be pattern-matched or defaulted into existence.
///
/// **(2) ABSENT ≠ ZERO.** `usage_usec: 0` means the kernel accounted NO CPU to this cgroup across the
/// window — for a SPIN cell that is a screaming anomaly (the loop ran; where did the CPU go?). A MISSING
/// `usage_usec` means the kernel was never asked, or never answered. Collapsing the two — the classic
/// `unwrap_or(0)` — turns "we have no evidence" into "we have evidence of nothing", and the anomaly
/// vanishes into a plausible-looking zero. The `Option<u64>` must survive end to end.
///
/// ANTI-FAKE, and it is deliberately FORMAT-INDEPENDENT: the zero arm and the absent arm differ ONLY in
/// whether `usage_usec` is present. If the gate conflates them, **its output for the two is byte-identical**
/// — and that is exactly what this test asserts cannot happen. It does not care HOW the gate words the
/// distinction, only that it makes one. A gate that cannot tell the two apart has no way to word it.
#[test]
fn the_second_witness_is_host_derived_and_absent_is_not_zero() {
    let cell = fixture("l3c_cell_cadence_witness.json");

    // (1) The witness is derived from the HOST's usage_usec.
    let (_published, printed) = verify(
        &cell,
        "spin",
        "0.5",
        &fixture("l3c_host_cadence_witness.json"),
        &[
            "--label-expect-throttle",
            "yes",
            "--expect-cell",
            "runc-cpu0.5-cadence-spin",
        ],
    );
    assert!(
        printed.contains("359"),
        "the second witness must be derived from the HOST's usage_usec: 19 800 000 µs over 55 091 200 \
         iterations is 359 ns/iteration. Nothing but that arithmetic produces 359 — it cannot be \
         defaulted or pattern-matched into existence; printed: {printed}"
    );
    assert!(
        !printed.contains("179") && !printed.contains("180"),
        "and it must NEVER fall back to the IN-POD usage_usec (9 900 000 µs ⇒ 179 ns). That figure was \
         read from INSIDE the sandbox — for a gVisor cell it is the alibi again, and as evidence it \
         cancels. The in-pod witness is a DISCLOSED CROSS-CHECK and can never be substituted for the \
         host's; printed: {printed}"
    );

    // (2) "The kernel said ZERO" and "the kernel said NOTHING" must not be the same thing.
    let (_p, zero_said) = verify(
        &cell,
        "spin",
        "0.5",
        &fixture("l3c_host_cadence_zero_usage.json"), // usage_usec: 0  — a FACT
        &[
            "--label-expect-throttle",
            "yes",
            "--expect-cell",
            "runc-cpu0.5-cadence-spin",
        ],
    );
    let (_p, nothing_said) = verify(
        &cell,
        "spin",
        "0.5",
        &fixture("l3c_host_cadence_absent_usage.json"), // usage_usec absent — NOT A FACT
        &[
            "--label-expect-throttle",
            "yes",
            "--expect-cell",
            "runc-cpu0.5-cadence-spin",
        ],
    );
    assert_ne!(
        zero_said, nothing_said,
        "ABSENT is not ZERO. `usage_usec: 0` says the kernel accounted NO CPU across the window — for a \
         SPIN cell that is a screaming anomaly (the loop ran; where did the CPU go?). A MISSING \
         `usage_usec` says the kernel was never asked, or never answered. Collapsing them (`unwrap_or(0)`) \
         turns `we have no evidence` into `we have evidence of nothing`, and the anomaly disappears into a \
         plausible zero. The gate's output for these two host documents is IDENTICAL, so it cannot tell \
         them apart.\n\nZERO said:\n{zero_said}\nNOTHING said:\n{nothing_said}"
    );
    assert!(
        !nothing_said.contains("179") && !nothing_said.contains("180"),
        "and when the host says NOTHING, the gate must not quietly substitute the pod's number; \
         printed: {nothing_said}"
    );
}
