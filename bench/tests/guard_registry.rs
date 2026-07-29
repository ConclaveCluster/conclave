//! L3.C-3 R2 policy mechanism **M3 — THE GUARD REGISTRY.** Makes CLAUDE.md rule 1b (mechanism deletion) a
//! MECHANISM instead of an exhortation.
//!
//! > The list of tests that MUST survive a schema move already exists — **in prose**, at
//! > `L3C-3-DESIGN-R2.md` ("Tests that MUST survive the schema move"). Prose is not enforced: a reviewer can
//! > delete a guard test and its prose row in two separate commits, or delete the test and forget the row,
//! > and nothing goes red. **A guard you can silently delete is not a guard.**
//!
//! So the list is committed as DATA — `deploy/l3c/guard-registry.json`, one `{test, hazard}` row per guard —
//! and this file asserts (a) every registered guard still EXISTS as a `#[test]` anywhere under
//! `bench/{tests,src}` or `conclave-core/{tests,src}` (the four trees `test_source_dirs` walks — the scope
//! was widened past `bench/tests/` when guards started living in `conclave-core/tests` and in `#[cfg(test)]`
//! modules under `src`),
//! and (b) the registry COVERS every guard the design ratified as must-survive. Deleting a guard now
//! requires deleting its registry row: a diff a reviewer sees, with the HAZARD it was protecting written
//! right next to it.
//!
//! This file was written RED-by-construction, before **`deploy/l3c/guard-registry.json`** existed: the
//! registry was the deliverable. It SHIPPED at L3.C-3 and has grown every slice since (21 rows as of
//! L4.1b). The file stays green only while every named guard is a real `#[test]` — which is the whole
//! mechanism, and the reason the note is kept in the past tense rather than deleted.
//!
//! ANTI-FAKE:
//!  * an empty or partial registry fails arm (b): the registry is held against the DESIGN's ratified list,
//!    not against whatever the suite happens to contain, so it cannot be a mirror of a hollowed-out suite;
//!  * a registry row whose test was deleted fails arm (a) — which is the whole point;
//!  * the `#[test]` check requires the `#[test]` ATTRIBUTE, not merely a function of that name, so renaming a
//!    guard into a plain helper does not satisfy its row.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use serde::Deserialize;

/// One committed guard: the test that must survive, and the hazard it protects against.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct Guard {
    /// The `#[test]` function name that MUST exist anywhere under the four trees `test_source_dirs`
    /// walks: `bench/{tests,src}` and `conclave-core/{tests,src}`.
    test: String,
    /// WHAT deleting this guard would re-open — the load-bearing half of the row, so a deletion diff carries
    /// its own justification-shaped hole.
    hazard: String,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct Registry {
    guards: Vec<Guard>,
}

/// The ratified must-survive list, from TWO sources: the 6 guards `L3C-3-DESIGN-R2.md` ("Tests that MUST
/// survive the schema move") names verbatim, PLUS the 3 load-independent grid-lock safeguards ratified by
/// the flake-fix slice (see the DEBT-11 revision) as a deliberate widening of the registry to must-survive
/// TEST COVERAGE (not just the L3.C measurement guards). The registry is held against THIS list — the
/// ratified contract — so a registry that drops a mandated guard fails, exactly like the matrix manifest is
/// held against the design rather than against the runner. The provenance of each block is stated below;
/// the DEBT-11 rows are NOT in the old design doc and must not be back-fitted into it.
const DESIGN_RATIFIED_MUST_SURVIVE: &[&str] = &[
    "l3c_verify_refuses_a_sandbox_label_that_contradicts_the_host_runtime_handler",
    "l3c_verify_refuses_host_facts_it_cannot_fully_parse",
    "the_gate_consumes_the_collectors_real_output_and_reads_the_evidence_in_it",
    "l3c_verify_publishes_the_unthrottled_control_and_refuses_a_contaminated_one",
    "the_second_witness_is_host_derived_and_absent_is_not_zero",
    "l3c_verify_refuses_any_cell_with_no_host_facts",
    // The three committed-grid LOAD-INDEPENDENT LOCKS. Registered when the DEBT-3 prong-3 revision
    // (2026-07-14) re-pointed every timing-sensitive `floor` E2E test off the committed grid onto a pinned
    // `--rates` anchor: those tests were the only thing that had ever swept the committed ring/log/framed
    // grids, so each grid is now guarded ONLY by its lock. The revision's entire premise is that coverage
    // came back STRONGER — a silently-deletable lock evaporates it and leaves a committed D10 baseline
    // guarded by nothing while `just ci` still looks green. They belong on the DESIGN list, not merely in the
    // registry, or arm (b) is a mirror: without this, a reviewer could delete a lock AND its registry row in
    // one commit and nothing would go red (FIND-5). The widening of this list's scope to "must-survive
    // safeguards" (beyond the L3.C measurement guards) is deliberate and orchestrator-ratified.
    "floor_log_sweeps_the_committed_grid_unchanged_when_rates_is_absent",
    "floor_sweeps_the_committed_grid_unchanged_when_rates_is_absent",
    "floor_framed_sweeps_the_committed_grid_unchanged_when_rates_is_absent",
    // The FOUR MORE committed-grid LOAD-INDEPENDENT LOCKS added when DEBT-13 completed the DEBT-11
    // "adopt the framed pattern REPO-WIDE" claim. Every floor-spawning E2E that asserts success on a real
    // sweep was measured flaking IN-BINARY under load (udp 8/10, tcp 10/10, session 9/10, shm's 2k anchor
    // failing a full `just test` under 6 CPU spinners with a 73 ms end-of-window stall), so each was
    // re-pointed onto the same small-`n` `--rates` anchor ring/log use (44-110 ms of sustain slack, the
    // ratio `0.0204 + 1/n` maximised at small n). Each now depends on the lock below to guard its committed
    // grid; delete a lock and that grid's D10 baseline is guarded by nothing. (`floor_framed` and
    // `l3c_pod2pod_geometry`/`l3c_session_listen` were re-pointed in the same slice: framed's anchor was
    // already off the committed grid so its existing lock still guards it; the two L3.C files pin a SINGLE
    // anchor, never the committed grid, so no lock is lost. `fdatasync`'s committed grid already starts at
    // 25 ops/s — a 92 ms slack — and was measured robust, so it keeps sweeping its grid directly.)
    "floor_udp_sweeps_the_committed_grid_unchanged_when_rates_is_absent",
    "floor_tcp_sweeps_the_committed_grid_unchanged_when_rates_is_absent",
    "floor_session_sweeps_the_committed_grid_unchanged_when_rates_is_absent",
    "floor_shm_sweeps_the_committed_grid_unchanged_when_rates_is_absent",
    // The L4.1b **D21 rule-7 oracle** — the FIRST registered guard that lives in `conclave-core/tests/`
    // rather than `bench/tests/` (see `test_source_dirs`). It is registered because it is the ONLY
    // executable mechanism binding a FROZEN SPEC row to the shipped code: D21 said follower-apply is off
    // the measured ack leg, the code has always said otherwise, and `just ci` was green through the whole
    // divergence. Both L4.1b governance errors (D21 and D22) were the same mechanism — a design-doc
    // inference that travelled into a frozen row as prose with nothing checking it — so this row is what
    // makes the mechanism's removal a reviewable diff instead of a one-line deletion.
    "the_ack_frontier_equals_the_applied_frontier_at_every_byte_prefix",
    // The REMAINING L4.1b guards (FIND-12-3, completed at FIND-14-2). The slice registered SEVEN rows —
    // eight with the cell-2 relay added at FIND-14-2 — and put only ONE on
    // this list, which left the others with just half of rule 1b's protection: registry-only rows can
    // be deleted TOGETHER WITH their row in a single commit and nothing goes red — verbatim the hazard the
    // DEBT-3 block above states as its own reason for existing. Each is the SOLE cover for its property,
    // and each is invisible to every other test in the suite:
    //  * the WILDCARD refusal on `conclave-follower`, the only listener in this tree that applies
    //    attacker-supplied bytes to replicated state (SPEC §7). Deleting the guard left `just ci` fully
    //    green before this test existed.
    //  * the ack's MONOTONICITY clause — the only arm that reds on a rewinding ack, and only because it
    //    keeps the stream going PAST the rewind (a bare rewind is absorbed by the rig's `.max()` clamp).
    //  * the FIFO PRE-TOUCH — deleting it changes no behaviour at all; only a fault-counter measurement
    //    can see the ~0.59 %-of-samples minor faults it puts back on the offer path.
    //  * the three-way `512` warmup bind, whose absence lets the launcher's $0 pre-flight and box A's
    //    own refusal compute different requirements — a burnt paid cell.
    //  * the per-connection LIVENESS bound, the `--follower-peer` geometry refusal, and the cell-2
    //    driver's metric/report relay: each fails only on a real campaign, never in the suite.
    "the_follower_peer_refuses_every_wildcard_listen_address",
    "an_ack_that_rewinds_below_the_observed_durable_frontier_fails_the_link_closed",
    "the_pending_fifo_is_pre_touched_so_the_offer_path_never_faults",
    "the_ratified_floor_warmup_is_the_same_number_in_all_three_places",
    "a_connected_but_silent_leader_fails_the_connection_closed_at_the_idle_deadline",
    "the_follower_peer_flag_is_refused_by_every_geometry_that_would_ignore_it",
    // The seventh property the block above ENUMERATES — "the cell-2 driver's metric/report relay" — which
    // the first pass named and then did not register (FIND-14-2). It is the sole cover for the relay
    // through the REAL binaries: the same loopback invocation recording `session-tcp-repl-loopback-rt`
    // WITH `--follower-peer` and `session-tcp-rt` WITHOUT it, plus the child's `REPL …` report whose
    // `follower_durable > 0` is cell 2's RC8 positive control.
    "the_cell_two_driver_derives_its_metric_and_relays_the_leader_childs_report",
    // The FIVE **L5.0 majority-commit guards** the L5 design ratified as must-survive (claim-register
    // row 11: "`deploy/l3c/guard-registry.json` gains the AC1/AC3/AC5 rows when they land"). They are on
    // THIS list and not only in the registry for the reason the DEBT-3 block above states as its own:
    // a registry-only row can be deleted TOGETHER WITH its test in a single commit and nothing goes red.
    // Each is the sole cover for a property no other test in the tree can see:
    //  * AC1 — the client's response means "held by a MAJORITY". Every other LeaderNode test drives a
    //    follower that acks honestly to completion, so leader-local commit is observationally identical
    //    in all of them; only a peer that WITHHOLDS an ack at a chosen frontier can tell them apart.
    //  * AC3 — the two arms of claim-register row 2's fixed-k oracle. The n=2 arm is the anti-phantom
    //    "remove the majority and the output must change" test; the n=3 kill-BOTH arm is the only place
    //    fixed-k and dynamic-k give OPPOSITE answers (the kill-ONE arm agrees under both, by design).
    //  * AC5 — the ack BOUNDARY check and its JOIN-seeded cursor. A real `FollowerNode` only ever acks
    //    boundaries, so nothing else in the tree can emit the mid-frame or below-JOIN position each
    //    refuses, and deleting either leaves `just ci` fully green.
    "a_client_response_is_withheld_until_a_majority_ack_covers_that_commands_frame",
    "killing_the_only_follower_freezes_the_commit_watermark_and_the_client_stops_being_answered",
    "killing_both_followers_stalls_commit_even_though_the_leader_alone_is_a_majority_of_the_open_links",
    "an_ack_landing_one_byte_off_a_frame_boundary_fails_the_link_closed",
    "an_ack_below_the_position_the_follower_joined_at_is_refused",
    // The L5.0 **DRIFT** guard — the sixth, and the one the first pass put in the registry alone, which is
    // exactly the half-protection the two blocks above each name as their own reason for existing. It is
    // the ONLY executable cover for the read-order claim that justifies REUSING the committed
    // `session-tcp-rt` baseline instead of re-recording it: hoisting the single-member apply frontier
    // above `ingress_poll` is functionally correct, adds a full duty cycle and one extra non-blocking
    // socket poll to EVERY command on the measured path, and leaves `just test` fully green. MEASURED: the
    // mutant reds this test at duty cycle 2. Behaviour guards cannot see it — the responses are all
    // correct, just one cycle late.
    "a_single_member_cluster_answers_in_the_same_cycle_it_appends",
    // The SIX guards protecting the L5.0 BLOCKER fix and the two defects the fix itself opened
    // (FIND-4.6-13). None was registered by the fix rounds that created them, which left the whole
    // liveness repair with only half of rule 1b's protection. Each is the sole cover for its property and
    // each was mutation-proved when it landed:
    //  * the RETENTION half — a stalled majority must not evict the live client it is back-pressuring.
    //    Routing the ABORT back to `IngressActivity::None` reds it at duty cycle 2; nothing else sees it,
    //    because the responses are all correct and merely absent.
    //  * the two RECLAIM halves — a client that HANGS UP while a frame is pinned must still be reaped, on
    //    BOTH ABORT sites. Removing the ABORT-path `fill_recv` reds exactly these two and leaves the
    //    retention arms green: while an ABORT is pinned the node takes no `read()` and (under a stall) no
    //    `write()`, so the peer's FIN is physically unobservable and the connection becomes an immortal
    //    zombie — a duty loop that never returns and a process a supervisor never restarts.
    //  * the CONTRACT — a waiting client survives a stall only by keeping alive, and a silent one is
    //    still closed. It is the only executable statement of a CLIENT-FACING obligation (SPEC §10), and
    //    the negative half is what stops the fix degenerating into "never time out".
    //  * the BUDGET — the back-pressure signal is trusted for exactly `MAX_STALLED_ABORT_CYCLES` and not
    //    one cycle longer. Two-sided: expiring early restores the round-1 eviction, never expiring
    //    restores the zombie.
    //  * the PEER'S CYCLE RATE — an accepted ack that advances nothing reports NO work. Without it a
    //    JOINed peer flooding duplicate acks holds the leader off its D13 idle strategy (observed at ~3
    //    orders of magnitude — an unarchived dev-box observation, magnitude only) and burns the work
    //    budget on its own schedule.
    "a_stalled_majority_never_evicts_the_client_it_is_back_pressuring",
    "a_client_that_hangs_up_while_the_in_flight_cap_pins_its_frame_is_reclaimed",
    "a_client_that_hangs_up_while_a_full_log_pins_its_frame_is_reclaimed",
    "a_waiting_client_survives_a_stall_only_by_keeping_alive",
    "the_back_pressure_signal_is_trusted_for_exactly_the_budget_and_not_one_cycle_longer",
    "a_peer_flooding_non_advancing_acks_reports_no_work_and_cannot_own_the_leaders_cycle_rate",
    // THE SLICE'S OWN DRIFT ORACLE (FIND-7-6), and the last thing anyone would think to protect because
    // it protects everything else. L5.0 records NO new baseline, so its drift oracle is PRESERVATION: the
    // committed files must be byte-identical and the real `ci:` gate invocations must still pass. This
    // file is the SOLE pin on `repl-ack-rt.json` and `session-tcp-repl-rt.json` — the L4.1b table predates
    // both — and therefore the only tripwire on the two bases L5.2's D4 diff is recomposed from. Delete it
    // and `just ci` stays green while nothing guards them.
    "every_committed_baseline_is_byte_untouched_by_the_l5_commit_slice",
    "the_two_bases_the_next_sub_slice_recomposes_carry_their_recorded_figures",
    // ★ THE SCANNER'S OWN COVERAGE — this file's mechanism, guarded by this file's registry. ★ Registered
    // because the round-7 BLOCKER was precisely that `preamble_attrs` had ZERO executable coverage:
    // restoring its old line-based body and deleting the two dead helpers left `fmt --check`,
    // `clippy -D warnings` and every test GREEN, while the wrapped-attribute hole re-opened across all
    // rows above. These four arms are what makes that revert RED — arms 2 and 3 discriminate (measured:
    // both fail against the reverted body), arms 1 and 4 are the invariant controls that keep the pair a
    // differential rather than two assertions, and arm 4 specifically refuses a walk that has become
    // paranoid and calls everything ignored.
    //
    // THE REGRESS STOPS WHERE IT ALREADY STOPPED — this adds no new unguarded thing. Revert the walk and
    // keep these: they red. Delete these and keep their rows: arm (a) reds. Delete both in one diff:
    // nothing — which is the ALREADY-DISCLOSED residual stated at arm (b), not a new one. Registering
    // moves the frontier down one level and leaves the stopping point exactly where it was, stated.
    "the_walk_sees_a_single_line_ignore_above_the_test_attribute",
    "the_walk_sees_a_fmt_wrapped_ignore_above_the_test_attribute",
    "the_walk_sees_a_fmt_wrapped_ignore_between_the_test_attribute_and_the_fn",
    "the_walk_leaves_an_ordinary_guard_unsilenced",
    // The four arms above are PASTED SNAPSHOTS of what `rustfmt` emits, so their generation condition is
    // itself a dependency — and the only one they cannot re-derive for themselves. This guards the CONFIG
    // half of it. Registered with its limit attached rather than its promise: it fires when
    // `rustfmt.toml`'s `max_width` moves, and it does NOT bound the emitted shape — MEASURED, a 119-column
    // input wrapped anyway, so wrapping is not a width threshold and no pin on width can be. Delete it and
    // a width change silently leaves four fixtures testing a form the formatter no longer produces, with
    // the wrapped-attribute coverage above still green and now decorative.
    "the_fixture_width_the_wrapped_shapes_were_generated_under_is_unchanged",
    // ★ THE EDGE FROM THE WALK TO ITS CONSUMER — the four arms above do not cross it. ★ They call
    // `preamble_attrs` directly and prove it can SEE a formatter-wrapped `#[ignore]`; none of them reaches
    // `collect_test_fns`, which is what must ACT on the finding. Delete that routing and every arm above
    // stays green, arm (a) filters all 41 rows against a permanently empty `ignored` set — passing while
    // checking nothing — and the gate is green with the hazard fully re-opened (MEASURED: the mutation
    // reds this arm ALONE, 7 passed / 1 failed). It drives the real collector over a real directory, with
    // a live guard beside the silenced one so it cannot be satisfied by a collector that marks everything
    // ignored.
    "the_collector_routes_a_wrapped_ignore_into_the_ignored_set",
    // The fixture's SHAPE, which every wrapped-attribute arm reads and none of them checked. MEASURED:
    // flattening `FMT_WRAPPED_IGNORE` to one line — a plausible, behaviour-preserving-looking tidy-up —
    // and restoring the old line-based walk left the ENTIRE suite green with the `cargo fmt`-wrapped
    // `#[ignore]` hazard re-opened across every row. Five arms, one edit. "Re-generate, never hand-edit"
    // was the only thing standing between that and a green gate, and an exhortation is exactly what this
    // file argues does not hold.
    "the_wrapped_fixture_still_has_the_shape_the_arms_depend_on",
];

// ★ RATIFICATION PROVENANCE FOR THE L5.0 ROWS (FIND-7-5). ★ This list's own docstring says it is held
// against the DESIGN — that trace is what makes arm (b) an INDEPENDENT check rather than a mirror of the
// suite. `deploy/l5/L5-LAYER-DESIGN.md` claim-register row 11 ratified the AC1/AC3/AC5 rows at authoring
// time; the remaining L5.0 rows above were ratified LATER, by the orchestrator, as each finding landed:
// the six blocker-fix guards and the two preservation guards at Steps 4.6/5/6 of the fix rounds
// (FIND-1-1, FIND-2-3, FIND-4.6-5, FIND-4.6-9, FIND-4.6-13, FIND-7-6), and the read-order guard at the
// round-2 drift seat (F6). Recorded here rather than left implicit, so a reader auditing the design→list
// trace finds every row's authority instead of a gap that looks like a mirror.

/// Every directory a registered guard may live in.
///
/// `bench/tests/` was the whole world while the registry held only measurement-instrument and
/// committed-grid guards. L4.1b registers the **D21 rule-7 oracle**, which necessarily lives in
/// `conclave-core/tests/` — it binds a frozen SPEC row to the RUNTIME crate's own follower, and moving it
/// into `bench/` to satisfy a scanner would put the assertion somewhere its subject is a dependency
/// rather than the code under test. So the scan covers BOTH trees: arm (a) asks "does this guard still
/// exist as a `#[test]`", and that question is about the repo, not about one directory.
fn test_source_dirs() -> Vec<PathBuf> {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    vec![
        root.join("tests"),
        root.join("../conclave-core/tests"),
        // …and the CRATE SOURCES, for `#[cfg(test)]` unit tests. Widened a second time (L4.1b FIND-2-4):
        // some guards can only live beside the code they bind — the box-B peer's liveness bound is a
        // private harness function, and pinning it through the BINARY would mean either a two-minute test
        // or a flag invented purely for testing. A registry that could not see a unit test would silently
        // exclude that whole class from rule 1b's protection.
        root.join("src"),
        root.join("../conclave-core/src"),
    ]
}

fn registry_path() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../deploy/l3c/guard-registry.json")
}

/// Load the committed registry, failing LOUDLY (RED) if it is not there — the registry IS the deliverable.
fn registry() -> Registry {
    let path = registry_path();
    let text = std::fs::read_to_string(&path).unwrap_or_else(|e| {
        panic!(
            "the guard registry {} must be committed: {e}\n\n\
             M3 (CLAUDE.md rule 1b): the `Tests that MUST survive the schema move` list lives ONLY as prose \
             in L3C-3-DESIGN-R2.md, so a guard can be deleted with nothing going red. Commit the list as \
             DATA — an array of {{\"test\": <fn name>, \"hazard\": <what its deletion re-opens>}} — so that \
             deleting a guard REQUIRES deleting its row, a diff a reviewer sees. At minimum it must carry \
             every row in DESIGN_RATIFIED_MUST_SURVIVE.",
            path.display()
        )
    });
    serde_json::from_str(&text).unwrap_or_else(|e| {
        panic!(
            "{} must be an object {{\"guards\":[{{\"test\":…,\"hazard\":…}}]}}: {e}",
            path.display()
        )
    })
}

/// Every `#[test]` function name declared anywhere under `dirs`, and separately every one that is
/// `#[ignore]`d.
///
/// A name qualifies ONLY if the `#[test]` ATTRIBUTE precedes the `fn` (walking back over attribute /
/// doc / blank lines): a plain helper named like a guard does not satisfy a registry row, so a guard
/// cannot be "kept" by demoting it to a no-op function. The SECOND set exists because "exists as a
/// `#[test]`" was not enough — see [`every_registered_guard_still_exists_as_a_test`].
///
/// Takes `dirs` rather than reading [`test_source_dirs`] itself, so a test can drive it over a
/// SYNTHETIC directory.
///
/// ★ WHY THIS SPLIT EXISTS, AND WHY IT IS NOT ANOTHER LINK IN A CHAIN. ★ `ignored` is EMPTY in production
/// by design — no registered guard is supposed to be `#[ignore]`d — so **every consumer of it is vacuous on
/// real input**, and only synthetic input exercises any of them. Each guard added so far moved the
/// injection point one hop down and left the next hop bare: arms 1–4 inject lines into `preamble_attrs`,
/// arm 6 injects a directory into `collect_test_fns`, and the accumulation above them was reachable by
/// nothing — `ignored.clear()` before its return passed every arm while a real registered guard sat
/// silenced by a `cargo fmt`-wrapped attribute. Covering it with a seventh arm would have left the FILTER
/// bare, and so on: whack-a-mole by construction.
///
/// The terminating property is not one arm per link — it is **ONE injection that flows to the assertion**.
/// [`the_collector_routes_a_wrapped_ignore_into_the_ignored_set`] now feeds a synthetic directory in HERE
/// and asserts on what [`silenced_rows`] returns, so a single arm spans collector → accumulation → filter
/// → verdict.
///
/// **And the chain terminates here for a REASON, not a hope — measured, not argued.** The wrapper that used
/// to sit above this function is GONE: both arms now call `collect_from_dirs(&test_source_dirs())` directly.
/// It was kept at first, reduced to a one-line adapter, and MEASURED: `ignored.clear()` inside
/// `collect_from_dirs` reds the spanning arm, but the same mutation inside that adapter did NOT — a small,
/// implausible, but genuinely SILENT hole. Deleting the adapter removes it rather than disclosing it, and
/// what is left beyond this function is only [`test_source_dirs`], whose defects are **fail-closed by
/// construction**: fewer or wrong dirs means a smaller `names`, so
/// [`every_registered_guard_still_exists_as_a_test`] reports registry rows missing, loudly, on the real
/// tree. There is no silent direction left to fail in.
fn collect_from_dirs(dirs: &[PathBuf]) -> (BTreeSet<String>, BTreeSet<String>) {
    let mut names = BTreeSet::new();
    let mut ignored = BTreeSet::new();
    for dir in dirs {
        collect_test_fns(dir, &mut names, &mut ignored);
    }
    (names, ignored)
}

fn collect_test_fns(dir: &Path, names: &mut BTreeSet<String>, ignored: &mut BTreeSet<String>) {
    let entries = std::fs::read_dir(dir).unwrap_or_else(|e| panic!("{} must be readable: {e}", dir.display()));
    for entry in entries {
        let path = entry.expect("dir entry").path();
        if path.is_dir() {
            collect_test_fns(&path, names, ignored);
        } else if path.extension().is_some_and(|ext| ext == "rs") {
            let text =
                std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("{} must be readable: {e}", path.display()));
            let lines: Vec<&str> = text.lines().collect();
            for (index, line) in lines.iter().enumerate() {
                let trimmed = line.trim_start();
                let Some(rest) = trimmed.strip_prefix("fn ") else {
                    continue;
                };
                let name: String = rest.chars().take_while(|c| c.is_alphanumeric() || *c == '_').collect();
                if name.is_empty() {
                    continue;
                }
                let attrs = preamble_attrs(&lines, index);
                if attrs.is_test {
                    if attrs.is_ignored {
                        ignored.insert(name.clone());
                    }
                    names.insert(name);
                }
            }
        }
    }
}

/// What the attribute / doc-comment / blank preamble above `fn_index` declares about that function.
#[derive(Default)]
struct PreambleAttrs {
    /// A `#[test]` attribute precedes the `fn`.
    is_test: bool,
    /// An `ignore` appears in that same preamble.
    ///
    /// Matched as a SUBSTRING of a LOGICAL ATTRIBUTE — the substring part is deliberate and unchanged:
    /// `#[ignore]`, `#[ignore = "…"]` and every `#[cfg_attr(…, ignore)]` are one check rather than an
    /// enumeration, because a source scanner CANNOT be repaired by enumerating shapes — the next shape is
    /// always the one that was not listed. It fails CLOSED: an attribute that merely contains the word (say
    /// a lint name) REFUSES a registered guard loudly, which is fixable in a minute.
    ///
    /// ★ ~~"…a substring of an attribute LINE…"~~ — THAT WAS THE HOLE, and the sentence claiming it
    /// prevented silent holes was asserting the opposite of the truth. ★ The enumeration reasoning was
    /// right and the UNIT was wrong: a physical line is not an attribute. `rustfmt.toml` sets
    /// `max_width = 120`, so `cargo fmt` — the repo's own mandatory formatter — WRAPS a realistic
    /// `#[cfg_attr(…, ignore = "…")]` across lines, and the old upward walk broke on the `)]` before ever
    /// reaching the word. Measured: the guard really was ignored (`1 ignored`) and this file stayed GREEN,
    /// across all 35 rows. Struck rather than deleted, because the next reader needs to know the mechanism
    /// once claimed the guarantee it did not provide.
    is_ignored: bool,
}

/// The net bracket depth a line closes: `+1` per `]`/`)`, `-1` per `[`/`(`. Walking UPWARD, a positive
/// total means we are inside an attribute that has not yet been opened above us.
fn bracket_delta(text: &str) -> i32 {
    text.chars().fold(0i32, |depth, c| match c {
        ']' | ')' => depth + 1,
        '[' | '(' => depth - 1,
        _ => depth,
    })
}

/// Match one WHOLE logical attribute. Never returns early on `#[test]`: `#[ignore]` is equally legal on
/// EITHER side of it, and stopping at whichever sits nearest the `fn` sees only one of them.
fn apply_logical_attr(attrs: &mut PreambleAttrs, attribute: &str) {
    if attribute == "#[test]" {
        attrs.is_test = true;
    }
    if attribute.contains("ignore") {
        attrs.is_ignored = true;
    }
}

/// Scan the whole preamble above `fn_index` in LOGICAL attributes, never physical lines.
///
/// A wrapped attribute is reassembled by bracket balance: walking up, a line that closes more brackets
/// than it opens (`)]`) is the TAIL of a multi-line attribute, and the lines above it are accumulated
/// until the brackets balance. This is the one fix for BOTH symptoms of the old line-based walk — `)]`
/// truncating the search for `ignore` (a silent hole) and `)]` truncating the search for `#[test]` (a
/// guard reported as DELETED when it exists and is merely ignored, which is fail-closed but sends the
/// reader hunting a deletion that never happened).
///
/// RESIDUAL, MEASURED — and the earlier wording named the one case that does NOT fail.
///
/// Bracket counting does not parse string literals. ~~"an attribute whose string holds an unbalanced `(`
/// or `[` (`ignore = "see ("`) miscounts … the walk ends early and the guard is reported missing"~~ —
/// **struck: that example is handled correctly, so the disclosure disproved itself.** A single-line
/// attribute takes the `starts_with("#[")` branch ABOVE, before bracket counting is ever consulted, so it
/// cannot miscount however unbalanced its string is. **A residual stated with a non-example is worse than
/// no residual — the next reader generalises from it, and the disclosure implies it was checked.**
///
/// Measured through this function, all four cells (`is_test` / `is_ignored`):
///
/// | string holds | placement | result |
/// |---|---|---|
/// | unbalanced `(` | single-line attribute | correct — the `#[` branch is taken first |
/// | unbalanced `)` | wrapped, ABOVE `#[test]` | correct |
/// | unbalanced `(` | wrapped, BETWEEN `#[test]` and `fn` | correct — an open bracket self-cancels against the `)]` it is walking through |
/// | **unbalanced `)`** | **wrapped, BETWEEN `#[test]` and `fn`** | ★ **`is_test` LOST** ★ |
///
/// So the failing case needs all three of: a **CLOSE** bracket, inside a **WRAPPED** attribute, placed
/// **BETWEEN** `#[test]` and the `fn`. The excess `)` keeps `pending` above zero past the `#[test]` line,
/// which is then swallowed into the accumulation instead of matched.
///
/// **The consequence is a MISLEADING DIAGNOSIS, never a silent hole.** `is_ignored` was correct in all four
/// cells, so a silenced guard is still caught; what is lost is `is_test`, and the guard is reported as
/// *"a guard was deleted"* when it exists and is merely ignored — the same wrong-reason failure the
/// line-based walk produced. No such attribute exists in the tree, and none of the four cells is a coverage
/// hole. Pinning this with a fifth `#[test]` arm is a one-line addition if it is ever wanted.
fn preamble_attrs(lines: &[&str], fn_index: usize) -> PreambleAttrs {
    let mut attrs = PreambleAttrs::default();
    // Lines of a not-yet-complete logical attribute, collected bottom-up.
    let mut wrapped: Vec<&str> = Vec::new();
    // How many brackets that attribute still needs opened above it before it is whole.
    let mut pending = 0i32;

    for line in lines[..fn_index].iter().rev() {
        let trimmed = line.trim();
        let delta = bracket_delta(trimmed);

        if pending > 0 {
            wrapped.push(trimmed);
            pending += delta;
            if pending <= 0 {
                wrapped.reverse();
                apply_logical_attr(&mut attrs, &wrapped.join(" "));
                wrapped.clear();
                pending = 0;
            }
            continue;
        }

        if trimmed.is_empty() || trimmed.starts_with("//") {
            continue;
        }
        if trimmed.starts_with("#[") || trimmed.starts_with("#![") {
            apply_logical_attr(&mut attrs, trimmed);
            continue;
        }
        if delta > 0 {
            // The TAIL of a wrapped attribute. Start accumulating upward.
            wrapped.push(trimmed);
            pending = delta;
            continue;
        }
        break;
    }

    // An attribute left unterminated at the top of the preamble is malformed source, but match what we
    // have rather than discard it: over-matching refuses a guard loudly, under-matching is the hole above.
    if !wrapped.is_empty() {
        wrapped.reverse();
        apply_logical_attr(&mut attrs, &wrapped.join(" "));
    }
    attrs
}

/// The `cargo fmt`-EMITTED wrapped silencer, pasted verbatim from the formatter's own output.
///
/// ★ NOT HAND-TYPED, AND THAT IS THE ENTIRE POINT. ★ The hazard this file guards is *what the formatter
/// produces*, and only the formatter knows that — a hand-written "wrapped" fixture tests a shape a human
/// imagined. The first proof of the wrapped-attribute fix made exactly that error: three shapes, all typed,
/// all short enough to stay on one line, and the class `rustfmt` actually emits left untested.
///
/// Generated by running `rustfmt --edition 2024` (repo `rustfmt.toml`) over a realistic one-line
/// `#[cfg_attr(any(target_os = …), ignore = "…")]` and pasting the result. **Measured while generating it:
/// the input was 119 columns and `rustfmt` wrapped it anyway** — attribute wrapping triggers BELOW
/// `max_width = 120`, so the hazard is easier to reach than that number suggests.
///
/// RESIDUAL: this is a SNAPSHOT of the formatter's output, and **both halves of that dependency are now
/// MECHANISED rather than exhorted** — [`the_fixture_width_the_wrapped_shapes_were_generated_under_is_unchanged`]
/// fires when the generating CONFIG moves, and
/// [`the_wrapped_fixture_still_has_the_shape_the_arms_depend_on`] fires when this constant loses the SHAPE
/// every arm reads from it. The second was added after a measured near-miss: **flattening this fixture and
/// restoring the old walk left the entire suite green with the hazard re-opened**, because five arms drew
/// their shape from here and none of them checked it. *"Re-generate, never hand-edit"* was the only thing
/// standing between that edit and a green gate, and an exhortation is exactly what this file argues does
/// not hold.
const FMT_WRAPPED_IGNORE: [&str; 4] = [
    "#[cfg_attr(",
    "    any(target_os = \"linux\", target_os = \"macos\"),",
    "    ignore = \"quarantined while the loaded-box race is triaged\"",
    ")]",
];

/// The `max_width` [`FMT_WRAPPED_IGNORE`] was generated under. Changing `rustfmt.toml` changes what the
/// formatter emits, which is the one input those fixtures cannot re-derive for themselves.
const FIXTURE_MAX_WIDTH: &str = "max_width = 120";

/// PROVES (**the fixtures' generation condition is still true**): `rustfmt.toml` still carries the
/// `max_width` the wrapped fixtures were generated under.
///
/// ★ WHY THIS IS A TRIPWIRE AND NOT A COMMENT. ★ [`FMT_WRAPPED_IGNORE`] is a **snapshot** of what `rustfmt`
/// emitted at one configuration. Change the width and the formatter starts producing a different shape,
/// while the pasted fixture keeps passing — a test that still goes green against a form nobody produces any
/// more. That is a smaller cousin of the very defect this file exists to close (a matcher validated against
/// inputs the author chose rather than the ones the toolchain emits), and "state it as a residual" would
/// leave it as something a reader must notice. This campaign has established those do not survive.
///
/// ★ RESIDUAL — AND THIS PIN CLAIMS LESS THAN ITS NAME SUGGESTS. IT BOUNDS THE CONFIG, NEVER THE SHAPE. ★
/// The proof is this file's own measurement: the source line the fixtures were generated from was **119
/// columns**, and `rustfmt` wrapped it **anyway**. So wrapping is not a width threshold, and `max_width`
/// does not determine what gets emitted — a pin on it cannot bound the emitted shape even at a fixed
/// toolchain. Two things slip past: a `rustfmt` whose wrapping STYLE changes at the same width, and any
/// shape change that width never governed in the first place.
///
/// What it DOES buy is real and worth its line: the one trigger a reader would otherwise have to remember
/// fires by itself, and the regeneration instruction arrives at the moment it is needed. Reading it as
/// coverage of the CLASS would be exactly the composition error this file exists to prevent — a mechanism
/// that covers one trigger, displayed as if it covered the set. Re-generate the fixtures (never hand-edit
/// them) if either input moves.
#[test]
fn the_fixture_width_the_wrapped_shapes_were_generated_under_is_unchanged() {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../rustfmt.toml");
    let text = std::fs::read_to_string(&path)
        .unwrap_or_else(|e| panic!("{} must be readable to check the fixture width: {e}", path.display()));
    assert!(
        text.lines().any(|line| line.trim() == FIXTURE_MAX_WIDTH),
        "`rustfmt.toml` no longer carries `{FIXTURE_MAX_WIDTH}`. The `preamble_attrs` fixtures \
         (`FMT_WRAPPED_IGNORE`) are PASTED SNAPSHOTS of what `rustfmt` emitted under that width — change it \
         and the formatter wraps differently, while those fixtures keep passing against a shape it no \
         longer produces. REGENERATE them (run the formatter over a long single-line \
         `#[cfg_attr(…, ignore = \"…\")]` and paste its output; never hand-edit), then update this constant"
    );
}

/// PROVES (**the fixture still has the SHAPE every other arm depends on**): [`FMT_WRAPPED_IGNORE`] is
/// actually wrapped, and its `ignore` is NOT reachable on the line that opens the attribute.
///
/// ★ ONE EDIT TO THE FIXTURE DEFEATED ALL FIVE ARMS AND REINSTATED THE BLOCKER. ★ Measured: flatten the
/// fixture to a single line **and** restore the old line-based `preamble_attrs`, and **every test passes**
/// — the walk arms, the collector-edge arm, arm (a), and the width tripwire (`rustfmt.toml` is untouched,
/// so it has nothing to fire on). The `cargo fmt`-wrapped-`#[ignore]` hazard is fully re-opened across
/// every registry row with the whole gate green. Five arms, one edit, because **all of them draw their
/// shape from this one constant and none of them checked it.**
///
/// It is a PLAUSIBLE maintenance edit, not a contrived one: `[&str; 4]` genuinely looks like an odd way to
/// spell one attribute, *"tidy this into a single string"* is behaviour-preserving for every arm, and it
/// passes review because nothing goes red. The file already said *"re-generate, never hand-edit"* — an
/// **exhortation**, which is the thing this file exists to argue does not hold.
///
/// The second assertion is the load-bearing one: it states, directly, **the exact property that makes arms
/// 2 and 3 discriminate.** A flattened fixture puts `ignore` on a line that starts with `#[`, which the old
/// line-based walk matched — so the arms would pass against the very body they exist to refuse.
#[test]
fn the_wrapped_fixture_still_has_the_shape_the_arms_depend_on() {
    assert!(
        FMT_WRAPPED_IGNORE.len() > 1,
        "`FMT_WRAPPED_IGNORE` is no longer WRAPPED — it is {} line(s). Every wrapped-attribute arm in this \
         file silently becomes a single-line test, and the line-based walk they exist to refuse would pass \
         them. Re-generate the fixture with `rustfmt`; never flatten it by hand",
        FMT_WRAPPED_IGNORE.len()
    );
    assert!(
        !FMT_WRAPPED_IGNORE
            .iter()
            .any(|line| line.contains("ignore") && line.trim_start().starts_with("#[")),
        "`FMT_WRAPPED_IGNORE` now carries `ignore` on the line that OPENS the attribute, so the old \
         line-based walk would find it without ever crossing a `)]`. That is precisely the property arms 2 \
         and 3 rely on to discriminate: with it gone they pass against the buggy body and the \
         wrapped-`#[ignore]` hazard is re-opened across every registry row with nothing red"
    );
}

/// Run [`preamble_attrs`] over `preamble` followed by a `fn` line, and report what the walk saw.
fn walk(preamble: &[&str]) -> PreambleAttrs {
    let mut lines: Vec<&str> = preamble.to_vec();
    lines.push("fn a_registered_guard() {");
    let fn_index = lines.len() - 1;
    preamble_attrs(&lines, fn_index)
}

/// PROVES (**the scanner's own coverage** — arm 1 of 4): the walk sees a bare single-line `#[ignore]`.
///
/// ★ WHY THESE FOUR TESTS EXIST, AND WHAT THEY COVER THAT THE FIVE-ARM DIFFERENTIAL DID NOT. ★ The
/// wrapped-attribute fix was proved by a pre/post differential run in a scratch copy — which established
/// that the fix WORKS and nothing about whether it can be REMOVED. Those are different properties, and the
/// second one had zero executable coverage: `preamble_attrs` has exactly one consumer (the tree scan), the
/// committed tree contains no wrapped attribute, so `bracket_delta` and the accumulation branch were never
/// executed by any test. **Restoring the old line-based body and deleting the two now-dead helpers left
/// `fmt --check`, `clippy -D warnings` and all 524 tests GREEN** — the workflow's own BLOCKER criterion.
/// `preamble_attrs` is a pure function over `&[&str]`, so the coverage costs four plain `#[test]`s.
///
/// Arms 1 and 4 are the INVARIANT controls: they pass against both the old body and the new one, so they
/// cannot be what makes the pair a differential. Arms 2 and 3 are the discrimination — **both RED against
/// the reverted line-based body**, which is the property this set is required to have.
#[test]
fn the_walk_sees_a_single_line_ignore_above_the_test_attribute() {
    let seen = walk(&["#[ignore = \"a bare, hand-written silencer\"]", "#[test]"]);
    assert!(seen.is_test, "a plain `#[test]` immediately above the fn must be seen");
    assert!(
        seen.is_ignored,
        "a single-line `#[ignore]` above `#[test]` must be seen — this is the shape the ORIGINAL proof \
         used, and it is kept as an invariant control rather than as the evidence"
    );
}

/// PROVES (arm 2 of 4 — **the silent hole**): a `cargo fmt`-wrapped `cfg_attr(…, ignore)` ABOVE `#[test]`
/// is seen. Against the line-based body the walk broke on `)]` before reaching the word, the registry
/// stayed GREEN while the guard was genuinely `ignored`, and that was the hole across all 35 rows.
#[test]
fn the_walk_sees_a_fmt_wrapped_ignore_above_the_test_attribute() {
    let mut preamble: Vec<&str> = FMT_WRAPPED_IGNORE.to_vec();
    preamble.push("#[test]");
    let seen = walk(&preamble);
    assert!(
        seen.is_test,
        "the `#[test]` below the wrapped attribute must still be seen"
    );
    assert!(
        seen.is_ignored,
        "a formatter-wrapped `cfg_attr(…, ignore)` above `#[test]` must be seen. Missing it is the SILENT \
         hole: the guard does not run, and the registry reports green across every row"
    );
}

/// PROVES (arm 3 of 4 — **the misleading diagnosis**): a wrapped `cfg_attr(…, ignore)` BETWEEN `#[test]`
/// and the `fn` is seen, with `is_test` INTACT. Against the line-based body the walk broke on `)]` before
/// reaching `#[test]`, so the guard was reported as *deleted* when it existed and was merely ignored —
/// fail-closed, but a guard-of-guards lying about WHY it fired sends the reader hunting a deletion that
/// never happened. `is_test` is asserted precisely because that is the bit the old body lost.
#[test]
fn the_walk_sees_a_fmt_wrapped_ignore_between_the_test_attribute_and_the_fn() {
    let mut preamble: Vec<&str> = vec!["#[test]"];
    preamble.extend_from_slice(&FMT_WRAPPED_IGNORE);
    let seen = walk(&preamble);
    assert!(
        seen.is_test,
        "`#[test]` sits ABOVE the wrapped attribute here, so losing it is what produced the misleading \
         \"a guard was deleted\" diagnosis for a guard that exists"
    );
    assert!(
        seen.is_ignored,
        "a formatter-wrapped `cfg_attr(…, ignore)` between `#[test]` and the `fn` must be seen"
    );
}

/// PROVES (arm 4 of 4 — **the negative control**): an ordinary guard is NOT reported ignored. Without this
/// the set could be satisfied by a walk that became paranoid and called everything ignored, which would
/// refuse all 35 rows and be discovered immediately — but by a red gate rather than by this file.
#[test]
fn the_walk_leaves_an_ordinary_guard_unsilenced() {
    let seen = walk(&["/// PROVES (something a registry row names): …", "#[test]"]);
    assert!(seen.is_test, "a documented `#[test]` must be seen as a test");
    assert!(
        !seen.is_ignored,
        "an ordinary guard with a doc comment must NOT be reported ignored — the arms above must not be \
         passing because the walk says `ignored` to everything"
    );
}

/// PROVES (**the production EDGE, which the four arms above do not touch**): [`collect_test_fns`] — the ONLY
/// consumer of [`preamble_attrs`] — actually ROUTES a wrapped-`ignore` finding into the `ignored` set that
/// arm (a) filters the registry against.
///
/// ★ WHY FOUR ARMS ON THE WALK WERE NOT ENOUGH, AND THIS IS NOT THE ROUND-7 BLOCKER RE-OPENING. ★ Those arms
/// call `preamble_attrs` directly and prove the walk can **SEE** a wrapped `#[ignore]`. Nothing proved the
/// collector **ACTS** on what it sees. Delete the two-line insertion in `collect_test_fns` and: the four arms
/// stay GREEN (they never reach it), arm (a)'s `silenced` check filters 40 rows against a permanently empty
/// set and goes VACUOUS, and the whole gate stays green with the `#[ignore]` hazard fully re-opened. That is
/// FP-9's axis one link down — **the value path materialises through the test's own call while the production
/// path is a no-op** — and it is exactly the argument that produced the four arms, applied to the next edge.
///
/// A landing-time mutation did exercise this chain (delete arm (a) ⇒ RED). **A landing-time mutation is not
/// standing coverage**, which is the whole reason the arms exist rather than a note in a review thread.
///
/// ★ IT SPANS THE WHOLE CHAIN, WHICH IS THE PROPERTY THAT MAKES IT TERMINATE. ★ One injection — a synthetic
/// directory — flows through the REAL [`collect_test_fns`], the REAL [`collect_from_dirs`] accumulation and
/// the REAL [`silenced_rows`] filter, and the assertion is on the filter's verdict. Covering each link with
/// its own arm would leave the next link bare forever; see [`collect_from_dirs`] for why nothing silent
/// remains beyond it.
///
/// The synthetic guards are named after REAL registry rows, read from the registry at run time. That is
/// load-bearing rather than cosmetic: [`silenced_rows`] only returns names the registry contains, so a
/// synthetic name would make it return empty and the assertion would pass against a broken filter.
///
/// Drives the real functions over a real directory — they take `&Path`/`&[PathBuf]`, so no seam is needed
/// and nothing is widened for the test. The scratch root is keyed on the PROCESS ID: a fixture constant
/// collides across parallel tests in one binary, and a process-local counter collides across concurrent
/// `cargo test` runs; only this test writes there, so the pid alone separates both.
#[test]
fn the_collector_routes_a_wrapped_ignore_into_the_ignored_set() {
    let registry = registry();
    assert!(
        registry.guards.len() >= 2,
        "this arm needs two registered rows to name its synthetic guards after"
    );
    let silenced_name = registry.guards[0].test.clone();
    let live_name = registry.guards[1].test.clone();

    let dir = std::env::temp_dir().join(format!("guard-registry-collector-edge-{}", std::process::id()));
    if dir.exists() {
        std::fs::remove_dir_all(&dir).expect("clear a stale scratch root");
    }
    std::fs::create_dir_all(&dir).expect("create the scratch root");

    // One synthetic source: a REGISTERED guard silenced by the FORMATTER-EMITTED wrapped attribute, and a
    // second REGISTERED guard live beside it. The live one is the negative control — without it this arm
    // would also pass against a collector, or a filter, that marked every name silenced.
    let mut source = String::new();
    for line in FMT_WRAPPED_IGNORE {
        source.push_str(line);
        source.push('\n');
    }
    source.push_str(&format!(
        "#[test]\nfn {silenced_name}() {{}}\n\n#[test]\nfn {live_name}() {{}}\n"
    ));
    std::fs::write(dir.join("synthetic_guards.rs"), source).expect("write the synthetic source");

    // THE WHOLE CHAIN, driven by that one injection.
    let (names, ignored) = collect_from_dirs(std::slice::from_ref(&dir));
    let silenced = silenced_rows(&registry, &ignored);
    std::fs::remove_dir_all(&dir).expect("remove the scratch root");

    assert!(
        names.contains(&silenced_name) && names.contains(&live_name),
        "the collector must find both synthetic `#[test]` fns at all — if it found neither, the assertions \
         below would be measuring an empty directory rather than the routing"
    );
    assert!(
        silenced.contains(&silenced_name.as_str()),
        "★ THE CHAIN. ★ `preamble_attrs` reports this guard ignored (the walk arms pin that), but the \
         registered row `{silenced_name}` did NOT come back from `silenced_rows` — so somewhere between the \
         collector, the accumulation and the filter the finding was dropped, arm (a) checks every registry \
         row against a set that can never contain them, and a guard silenced by a formatter-wrapped \
         `cfg_attr` passes the gate while running in no test"
    );
    assert!(
        !silenced.contains(&live_name.as_str()),
        "the negative control: the live registered guard `{live_name}` must NOT come back silenced, or this \
         arm would pass against a collector or filter that marks everything ignored"
    );
}

/// Which REGISTERED guards appear in `ignored` — arm (a)'s verdict, as a pure function of its two inputs.
///
/// Extracted so the collector-edge arm can drive it with an `ignored` set produced by the REAL collector on
/// a synthetic directory, rather than with a set a test built by hand. On the real tree it returns empty by
/// design, which is exactly why it needed an injected input to be exercised at all.
fn silenced_rows<'r>(registry: &'r Registry, ignored: &BTreeSet<String>) -> Vec<&'r str> {
    registry
        .guards
        .iter()
        .map(|guard| guard.test.as_str())
        .filter(|test| ignored.contains(*test))
        .collect()
}

/// PROVES (**M3 arm (a) — mechanism deletion is now a mechanism**): every guard the registry names still
/// exists as a `#[test]` under one of the four trees `test_source_dirs` walks (`bench/{tests,src}`,
/// `conclave-core/{tests,src}`). Delete a guard and its row must go too, or this fails.
#[test]
fn every_registered_guard_still_exists_as_a_test() {
    let registry = registry();
    assert!(
        !registry.guards.is_empty(),
        "the guard registry is EMPTY — a registry that guards nothing guards nothing"
    );
    let (present, ignored) = collect_from_dirs(&test_source_dirs());

    let mut seen: BTreeSet<&str> = BTreeSet::new();
    let mut missing: Vec<String> = Vec::new();
    for guard in &registry.guards {
        assert!(
            !guard.hazard.trim().is_empty(),
            "the guard `{}` has an EMPTY hazard — the whole point of the row is that its deletion diff \
             carries the hazard it re-opens, in words a reviewer reads",
            guard.test
        );
        assert!(
            seen.insert(guard.test.as_str()),
            "the guard `{}` appears twice in the registry — a guard is one row",
            guard.test
        );
        if !present.contains(&guard.test) {
            missing.push(guard.test.clone());
        }
    }
    assert!(
        missing.is_empty(),
        "these registered guards no longer exist as a `#[test]` anywhere under bench/ or conclave-core/ — a guard was deleted \
         WITHOUT deleting its registry row (or was demoted to a non-`#[test]` helper), which is exactly the \
         silent mechanism-deletion M3 exists to make visible:\n  {}",
        missing.join("\n  ")
    );

    // ★ EXISTING AS A `#[test]` IS NOT ENOUGH — AN IGNORED GUARD GUARDS NOTHING. ★ The preamble walk used
    // to treat any `#[...]` as skippable, so `#[ignore]` was crossed on the way to `#[test]` and the row
    // stayed green. That is the registry's own hazard reached one line cheaper than deleting the test: a
    // fix round that cannot make a guard pass adds `#[ignore]`, `just test` goes green, the deletion diff a
    // reviewer would have seen never appears, and `just ci` names no ignored count. It is also the FIRST
    // suppression the workflow lists, which is why it must be the one the mechanism sees.
    let silenced = silenced_rows(&registry, &ignored);
    assert!(
        silenced.is_empty(),
        "these registered guards still EXIST but are `#[ignore]`d, so they run in no gate and protect \
         nothing while their rows still read as live coverage. A guard that cannot be made to pass is a \
         finding, never a suppression — restore it or delete BOTH it and its row, so the hazard the row \
         names travels with the diff:\n  {}",
        silenced.join("\n  ")
    );

    // RESIDUAL, stated rather than implied: this scanner sees ATTRIBUTES, so a guard GUTTED IN ITS BODY
    // while keeping its name and its `#[test]` is still invisible here. No source scan closes that; what
    // does is mutation-proving each guard AT LANDING (every L5.0 row above was), which is why those proofs
    // are recorded in the hazard text rather than left in a review thread.
}

/// The `#[test]`s that ENFORCE the registry — the mechanisms, as opposed to the guards they protect.
///
/// They are checked from arm (b) rather than registered as rows. A ROW for arm (a) would be checked BY arm
/// (a), which is self-referential: it holds only while arm (a) exists, and the hazard is precisely arm (a)
/// ceasing to exist.
const ENFORCEMENT_ARMS: &[&str] = &[
    "every_registered_guard_still_exists_as_a_test",
    "the_registry_covers_every_guard_the_design_ratified_as_must_survive",
];

/// PROVES (**M3 arm (b) — the registry is held against the DESIGN, not the suite**): every guard the design
/// ratified as must-survive is in the registry. Without this, arm (a) is a mirror — a registry that echoes a
/// hollowed-out suite would pass it.
///
/// ALSO PROVES (**the mechanisms' own guard**): both enforcement arms still exist as live `#[test]`s. Arms
/// (a) and (b) enforce every registry row and NOTHING enforced them — deleting arm (a) removed existence
/// and `#[ignore]` checking for all 35 rows with `just test`, `just ci` and `just guardrails` still green.
#[test]
fn the_registry_covers_every_guard_the_design_ratified_as_must_survive() {
    let registry = registry();
    let registered: BTreeSet<&str> = registry.guards.iter().map(|g| g.test.as_str()).collect();

    // The cross-check lives in the OTHER arm on purpose: delete arm (a) and this reds.
    let (present, ignored) = collect_from_dirs(&test_source_dirs());
    for mechanism in ENFORCEMENT_ARMS {
        assert!(
            present.contains(*mechanism),
            "the registry ENFORCEMENT arm `{mechanism}` no longer exists as a `#[test]`. It is not a guard, \
             it is what makes every guard row mean anything: without it a registered test can be deleted \
             and the whole gate stays green. Restore it — and if it is genuinely being replaced, the \
             replacement lands in ENFORCEMENT_ARMS in the SAME diff"
        );
        assert!(
            !ignored.contains(*mechanism),
            "the registry ENFORCEMENT arm `{mechanism}` still exists but is `#[ignore]`d, which is the same \
             hole as deleting it and quieter. An enforcement arm that does not run enforces nothing"
        );
    }
    // RESIDUAL, stated rather than implied — and it is why the two entries above are NOT equal in value.
    // The `every_registered_guard_still_exists_as_a_test` entry is load-bearing: arm (a) is checked by a
    // DIFFERENT test, so deleting arm (a) alone reds here. This test's OWN entry is self-referential and
    // therefore inert against its own deletion — if arm (b) goes, nothing runs to notice. Closing that
    // needs a third party outside both arms, which does not exist and is not worth inventing: deleting
    // BOTH enforcement arms in one diff is a loud, reviewable change, whereas deleting ONE was silent.
    // That asymmetry — one silent hole closed, one loud hole disclosed — is the whole gain here.
    //
    // ★ THE `#[ignore]` HALF IS PROVED AGAINST THE SHAPE `cargo fmt` ACTUALLY EMITS, NOT A BARE `#[ignore]`. ★
    // Its first proof used a hand-written `#[ignore]`, which was insufficient rather than wrong: this check
    // reads `preamble_attrs`, and that walk was once blind to WRAPPED attributes — so the proof exercised
    // the one shape the hole did not cover. Re-measured with arm (a) silenced by a long single-line
    // `cfg_attr` that `rustfmt` (`max_width = 120`) wrapped by itself: PRE-FIX the cross-check DID NOT FIRE
    // and this binary reported GREEN; POST-FIX it reds 3/3 with the enforcement-arm message. The term that
    // makes those two a COMPARISON rather than two measurements is that the harness reported `1 ignored` in
    // BOTH arms — arm (a) was genuinely silenced either way, so the only variable is whether arm (b)
    // noticed. A guard whose strengthening proof lives only in a review thread is not strengthened.

    let mut missing: Vec<&str> = DESIGN_RATIFIED_MUST_SURVIVE
        .iter()
        .copied()
        .filter(|name| !registered.contains(name))
        .collect();
    missing.sort_unstable();
    assert!(
        missing.is_empty(),
        "the guard registry is missing guards L3C-3-DESIGN-R2.md ratified as MUST-SURVIVE. A registry that \
         does not carry the design's own list is a mirror of whatever the suite happens to contain — commit \
         a row (test + hazard) for each:\n  {}",
        missing.join("\n  ")
    );
}
