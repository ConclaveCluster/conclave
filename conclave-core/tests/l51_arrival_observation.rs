//! L5.1 **AC1 — THE ARRIVAL OBSERVATION.** The rung's ROOT FACT, and the file the implementer should read
//! first (SPEC §10 L5.1-AC1; `deploy/l5/L5.1-LAYER-DESIGN.md` §4).
//!
//! ★ THE RULE-5 COLLAPSE THIS FILE EXISTS TO REPAIR. ★ L5.0's security fix made
//! [`FollowerLink::ack_poll`]'s work count follow the STATE CHANGE (`advanced as usize`), closing a
//! peer-controlled cycle-rate channel — necessary and correct — and in doing so it COLLAPSED two facts:
//!
//! | the peer did this | `ack_poll` reports | and L5.1 must be able to tell them apart because |
//! |---|---|---|
//! | heartbeated at a STALE position | **0** | it is ALIVE — a throttled member that must STAY in the quorum bag |
//! | sent NOTHING AT ALL | **0** | it is a candidate for EXCLUSION |
//!
//! `absent` is not `0` (CLAUDE.md rule 5). `FollowerLink`'s entire shipped surface — `new`,
//! `replicate_poll`, `ack_poll`, `follower_durable`, `is_joined`, `is_closed`, and its eight fields —
//! records NOTHING meaning *"a control frame arrived this cycle"*. That observation does not exist and
//! **L5.1 must BUILD it, never infer it.**
//!
//! # ★ THE REQUIRED NEW SURFACE — the AUTHORITATIVE statement for the whole L5.1 suite ★
//!
//! This is the coordination point with the implementer (the L4.0 wire-codec / L5.0 quorum precedent). It is
//! deliberately the SMALLEST surface that makes the six ACs executable; everything else is the
//! implementer's to choose, and no test in this suite asserts on anything below it.
//!
//! ```text
//! // conclave_core::replication
//! impl FollowerLink {
//!     /// How many COMPLETE control frames have ARRIVED from this follower and been consumed since
//!     /// construction — JOIN or ACK, advancing or NOT. Monotone non-decreasing. Distinct from
//!     /// `ack_poll`'s work count BY CONSTRUCTION: the work count follows the STATE CHANGE, this
//!     /// follows the ARRIVAL. Reads no clock (the link stays clock-free; the LEADER owns the clock).
//!     pub fn frames_arrived(&self) -> u64;
//! }
//!
//! impl FollowerNode<C: Clock> {
//!     /// The follower runtime with an INJECTED clock — L5.1 gives the follower its first clock, for
//!     /// the heartbeat interval and for nothing else.
//!     pub fn with_clock(stream: TcpStream, capacity: usize, clock: C) -> std::io::Result<FollowerNode<C>>;
//! }
//!
//! // conclave_core::liveness  (beside DEFAULT_SESSION_TIMEOUT and CLOCK_REFRESH_CYCLES, which are the
//! // two constants of exactly this class, and beside which the AC5 derivation must read them)
//! /// `I` — the follower's heartbeat interval: with no advance for this long, re-send the latest boundary.
//! pub const HEARTBEAT_INTERVAL: Duration;
//! /// `T` — the leader's per-link progress timeout: a link with no ARRIVING FRAMES for this long leaves
//! /// the quorum set.
//! pub const LINK_PROGRESS_TIMEOUT: Duration;
//! ```
//!
//! **A counter, not a timestamp, and that is deliberate.** It keeps the LINK clock-free (D21: the
//! follower-facing state machine reads no clock, so its behaviour stays a pure function of the bytes) and
//! leaves the leader — which already owns an injected [`conclave_core::clock::Clock`] — to stamp the
//! deadline. It also does not force WHERE the timeout lives: an implementation that instead keeps the
//! clock inside the link satisfies every test here unchanged.
//!
//! # RED STATUS
//!
//! ★ COMPILE-RED at HEAD (`FollowerLink::frames_arrived` does not exist) — and a compile error proves
//! NOTHING about behaviour. ★ The BEHAVIOURAL existence proof for this rung lives in
//! `l51_progress_timeout.rs`, which names no new symbol, compiles against the shipped tree, and fails on an
//! ASSERTION. Read the two together: this file pins the observation, that one pins its consequence at the
//! product entry point.
//!
//! # ★ THE MEASURED MUTATION MATRIX FOR THE WHOLE L5.1 SUITE — ONE AUTHORITATIVE COPY, HERE ★
//!
//! Every row below was RUN, not predicted. **Two different kinds of evidence, labelled, because they are
//! not interchangeable:**
//!
//! **(a) SHIPPED-TREE rows** — executed against HEAD `ebc246d`, per-file binaries run directly (`cargo test
//! --all` halts at the first failing target, so a RED file would hide every later one):
//!
//! | file | `#[test]`s | at HEAD |
//! |---|---|---|
//! | `l51_measured_terms.rs` | 4 | 4 GREEN — it binds recorded terms, the kernel's counter identity, and the shipped idle ladder, all of which exist today |
//! | `bench/tests/l51_committed_baselines_untouched.rs` | 4 | 4 GREEN — the AC6 preservation oracle, green before and after |
//! | `l51_progress_timeout.rs` | 6 | 3 GREEN / **3 behaviour-RED** (the exclusion arm; the per-link arm; the guard-registry rows) |
//! | `l51_reanchor.rs` | 5 | 2 GREEN / **1 behaviour-RED** at Step 2 (the genuinely-silent peer is never excluded); **+2 arms added at the Step-4 board** |
//! | `l51_arrival_observation.rs` | 3 | compile-RED, on the missing surface above and NOTHING else |
//! | `l51_heartbeat_arm.rs` | 5 | compile-RED, likewise |
//! | `l51_derivation.rs` | 6 | compile-RED, likewise |
//! | **total** | **33** | at Step 2: **13 GREEN · 4 behaviour-RED · 14 compile-RED** (4+4+3+2 = 13; 3+1 = 4; 3+5+6 = 14). The two AC4 arms added during Step-4 repair take `l51_reanchor.rs` from 3 to 5 |
//!
//! **(b) REFERENCE-CRATE rows** — a THROWAWAY minimal implementation of the surface above, written in the
//! session scratchpad, never shown to the implementer and not a design, deleted after the run. Its only
//! outputs are *"the suite is SATISFIABLE"* (**27/27 GREEN, and 27 is the whole of `conclave-core`, not the
//! whole suite** — see the scope note) and *"20 consecutive repeat passes with zero failures"* (the
//! zero-flake bar). Its `I`/`T` were picked only to satisfy AC5 and are NOT a recommendation.
//!
//! ★ **SCOPE OF THE REFERENCE-CRATE PROOF — 27 of 31, and the missing 4 are named.** ★ The suite is **31**
//! `#[test]`s: **27 in `conclave-core`** (arrival 3 · heartbeat 5 · progress 6 · reanchor 3 · derivation 6 ·
//! measured_terms 4) and **4 in `bench`** (the AC6 file). The arena mirrored `conclave-core` ONLY, so the
//! AC6 four are NOT in the M-series — and that is not laziness, it is that a reference implementation of
//! `conclave-core` **cannot move any of AC6's subjects**: committed baseline BYTES, the real `justfile`
//! recipe, and the real `drift-gate` binary. Mutating it would have proved nothing about them. AC6 gets its
//! own mutation series instead, below, run against the SHIPPED tree where its subjects actually live.
//!
//! **(c) AC6 rows — the A-series, run at HEAD against the real artifacts.** AC6 is this offline slice's
//! CO-EQUAL DRIFT ORACLE, so *"never mutation-proven"* would have been the wrong status for it. Each
//! mutation was applied to the real file, the test binary re-run, and the tree restored and verified byte-
//! identical (`cmp` + `git status`) in the same command:
//!
//! | # | mutation | RED |
//! |---|---|---|
//! | A1 | **PROVENANCE only** (`…-r1` → `…-r2`); every gated number byte-identical, verified field-by-field | **1**: the digest/completeness test, and ONLY it — the drift gate and the recorded-figures test both still PASS. This is the docstring's own claim proven: a re-serialization that preserves the percentiles is silent to a numbers-only check and caught by the digest |
//! | A2 | an UNPINNED baseline appears (`session-tcp-commit-rt.json`) | **1**: the completeness arm, with its own message — the strengthening over the L4.1b/L5.0 tables |
//! | A3 | ONE `drift-gate` line deleted from the `ci:` recipe | **2**: the extraction arm (count drops) and the doctored-candidate arm (fewer comparing invocations) |
//! | A4 | each comparing candidate's p99.9 ×5 and throughput ÷4 | **1**: `the_ci_drift_gate_invocations_still_fail_on_a_doctored_candidate` — this one is not a manual mutation at all, it is a mutation the test PERFORMS on every run |
//!
//! *(A blunt first attempt — flipping a digit inside a gated percentile — red all four tests and
//! discriminated nothing. A1 is the version that isolates the digest, and it is the one worth keeping: a
//! mutation that reds everything proves only that the file is load-bearing somewhere.)*
//!
//! **★ FIND-1-3 — THE AC5 BOUND ADMITTED A `T` THAT BREAKS THE RUNG, AND THE DISCLOSURE WAS NOT THE FIX. ★**
//! The Step-4.6 audit measured that `T = 1.5 s` passed every AC5 clause while falsely excluding EVERY
//! healthy idle member on the container venue (`2 × 1.05 s = 2.1 s > 1.5 s`) — at n ≥ 3, a total commit
//! stall on a healthy cluster, which is the very failure this suite's headline arm forbids. **Root cause:
//! the clause gated `1 ×` the SHORTEST (derived, 985 ms) refresh window where the hazard needs `2 ×` the
//! LONGEST MEASURED one (1.32 s) — a 2.68× gap on the sum's dominant term.** The docstring had DISCLOSED
//! that it was "a floor under the floor"; that disclosure was honest and it was **not a substitute for the
//! clause** — AC5's deliverable is the BINDING, and rule 7 is precisely that a ratified parameter's
//! dominant term must not be bound by prose. Two derivations came out of the repair, both now asserted:
//! the `2 ×` (a follower beats at ITS cadence sample, the leader evaluates at ITS OWN, and the two windows
//! are INDEPENDENTLY PHASED) and the `3 ×` on the RTO (two consecutive losses cost `RTO + 2·RTO` because
//! backoff DOUBLES — writing `2 × RTO` under-counts by a whole base interval, forgetting the very ladder
//! this suite asserts). The alternative fix — keeping the derived cadence and just raising the multiplier —
//! was REJECTED after arithmetic: it admits `T ∈ [2.615, 2.640) s`, still below the dev box's own healthy
//! beat gap, i.e. a residual instance of the same defect 25 ms wide.
//!
//! **★ M4b — THE ARM WHOSE OWN ANTI-FAKE BULLET WAS A FALSE RATIONALE. ★** The AC4 recovery arm claimed
//! *"only the re-anchor rule survives this"*. **MEASURED false by the Step-4 process seat:** an
//! implementation re-anchoring to the window's OPENING reading rather than its CLOSING one passed the whole
//! 159-test suite while falsely evicting a live peer — **M4b red ZERO tests.** The arm keeps the peer
//! CONTINUOUSLY heartbeating, so every window re-anchors and a one-window-stale anchor never accumulates.
//! Two arms were added: a **quiet window** sized at `T − ½ window` (so a one-window-stale anchor straddles
//! `T` while a correct one does not), and the **duty-cycle ORDERING** arm. M4b now reds 2, M20 reds 1.
//!
//! **★ AND ONE OF THOSE ARMS IS PROBABILISTIC BY CONSTRUCTION — the only one in the suite, disclosed here
//! because a reader is entitled to know which test can fail for a reason that is not a defect. ★** The
//! ordering arm's discriminating condition is a window whose ONLY arrival is consumed by the sampling cycle
//! itself, which needs the peer's bytes DELIVERED but UNCONSUMED at that instant — and no public observable
//! exposes that state, so no bounded-condition formulation exists (the argument is worked at the site).
//! It uses the suite's single wall-clock span, standing in for the freeze's real duration, which the harness
//! collapses to zero. **Measured: 15/30 failures with no span, 1/180 at 100 ms, 0/160 at 250 ms both
//! isolated and under an 8-way CPU load.** If it ever flakes in CI the answer is to DELETE it and record the
//! ordering as an unguarded hazard, not to widen the constant.
//!
//! **★ L51-W1 — THE THIRD INSTANCE, AND THE FIND-1-3 FIX MADE IT MORE LOAD-BEARING RATHER THAN LESS. ★**
//! AC5 gated `I`'s FLOOR (`I > park cap`) and its RELATIONS (`T >= I + RTO`, `I < T`) — but the constraint
//! `I` was actually chosen for, **`I ≤ one refresh window`**, was argued in prose beside the constant and
//! asserted nowhere. `I = 1500 ms` passed the whole suite, **27/27, before AND after the FIND-1-3 fix.**
//! The reason it matters is that the FIND-1-3 clause's `2 × window` term is derived from *"a follower
//! notices `I` at ITS sample and the leader evaluates at ITS OWN"* — **true only while a beat fits in one
//! window.** At `I = 1.5 s` the follower beats once per TWO windows, the healthy gap becomes THREE
//! (`3 × 1.32 + 0.645 = 4.605 s > T = 4 s`), and healthy peers are excluded while the `T` clause stays green
//! because it never knew. **A repaired clause acquired a new unasserted premise, which is the same shape
//! arriving through the repair.**
//!
//! **The ceiling takes the SHORTEST window where the `T` floor takes the LONGEST, and that is not an
//! inconsistency:** both take the value that makes the constraint TIGHTEST. A floor under `T` must survive
//! the longest window a venue produces; a ceiling over `I` must survive the shortest, because a short window
//! is what makes a given `I` alias.
//!
//! **★ FIND-C-1 — THE SAME ROOT, ONE AXIS OVER, FOUND BY A DIFFERENT SEAT. ★** `l51_measured_terms.rs`
//! MEASURED the refresh window and `l51_derivation.rs` GATED `T`, and **the two never appeared in the same
//! assertion** — so the window oracle's ceiling was a loose 10 s liveness guard against a 4 s timeout. A
//! window at or above `T` excludes a healthy idle follower **before its own first beat is due**, on every
//! link, forever. Fixed by GATING `measured < LINK_PROGRESS_TIMEOUT` (physics, ~3× margin) and DISCLOSING —
//! never gating — the design's own `2 × window + 3 × RTO ≤ T` ceiling of **1.6775 s**, which leaves only
//! ~21% headroom on this box and would fail a correct tree under load (rule 6).
//!
//! **The measured cost of the old ceiling, which is what makes this a defect rather than a nit:** the M17
//! mutation raising the park cap **8×** produced a 9.749 s window — and the old 10 s guard **would have
//! passed it**. Both M17 variants pass the guard they replaced. *(FIND-1-3 and FIND-C-1 were found by two
//! seats, by different methods, neither able to see the other's; they reduce to one root and are fixed
//! together.)*
//!
//! **★ M13 GOT STRONGER AFTER A LINT, AND THE ROUTE IS WORTH RECORDING. ★** The mechanism ordering
//! `RTO >= TLP` began as a RUNTIME assertion inside the counter test. Clippy's `assertions_on_constants`
//! observed that both operands are `const` and offered a const-block form; taking it moved the guard to a
//! file-level `const _: () = assert!(…)` beside the two constants, so **a tree with the rows swapped can no
//! longer be COMPILED** rather than failing when someone runs that test. The same lint pass found the
//! opposite kind of defect one assertion away — see the rule-1 note in
//! `l51_measured_terms.rs`'s dominance assertion, where adding this very ordering had silently made a
//! conjunct tautological. **One correct strengthening produced both a stronger guard and a weaker check,
//! two lines apart, and neither was visible while the files were compile-RED.**
//!
//! Mutations **M1–M12 are PRODUCTION-side** (applied to the reference implementation); **M13–M15 are
//! TEST-side**, applied to this suite's own recorded input tables. The two are different evidence and are
//! labelled: a production mutation proves the tests bite the code, a test-side one proves a recorded number
//! is guarded rather than decorative — the same distinction the drift gate's doctored-candidate tooth makes.
//!
//! | # | mutation | tests that went RED |
//! |---|---|---|
//! | M1 | the arrival counter follows the ADVANCE (`+= advanced as u64`) — the rule-5 collapse restored | **8**: both AC1 arms, both n=2 retention arms, both n=3 arms, the AC4 recovery arm, the composed arm |
//! | M2 | it follows the socket READ rather than the complete FRAME | **5–6**: AC1's silent arm + the half-frame arm, and all three exclusion arms |
//! | M3 | the progress timeout is deleted | **3**: all three exclusion arms |
//! | M4 | the v1.17 re-anchor is deleted | **6**: the AC4 recovery arm, all four retention arms, the composed arm |
//! | M5 | the heartbeat arm is deleted (ack strictly on advance) | **3**: AC2's interval arm, the idle-cluster arm, the composed arm |
//! | M6 | the heartbeat is gated on `acked_position > 0` | **1**: the idle-cluster arm — and ONLY it, which is why that arm exists |
//! | M7 | the follower acks EVERY cycle (no interval) | **1**: AC2's interval arm, on its BEFORE half |
//! | M8 | the LEADER samples the real clock every duty cycle | **1**: the leader clock-read ceiling |
//! | M9 | the FOLLOWER samples the real clock every duty cycle | **1**: the follower clock-read ceiling |
//! | M10 | `T` edited to 100 ms (below the MEASURED RTO floor) | **4**: both AC5 bounds, the input-status check, and — behaviourally — the composed arm, whose heartbeats now exceed `T` |
//! | M11 | `I` edited above `T` | **3**: the `I + RTO` bound, the ordering check, the composed arm |
//! | M12 | ONE cluster-wide deadline, refreshed by ANY peer's traffic | **1**: `at_three_members_the_progress_timeout_is_per_link_not_per_cluster` — and only it, which is the rule-1 proof of that arm's own docstring |
//! | M13 *(test-side)* | the **RTO and TLP rows SWAPPED**, so `T` would be derived against the faster mechanism | **the tree does not BUILD** — `l51_measured_terms.rs` fails with `error[E0080]` carrying the ordering guard's own message; `l51_derivation.rs` additionally reds `the_progress_timeout_clears_…` at runtime (1 of 6) |
//! | M14 *(test-side)* | ONE digit of a recorded capture (`407 → 507 ms`) | **1**: the ×2 ladder authentication — and only it |
//! | M15 *(test-side)* | ONE kernel counter (`TCPTimeouts 4 → 3`), leaving a retransmit unattributed | **1**: the counter conservation identity — and only it |
//! | M16 *(test-side)* | the `T` bound's refresh window **re-based onto the DERIVED (shortest) cadence** — FIND-1-3's root shape | **the tree does not BUILD**: `error[E0080]` carrying the guard's own message |
//! | **M17** *(PRODUCTION-side, isolated arena)* | `idle.rs`'s `DEFAULT_PARK_MAX_NS` **1 ms → 8 ms**, so one refresh window becomes ~7.9 s against a 4 s `T` | **1**: the window gate (FIND-C-1). Measured **9.749 s** |
//! | M17b | the same at **4 ms** (pure window 3 932 ms) | **1**, measured 4.901 s — **but only because macOS `sleep` overshot by ~25%**; the PURE window is BELOW the 4 s gate, so this variant is venue-dependent and 8 ms is the decisive one |
//! | **M18** *(PRODUCTION-side, isolated arena)* | `HEARTBEAT_INTERVAL` **500 → 1500 ms**, so `I` exceeds one refresh window and the follower's beat ALIASES to two | **1**: the `I` ceiling (L51-W1) — **26 GREEN / 1 RED, and only that clause**. Against the pre-fix tree the same mutant passed **27/27** |
//! | **M19** *(PRODUCTION-side)* | **M4b** — the deadline anchor re-anchored to the window's **OPENING** reading instead of its CLOSING one (+1 field, +2 lines) | **2**: the quiet-window arm and the ordering arm. ★ Against the pre-repair suite this mutant red **ZERO of 159** — it is the defect the AC4 arm's own false rationale claimed to cover ★ |
//! | **M20** *(PRODUCTION-side)* | the liveness tick moved to run **BEFORE** `replication_cycle` consumes acks | **1**: `the_liveness_tick_observes_arrivals_before_it_judges_them_even_at_a_window_boundary` — and only it |
//!
//! **The composed arm (`a_real_follower_heartbeating_into_a_real_leader_…`) is the broadest-sensitivity test
//! in the suite** — it reds under M1, M4, M5, M10 and M11 — and it is the ONLY one that reds on a
//! badly-DERIVED constant through BEHAVIOUR rather than through arithmetic. It correctly stays green under
//! M3 and M12, which are exclusion defects; it is a retention arm.
//!
//! **Arms that correctly stay GREEN under every PRODUCTION mutation, stated because an unexplained green
//! reads as a hole:** the four `l51_measured_terms.rs` tests and `l51_derivation.rs`'s
//! `gating_a_constant_on_an_unverified_input_is_refused_by_construction` bind RECORDED TERMS, the kernel's
//! own counters, the shipped idle ladder, and this suite's rule-6 mechanism — none of which any code
//! mutation touches, which is exactly why M13–M15 exist to bite them instead; the AC6 bench file binds
//! recorded numbers and the drift gate, not the runtime;
//! `the_progress_timeout_stays_inside_the_span_its_behavioural_oracle_drives` survives M10 because it is an
//! UPPER bound only; and `a_half_delivered_control_frame_is_not_an_arrival_until_its_last_byte_lands`
//! survives M1 because an advance-keyed counter also declines to tick on a partial frame — the two
//! formulations agree on that input BY CONSTRUCTION, which is exactly why M2 is the mutation that arm is
//! for.
//!
//! **Three disclosures.** (i) Under M4 the AC3 RETENTION arms red as well as the AC4 arm, because in the
//! reference the only thing that refreshes a peer's deadline anchor IS the re-anchor path; so those arms are
//! not independent of AC4 at the reference's `I`/`T`, and a reviewer should not read a green there as
//! evidence about AC3 alone. (ii) M8's red set and (iii) M2's vary run to run by one arm — M8 sometimes
//! also reds the AC4 recovery arm (sampling every cycle removes the ~1024-cycle slack that hides loopback
//! delivery latency after a resume), M2 sometimes also reds AC1's advance-vs-heartbeat arm (a read-counting
//! mutant's deltas depend on how many cycles each bounded wait took). Both are EXTRA reds under a mutation,
//! never flakes against a correct implementation: **20 repeat passes of the unmutated reference (27 tests,
//! 540 executions) and 12 of the shipped tree produced identical results every time.**
//!
//! # ★ WHAT THIS SUITE DOES **NOT** CATCH — stated, because an unstated hole is the one that bites ★
//!
//! 1. **The arrival observation's behaviour on a MALFORMED frame is unpinned.** Every arm feeds well-formed
//!    frames; an implementation that does or does not count a frame which fails the link CLOSED passes
//!    either way. Judged harmless (a closed link is excluded regardless, so the count cannot change a
//!    verdict) — but it is an assumption, not a proof.
//! 2. **`I` has no lower bound beyond the sender's own park cap.** DELIBERATE (rule 6): SPEC §10 carries
//!    *"is `I ≈ 100 ms` too fast?"* as the rung's OPEN question, and a guard answering it would delete the
//!    finding. An implementer may ship `I = 2 ms` and pass this suite.
//! 3. **Whether exclusion is REVOCABLE is unpinned.** No arm distinguishes *"excluded permanently"* from
//!    *"excluded, then re-admitted when frames resume"*; both pass. (What IS forbidden is a transient
//!    exclusion of a CONTINUOUSLY heartbeating link — `a_link_heartbeating_at_a_stale_position_stays_in_the_quorum_bag`
//!    requires ZERO backtracks.) Re-admission is entangled with the L7 reconnect path and is not this
//!    rung's to settle.
//! 4. **`T`'s proven reach is bounded by the oracles' own schedules** — 300 s of logical time in
//!    `l51_progress_timeout.rs`, 30 minutes in `l51_reanchor.rs`. A larger `T` REDs, deliberately, and
//!    `the_progress_timeout_stays_inside_the_span_its_behavioural_oracle_drives` makes that bound explicit
//!    rather than accidental.
//! 5. **Nothing here runs on a REAL clock.** Every arm injects a logical clock, so a production build that
//!    wires `SystemClock` to the wrong epoch, or converts units wrongly at the `SystemClock` boundary, is
//!    invisible to this suite; what is proven is the contract against an injected `Clock`.
//! 6. **Ordering inside the duty cycle is constrained only where it is observable.** The reference had to
//!    run its liveness tick AFTER the ack consumption or a recovering leader evicted peers whose frames it
//!    was still holding — but that is a property `a_leader_recovering_from_its_own_freeze_…` catches only
//!    because the leader's cadence gives it ~1024 cycles of slack. A different sampling scheme could put a
//!    real eviction inside that slack and stay green.
//! 7. **The COMPOSED arm proves retention, not exclusion.**
//!    `a_real_follower_heartbeating_into_a_real_leader_keeps_an_idle_clusters_link_alive` is the only test
//!    where both production runtimes face each other, and it can only fail toward *"the cluster stopped
//!    serving"*. No arm runs a real `FollowerNode` that STOPS and watches a real `LeaderNode` exclude it;
//!    the exclusion half is always proven against a scripted peer, because only a scripted peer can be made
//!    to go silent on cue while its socket stays healthy.

mod l51_support;

use conclave_core::log::Log;
use conclave_core::replication::{FollowerLink, encode_repl_ack, encode_repl_join};

use l51_support::RawPeer;
use l51_support::base::{COMMAND_FRAME_BYTES, LOG_CAPACITY, MAX_DRIVE_ITERS, SETTLE_ITERS, loopback_pair, workload};

/// The leader-side link under test plus the raw peer that feeds it — the smallest rig that can exercise
/// the ARRIVAL observation without a whole node composition in the way.
struct LinkRig {
    /// The production leader-side replication duty.
    link: FollowerLink,
    /// The follower end, driven as raw bytes so the test can emit HALF a control frame.
    peer: RawPeer,
    /// The leader's log — the bytes `replicate_poll` streams and `ack_poll` validates boundaries against.
    log: Log,
}

impl LinkRig {
    /// A rig whose log already holds `frames` command frames, with the peer attached but NOT joined.
    fn with_frames(frames: usize) -> LinkRig {
        let (link_end, peer_end) = loopback_pair();
        let mut log = Log::with_capacity(LOG_CAPACITY);
        for record in &workload(frames) {
            log.append(record).expect("the test log must hold the workload");
        }
        LinkRig {
            link: FollowerLink::new(link_end),
            peer: RawPeer::attach(peer_end),
            log,
        }
    }

    /// One duty cycle of the leader-side link plus the peer's stream drain, returning the work `ack_poll`
    /// reported for this cycle.
    fn cycle(&mut self) -> usize {
        self.link.replicate_poll(&self.log);
        let work = self.link.ack_poll(&self.log);
        self.peer.pump();
        work
    }

    /// Drive at most `max_iters` cycles until `done` holds, returning `(it held, the ack work reported
    /// across those cycles)`. A bounded CONDITION WAIT, never a fixed cycle count: loopback delivery is not
    /// instant, and driving a small fixed number of cycles after a scripted write is a flake generator.
    fn drive_until(&mut self, max_iters: usize, done: impl Fn(&LinkRig) -> bool) -> (bool, usize) {
        let mut work = 0usize;
        for _ in 0..max_iters {
            work += self.cycle();
            if done(self) {
                return (true, work);
            }
        }
        (false, work)
    }

    /// Drive exactly `iters` cycles, returning the total ack work reported (the "and it STAYS that way"
    /// settle).
    fn settle(&mut self, iters: usize) -> usize {
        let mut work = 0usize;
        for _ in 0..iters {
            work += self.cycle();
        }
        work
    }

    /// Complete the `REPL_JOIN{0,0}` handshake through the PRODUCTION encoder and wait for the link to
    /// report joined.
    fn join(&mut self) {
        self.peer.send(&encode_repl_join(0, 0));
        let (joined, _work) = self.drive_until(MAX_DRIVE_ITERS, |rig| rig.link.is_joined());
        assert!(
            joined,
            "the leader must consume and accept a well-formed REPL_JOIN{{0,0}} — without the handshake \
             nothing below is a test of the ARRIVAL observation"
        );
    }
}

/// PROVES (**AC1**, the rung's root fact): *"the peer heartbeated at a stale position"* and *"the peer sent
/// nothing at all"* are DISTINGUISHABLE from outside the link, even though `ack_poll` reports work `0` for
/// BOTH.
///
/// ANTI-FAKE — this is the mutation oracle AC1 names, written as an assertion rather than as a promise.
/// The two arms are a ONE-VARIABLE differential: same link, same log, same joined peer, same reported work
/// (asserted, in both arms, to be exactly `0`), and the ONLY difference is whether a control frame was put
/// on the wire. So:
///
///  * an implementation that COLLAPSES the two back into one value — returns the advance count, returns
///    `follower_durable / 24`, returns `ack_poll`'s own work, or simply returns a constant — makes the two
///    deltas EQUAL and REDs on the first assertion;
///  * an implementation that counts SOCKET READS or received BYTES instead of complete FRAMES makes the
///    silent arm's delta NON-ZERO (`ack_poll` issues one unconditional non-blocking `read` per open link
///    per cycle, so a read-counter ticks on every silent cycle) and REDs on the second;
///  * a stub returning `0` forever REDs on the heartbeat arm.
///
/// The work counts are asserted alongside the arrivals precisely so this cannot be satisfied by re-opening
/// the channel L5.0 closed: reporting `1` for a non-advancing ack would let a peer hold the leader off its
/// D13 idle strategy at a rate of its own choosing, which is the defect `advanced as usize` exists to
/// prevent. **The fix must add an observation, never restore the work count.**
#[test]
fn a_stale_heartbeat_and_a_silent_cycle_are_distinguishable_though_both_report_zero_work() {
    const FRAMES: usize = 4;
    let mut rig = LinkRig::with_frames(FRAMES);
    rig.join();

    // Reach a real, advanced frontier first, so the heartbeat below is a REPEAT of a genuine boundary
    // rather than the degenerate `position == 0` case.
    let frontier = 2 * COMMAND_FRAME_BYTES;
    rig.peer.send(&encode_repl_ack(0, frontier));
    let (advanced, _work) = rig.drive_until(MAX_DRIVE_ITERS, |rig| rig.link.follower_durable() == frontier);
    assert!(
        advanced,
        "the leader must consume an honest advancing ack at {frontier}; it reported {} — the arms below \
         would otherwise be measuring a link that never worked",
        rig.link.follower_durable()
    );

    // ── ARM A: the peer HEARTBEATS — it re-sends the SAME boundary. Alive, advancing nothing. ──
    let before_heartbeat = rig.link.frames_arrived();
    rig.peer.send(&encode_repl_ack(0, frontier));
    let (arrived, heartbeat_work) =
        rig.drive_until(MAX_DRIVE_ITERS, |rig| rig.link.frames_arrived() > before_heartbeat);
    let after_heartbeat = rig.link.frames_arrived();
    assert!(
        arrived,
        "★ THE RULE-5 COLLAPSE (AC1). ★ The peer re-sent its latest boundary {frontier} — a HEARTBEAT ack, \
         the exact frame L5.1 ships — and after {MAX_DRIVE_ITERS} duty cycles the link's arrival \
         observation still reads {after_heartbeat}. Since L5.0's security fix `ack_poll` reports work 0 for \
         this frame BY DESIGN, so if nothing else records that it ARRIVED, a live-but-throttled member is \
         indistinguishable from a dead one — and excluding it at n >= 3 is a self-inflicted majority loss"
    );
    assert_eq!(
        heartbeat_work, 0,
        "the heartbeat ack must still report ZERO work: the count feeds `idle.idle(work)`, so reporting 1 \
         for a non-advancing ack lets a peer reset the D13 backoff ladder every cycle and hold the leader \
         off its idle strategy forever (the channel L5.0's `advanced as usize` closed). AC1 asks for a new \
         OBSERVATION, never for the old work count back"
    );
    assert!(
        !rig.link.is_closed(),
        "a heartbeat ack is a WELL-FORMED, in-contract frame (the monotonicity clause is `<`, not `<=`) — \
         it must never fail the link closed"
    );

    // ── ARM B: the peer sends NOTHING. Same link, same log, same reported work. ──
    let silent_work = rig.settle(SETTLE_ITERS);
    assert_eq!(
        rig.link.frames_arrived(),
        after_heartbeat,
        "★ THE OTHER HALF OF THE COLLAPSE. ★ The peer sent NOTHING for {SETTLE_ITERS} duty cycles, yet the \
         arrival observation moved. It is counting something that is not a frame — a socket `read` call, a \
         WouldBlock, a duty cycle — and a counter that ticks while the peer is silent can never tell a \
         throttled member from a dead one, which is the whole point of AC1"
    );
    assert_eq!(
        silent_work, 0,
        "a silent peer must report zero work (it is the same 0 the heartbeat reports — that is the \
         collapse, and it is why the ARRIVAL observation, not the work count, must be what the timeout \
         keys on)"
    );
    assert!(
        after_heartbeat > before_heartbeat,
        "★ THE DISCRIMINATOR ITSELF. ★ The heartbeat window moved the arrival observation by {} and the \
         silent window moved it by 0. If those two deltas are ever EQUAL the two facts have been collapsed \
         back into one value and L5.1's whole premise is gone",
        after_heartbeat - before_heartbeat
    );
}

/// PROVES (**AC1**, *"distinct from the work count"* stated as an equality rather than as prose): the
/// arrival observation moves by the SAME amount for a frame that ADVANCES the frontier and for one that
/// does not.
///
/// ANTI-FAKE: the sibling above proves heartbeat-vs-silence; this proves advance-vs-heartbeat, which is the
/// arm that kills the most plausible cheap implementation — aliasing the new getter onto something the link
/// already tracks. `follower_durable()`, its frame count, `ack_poll`'s accumulated work and "the number of
/// acks that moved the cursor" all step by 1 on the advancing frame and by 0 on the heartbeat, so each of
/// them makes the two deltas UNEQUAL and REDs here. Only a counter that follows the ARRIVAL — the thing
/// `absent` vs `0` requires — gives 1 and 1. The advancing ack's work is asserted to be exactly 1 in the
/// same breath, so the equality cannot be reached by making everything report 0.
#[test]
fn the_arrival_observation_counts_a_frame_that_advances_and_one_that_does_not_alike() {
    const FRAMES: usize = 4;
    let mut rig = LinkRig::with_frames(FRAMES);
    rig.join();

    // ── An ADVANCING ack. ──
    let before_advance = rig.link.frames_arrived();
    let frontier = COMMAND_FRAME_BYTES;
    rig.peer.send(&encode_repl_ack(0, frontier));
    let (advanced, advance_work) = rig.drive_until(MAX_DRIVE_ITERS, |rig| rig.link.follower_durable() == frontier);
    assert!(advanced, "the leader must consume the advancing ack at {frontier}");
    let advance_delta = rig.link.frames_arrived() - before_advance;
    assert_eq!(
        advance_work, 1,
        "an ack that ADVANCES the durable frontier is forward progress and must report work 1 — the L5.0 \
         contract, unchanged by L5.1"
    );

    // ── A HEARTBEAT ack at the SAME boundary. ──
    let before_heartbeat = rig.link.frames_arrived();
    rig.peer.send(&encode_repl_ack(0, frontier));
    let (arrived, heartbeat_work) =
        rig.drive_until(MAX_DRIVE_ITERS, |rig| rig.link.frames_arrived() > before_heartbeat);
    assert!(
        arrived,
        "the heartbeat ack at {frontier} must be observed to ARRIVE (see \
         `a_stale_heartbeat_and_a_silent_cycle_are_distinguishable_though_both_report_zero_work`)"
    );
    let heartbeat_delta = rig.link.frames_arrived() - before_heartbeat;
    assert_eq!(
        heartbeat_work, 0,
        "and it must still report ZERO work (the closed cycle-rate channel stays closed)"
    );

    assert_eq!(
        advance_delta, heartbeat_delta,
        "★ THE OBSERVATION MUST FOLLOW THE ARRIVAL, NOT THE STATE CHANGE. ★ One advancing ack moved it by \
         {advance_delta} and one heartbeat ack moved it by {heartbeat_delta}. Any counter aliased onto \
         something the link already tracks — the durable frontier, the accumulated work, the number of acks \
         that moved the cursor — produces exactly this inequality, and would leave a throttled member \
         reporting the same thing as a dead one"
    );
    assert_eq!(
        advance_delta, 1,
        "and each COMPLETE control frame counts exactly once — a counter that jumps by more than one per \
         frame is measuring bytes or reads, not frames"
    );
}

/// PROVES (**AC1**, the sharpest negative — the one aimed at the cheapest wrong implementation): a control
/// frame that is only HALF delivered is NOT an arrival. The observation moves only when the frame's last
/// byte lands.
///
/// ANTI-FAKE: this is the v1.17 partial-frame-squatter discriminator, one layer down and pointed at the
/// inter-node boundary. A peer that dribbles bytes is producing real socket traffic and real successful
/// `read`s, so any implementation that counts READS, BYTES, or "the socket had something for us" ticks
/// here — and a peer could then hold its place in the quorum bag forever at one byte per timeout window,
/// while never completing a frame and never acking anything. That is a live-forever member the cluster can
/// never reclaim, reached for 1 byte per `T`. The link must also NOT fail closed on the partial frame
/// (`ctl_len` accumulates one frame across partial reads BY DESIGN — a chunked control frame is ordinary
/// TCP, not a fault), so the test pins both halves: no arrival, and no close.
#[test]
fn a_half_delivered_control_frame_is_not_an_arrival_until_its_last_byte_lands() {
    const FRAMES: usize = 4;
    let mut rig = LinkRig::with_frames(FRAMES);
    rig.join();

    let frontier = COMMAND_FRAME_BYTES;
    let frame = encode_repl_ack(0, frontier);
    let (head, tail) = frame.split_at(frame.len() / 2);

    let before = rig.link.frames_arrived();
    rig.peer.send(head);
    let dribble_work = rig.settle(SETTLE_ITERS);
    assert_eq!(
        rig.link.frames_arrived(),
        before,
        "★ A DRIBBLE IS NOT AN ARRIVAL. ★ {} of {} bytes of a control frame were delivered and the arrival \
         observation moved after {SETTLE_ITERS} duty cycles. Received BYTES are not a complete FRAME — a \
         peer that never completes one is not proving it is alive, it is proving it can write to a socket, \
         and an observation that accepts it hands any peer an unreclaimable seat in the quorum bag for one \
         byte per progress timeout",
        head.len(),
        frame.len()
    );
    assert_eq!(dribble_work, 0, "a partial control frame is not work either");
    assert!(
        !rig.link.is_closed(),
        "a chunked control frame is ordinary TCP, not a fault: the link accumulates one frame across \
         partial reads by design and must NOT fail closed on the half-delivered frame (that would turn \
         every MTU-straddling ack into a link death)"
    );

    rig.peer.send(tail);
    let (arrived, _work) = rig.drive_until(MAX_DRIVE_ITERS, |rig| rig.link.frames_arrived() > before);
    assert!(
        arrived,
        "once the frame's LAST byte lands it is a complete control frame and MUST be observed to arrive — \
         a rule that only ever refuses would pass the first half of this test and starve every real peer \
         whose ack straddled a chunk boundary"
    );
    assert_eq!(
        rig.link.follower_durable(),
        frontier,
        "and the completed frame is consumed as the ack it is — the arrival observation is an ADDITION to \
         the ack path, never a replacement for it"
    );
}
