#![cfg(unix)]
//! L4.0 — **the venue metric is a physically-authenticated fact, not an operator label (RC8).**
//!
//! This is the Step-2 behavioral suite for the ONE genuinely-new offline piece of the L4.0
//! two-box cross-node RTT floor: the metric-name DERIVATION (`L4.0-FLOOR-DESIGN.md` §3, AC1/AC3/AC4).
//! Every S0/L3 floor to date is single-box; L4.0 measures a TCP round-trip between two `c7g.xlarge`
//! boxes, and the metric that sweep records under (`tcp-crossnode-rt` — the gating floor —
//! vs `tcp-crossaz-rt` — the disclosed arm) MUST be derived from BOTH ends' authenticated IMDS
//! identity `(instance-id, AZ)`, never chosen by a flag. `tcp_metric_for(peer_ip)` today collapses
//! every routable peer into one `tcp-pod2pod-rt` bucket (`tcp.rs::tcp_metric_for` — cited by NAME, not by
//! line, so an insertion upstream cannot silently re-point it; note its BODY still does this, unchanged.
//! What L4.0 changed is that `connect_to_peer` no longer CONSULTS it for a routable peer) — an IP cannot tell same-node
//! from cross-node from cross-AZ, so a routable peer is three physical paths under one label. That is
//! the exact RC8 hazard the design closes: **a label asserted by an unauthenticated instrument.**
//!
//! # The contract these tests IMPOSE on the implementer (Step 3 conforms to it)
//!
//! The exact NAMES are a coordination point (as `tcp_crossing.rs` states for L3.0); the un-fakeable
//! SEMANTICS below are design-mandated. In `conclave_bench::probes::tcp`:
//!
//!   * `pub const TCP_CROSSNODE_METRIC: &str = "tcp-crossnode-rt";` (diff instance, same AZ — GATING)
//!   * `pub const TCP_CROSSAZ_METRIC:   &str = "tcp-crossaz-rt";`   (diff AZ — DISCLOSED)
//!     (`TCP_METRIC` stays `"tcp-loopback-rt"`.)
//!   * `pub enum ImdsField { Present(String), AbsentByConstruction, LookupFailed }` — one IMDS field
//!     as a TAGGED ENUM that NAMES its states (rule 5). NEVER an `Option<String>`: `AbsentByConstruction`
//!     ("loopback — no cross-node identity BY DESIGN") and `LookupFailed` ("the read failed — a hole")
//!     are DIFFERENT FACTS with DIFFERENT outcomes, and an `Option` would collapse both into `None`.
//!     (Derives `Clone`, so a test can put the same identity on both ends.)
//!   * `pub struct VenueIdentity { pub instance_id: ImdsField, pub az: ImdsField }` — one probe end
//!     (derives `Clone`).
//!   * `pub enum VenueRefusal { SameInstance, LookupFailed }` (derives `Debug`) — why a run is REFUSED.
//!   * `pub fn venue_metric(local: &VenueIdentity, peer: &VenueIdentity) -> Result<&'static str, VenueRefusal>`
//!     — the authenticated derivation. `Ok` is one of the three metric literals; `Err` fails closed.
//!     It is TOTAL over the tagged-enum states so the `AbsentByConstruction` vs `LookupFailed`
//!     distinction is a property of the PURE FUNCTION, not of the wiring (that is what makes the
//!     anti-`Option` proof below executable offline, without a cloud pair).
//!
//! # Anti-fake axes (a stub / a prior-layer / an `Option` model / a phantom cannot pass)
//!
//!   1. DIFFERENTIAL (AC1): in ONE run the derivation returns THREE DISTINCT labels on the arms of a
//!      known-different pair (crossnode vs crossaz vs loopback) and REFUSES the degenerate same-box
//!      pair. A stub returning one constant fails the distinctness; a fixture that mislabels fails the
//!      differential (crossnode vs crossaz differ ONLY by AZ). No fixture can catch label infidelity;
//!      a differential control catches it in one call.
//!   2. FOUR-POSITION FAIL-CLOSED (rule 5): a `LookupFailed` in ANY of the four IMDS positions REFUSES,
//!      not defaults to loopback and not a silent same-instance. A stub that ignores that field would
//!      still spell the un-flipped `crossnode`, so only genuinely reading the field passes.
//!   3. ANTI-`Option` COLLAPSE (rule 5, THE load-bearing rule-5 test): a full-`AbsentByConstruction`
//!      end ⇒ `Ok(loopback)` while a full-`LookupFailed` end ⇒ `Err(refuse)`. Both are `(None, None)`
//!      under an `Option<String>` model, so NO `Option`-based function can satisfy both — the pair of
//!      assertions is jointly unsatisfiable unless the states are genuinely distinct.
//!   4. POSITIVE CONTROL (AC3, the free half of rule 3b): the same-instance pair REFUSES — proof the
//!      authenticator can emit "no". An authenticator that always returns a plausible metric fails.
//!   5. DISTINCT-METRIC / NoBaseline PEER-FLOOR posture (AC4): the new floors are DISTINCT metrics
//!      diffed NoBaseline by the REAL `drift-gate`; a crossnode curve fed against the LOOPBACK baseline
//!      is a `MetricMismatch`, so the wire's physics can never be published as a phantom regression of
//!      the loopback floor (the very collapse the RC8 fix exists to prevent).
//!
//! This file was written INTENDED-RED, before `venue_metric` and the L4.0 venue symbols existed — that is
//! the point of Step 2. They SHIPPED at L4.0 (it imports `venue_metric` below), so it is green now; the
//! note is kept in the past tense because the red-first provenance is what makes these assertions a
//! contract rather than a description of whatever the code happened to do.

use std::path::PathBuf;
use std::process::Command;

use conclave_bench::drift::{CurvePoint, Provenance, RunArtifact};
use conclave_bench::probes::tcp::{
    ImdsField, TCP_CROSSAZ_METRIC, TCP_CROSSNODE_METRIC, TCP_METRIC, VenueIdentity, VenueRefusal, venue_metric,
};

// ─── derivation-test helpers (pure, no I/O) ─────────────────────────────────────────────────────────────

/// A read-succeeded IMDS field carrying a concrete value.
fn present(value: &str) -> ImdsField {
    ImdsField::Present(value.to_string())
}

/// One probe end's authenticated identity.
fn end(instance_id: ImdsField, az: ImdsField) -> VenueIdentity {
    VenueIdentity { instance_id, az }
}

/// Assert `venue_metric(local, peer)` yields exactly `expected` (a metric literal), with a message that
/// names what physical path was expected. Also asserts the derivation is ORDER-INDEPENDENT (a venue is
/// the same fact whichever box drives), which kills an implementation that inspects only `local`.
fn assert_metric(local: &VenueIdentity, peer: &VenueIdentity, expected: &str, why: &str) {
    match venue_metric(local, peer) {
        Ok(got) => assert_eq!(got, expected, "{why}"),
        Err(refusal) => panic!("expected Ok({expected:?}) — {why} — but the derivation REFUSED: {refusal:?}"),
    }
    match venue_metric(peer, local) {
        Ok(got) => assert_eq!(
            got, expected,
            "the venue label must be ORDER-INDEPENDENT (the physical path A<->B is the same fact as \
             B<->A); swapping local/peer changed it — the derivation is reading only one end. {why}"
        ),
        Err(refusal) => panic!("expected the swapped order to also yield Ok({expected:?}); REFUSED: {refusal:?}"),
    }
}

// ─── AC1 — the DIFFERENTIAL derivation (the load-bearing RC8 control) ────────────────────────────────────

/// PROVES (**L4.0-AC1**, the differential RC8 control): in ONE run the venue authenticator returns a
/// DIFFERENT, EXACT, authenticated label on each arm of a known-different pair, and REFUSES the
/// degenerate same-box pair. This is the whole design item — the metric follows the PHYSICAL PATH.
///
/// ANTI-FAKE: (a) a stub that returns a single constant fails the pairwise-DISTINCT assertion; (b) a
/// fixture that hard-codes an answer fails the differential — `crossnode` and `crossaz` are fed inputs
/// that differ ONLY in the AZ field, so a derivation that does not actually read+compare the AZ cannot
/// tell them apart; (c) two DIFFERENT instance-id pairs both yield `crossnode`, so the label keys on the
/// DIFFERENCE of the authenticated ids, never on a memorised value; (d) the exact-literal assertions pin
/// the strings the ENVELOPE/`just ci`/baseline filenames will reference, so a rename is caught here.
#[test]
fn venue_metric_returns_a_distinct_authenticated_label_on_each_arm_of_a_known_different_pair() {
    // The three metric literals are DISTINCT and are EXACTLY the strings the campaign commits under —
    // a stub that aliased any two (or renamed one) is caught before any arm runs.
    assert_eq!(TCP_METRIC, "tcp-loopback-rt");
    assert_eq!(TCP_CROSSNODE_METRIC, "tcp-crossnode-rt");
    assert_eq!(TCP_CROSSAZ_METRIC, "tcp-crossaz-rt");
    assert_ne!(TCP_METRIC, TCP_CROSSNODE_METRIC);
    assert_ne!(TCP_CROSSNODE_METRIC, TCP_CROSSAZ_METRIC);
    assert_ne!(TCP_METRIC, TCP_CROSSAZ_METRIC);

    // Arm 1 — SAME instance-id (a "cross-node" floor measured on ONE box): REFUSE. A phantom cell.
    let one_box = end(present("i-0aaa"), present("use1-az1"));
    match venue_metric(&one_box, &one_box.clone()) {
        Err(VenueRefusal::SameInstance) => {}
        other => panic!(
            "a same-instance pair is one physical box — a 'cross-node' RTT there is a phantom and MUST be \
             refused as SameInstance; got {other:?}"
        ),
    }

    // Arm 2 — DIFFERENT instance, SAME AZ ⇒ the GATING cross-node floor. Two different id pairs, so the
    // label keys on the DIFFERENCE, not a hard-coded id.
    assert_metric(
        &end(present("i-0aaa"), present("use1-az1")),
        &end(present("i-0bbb"), present("use1-az1")),
        TCP_CROSSNODE_METRIC,
        "two DIFFERENT instances in the SAME AZ is a same-AZ cross-node round-trip (the gating floor)",
    );
    assert_metric(
        &end(present("i-1ccc"), present("euw2-az3")),
        &end(present("i-1ddd"), present("euw2-az3")),
        TCP_CROSSNODE_METRIC,
        "a second, unrelated same-AZ pair must ALSO be crossnode — the label is a function of the id \
         DIFFERENCE, never of a memorised instance-id value",
    );

    // Arm 3 — DIFFERENT AZ ⇒ the DISCLOSED cross-AZ floor. Differs from Arm 2 ONLY in the AZ field, so a
    // derivation that ignores the AZ would (wrongly) return crossnode and fail here.
    assert_metric(
        &end(present("i-0aaa"), present("use1-az1")),
        &end(present("i-0bbb"), present("use1-az2")),
        TCP_CROSSAZ_METRIC,
        "two instances in DIFFERENT AZs is a cross-AZ round-trip (the disclosed arm) — this input differs \
         from the crossnode arm ONLY in the AZ field",
    );

    // Arm 4 — LOOPBACK venue (no cross-node identity BY DESIGN) ⇒ the committed loopback floor.
    let loopback = end(ImdsField::AbsentByConstruction, ImdsField::AbsentByConstruction);
    assert_metric(
        &loopback,
        &loopback,
        TCP_METRIC,
        "a loopback venue has NO cross-node IMDS identity by construction, so it stays the committed \
         `tcp-loopback-rt` floor's id",
    );
}

// ─── AC1 / rule 5 — a LookupFailed in ANY position fails closed ──────────────────────────────────────────

/// PROVES (**L4.0-AC1 / rule 5**, four-position fail-closed): a `LookupFailed` in ANY of the four IMDS
/// positions (instance-id or AZ, local or peer) REFUSES the run with the `LookupFailed` reason — never a
/// default, never loopback, never a silent same-instance. `absent` != `null` != `0`.
///
/// ANTI-FAKE: the base pair `(i-1, azA)+(i-2, azA)` would derive `crossnode`. Flipping exactly ONE field
/// to `LookupFailed` must flip the outcome to `Err(LookupFailed)`. A stub that ignores that field still
/// reads the three un-flipped fields and spells `crossnode` — so ONLY a derivation that genuinely reads
/// every position passes all four. Asserting the EXACT `LookupFailed` variant (not merely `Err`) rules out
/// a mislabel as `SameInstance`, and asserting it is not `Ok(TCP_METRIC)` rules out the rule-5 disaster of
/// a failed read defaulting to the benign-looking loopback floor.
#[test]
fn a_lookup_failure_in_any_of_the_four_imds_positions_fails_closed() {
    // Position labels for a precise failure message; each replaces exactly one field of the crossnode base.
    let cases: [(&str, VenueIdentity, VenueIdentity); 4] = [
        (
            "local.instance_id",
            end(ImdsField::LookupFailed, present("azA")),
            end(present("i-2"), present("azA")),
        ),
        (
            "local.az",
            end(present("i-1"), ImdsField::LookupFailed),
            end(present("i-2"), present("azA")),
        ),
        (
            "peer.instance_id",
            end(present("i-1"), present("azA")),
            end(ImdsField::LookupFailed, present("azA")),
        ),
        (
            "peer.az",
            end(present("i-1"), present("azA")),
            end(present("i-2"), ImdsField::LookupFailed),
        ),
    ];

    for (position, local, peer) in cases {
        match venue_metric(&local, &peer) {
            Err(VenueRefusal::LookupFailed) => {}
            Ok(metric) => panic!(
                "a LookupFailed at {position} must REFUSE the run (rule 5: a failed instrument read is NOT a \
                 default) — the derivation instead returned Ok({metric:?}); if that is `tcp-loopback-rt` the \
                 failed read silently defaulted to the loopback floor, the exact rule-5 disaster"
            ),
            Err(VenueRefusal::SameInstance) => panic!(
                "a LookupFailed at {position} was mislabelled SameInstance — a read failure is a HOLE, not a \
                 same-box measurement; the reason must name the failed read"
            ),
        }
    }
}

/// PROVES (**L4.0-AC1 / rule 5**, the ANTI-`Option` collapse — the load-bearing rule-5 test): the
/// `AbsentByConstruction` state ("loopback, by design") and the `LookupFailed` state ("the read failed")
/// are DISTINCT FACTS with DISTINCT outcomes, so the evidence field CANNOT be an `Option<String>`.
///
/// ANTI-FAKE: a full-`AbsentByConstruction` end derives `Ok(TCP_METRIC)`; a full-`LookupFailed` end
/// derives `Err(refuse)`. Under an `Option<String>` model BOTH ends present as `(None, None)` — byte for
/// byte the same input — so NO `Option`-based `venue_metric` can return `Ok(loopback)` for one and
/// `Err(refuse)` for the other. This pair of assertions is jointly UNSATISFIABLE by any function of a
/// collapsed `None`, which is precisely why rule 5 forbids the `Option` and mandates the tagged enum. If
/// an implementer models the fact as `Option`, exactly one of these two assertions reds — by construction.
#[test]
fn absent_by_construction_and_lookup_failed_are_distinct_facts_not_a_collapsed_none() {
    // Loopback venue: no cross-node identity BY DESIGN — a legitimate fact ⇒ the loopback floor.
    let by_construction = end(ImdsField::AbsentByConstruction, ImdsField::AbsentByConstruction);
    match venue_metric(&by_construction, &by_construction) {
        Ok(metric) => assert_eq!(
            metric, TCP_METRIC,
            "a fully AbsentByConstruction venue is loopback by design and must derive the committed \
             loopback floor's id"
        ),
        Err(refusal) => panic!(
            "AbsentByConstruction is a legitimate fact (loopback, by design), NOT a failure — it must derive \
             Ok(loopback), but the derivation refused: {refusal:?}. If this refused, AbsentByConstruction and \
             LookupFailed have been collapsed (probably into one `Option::None`)."
        ),
    }

    // Read failed: a HOLE ⇒ REFUSE. Same `(None, None)` shape as loopback under an `Option` model.
    let read_failed = end(ImdsField::LookupFailed, ImdsField::LookupFailed);
    match venue_metric(&read_failed, &read_failed) {
        Err(_) => {}
        Ok(metric) => panic!(
            "a fully LookupFailed venue is an unauthenticated instrument and must REFUSE — it instead \
             derived Ok({metric:?}). Under an `Option<String>` model this end and the loopback end are the \
             identical `(None, None)`, so a green here means the two facts were collapsed and the failed read \
             is masquerading as loopback (rule 5)."
        ),
    }
}

// ─── AC3 — the positive control fires (offline half of rule 3b) ──────────────────────────────────────────

/// PROVES (**L4.0-AC3**, the offline POSITIVE CONTROL — the free half of rule 3b): the venue authenticator
/// can emit "no" — a same-instance pair (both ends on ONE box) is REFUSED with the `SameInstance` reason.
///
/// This is the authenticator's own positive control: a null/quiet instrument is worthless, so before any
/// silence is believed the instrument must be shown to REFUSE something it must refuse. A "cross-node"
/// floor measured on one box is a phantom, and the derivation says so — for $0, no cloud pair needed (the
/// paid smoke's live same-box run is Commit B; the authenticator half is proven here).
///
/// ANTI-FAKE: an authenticator that ALWAYS returns a plausible metric (never refuses) fails here; a stub
/// that returns `crossnode` for any two-end input fails; and asserting the EXACT `SameInstance` variant
/// (not merely `Err`) rules out a refusal that fired for an unrelated reason.
#[test]
fn the_venue_authenticator_refuses_a_same_instance_pair_the_offline_positive_control() {
    let same = end(present("i-0deadbeef"), present("use1-az4"));
    match venue_metric(&same, &same.clone()) {
        Err(VenueRefusal::SameInstance) => {}
        Ok(metric) => panic!(
            "POSITIVE CONTROL: a same-instance pair is ONE physical box — a cross-node RTT there is a \
             phantom and MUST be refused, but the authenticator returned Ok({metric:?}). An authenticator \
             that can never say 'no' cannot authenticate anything (RC8)."
        ),
        Err(VenueRefusal::LookupFailed) => panic!(
            "the same-instance pair was refused for the WRONG reason (LookupFailed) — both fields read \
             successfully and are equal, so the reason must be SameInstance"
        ),
    }
}

// ─── AC4 — NoBaseline PEER-FLOOR posture, through the REAL drift-gate ─────────────────────────────────────

/// A synthetic-but-schema-valid one-point curve artifact for `metric`. Built entirely in code (the
/// mutation-proof lineage): there is no cross-node producer on a laptop, so the offline AC4 posture is
/// proven by feeding a hand-built artifact carrying the NEW metric id to the REAL `drift-gate` consumer.
fn synthetic_artifact(metric: &str, run: &str) -> RunArtifact {
    RunArtifact {
        schema_version: 1,
        metric: metric.to_string(),
        unit: "ns".to_string(),
        valid: true,
        provenance: Provenance {
            harness: "l4-crossnode-venue-test".to_string(),
            environment: "offline-synthetic".to_string(),
            run: run.to_string(),
            env_facts: None,
            instrument_env_facts: None,
        },
        max_throughput_ops_per_sec: 50_000,
        // Identical across the loopback baseline and the crossnode candidate below, so a metric COLLAPSE
        // would produce a WithinBudget PASS — making the MetricMismatch assertion specifically catch the
        // collapse, not some incidental curve difference.
        curve: vec![CurvePoint {
            offered_ops_per_sec: 10_000,
            n: 200,
            min: 100,
            p99: 200,
            p99_9: 300,
            p99_99: 400,
            p99_999: 500,
            max: 600,
        }],
    }
}

/// Write `artifact` to a unique temp path and return it.
fn write_artifact(artifact: &RunArtifact, tag: &str) -> PathBuf {
    let path = std::env::temp_dir().join(format!("conclave-l4-venue-{}-{tag}.json", std::process::id()));
    std::fs::write(&path, serde_json::to_string(artifact).expect("artifact must serialize"))
        .expect("artifact must write");
    path
}

/// PROVES (**L4.0-AC4**, the NoBaseline PEER-FLOOR posture): the new cross-node floors are recognised by
/// the REAL `drift-gate` binary as legitimate NoBaseline peer floors — a candidate with `tcp-crossnode-rt`
/// (or `tcp-crossaz-rt`) and NO `--baseline` exits 0 with the `NoBaseline` verdict. The real D4 drift
/// verdict belongs to the L4.1 LAYER, not to the floor (the L3.0 precedent).
///
/// ANTI-FAKE: this drives the production consumer (`CARGO_BIN_EXE_drift-gate`) end to end, not a
/// reimplementation, and binds the NEW metric constants (so it is compile-RED at HEAD). It asserts BOTH
/// the exit code AND the `NoBaseline` verdict string — a gate that errored on the unknown metric, or that
/// tried to gate the floor against a prior layer, would not print `NoBaseline` and would not exit 0.
#[test]
fn the_crossnode_and_crossaz_floors_are_nobaseline_peer_floors_in_the_real_gate() {
    for (metric, tag) in [
        (TCP_CROSSNODE_METRIC, "crossnode-nb"),
        (TCP_CROSSAZ_METRIC, "crossaz-nb"),
    ] {
        let path = write_artifact(&synthetic_artifact(metric, tag), tag);
        let output = Command::new(env!("CARGO_BIN_EXE_drift-gate"))
            .args(["--candidate", path.to_str().unwrap()])
            .output()
            .expect("drift-gate must be invocable");
        let _ = std::fs::remove_file(&path);

        let stdout = String::from_utf8_lossy(&output.stdout).into_owned();
        let stderr = String::from_utf8_lossy(&output.stderr).into_owned();
        assert!(
            output.status.success(),
            "a {metric} candidate with no --baseline must exit 0 (the NoBaseline peer-floor pass — the real \
             D4 verdict is the L4.1 LAYER's). stdout: {stdout}\nstderr: {stderr}"
        );
        assert!(
            stdout.contains("NoBaseline"),
            "the {metric} floor's co-equal drift oracle is the HONEST NoBaseline pass, not a skipped check — \
             the gate must render the NoBaseline verdict. stdout: {stdout}\nstderr: {stderr}"
        );
    }
}

/// PROVES (**L4.0-AC4**, the DISTINCT-METRIC discriminator — the load-bearing AC4 assertion): a cross-node
/// curve is NEVER diffed against the committed LOOPBACK baseline — the REAL `drift-gate` answers
/// `MetricMismatch`. The differ keys on `metric`; a `tcp-crossnode-rt` curve recorded (or aliased) under
/// the loopback id would be diffed against a baseline measured over a DIFFERENT physical path, publishing
/// the cross-node wire's physics (tens of µs) as a phantom REGRESSION of the loopback floor.
///
/// ANTI-FAKE: the two artifacts carry IDENTICAL curves, so if the implementer COLLAPSED the new metric
/// into the loopback id (`TCP_CROSSNODE_METRIC == TCP_METRIC` — the exact RC8 collapse the derivation
/// exists to prevent), the diff would proceed and PASS `WithinBudget` (exit 0). Requiring exit NON-ZERO
/// and the `MetricMismatch` verdict naming BOTH metric ids reds against that collapse and binds the
/// constants (compile-RED at HEAD).
#[test]
fn a_crossnode_curve_is_never_diffed_against_the_loopback_baseline() {
    let baseline = write_artifact(&synthetic_artifact(TCP_METRIC, "loopback-base"), "loopback-base");
    let candidate = write_artifact(
        &synthetic_artifact(TCP_CROSSNODE_METRIC, "crossnode-cand"),
        "crossnode-cand",
    );

    let output = Command::new(env!("CARGO_BIN_EXE_drift-gate"))
        .args([
            "--baseline",
            baseline.to_str().unwrap(),
            "--candidate",
            candidate.to_str().unwrap(),
        ])
        .output()
        .expect("drift-gate must be invocable");
    let _ = std::fs::remove_file(&baseline);
    let _ = std::fs::remove_file(&candidate);

    let stdout = String::from_utf8_lossy(&output.stdout).into_owned();
    let stderr = String::from_utf8_lossy(&output.stderr).into_owned();
    assert!(
        !output.status.success(),
        "diffing a `tcp-crossnode-rt` candidate against the `tcp-loopback-rt` baseline must FAIL (exit \
         non-zero): they are different physical paths. A zero exit means the two metrics collapsed into one \
         id, so the cross-node wire's physics would be published as a regression of the loopback floor. \
         stdout: {stdout}\nstderr: {stderr}"
    );
    assert!(
        stdout.contains("MetricMismatch") && stdout.contains(TCP_METRIC) && stdout.contains(TCP_CROSSNODE_METRIC),
        "the failure must be a MetricMismatch naming BOTH metric ids ({TCP_METRIC} and \
         {TCP_CROSSNODE_METRIC}) — proving the crossnode floor is a DISTINCT metric the differ refuses to \
         compare with the loopback baseline, never a silent same-metric diff. stdout: {stdout}\nstderr: {stderr}"
    );
}
