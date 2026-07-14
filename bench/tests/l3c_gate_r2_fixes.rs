//! L3.C-3 R2 fix oracles for `l3c-verify`'s GATE LOGIC. Three findings the R2 board reproduced against the
//! built binary, each RED at HEAD for the RIGHT reason (missing behaviour, not a typo):
//!
//!  * **D — FIND-R2-2 `Fact<T>` unknown-key.** `#[serde(deny_unknown_fields)]` is a NO-OP on an adjacently
//!    tagged enum, so a junk sibling key inside a `Fact` wrapper is silently dropped and the cell PUBLISHES.
//!    The design claims "unknown key ⇒ REFUSE"; this pins REFUSE (needs a `deserialize_with` validator).
//!  * **E — Drift L3C-R2-001 idle-binding.** `Cell` has no `idle` field, so a cadence artifact whose MEASURED
//!    idle is `spin`, fed `--label-idle backoff`, is trusted blindly and PUBLISHES. This pins REFUSE on the
//!    mismatch, with a positive control that a MATCHING idle still publishes.
//!  * **F — FIND-R2-1 slack gate.** A backoff/`open` cell whose only throttling sits in the bracket SLACK
//!    (outside the window) still prints an unqualified "★ D13 REFUTATION CANDIDATE ★ … DURING ITS
//!    MEASUREMENT WINDOW" — a FABRICATED refutation, the single most valuable result the campaign can
//!    produce, faked. This pins the downgrade to SLACK-AMBIGUOUS, with a positive control that a
//!    window-INTERNAL throttle STILL prints the refutation (so "never say refutation" is not a way to pass).
//!
//! The inputs are built through the REAL SHARED TYPE (`common/hostfacts.rs`), never as hand-written JSON, so
//! a schema change is a compile error here too.

use std::path::{Path, PathBuf};
use std::process::Command;

use conclave_bench::hostfacts::CgroupCounters;

#[path = "common/hostfacts.rs"]
mod hostfacts;

use hostfacts::{Host, HostFixture, RUNC, throttled, unique_tag, unthrottled};

fn fixture(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures").join(name)
}

/// The COMPLETE production invocation of the gate against a specific host fixture — every flag, every time.
fn verify(
    cell: &Path,
    sandbox: &str,
    cpu_limit: &str,
    idle: &str,
    expect: &str,
    host: &HostFixture,
    of: &Host,
) -> (bool, String) {
    let output = Command::new(env!("CARGO_BIN_EXE_l3c-verify"))
        .args([
            "--cell",
            &cell.to_string_lossy(),
            "--label-sandbox",
            sandbox,
            "--label-cpu-limit",
            cpu_limit,
            "--label-idle",
            idle,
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
        .expect("l3c-verify binary must be invocable");
    (
        output.status.success(),
        format!(
            "{}{}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        ),
    )
}

// ─── D — FIND-R2-2: a junk sibling key INSIDE a `Fact<T>` wrapper must REFUSE ──────────────────────────

/// PROVES (**FIND-R2-2**): a host-facts sample whose `restart_count` Fact wrapper carries a THIRD sibling
/// key (`{"state":"present","value":0,"junk":1}`) is REFUSED — a producer that drifted from the schema fails
/// LOUD, never silently drops the extra field.
///
/// P0 MADE UN-REPEATABLE: `#[serde(deny_unknown_fields)]` is a **no-op on an adjacently tagged enum** (serde
/// limitation). Every nested struct rejects unknown keys; every `Fact<T>` evidence field silently drops a
/// third sibling. This is the R1 `Option`→`Ok(None)` P0 reproduced one level down by the fix for it — and
/// the unit test proves the claim exactly where it holds (a top-level struct) and not where it fails (the
/// Fact wrapper). A false rationale is worse than no check.
///
/// ANTI-FAKE: the ONLY difference from the publishing positive control is the junk key inside the Fact
/// wrapper — it is injected into the REAL producer type's serialized bytes (via the shared builder), so a
/// gate that "handles" the unknown key by ignoring it fails, and only a wrapper-level validator passes.
#[test]
fn a_junk_sibling_key_inside_a_fact_wrapper_is_refused() {
    let of = throttled("runc-cpu0.5-session-spin", "50000 100000");

    // POSITIVE CONTROL: the untouched bytes PUBLISH — so the refusal below is about the junk key alone.
    let clean = HostFixture::new(&unique_tag());
    clean.write(&of);
    let (published, printed) = verify(
        &fixture("l3c_cell_spin_throttled.json"),
        "runc",
        "0.5",
        "spin",
        "yes",
        &clean,
        &of,
    );
    assert!(
        published,
        "POSITIVE CONTROL: the untouched producer bytes must PUBLISH, or the refusal below proves nothing; \
         printed: {printed}"
    );

    // Inject a THIRD sibling key into the `restart_count` Fact wrapper, in the producer's own serialized
    // bytes: {"state":"present","value":0} -> {"state":"present","value":0,"junk":1}.
    let dirty = HostFixture::new(&unique_tag());
    dirty.write_mutated(&of, |value| {
        let fact = value
            .as_object_mut()
            .expect("a HostFacts sample is a JSON object")
            .get_mut("restart_count")
            .expect("restart_count must be PRESENT for this mutation to mean anything")
            .as_object_mut()
            .expect("a Fact<T> serializes as an object {state, value}");
        fact.insert("junk".to_string(), serde_json::json!(1));
    });
    let (published, printed) = verify(
        &fixture("l3c_cell_spin_throttled.json"),
        "runc",
        "0.5",
        "spin",
        "yes",
        &dirty,
        &of,
    );
    assert!(
        !published,
        "a `restart_count` Fact wrapper carrying a THIRD sibling key `junk` must be REFUSED. \
         `#[serde(deny_unknown_fields)]` is a NO-OP on the adjacently tagged `Fact<T>` enum, so today this \
         extra key is silently dropped and the cell publishes — the R1 `Option`→`Ok(None)` P0 reproduced one \
         level down by the fix for it. The design claims `unknown key ⇒ REFUSE`; that claim is only true with \
         a `deserialize_with` validator on the wrapper. An unparseable fact must fail closed exactly like an \
         absent one; printed: {printed}"
    );
}

// ─── E — Drift L3C-R2-001: the artifact's MEASURED idle must bind to `--label-idle` ────────────────────

/// PROVES (**Drift L3C-R2-001**): a cadence artifact whose MEASURED `idle` is `spin`, verified with
/// `--label-idle backoff`, is REFUSED — the operator's idle label is bound to what the run actually did, not
/// trusted blindly.
///
/// P0 MADE UN-REPEATABLE: the artifact carries `"idle": "spin"` (see `l3c_cell_cadence_witness.json`), but
/// `l3c-verify`'s `Cell` struct has NO `idle` field and no `deny_unknown_fields`, so the measured idle is
/// silently discarded and `--label-idle` decides everything. A gVisor/backoff cell mislabelled — or a spin
/// cell relabelled `backoff` to dodge the naive-cell trap via `open` — sails straight through.
///
/// ANTI-FAKE — two arms that a "refuse every idle mismatch by refusing everything" cannot both satisfy:
///  * the artifact idle=spin under `--label-idle backoff` ⇒ REFUSE (RED at HEAD: today it publishes);
///  * the SAME artifact under `--label-idle spin` (matching) ⇒ PUBLISH.
#[test]
fn a_cadence_artifacts_measured_idle_is_bound_to_the_label() {
    let cadence = fixture("l3c_cell_cadence_witness.json"); // measured idle = "spin"

    // (1) MISMATCH: the artifact measured `spin`, the label says `backoff`. Must REFUSE.
    let backoff_host = unthrottled("runc-cpu0.5-cadence-spin", "50000 100000");
    let backoff = HostFixture::new(&unique_tag());
    backoff.write(&backoff_host);
    let (published, printed) = verify(&cadence, "runc", "0.5", "backoff", "open", &backoff, &backoff_host);
    assert!(
        !published,
        "a cadence artifact whose MEASURED idle is `spin` must be REFUSED under `--label-idle backoff`. \
         `l3c-verify`'s `Cell` has no `idle` field, so the artifact's own `\"idle\": \"spin\"` is silently \
         discarded and the label is trusted blindly — a spin cell relabelled `backoff` then gets `open`, \
         which disarms the naive-cell trap. The artifact's measured idle must be bound to the label and a \
         mismatch on a cadence artifact refused; printed: {printed}"
    );
    assert!(
        printed.to_lowercase().contains("idle"),
        "the refusal must NAME the idle mismatch; printed: {printed}"
    );

    // (2) POSITIVE CONTROL: the SAME artifact under the MATCHING label `spin` must PUBLISH (a throttled spin
    //     cell satisfies the naive-cell trap), proving the binding refuses only on MISMATCH, not always.
    let spin_host = throttled("runc-cpu0.5-cadence-spin", "50000 100000");
    let spin = HostFixture::new(&unique_tag());
    spin.write(&spin_host);
    let (published, printed) = verify(&cadence, "runc", "0.5", "spin", "yes", &spin, &spin_host);
    assert!(
        published,
        "…and the SAME cadence artifact under the MATCHING `--label-idle spin` must PUBLISH — the idle binding \
         refuses a CONTRADICTION, not every cell. If this refuses, the binding has become `refuse everything`; \
         printed: {printed}"
    );
}

// ─── F — FIND-R2-1: throttling that sits in the bracket SLACK is not a window refutation ───────────────

/// A backoff cell's host facts with a chosen WINDOWED throttle count. `common/hostfacts.rs` brackets the
/// window with samples 1 s outside it on each side (period 100 ms ⇒ ~20 CFS periods of slack), so a delta of
/// a few throttled periods COULD sit entirely in that slack.
fn backoff_host(nr_throttled: u64) -> Host {
    Host::new(
        "runc-cpu0.5-session-backoff",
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

/// PROVES (**FIND-R2-1**): a backoff/`open` cell whose ENTIRE windowed throttle count is within the
/// bracketing slack does NOT get an unqualified "throttled DURING ITS MEASUREMENT WINDOW" refutation — it is
/// downgraded to SLACK-AMBIGUOUS; while a cell throttled BEYOND the slack STILL gets the refutation.
///
/// P0 MADE UN-REPEATABLE: `check_throttling` fires the refutation NOTE on `delta.nr_throttled > 0` and
/// asserts "throttled DURING ITS MEASUREMENT WINDOW", but the delta spans the whole `[before-sample,
/// after-sample]` bracket — WIDER than the marked window by the slack on each side. Throttling that sits in
/// the slack is thus announced as a window refutation: **a fabricated D13 refutation, the most valuable
/// result the campaign can produce, faked.**
///
/// ANTI-FAKE — the positive control is what makes "downgrade" safe rather than "never disclose": a cell
/// throttled well beyond the slack MUST still print the refutation, so a gate that simply stops printing it
/// fails the second arm.
#[test]
fn slack_only_throttling_is_not_announced_as_a_window_refutation() {
    let cell = fixture("l3c_cell_backoff_throttled.json");

    // (1) SLACK-ONLY: a handful of throttled periods that could all be in the ~20 slack periods.
    let slack_host = backoff_host(5);
    let slack = HostFixture::new(&unique_tag());
    slack.write(&slack_host);
    let (published, printed) = verify(&cell, "runc", "0.5", "backoff", "open", &slack, &slack_host);
    assert!(
        published,
        "a backoff/`open` cell always PUBLISHES (the gate never gates the hypothesis) — this arm is about the \
         DISCLOSURE, not the verdict; printed: {printed}"
    );
    let low = printed.to_lowercase();
    assert!(
        !low.contains("during its measurement window"),
        "★ FIND-R2-1 ★ — this cell's ONLY throttling (5 periods) can sit entirely in the bracket SLACK (the \
         samples are 1 s outside the marked window on each side, ~20 CFS periods), so the gate must NOT \
         assert it was `throttled DURING ITS MEASUREMENT WINDOW`. That is a FABRICATED D13 REFUTATION built \
         out of non-measurement throttling — the single most valuable result the campaign can produce, faked; \
         printed: {printed}"
    );
    assert!(
        low.contains("slack-ambiguous"),
        "…and the disclosure must be DOWNGRADED to SLACK-AMBIGUOUS when `nr_throttled <= slack_periods`, so \
         the operator sees the throttle happened but cannot be attributed to the window. Compute the slack in \
         CFS periods and say so; printed: {printed}"
    );

    // (2) POSITIVE CONTROL — window-INTERNAL throttling (well beyond the slack) MUST still be the refutation,
    //     or "never say refutation" would be a way to pass arm (1).
    let window_host = backoff_host(214);
    let window = HostFixture::new(&unique_tag());
    window.write(&window_host);
    let (published, printed) = verify(&cell, "runc", "0.5", "backoff", "open", &window, &window_host);
    assert!(
        published,
        "the window-internal backoff cell must PUBLISH under `open`; printed: {printed}"
    );
    let low = printed.to_lowercase();
    assert!(
        low.contains("refutation") && low.contains("during its measurement window"),
        "a backoff cell throttled 214/300 periods — far beyond the ~20 slack periods — IS the D13 refutation, \
         DURING ITS MEASUREMENT WINDOW, and it must be disclosed loudly. This is the positive control that \
         makes the SLACK-AMBIGUOUS downgrade honest rather than a blanket silencing of the refutation; \
         printed: {printed}"
    );
}
