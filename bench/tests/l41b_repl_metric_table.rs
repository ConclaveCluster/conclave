#![cfg(unix)]
//! L4.1b **AC5** — the replication metric name is DERIVED from both ends' physically-authenticated venue,
//! never chosen by a flag, and a loopback curve can never be scored against the cross-node floor
//! (`deploy/l4/L4.1b-RIG-DESIGN.md` §F4, §6 AC5).
//!
//! §F4 is an APPLICATION of the frozen D19/RC8 rule, not a new decision: a single fixed metric name is
//! the pre-L4.0 `tcp-pod2pod-rt` collapsed-bucket hazard, and the fix is that BOTH cells' metric ids come
//! out of the already-audited `venue_metric` derivation. This file binds the whole table:
//!
//! | authenticated venue      | cell 1 (`repl_ack_metric`) | cell 2, leader-local commit    | cell 2, QUORUM commit |
//! |--------------------------|----------------------------|--------------------------------|-----------------------|
//! | same instance            | REFUSE (positive control)  | REFUSE                         | REFUSE |
//! | diff instance, same AZ   | `repl-ack-rt`              | `session-tcp-repl-rt`          | `session-tcp-repl-quorum-rt` |
//! | diff instance, diff AZ   | `repl-ack-crossaz-rt`      | REFUSE (`CrossAzUnsupported`)  | REFUSE (`CrossAzUnsupported`) |
//! | any IMDS `LookupFailed`  | REFUSE                     | REFUSE                         | REFUSE |
//! | both ends loopback       | `repl-ack-loopback-rt`     | `session-tcp-repl-loopback-rt` | `session-tcp-repl-quorum-loopback-rt` |
//!
//! ★ THE COMMIT-RULE COLUMN IS L5.0 (round-2 drift finding F3). ★ Cell 2's id has TWO axes, not one: the
//! venue AND the `CommitRule` its composed cluster derives to. Every `--follower-peer` geometry this tree
//! can compose is a 2-member cluster, so the QUORUM column is the one a real child produces and the
//! leader-local column is the name the committed L4.1b baseline wears. Without the second axis a
//! commit-gated re-run would record under that baseline's id, and the launcher's `EXPECT_METRIC` grep —
//! comparing the recorded id against a constant the probe also hard-coded — would print OK.
//!
//! # The contract these tests IMPOSE on the implementer
//!
//! In `conclave_bench::probes::repl`:
//!
//! ```ignore
//! pub const REPL_ACK_METRIC: &str            = "repl-ack-rt";
//! pub const REPL_ACK_LOOPBACK_METRIC: &str   = "repl-ack-loopback-rt";
//! pub const REPL_ACK_CROSSAZ_METRIC: &str    = "repl-ack-crossaz-rt";   // NAME RESERVED (design §F4)
//! pub const SESSION_REPL_METRIC: &str          = "session-tcp-repl-rt";
//! pub const SESSION_REPL_LOOPBACK_METRIC: &str = "session-tcp-repl-loopback-rt";
//! pub const SESSION_REPL_QUORUM_METRIC: &str          = "session-tcp-repl-quorum-rt";
//! pub const SESSION_REPL_QUORUM_LOOPBACK_METRIC: &str = "session-tcp-repl-quorum-loopback-rt";
//!
//! /// Why a repl venue was refused. A NEW error type rather than a new `VenueRefusal` variant: the L4.0
//! /// enum is frozen and matched exhaustively by `l4_crossnode_venue.rs`.
//! #[derive(Debug)]
//! pub enum ReplVenueRefusal { Venue(VenueRefusal), CrossAzUnsupported }
//!
//! pub fn repl_ack_metric(local: &VenueIdentity, peer: &VenueIdentity)
//!     -> Result<&'static str, ReplVenueRefusal>;
//! pub fn session_repl_metric(local: &VenueIdentity, peer: &VenueIdentity, rule: CommitRule)
//!     -> Result<&'static str, ReplVenueRefusal>;   // `rule` added at L5.0 (finding F3)
//! ```
//!
//! Both DERIVE from `venue_metric` — they map an authenticated venue onto the layer's name; they must
//! never re-derive the venue themselves (a second, unaudited authenticator is the RC8 hazard again).
//!
//! # The anti-fake axes
//!
//!  1. **DIFFERENTIAL** — in ONE run each derivation returns THREE DISTINCT labels on the arms of a
//!     known-different pair and REFUSES the degenerate same-box pair. A stub returning one constant fails
//!     distinctness; a mislabelling fixture fails the same-AZ vs cross-AZ arm, which differs ONLY by AZ.
//!  2. **FOUR-POSITION FAIL-CLOSED** (rule 5) — a `LookupFailed` in ANY of the four IMDS fields refuses.
//!  3. **ANTI-`Option` COLLAPSE** (rule 5) — a fully `AbsentByConstruction` pair yields the LOOPBACK name
//!     while a fully `LookupFailed` pair REFUSES. Both are `(None, None)` under an `Option<String>`
//!     model, so no `Option`-based derivation can satisfy both.
//!  4. **NO OPERATOR LABEL** — `floor --probe repl` must reject a `--metric` flag: the label is a derived
//!     PHYSICAL FACT, and a flag that could set it is the RC8 defect itself.
//!  5. **THE MANDATORY NEGATIVE, through the REAL gate** — a loopback artifact diffed against the
//!     committed `tcp-crossnode-rt` floor is REFUSED (`MetricMismatch`), with IDENTICAL curves on both
//!     sides so a metric COLLAPSE would otherwise PASS.
//!
//! This file was written INTENDED-RED, before `conclave_bench::probes::repl` existed. It SHIPPED with
//! L4.1b Commit A; the note is past tense, kept for the red-first provenance.

use std::path::PathBuf;
use std::process::Command;

use conclave_bench::drift::{CurvePoint, Provenance, RunArtifact};
use conclave_bench::probes::repl::{
    CELL2_CONFIGURED_MEMBERS, CommitRule, REPL_ACK_CROSSAZ_METRIC, REPL_ACK_LOOPBACK_METRIC, REPL_ACK_METRIC,
    ReplVenueRefusal, SESSION_REPL_LOOPBACK_METRIC, SESSION_REPL_METRIC, SESSION_REPL_QUORUM_LOOPBACK_METRIC,
    SESSION_REPL_QUORUM_METRIC, repl_ack_metric, session_repl_metric,
};
use conclave_bench::probes::session_tcp::SESSION_TCP_METRIC;
use conclave_bench::probes::tcp::{
    ImdsField, TCP_CROSSAZ_METRIC, TCP_CROSSNODE_METRIC, TCP_METRIC, VenueIdentity, VenueRefusal,
};

// ─── venue fixtures (pure, no I/O) ───────────────────────────────────────────────────────────────────────

/// A read-succeeded IMDS field carrying a concrete value.
fn present(value: &str) -> ImdsField {
    ImdsField::Present(value.to_string())
}

/// One probe end's authenticated identity.
fn end(instance_id: ImdsField, az: ImdsField) -> VenueIdentity {
    VenueIdentity { instance_id, az }
}

/// A loopback end: NO cross-node identity by construction (a fact, not a failed read).
fn loopback_end() -> VenueIdentity {
    end(ImdsField::AbsentByConstruction, ImdsField::AbsentByConstruction)
}

/// Box A of the ratified same-AZ pair.
fn box_a() -> VenueIdentity {
    end(present("i-0aaaa1111"), present("use1-az4"))
}

/// Box B of the ratified same-AZ pair — a DIFFERENT instance in the SAME AZ.
fn box_b_same_az() -> VenueIdentity {
    end(present("i-0bbbb2222"), present("use1-az4"))
}

/// Box B of the cross-AZ arm — differing from [`box_a`] ONLY in the AZ field, so the same-AZ vs cross-AZ
/// arms are a one-variable differential.
fn box_b_other_az() -> VenueIdentity {
    end(present("i-0bbbb2222"), present("use1-az6"))
}

/// Assert a cell derivation yields exactly `expected`, naming the venue on failure.
fn assert_metric(derived: Result<&'static str, ReplVenueRefusal>, expected: &str, cell: &str, venue: &str) {
    match derived {
        Ok(metric) => assert_eq!(
            metric, expected,
            "{cell} on a {venue} venue must record {expected:?}; it derived {metric:?}. The differ keys \
             on `metric`, so a wrong label diffs a curve against a baseline measured over a DIFFERENT \
             physical path"
        ),
        Err(refusal) => panic!("{cell} on a {venue} venue must derive {expected:?}, not refuse: {refusal:?}"),
    }
}

// ─── AC5 — the DERIVED name table, cell by cell ──────────────────────────────────────────────────────────

/// PROVES (**AC5**, the cell-1 differential): `repl_ack_metric` returns THREE DISTINCT labels on the
/// three legitimate venues and REFUSES the degenerate same-instance pair — the label follows the
/// PHYSICAL PATH.
///
/// ANTI-FAKE: the same-AZ and cross-AZ ends differ ONLY in the AZ field, so a derivation that ignored it
/// would spell the same name for both and fail the distinctness assertion; a derivation that always
/// returned a plausible name fails the same-instance refusal (the authenticator's own positive control).
/// Order-independence is asserted too, since a venue A<->B is the same fact as B<->A.
#[test]
fn the_cell_one_repl_ack_metric_is_derived_from_the_authenticated_venue() {
    assert_metric(
        repl_ack_metric(&loopback_end(), &loopback_end()),
        REPL_ACK_LOOPBACK_METRIC,
        "repl_ack_metric",
        "both-ends-loopback",
    );
    assert_metric(
        repl_ack_metric(&box_a(), &box_b_same_az()),
        REPL_ACK_METRIC,
        "repl_ack_metric",
        "diff-instance same-AZ",
    );
    assert_metric(
        repl_ack_metric(&box_b_same_az(), &box_a()),
        REPL_ACK_METRIC,
        "repl_ack_metric",
        "diff-instance same-AZ (REVERSED — the venue is order-independent)",
    );
    assert_metric(
        repl_ack_metric(&box_a(), &box_b_other_az()),
        REPL_ACK_CROSSAZ_METRIC,
        "repl_ack_metric",
        "diff-instance cross-AZ",
    );

    match repl_ack_metric(&box_a(), &box_a()) {
        Err(ReplVenueRefusal::Venue(VenueRefusal::SameInstance)) => {}
        Ok(metric) => panic!(
            "POSITIVE CONTROL: a same-instance pair is ONE physical box — a cross-node replication leg \
             measured there is a phantom and MUST be refused; it derived Ok({metric:?}). A derivation \
             that can never say 'no' authenticates nothing (RC8)"
        ),
        Err(other) => panic!(
            "the same-instance pair must be refused for the SameInstance reason (both fields read fine \
             and are equal); got {other:?}"
        ),
    }
}

/// The commit rule a cell-2 child actually composes, DERIVED the way the probe derives it — never a
/// literal. If `--follower-peer` ever stopped configuring a 2-member cluster, this helper and the probe
/// would move together, which is the point of deriving it in both places from the same named size.
fn quorum_rule() -> CommitRule {
    CommitRule::for_configured_members(CELL2_CONFIGURED_MEMBERS)
}

/// PROVES (**AC5**, the cell-2 differential INCLUDING the ratified cross-AZ refusal): `session_repl_metric`
/// derives the loopback and same-AZ client-edge names, and REFUSES a cross-AZ venue — the design's table
/// row "diff AZ ⇒ child refuses".
///
/// ANTI-FAKE: cell 2's cross-AZ row is the one place the two cells DIVERGE (cell 1 derives a reserved
/// name there, cell 2 refuses), so a single shared mapping used for both cells reds here. The exact
/// refusal variant is asserted, ruling out a refusal that fired for an unrelated reason.
///
/// ★ THE COMMIT RULE IS THE SECOND AXIS (L5.0). ★ Every arm here derives its rule from the configured
/// cluster size rather than naming one, so what is asserted is the id a REAL cell-2 child produces. The
/// leader-local ids are exercised in
/// [`the_commit_rule_decides_the_cell_two_id_so_a_quorum_rerun_cannot_wear_the_committed_name`].
#[test]
fn the_cell_two_session_repl_metric_is_derived_and_refuses_a_cross_az_venue() {
    assert_metric(
        session_repl_metric(&loopback_end(), &loopback_end(), quorum_rule()),
        SESSION_REPL_QUORUM_LOOPBACK_METRIC,
        "session_repl_metric",
        "both-ends-loopback",
    );
    assert_metric(
        session_repl_metric(&box_a(), &box_b_same_az(), quorum_rule()),
        SESSION_REPL_QUORUM_METRIC,
        "session_repl_metric",
        "diff-instance same-AZ",
    );

    match session_repl_metric(&box_a(), &box_b_other_az(), quorum_rule()) {
        Err(ReplVenueRefusal::CrossAzUnsupported) => {}
        Ok(metric) => panic!(
            "the client-edge cell has NO cross-AZ arm at L4.1b (design §F4: 'child refuses'), so a \
             cross-AZ venue must be refused; it derived Ok({metric:?}) — which would publish a cross-AZ \
             client-edge curve against the same-AZ `session-tcp-rt` basis"
        ),
        Err(other) => panic!("the cross-AZ cell-2 refusal must be CrossAzUnsupported; got {other:?}"),
    }

    match session_repl_metric(&box_a(), &box_a(), quorum_rule()) {
        Err(ReplVenueRefusal::Venue(VenueRefusal::SameInstance)) => {}
        other => panic!("a same-instance cell-2 venue must be refused as SameInstance; got {other:?}"),
    }
}

/// PROVES (round-2 drift finding F3 — the COMMIT RULE is part of a cell-2 curve's identity): the same
/// venue derives DIFFERENT ids under the two commit rules, and the rule a real cell-2 child composes is
/// the QUORUM one — so a re-run of the session-repl arm can no longer produce the id the committed
/// leader-local baseline wears.
///
/// # The hazard this closes, worked
///
/// `bench/baselines/session-tcp-repl-rt.json` was recorded at L4.1b under leader-local commit. L5.0 gates
/// every response on a majority ack, so the SAME invocation over the SAME wire now measures a round trip
/// with a replication leg inside it. Before this axis existed the id came from the venue alone, so the
/// re-run wore the old name — and `scripts/measure-cloud-pair.sh`'s `EXPECT_METRIC` grep compared it
/// against a constant the probe ALSO hard-coded, so the cross-check printed OK. A `just record-baseline`
/// / `assemble-baseline` pass would then have overwritten the committed bytes with a different geometry
/// under the same name, corrupting the basis L5.2's own D4 diff is recomposed from.
/// `l5_committed_baselines_untouched.rs` pins the FILE, so it fires only AFTER that overwrite.
///
/// ANTI-FAKE, and this is the load-bearing part: the last assertion derives the rule from
/// `CELL2_CONFIGURED_MEMBERS` exactly as the probe does, rather than asserting `CommitRule::Quorum`
/// directly. A test that named the rule would pass even if the probe's derivation drifted away from the
/// geometry — which is the field infidelity (rule 8) the whole finding is about. The leader-local arms
/// keep a derivation for the committed baseline's name, so that id is still REACHABLE and its meaning
/// stays written down, rather than becoming an orphan string.
#[test]
fn the_commit_rule_decides_the_cell_two_id_so_a_quorum_rerun_cannot_wear_the_committed_name() {
    // Same venue, both rules — the id must differ, or the rule is not an input at all.
    for (venue, local, peer, leader_local, quorum) in [
        (
            "both-ends-loopback",
            loopback_end(),
            loopback_end(),
            SESSION_REPL_LOOPBACK_METRIC,
            SESSION_REPL_QUORUM_LOOPBACK_METRIC,
        ),
        (
            "diff-instance same-AZ",
            box_a(),
            box_b_same_az(),
            SESSION_REPL_METRIC,
            SESSION_REPL_QUORUM_METRIC,
        ),
    ] {
        assert_metric(
            session_repl_metric(&local, &peer, CommitRule::LeaderLocal),
            leader_local,
            "session_repl_metric",
            venue,
        );
        assert_metric(
            session_repl_metric(&local, &peer, CommitRule::Quorum),
            quorum,
            "session_repl_metric",
            venue,
        );
    }

    // And the rule a REAL cell-2 child composes is the quorum one — derived from the configured cluster
    // size, never named. This is what makes the committed leader-local id unreachable by a re-run.
    assert_eq!(
        CommitRule::for_configured_members(CELL2_CONFIGURED_MEMBERS),
        CommitRule::Quorum,
        "a `--follower-peer` child hands `LeaderNode::with_link` ONE link, so it configures \
         {CELL2_CONFIGURED_MEMBERS} members and `k = (n >> 1) + 1 = 2` — its client's response waits for \
         a follower ack. If this ever derived LeaderLocal, a commit-gated curve would again be recorded \
         under `{SESSION_REPL_METRIC}`, whose committed baseline measured a geometry that no longer exists"
    );
    assert_metric(
        session_repl_metric(&box_a(), &box_b_same_az(), quorum_rule()),
        SESSION_REPL_QUORUM_METRIC,
        "session_repl_metric",
        "the geometry a real cell-2 child composes",
    );
}

/// PROVES (**AC5**, rule 5 four-position fail-closed): a `LookupFailed` in ANY of the four IMDS fields
/// REFUSES both cells — a hole never defaults to a label.
///
/// ANTI-FAKE: each case flips exactly ONE field of an otherwise-valid cross-node pair. A derivation that
/// ignored the flipped field would still spell the un-flipped `repl-ack-rt` / `session-tcp-repl-rt`, so
/// only genuinely propagating the failure passes — for all four positions, both cells.
#[test]
fn any_failed_imds_read_refuses_both_repl_cells() {
    let cases: [(&str, VenueIdentity, VenueIdentity); 4] = [
        (
            "local instance-id",
            end(ImdsField::LookupFailed, present("use1-az4")),
            box_b_same_az(),
        ),
        (
            "local az",
            end(present("i-0aaaa1111"), ImdsField::LookupFailed),
            box_b_same_az(),
        ),
        (
            "peer instance-id",
            box_a(),
            end(ImdsField::LookupFailed, present("use1-az4")),
        ),
        ("peer az", box_a(), end(present("i-0bbbb2222"), ImdsField::LookupFailed)),
    ];
    for (position, local, peer) in cases {
        match repl_ack_metric(&local, &peer) {
            Err(ReplVenueRefusal::Venue(VenueRefusal::LookupFailed)) => {}
            other => panic!(
                "a failed IMDS read in the {position} position must REFUSE the ack-leg cell (rule 5: a \
                 hole is never a benign default); got {other:?}"
            ),
        }
        match session_repl_metric(&local, &peer, quorum_rule()) {
            Err(ReplVenueRefusal::Venue(VenueRefusal::LookupFailed)) => {}
            other => panic!(
                "a failed IMDS read in the {position} position must REFUSE the client-edge cell; got \
                 {other:?}"
            ),
        }
    }
}

/// PROVES (**AC5**, THE load-bearing rule-5 test): `AbsentByConstruction` and `LookupFailed` stay
/// DIFFERENT FACTS through the repl derivation — a fully absent-by-construction pair yields the LOOPBACK
/// name, a fully failed-read pair REFUSES.
///
/// ANTI-FAKE: under an `Option<String>` model both ends are the identical `(None, None)`, so the two
/// assertions are JOINTLY UNSATISFIABLE by any derivation that collapsed the states. This re-proves the
/// property for the NEW mapping (which could re-introduce the collapse even though `venue_metric` does
/// not), never by inspecting the type.
#[test]
fn absent_by_construction_and_lookup_failed_do_not_collapse_in_the_repl_derivation() {
    assert_metric(
        repl_ack_metric(&loopback_end(), &loopback_end()),
        REPL_ACK_LOOPBACK_METRIC,
        "repl_ack_metric",
        "fully absent-by-construction (a legitimate loopback FACT)",
    );
    match repl_ack_metric(
        &end(ImdsField::LookupFailed, ImdsField::LookupFailed),
        &end(ImdsField::LookupFailed, ImdsField::LookupFailed),
    ) {
        Err(_) => {}
        Ok(metric) => panic!(
            "a fully LookupFailed pair is an unauthenticated instrument and must REFUSE; it derived \
             Ok({metric:?}). Under an `Option<String>` model this pair and the loopback pair are the \
             identical `(None, None)`, so a green here means the two facts collapsed and a failed read is \
             masquerading as loopback (rule 5)"
        ),
    }
}

/// PROVES (**AC5**, the DISTINCT-METRIC posture): the five repl metric ids are pairwise distinct AND
/// distinct from every metric a committed baseline already carries.
///
/// ANTI-FAKE: this is the compile-time-and-runtime guard against the exact RC8 collapse the derivation
/// exists to prevent — an alias of `repl-ack-rt` onto `tcp-crossnode-rt`, or of the loopback name onto
/// the cross-node one, would make a loopback curve diff beautifully against the 48-86 us wire floor and
/// PASS. The gate-level consequence is asserted by the mandatory negative below.
#[test]
fn the_repl_metric_ids_are_distinct_from_each_other_and_from_every_committed_metric() {
    let repl = [
        REPL_ACK_METRIC,
        REPL_ACK_LOOPBACK_METRIC,
        REPL_ACK_CROSSAZ_METRIC,
        SESSION_REPL_METRIC,
        SESSION_REPL_LOOPBACK_METRIC,
        SESSION_REPL_QUORUM_METRIC,
        SESSION_REPL_QUORUM_LOOPBACK_METRIC,
    ];
    for (i, left) in repl.iter().enumerate() {
        for right in repl.iter().skip(i + 1) {
            assert_ne!(
                left, right,
                "the repl metric ids must be pairwise DISTINCT — two cells or two venues sharing an id \
                 is the collapsed-bucket hazard §F4 exists to close"
            );
        }
        for committed in [TCP_METRIC, TCP_CROSSNODE_METRIC, TCP_CROSSAZ_METRIC, SESSION_TCP_METRIC] {
            assert_ne!(
                *left, committed,
                "a repl LAYER curve must never wear a committed FLOOR/layer id ({committed}): the differ \
                 keys on `metric`, so it would be diffed against a baseline recorded over a different \
                 physical path and either PASS as a phantom or publish the wire's physics as a regression"
            );
        }
    }
    assert_eq!(REPL_ACK_METRIC, "repl-ack-rt");
    assert_eq!(REPL_ACK_LOOPBACK_METRIC, "repl-ack-loopback-rt");
    assert_eq!(REPL_ACK_CROSSAZ_METRIC, "repl-ack-crossaz-rt");
    assert_eq!(SESSION_REPL_METRIC, "session-tcp-repl-rt");
    assert_eq!(SESSION_REPL_LOOPBACK_METRIC, "session-tcp-repl-loopback-rt");
    assert_eq!(SESSION_REPL_QUORUM_METRIC, "session-tcp-repl-quorum-rt");
    assert_eq!(
        SESSION_REPL_QUORUM_LOOPBACK_METRIC,
        "session-tcp-repl-quorum-loopback-rt"
    );
}

// ─── AC5 — the MANDATORY NEGATIVE, through the REAL drift-gate binary ────────────────────────────────────

/// A schema-valid one-point artifact for `metric`. Built in code (there is no cross-node producer on a
/// laptop), so the offline posture is proven by feeding a real artifact to the REAL gate consumer.
fn synthetic_artifact(metric: &str, run: &str) -> RunArtifact {
    RunArtifact {
        schema_version: 1,
        metric: metric.to_string(),
        unit: "ns".to_string(),
        valid: true,
        provenance: Provenance {
            harness: "l41b-repl-metric-table test".to_string(),
            environment: "offline-synthetic".to_string(),
            run: run.to_string(),
            env_facts: None,
            instrument_env_facts: None,
        },
        max_throughput_ops_per_sec: 10_000,
        // IDENTICAL on both sides below, so a metric COLLAPSE would produce a WithinBudget PASS — which
        // makes the MetricMismatch assertion specifically catch the collapse, not a curve difference.
        curve: vec![CurvePoint {
            offered_ops_per_sec: 1_000,
            n: 50_000,
            min: 100,
            p99: 200,
            p99_9: 300,
            p99_99: 400,
            p99_999: 500,
            max: 600,
        }],
    }
}

/// Write `artifact` to a unique temp path.
fn write_artifact(artifact: &RunArtifact, tag: &str) -> PathBuf {
    let path = std::env::temp_dir().join(format!("conclave-l41b-metric-{}-{tag}.json", std::process::id()));
    std::fs::write(&path, serde_json::to_string(artifact).expect("artifact must serialize"))
        .expect("artifact must write");
    path
}

/// PROVES (**AC5, THE MANDATORY NEGATIVE**): a LOOPBACK replication curve diffed against the committed
/// CROSS-NODE floor is REFUSED by the REAL `drift-gate` binary with `MetricMismatch` naming both ids —
/// the free `$0` chain proof's artifact can never be read as a cross-node measurement.
///
/// ANTI-FAKE: the two artifacts carry IDENTICAL curves, so if the loopback name were aliased onto the
/// cross-node one (or onto `repl-ack-rt`), the diff would proceed and PASS `WithinBudget` with exit 0.
/// Requiring exit NON-ZERO plus the `MetricMismatch` verdict naming BOTH ids reds against exactly that
/// collapse. This is the third of the three independent guards of §F4 (distinct name, the gate's
/// unconditional MetricMismatch, the launcher's `EXPECT_METRIC` grep) — driven through the production
/// consumer, not a reimplementation.
#[test]
fn a_loopback_replication_curve_is_refused_against_the_cross_node_floor_by_the_real_gate() {
    for (baseline_metric, candidate_metric, tag) in [
        (TCP_CROSSNODE_METRIC, REPL_ACK_LOOPBACK_METRIC, "crossnode-vs-loopback"),
        (REPL_ACK_METRIC, REPL_ACK_LOOPBACK_METRIC, "replack-vs-loopback"),
    ] {
        let baseline = write_artifact(&synthetic_artifact(baseline_metric, "baseline"), &format!("{tag}-base"));
        let candidate = write_artifact(
            &synthetic_artifact(candidate_metric, "candidate"),
            &format!("{tag}-cand"),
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
            "diffing a {candidate_metric} candidate against a {baseline_metric} baseline must FAIL (exit \
             non-zero): they are different physical paths. A zero exit means the two ids collapsed, so a \
             loopback curve would be scored against the cross-node wire floor and PASS as a phantom. \
             stdout: {stdout}\nstderr: {stderr}"
        );
        assert!(
            stdout.contains("MetricMismatch") && stdout.contains(baseline_metric) && stdout.contains(candidate_metric),
            "the failure must be a MetricMismatch naming BOTH ids ({baseline_metric} and \
             {candidate_metric}) — the differ REFUSING to compare unlike venues, never a silent \
             same-metric diff. stdout: {stdout}\nstderr: {stderr}"
        );
    }
}

/// PROVES (**AC5**, no operator-settable label — the RC8 heart): `floor --probe repl` has NO `--metric`
/// flag; the label is a DERIVED physical fact.
///
/// ANTI-FAKE: the positive control is in the same test — `--probe repl` with a KNOWN-GOOD flag set must
/// NOT be rejected as an unexpected argument, so "rejected" is a claim about a parser that
/// discriminates, not one that rejects everything. A `--metric` flag would be the RC8 defect itself: the
/// label is what a paid campaign publishes, and an operator who could type it could publish a loopback
/// curve as a cross-node one.
#[test]
fn floor_probe_repl_has_no_operator_settable_metric_flag() {
    let bad = Command::new(env!("CARGO_BIN_EXE_floor"))
        .args(["--probe", "repl", "--metric", REPL_ACK_METRIC])
        .output()
        .expect("floor must be invocable");
    let bad_text = format!(
        "{}{}",
        String::from_utf8_lossy(&bad.stdout),
        String::from_utf8_lossy(&bad.stderr)
    );
    assert!(
        bad_text.contains("unexpected argument"),
        "`floor --metric` must be an UNEXPECTED ARGUMENT: the metric a replication sweep records under is \
         DERIVED from both ends' authenticated IMDS identity, never from a flag an operator could set \
         (design §F4 / RC8). Got:\n{bad_text}"
    );

    // POSITIVE CONTROL: a real flag on the same binary is NOT reported unexpected (the parser
    // discriminates), and `repl` is a KNOWN probe (not an unknown-probe rejection in disguise).
    let good = Command::new(env!("CARGO_BIN_EXE_floor"))
        .args(["--probe", "repl", "--peer", "127.0.0.1:1"])
        .output()
        .expect("floor must be invocable");
    let good_text = format!(
        "{}{}",
        String::from_utf8_lossy(&good.stdout),
        String::from_utf8_lossy(&good.stderr)
    );
    assert!(
        !good_text.contains("unexpected argument"),
        "POSITIVE CONTROL: `--peer` is a real flag, so it must NOT be reported unexpected — otherwise the \
         `--metric` assertion above is vacuous (a parser that rejects everything). Got:\n{good_text}"
    );
}
