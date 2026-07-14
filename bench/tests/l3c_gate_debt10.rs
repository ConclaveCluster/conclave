//! DEBT-10a — THE SLACK CAP for `l3c-verify`'s window-bracket SLACK gate (R2 disclosure-only P2, a
//! follow-up to FIND-R2-1). RED at HEAD for the RIGHT reason: a missing REFUSE, not a typo.
//!
//! FIND-R2-1 taught the gate to DOWNGRADE a backoff/`open` cell's D13-refutation NOTE to `SLACK-AMBIGUOUS`
//! when the whole windowed throttle count could sit in the bracketing slack (`nr_throttled <= slack_periods`).
//! But `slack_periods` is UN-CAPPED. Under a self-throttling collector (the P1-3 failure this same DEBT round
//! also fixes) the bracketing samples drift FAR from the marks, `slack_periods` inflates without bound, and a
//! GENUINE window-internal refutation of moderate magnitude (say 5 throttled periods) is then LAUNDERED as a
//! disclosed `SLACK-AMBIGUOUS` note on a bracket that never actually bracketed the measurement window. A
//! fabricated D13 non-refutation is exactly as corrosive as a fabricated refutation — both replace evidence
//! with a plausible number nothing is guarding.
//!
//! THE CONTRACT this oracle pins (the implementer picks K, in terms the gate already has — the CFS period
//! from `cpu.max` and/or the sample cadence — with a rationale): **when the total bracket slack exceeds a
//! small bound K CFS periods, the bracket has NOT bracketed the window, so the gate REFUSES the cell — it
//! does NOT publish a SLACK-AMBIGUOUS verdict on an untrustworthy bracket.** K must sit ABOVE the existing
//! `l3c_gate_r2_fixes.rs` slack-ambiguous case (a 20-period bracket that still PUBLISHES) and BELOW this
//! oracle's loose bracket (2000 periods), so both survive.
//!
//! The inputs are built through the REAL SHARED TYPE (`common/hostfacts.rs`) and consumed by the REAL gate
//! binary; only the samples' `sampled_at_unix_ns` is rewritten (to set the slack), so a schema change is a
//! compile error here too.

use std::path::{Path, PathBuf};
use std::process::Command;

use conclave_bench::hostfacts::CgroupCounters;
use serde_json::Value;

#[path = "common/hostfacts.rs"]
mod hostfacts;

use hostfacts::{Host, HostFixture, RUNC, WINDOW_BEGIN_NS, WINDOW_LEN_NS, unique_tag};

/// The CFS period the `"50000 100000"` cpu.max encodes (100 ms), in ns — the unit `slack_periods` divides by.
const PERIOD_NS: u64 = 100_000_000;
/// A LOOSE bracket: 100 s of slack on EACH side ⇒ `2 * 100 s / 100 ms = 2000` CFS periods of slack around a
/// 200-period (20 s) window. A bracket 10× wider than the window it brackets has not bracketed it, and sits
/// unambiguously ABOVE any bound K a reasonable implementer would pick.
const LOOSE_SLACK_NS: u64 = 100 * 1_000_000_000;
/// A TIGHT bracket: 50 ms each side ⇒ `2 * 50 ms / 100 ms = 1` CFS period of slack total — a real ≥10 Hz
/// collector's worst case.
const TIGHT_SLACK_NS: u64 = PERIOD_NS / 2;
/// A small (but non-trivial) tight bracket: 100 ms each side ⇒ 2 CFS periods of slack total.
const SMALL_SLACK_NS: u64 = PERIOD_NS;

fn fixture(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures").join(name)
}

/// The COMPLETE production invocation of the gate against one host fixture. `--label-*` are fixed to a
/// runc/0.5/backoff cell throughout (the only shape the slack gate can fire on: `open` requires `backoff`).
fn verify(cell: &Path, expect: &str, host: &HostFixture, of: &Host) -> (bool, String) {
    let output = Command::new(env!("CARGO_BIN_EXE_l3c-verify"))
        .args([
            "--cell",
            &cell.to_string_lossy(),
            "--label-sandbox",
            "runc",
            "--label-cpu-limit",
            "0.5",
            "--label-idle",
            "backoff",
            "--label-expect-throttle",
            expect,
            "--host-facts",
            &host.facts(of.cell).to_string_lossy(),
            "--window-marks",
            &host.marks().to_string_lossy(),
            "--expect-cell",
            of.cell,
            "--expect-pod-uid",
            of.pod_uid,
        ])
        .output()
        .expect("l3c-verify must be invocable");
    (
        output.status.success(),
        format!(
            "{}{}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        ),
    )
}

/// A runc/0.5 backoff cell whose pod slice throttled `nr_throttled` periods ACROSS the window.
fn backoff_cell(cell: &'static str, nr_throttled: u64) -> Host {
    Host::new(
        cell,
        RUNC,
        "50000 100000",
        CgroupCounters {
            usage_usec: 14_200_000,
            nr_periods: 300,
            nr_throttled,
            throttled_usec: nr_throttled * 40_000,
        },
    )
}

/// A mutator that rewrites EACH sample's `sampled_at_unix_ns` to sit exactly `slack_ns` OUTSIDE the fixed
/// window on its own side, so the bracketing SLACK the gate computes is `2 * slack_ns` (before + after). The
/// counters (and therefore the windowed delta) are untouched — only the bracket's WIDTH changes.
fn reslack(slack_ns: u64) -> impl Fn(&mut Value) {
    move |value: &mut Value| {
        let object = value.as_object_mut().expect("a HostFacts sample is a JSON object");
        let sampled = object["sampled_at_unix_ns"]
            .as_u64()
            .expect("sampled_at_unix_ns is a u64");
        let rewritten = if sampled < WINDOW_BEGIN_NS {
            WINDOW_BEGIN_NS - slack_ns
        } else {
            WINDOW_BEGIN_NS + WINDOW_LEN_NS + slack_ns
        };
        object.insert("sampled_at_unix_ns".to_string(), Value::from(rewritten));
    }
}

/// PROVES (**DEBT-10a**): a backoff/`open` cell whose bracket is LOOSE (2000 CFS periods of slack around a
/// 200-period window) with a moderate window-internal throttle is REFUSED — the gate does NOT publish a
/// `SLACK-AMBIGUOUS` verdict on a bracket that never bracketed the window — while the SAME cell under a TIGHT
/// bracket still PUBLISHES its genuine D13 refutation, and a small-slack cell still PUBLISHES `SLACK-AMBIGUOUS`.
///
/// RED AT HEAD: `slack_periods` is un-capped, so the loose bracket computes `slack_periods = 2000`,
/// `5 <= 2000` ⇒ `SLACK-AMBIGUOUS` NOTE ⇒ exit 0 (PUBLISH). This oracle asserts a clean `l3c-verify: REFUSE`.
///
/// ANTI-FAKE (three arms one shortcut cannot satisfy):
///  * the TIGHT positive control shares the loose arm's cell, fixture and label and differs ONLY in the
///    bracket width, so its PUBLISH proves the accept path works and the loose REFUSE is not a panic (a panic
///    also exits non-zero — pinned via the exact `l3c-verify: REFUSE` marker, absent from a publishing run);
///  * the SMALL-SLACK arm still PUBLISHES `SLACK-AMBIGUOUS`, so a fix that collapses EVERY slack case into a
///    refusal fails it (and would also break the un-editable `l3c_gate_r2_fixes.rs` 20-period arm, forcing
///    K > 20);
///  * the loose bracket carries an HONEST window-internal throttle (5 periods) — the very kind FIND-R2-1's
///    downgrade is supposed to protect — so "downgrade harder" is not a way to pass: only REFUSING the
///    untrustworthy BRACKET is.
#[test]
fn a_loose_bracket_is_refused_never_published_as_slack_ambiguous() {
    let artifact = fixture("l3c_cell_backoff_throttled.json");

    // POSITIVE CONTROL A — a TIGHT bracket (~1 CFS period of slack): 5 throttled periods are BEYOND the
    // slack, so this IS the D13 refutation DURING ITS MEASUREMENT WINDOW ⇒ PUBLISH and say so. The cap must
    // not swallow the healthy case.
    let tight_host = backoff_cell("runc-cpu-slack-tight", 5);
    let tight = HostFixture::new(&unique_tag());
    tight.write_mutated(&tight_host, reslack(TIGHT_SLACK_NS));
    let (published, printed) = verify(&artifact, "open", &tight, &tight_host);
    assert!(
        published,
        "POSITIVE CONTROL: a tight-bracket backoff/`open` cell must PUBLISH (the hypothesis is never gated); \
         printed: {printed}"
    );
    let low = printed.to_lowercase();
    assert!(
        low.contains("refutation") && low.contains("during its measurement window"),
        "POSITIVE CONTROL: with a TIGHT bracket (~1 CFS period of slack) the 5 throttled periods are BEYOND \
         the slack, so this IS the D13 refutation DURING ITS MEASUREMENT WINDOW and must be disclosed loudly. \
         The slack cap must not swallow the genuine refutation; printed: {printed}"
    );

    // POSITIVE CONTROL B — a small-but-tight bracket (2 CFS periods) with slack-only throttling
    // (`1 <= 2`) still discloses SLACK-AMBIGUOUS and PUBLISHES. The cap must REFUSE only a LOOSE bracket, never
    // collapse every slack case into a refusal.
    let small_host = backoff_cell("runc-cpu-slack-small", 1);
    let small = HostFixture::new(&unique_tag());
    small.write_mutated(&small_host, reslack(SMALL_SLACK_NS));
    let (published, printed) = verify(&artifact, "open", &small, &small_host);
    assert!(
        published,
        "a tight small-slack backoff/`open` cell must PUBLISH; printed: {printed}"
    );
    let low = printed.to_lowercase();
    assert!(
        low.contains("slack-ambiguous") && !low.contains("during its measurement window"),
        "with a TIGHT bracket (2 CFS periods of slack) and 1 throttled period (`1 <= 2`), the throttle CANNOT \
         be attributed to the window ⇒ SLACK-AMBIGUOUS, PUBLISHED. The slack cap must NOT turn this trustworthy \
         small-slack case into a refusal (K must sit above it, exactly as it sits above the un-editable \
         20-period arm in l3c_gate_r2_fixes.rs); printed: {printed}"
    );

    // ★ THE FINDING ★ — a LOOSE bracket (2000 CFS periods of slack around a 200-period window) with the SAME
    // moderate window-internal throttle. Today `5 <= 2000` ⇒ a SLACK-AMBIGUOUS NOTE laundered onto a bracket
    // that never bracketed the window. The cap must REFUSE it.
    let loose_host = backoff_cell("runc-cpu-slack-loose", 5);
    let loose = HostFixture::new(&unique_tag());
    loose.write_mutated(&loose_host, reslack(LOOSE_SLACK_NS));
    let (published, printed) = verify(&artifact, "open", &loose, &loose_host);
    let low = printed.to_lowercase();
    assert!(
        !published && low.contains("l3c-verify: refuse"),
        "★ DEBT-10a ★ a bracket whose total slack is 2000 CFS periods around a 200-period (20 s) window has \
         NOT bracketed the measurement window: its 5 throttled periods could sit anywhere in 2000 periods of \
         slack, so a SLACK-AMBIGUOUS note here launders an untrustworthy bracket as a disclosed result — a \
         fabricated D13 non-refutation, exactly as corrosive as a fabricated one. `slack_periods` is UN-CAPPED \
         today, so `5 <= 2000` masks the ambiguity and the cell PUBLISHES. The gate must REFUSE it with a \
         clean `l3c-verify: REFUSE` (never a panic) when the total slack exceeds a small bound K CFS periods \
         (20 < K < 2000). published={published}; printed: {printed}"
    );
}
