//! The node's LIVENESS duties — the cached-clock session-timeout manager (SPEC §12 rung L3.1b, §9;
//! L3.1b design §5) and, from L5.1, the two LEADERSHIP-liveness constants ([`HEARTBEAT_INTERVAL`],
//! [`LINK_PROGRESS_TIMEOUT`]) plus the [`ClockEpoch`] that lets a second duty ride this one's cadence.
//!
//! Both L5.1 mechanisms live where their DERIVATION's inputs already live: `CLOCK_REFRESH_CYCLES` is the
//! observation cadence both constants are derived against, and the timeout's subject-is-the-peer's-silence
//! rule is the same v1.17 invariant this module states below for the client's session.
//!
//! The composable management duty (Aeron's conductor/slow-tick liveness, single-thread realization),
//! owned by [`crate::session_node::SessionNode`] and polled once per duty-cycle iteration. It keeps the
//! node's clock read OFF the measured command path via Aeron's CachedNanoClock mechanism: the hot loop
//! reads a CACHED `u64` (a free field load); the REAL clock ([`crate::clock::Clock`]) is sampled into the
//! cache only on a bounded cadence (at most once per [`CLOCK_REFRESH_CYCLES`] duty cycles, busy OR idle —
//! the cadence that both bounds a saturated stream's reads AND advances the cache during idle so an idle
//! timeout is detected), PLUS one fresh read per valid KEEPALIVE — a frame that is OFF the measured
//! command path (the `session-tcp-rt` probe sends none), so pinning a silent-but-kept-alive session's
//! deadline exactly costs the reused baseline nothing. A COMMAND (the MEASURED path) NEVER reads the
//! clock — it refreshes its deadline from the CACHED value. So a saturated command stream costs ~one real
//! read per [`CLOCK_REFRESH_CYCLES`] commands (amortized ~0) — never a per-command syscall (SPEC §5
//! forbidden-pattern-2/6, the co-equal structural drift oracle proves this).
//!
//! # The timeout's subject is the CLIENT's silence — never the NODE's unavailability
//!
//! A cached clock and a cached deadline anchor are two readings of the same clock, so they must never be
//! denominated in incomparable clock EPOCHS. They can diverge: a COMMAND stamps its anchor from the
//! CACHED value (by design — it reads no clock), and the cache may afterwards leap forward by an
//! arbitrary span if the node itself went OFF-CPU between the two samples (a SIGSTOP, a KVM VM pause /
//! live migration, the k8s freezer cgroup `cgroup.freeze` used for pod checkpoint-restore / in-place
//! pause / eviction, extreme vCPU steal, heavy swap). Comparing a pre-freeze anchor against a post-freeze cache
//! measures the NODE's freeze, not the CLIENT's silence — it would close a client whose commands the node
//! dispatched microseconds earlier, post-recovery.
//!
//! The invariant that forbids it: **if any client frame was OBSERVED in the window since the previous
//! clock sample, then the sample that closes that window RE-ANCHORS the deadline to its fresh reading**
//! ([`SessionLiveness::on_cycle`]). The node had direct, fresh evidence of that client's liveness — it
//! held their frames — so their deadline is measured from the fresh epoch, never from a stranded older
//! one. It costs the measured path one plain `bool` store — no clock read, no syscall, no allocation, no
//! lock/CAS — and it can only DELAY a timeout by at most one cadence window, never fire one early.
//!
//! # The discriminator: a COMPLETE, VALID, AUTHENTICATED client frame — dispatched OR held
//!
//! The activity signal is a client FRAME the ingress duty fully validated ([`IngressActivity::Command`],
//! [`IngressActivity::Keepalive`], [`IngressActivity::BackPressured`]) — never received bytes and never
//! "the connection exists". Three things must still time out, and none of them can produce any of those
//! three variants: a silent session, a silent pre-auth squatter, and a squatter dribbling an incomplete
//! frame (the D14 safe default and the D15 one-slot DoS defense both depend on that close).
//!
//! [`IngressActivity::BackPressured`] — a fully validated command the node REFUSED because it cannot
//! accept it yet — counts as activity for the same reason a dispatched frame does, and its omission was
//! the L5.0 defect: under a commit stall the pending FIFO never drains, so ingress ABORTs every cycle on
//! the same buffered frame; the ingress duty refills its receive buffer only when it does NOT already
//! hold a complete frame, so the client's keep-alives queue behind that pinned frame and are never read
//! either. Reading the ABORT as silence therefore made a leader whose majority was away for longer than
//! the session timeout EVICT the very client it was back-pressuring — the node measuring its own
//! inability to progress as its client's silence, which is the same defect class as the stale anchor
//! above, arriving through a peer instead of through a freeze.
//!
//! # ★ THE CLIENT CONTRACT AT L5.0: an accepted command may go unanswered for an UNBOUNDED time ★
//!
//! From L5.0 a client's response means "held by a majority", so a leader that has lost one stops
//! ANSWERING while it keeps ACCEPTING — and at this rung that stall has no upper bound, because a closed
//! [`crate::replication::FollowerLink`] is permanent and no reconnect path is wired until L7. **A client
//! must therefore not treat an outstanding command as a reason to stay silent.** Concretely:
//!
//!  * A client with commands outstanding and nothing more to send **MUST send `SESSION_KEEPALIVE`s** to
//!    hold its session. This is the Aeron client-heartbeat contract and it is not optional here.
//!  * A client SATURATING the node (offering past the in-flight cap) needs no keep-alive: the frame the
//!    node is refusing is itself the evidence ([`IngressActivity::BackPressured`]). Its keep-alives would
//!    not help anyway — they queue behind the pinned frame and are never dispatched — which is exactly
//!    why that signal has to exist. The two mechanisms are complementary and together cover every LIVE
//!    client **for [`MAX_STALLED_ABORT_CYCLES`] of no progress**.
//!  * A client **MUST NOT HALF-CLOSE** (`shutdown(Write)`) while commands are outstanding. The node
//!    treats `Ok(0)` on the ingress read as a full disconnect, so a FIN discards every outstanding
//!    response and any unflushed send-buffer tail. SPEC §10 carries the normative statement; this is the
//!    pointer, not a restatement.
//!
//!    It is called out HERE because L5.0 is what makes it bite. At L3.1b the idiom was survivable —
//!    responses followed within microseconds, so "send everything, half-close, read the replies" lost
//!    nothing in practice. Under quorum commit a response may be delayed WITHOUT BOUND, so the window in
//!    which a half-close destroys answered-but-unread work is now unbounded too; and the bullet above
//!    makes it worse rather than better, because a half-closed client cannot send the keep-alives its own
//!    outstanding commands oblige it to send. **The two obligations are in direct conflict for any client
//!    that half-closes, which is why the contract has to forbid it explicitly instead of leaving it to be
//!    discovered.**
//!
//! ★ THE RESIDUAL, past that budget, stated because the client has NO AVAILABLE ACTION. ★ A saturating
//! client is covered only while the budget lasts: once it is spent the deadline governs, and that client
//! cannot keep-alive its way out — its keep-alives queue behind its own pinned frame and can never be
//! dispatched, by construction. So "covered with no gap" is true within the budget and FALSE past it, and
//! the honest statement of the trade is [`MAX_STALLED_ABORT_CYCLES`]'s: a live saturating client and a
//! peer that hung up without a FIN are observationally identical, so the choice is LOUD + RECOVERABLE at
//! the budget versus SILENT + PERMANENT forever. DEBT-17's arrival-aware wait removes the dilemma rather
//! than tuning it.
//!
//! **Why the node cannot simply retain a client it owes a response to**, tempting as that is: *"we owe
//! you a response"* is not evidence you still exist. A client partitioned, power-cycled or `SIGKILL`ed
//! mid-wait delivers no FIN and leaves nothing buffered, so it is byte-for-byte indistinguishable at the
//! socket from one patiently waiting — and a rule that retained both would produce a session no
//! observation could ever reclaim. That is the same unfalsifiable-signal failure as an unbounded ABORT
//! refresh, and the contrast with the round-1 defect is the whole point: there the node held POSITIVE
//! evidence of life and evicted anyway; here it holds none. **Mechanism:**
//! `conclave-core/tests/l5_bend_not_break.rs::a_waiting_client_survives_a_stall_only_by_keeping_alive`
//! pins BOTH halves as a one-variable differential.
//!
//! Everything here is UNLOGGED (SPEC §9): keep-alives refresh a node-local `last_activity`, and an
//! idle-timeout is a LOCAL close decision — NOT a logged event at L3.1b (a logged `SessionCloseEvent`
//! becomes a consensus decision at L5/L9, per Aeron Cluster §1.5 "sessions are replicated state;
//! keep-alives are not"). The clock's value NEVER enters the log, a response, or the serialized applied
//! state — the byte-identical-replay contract from L2/L3.1a is unchanged.

use std::time::Duration;

use crate::clock::Clock;
use crate::connection::IngressActivity;

/// The D14 safe zero-config session timeout (the Aeron 10 s heartbeat-timeout family): a session from
/// which no client frame was OBSERVED for this long is closed. The subject is the CLIENT's silence — a
/// node that was itself off-CPU for this long does NOT close a client whose frames it then dispatches,
/// and a leader whose majority is away for this long does NOT close a client whose frames it is refusing
/// (the re-anchor invariant, module docs). A safe default that needs no operator tuning; a deployment
/// overrides it via [`crate::session_node::SessionNode::with_timeout`].
pub const DEFAULT_SESSION_TIMEOUT: Duration = Duration::from_secs(10);

/// The cadence bound: the real clock is sampled into the cache at most once per this many duty cycles,
/// busy OR idle (the single-thread analogue of Aeron's ~1 ms CachedNanoClock refresh). This is the sole
/// clock read a COMMAND-only stream ever performs — so a saturated stream reads the real clock ~once per
/// this many commands, the "get out of the way" property the structural drift oracle enforces (no
/// per-command syscall). The SAME cadence advances the cache during a genuinely idle stretch, so an idle
/// session's timeout is DETECTED within this many cycles of the deadline.
///
/// The cache staleness — hence the detection slack — is therefore ONE cadence window: a frame dispatched
/// anywhere inside a window is stamped from the window's OPENING sample, and (per the re-anchor
/// invariant) re-stamped from its CLOSING sample. So the duty cannot resolve WHERE inside a window a
/// frame fell, and conservatively takes the later reading: a timeout can be delayed by at most one
/// window, never fired early. That window is ≪ the seconds-scale timeout in wall time, and the wall-time
/// interval between samples varying with load is the correct COARSE-liveness behavior (a precise timer
/// through the log is L9).
///
/// PUBLIC because it is the conversion factor between the only observable a duty loop exposes from
/// outside — its clock reads — and the thing being measured: its ITERATIONS. The L3.C cadence probe
/// (DEBT-7's `cycle_cost`) counts reads with an injected clock and multiplies by this; duplicating the
/// literal in the harness would let the two silently diverge the day this changes.
pub const CLOCK_REFRESH_CYCLES: u64 = 1024;

/// How many CONSECUTIVE duty cycles a connection may keep its deadline alive on nothing but a
/// back-pressure ABORT while apply makes NO progress, before the refusal stops counting as evidence and
/// the deadline governs again ([`StalledAbortBudget`]).
///
/// # Why a WORK budget and not a time one — the decisive property
///
/// A time-based budget would fire while the node was DESCHEDULED: under a CFS quota, a cgroup freeze or
/// vCPU steal the wall clock advances and the duty loop does not, so the node would evict a live client
/// because *WE* were frozen. That is the SPEC v1.17 stale-anchor class exactly, and it is the defect this
/// whole area exists to prevent. A cycle budget can only be spent by a node that is RUNNING and getting
/// nowhere, so it may DELAY a reclamation and can never accelerate an eviction — the conservative
/// direction, and the same one the clock cadence already takes.
///
/// # The number, and why it is a LOWER BOUND rather than an estimate
///
/// 1e8 cycles is **~32 s** of CONTINUOUS spinning at **320 ns/cycle**, and the D14 timeout then runs on
/// top, so a wedged connection under `--idle spin` is reclaimed in ~42 s.
///
/// **The transient it must clear is a CONTAINER transient, not a quiet-box one.** A same-AZ ack round trip
/// is ~50 µs (~156 cycles) — the committed `tcp-crossnode-rt` floor's p99 band under `bench/baselines/` —
/// and that figure is reassuring for the wrong reason: it prices a quiet dedicated box in the spin regime. The worst MEASURED transient in this repo is a follower-side STALL: 50–89 ms under a
/// CFS quota, 167–224 ms under gVisor spin (ENVELOPE §1d). The worst pairing is a fast leader with a slow
/// follower — ordinary in a mixed node pool — so take the FASTEST leader coefficient against the LONGEST
/// follower stall: 224 ms / 320 ns = 700 000 cycles, a margin of **~143x**; the CFS end gives 50 ms /
/// 320 ns = 156 250 cycles, ~640x. **So the real margin is ~2–3 orders of magnitude, not ~5.** Still
/// ample, and the conclusion is unchanged — but a reader sizing a change against 5 orders would be
/// working with 150–700x less headroom than they believed (1e5 against the 640x and 143x ends). The no-apply-progress conjunct is the other half: a genuinely
/// progressing client can never spend the budget at all, whatever the transient.
///
/// **Provenance of the 320 ns** (D3 — a figure with no artifact is a fabricated number): the committed
/// D16 corpus at `deploy/l3c/evidence/d16-floorlogs/`, ENVELOPE §1d. Re-measured here rather than quoted,
/// with an ANCHORED field match (`grep -oE '(^| )cycle_cost_ns=[0-9]*'`): the **9** `runc-cpumax`
/// `cadence-spin` executions report `cycle_cost_ns` of 318–338, modal 320. It is the SAME figure the
/// DEBT-7 canary
/// derivation already stands on (`conclave-core/tests/session_liveness_clock_drift.rs`, where 320 ns is
/// "the fastest legitimate box the D16 campaign measured" and 320/223 = 1.43x is the ratified margin), so
/// this is one corpus read twice, not two estimates that happen to agree.
///
/// That "fastest legitimate" status is itself part of the bound: the shortest cycle gives the shortest
/// reclaim time, so no legitimate box reclaims FASTER than the figure below.
///
/// ★ **THE 32 s FIGURE NAMES A VENUE, AND IT IS THE FASTEST ONE.** ★ 320 ns is `runc` at `cpu: max`. The
/// same corpus, same `cadence-spin` loop, re-measured here per venue — and the budget's wall-clock span is
/// this figure times 1e8:
///
/// | venue (spin) | `cycle_cost_ns` | 1e8 cycles |
/// |---|---|---|
/// | runc, `cpu: max` | 318–338 (modal **320**) | **~32 s** |
/// | runc, `cpu: 0.5` | 627–645 WALL (see below) | ~63 s |
/// | gVisor, `cpu: max` | 3518–3682 | **~6 min** |
/// | gVisor, `cpu: 0.5` | 14956–15677 | **~25 min** |
///
/// So on the D11 cloud-native venues this rung targets, the reclaim span is MINUTES, not half a minute —
/// and quoting the runc number alone would understate it by up to ~47x.
///
/// ★ THE QUOTA'D ROW IS ALSO THE PROOF THIS MUST BE A WORK BUDGET. ★ Those 9 quota'd records carry a
/// SECOND field, `cpu_cycle_cost_ns`, at **314–323** — a different FIELD, never a second mode of the
/// first. (An unanchored `grep cycle_cost_ns=` also matches inside `cpu_cycle_cost_ns=`, so it returns 18
/// values from 9 files and the two fields merge into one apparent two-humped distribution. Check `n`
/// against the file count before believing any distribution drawn from this corpus.) The CPU cost per iteration
/// under a 0.5 quota (314–323) is the SAME as unquota'd (318–338), so **the quota does not slow the cycle
/// at all — it DESCHEDULES the node for half the wall clock** (627/314 = 1.997, i.e. the quota itself).
/// That wall-versus-CPU split IS the CFS signature, and it is exactly why a TIME budget would be wrong:
/// it would spend itself during the half of the wall clock in which this node does not run.
///
/// ★ **And every one of those is still a LOWER BOUND.** ★ The corpus measures a CADENCE-IDLE cycle, and a
/// stalled ABORT cycle is strictly more expensive: where the idle cycle classifies an empty buffer and
/// returns, the ABORT cycle parses a complete header, runs the WHOLE `dispatch_command_frame`
/// re-validation (length, session binding, monotonic `seq`, command decode, a 16-byte copy) and only then
/// refuses — and since the reclaim fix it also takes a `read(2)` the pre-fix ABORT cycle did not. Under
/// gVisor that extra syscall is sentry-taxed, which is exactly where the coefficient is already worst.
/// The bound is the honest statement; if the real denominator is ever needed, `floor --probe cadence`
/// already reports `cycle_cost_ns` and a stalled-ABORT variant of it would measure this directly.
///
/// ★ DISCLOSED LIMITATION — under the PRODUCT DEFAULT the budget is effectively never. ★ A
/// `BackPressured` cycle reports `work_count() == 0`, so under [`crate::idle::IdleStrategy::backoff`] a
/// stalled node PARKS (correctly — it yields its quota instead of burning it), and these cycles then
/// accrue at roughly 1/ms rather than 1/320 ns: ~1e5 seconds, on the order of a day.
///
/// **That one is NOT a venue-blind figure, and saying so matters** — after the spin row needed a four-row
/// table, the next reader is entitled to distrust any single number here. Measured from the same corpus's
/// `cadence-backoff` cells (n=9 per arm, at `cpu: 0.5`, the quota where they were run): **runc 1 051 524
/// ns/cycle vs gVisor 1 063 829–1 064 962 — a 1.3 % spread across runtimes.** The 1 ms park cap dominates
/// and the sandbox tax is syscall-confined, so the backoff coefficient IS venue-portable and one number
/// is the honest presentation. So under `backoff`
/// this is not a practical reclaim path for the peer-gone-without-FIN case. That is ACCEPTED rather than
/// fixed by shrinking the number, because a budget small enough to matter under `backoff` would evict a
/// LIVE saturating client in well under a second under `spin` — the round-1 BLOCKER, back. The real
/// resolution is **DEBT-17's arrival-aware wait**: a `poll(2)`/`epoll_wait` over the client and link fds
/// makes the kernel deliver EOF and the timeout directly, and this budget stops being the reclaim path at
/// all rather than being tuned.
///
/// PUBLIC because it is the conversion factor an oracle needs between the only observable the budget
/// exposes — the activity it reports — and the thing being budgeted: duty CYCLES. Duplicating the literal
/// in a test would let the two silently diverge the day this changes.
///
/// ★ THE WIRING IS PROVEN BY MEASUREMENT, because this number makes it unprovable any other way. ★ No
/// socket-driven test can spend 1e8 cycles, so within the suite the budget has NO observable effect and a
/// `service_cycle` that passed `ingress` straight through instead of the budget's verdict would look
/// identical — textbook phantom wiring. So it was measured instead: with this constant temporarily set to
/// **1 000**, `l5_bend_not_break::a_stalled_majority_never_evicts_the_client_it_is_back_pressuring` FLIPS
/// to closed and EVERY OTHER ARM OF THAT FILE stays green — no count here, because the file gains arms
/// (the keep-alive arm never produces a refusal, both reclaim arms observe EOF long before 1 000 cycles,
/// and the peer-flood arm is about the ack duty's work count, which the budget does not touch). That is the production path carrying this verdict
/// to the deadline, end to end. `conclave-core/tests/l5_stalled_abort_budget.rs` then pins the TRANSITION
/// itself against the real API, where the full budget is reachable.
pub const MAX_STALLED_ABORT_CYCLES: u64 = 100_000_000;

/// `I` — the FOLLOWER's heartbeat interval (SPEC §10 L5.1-AC2): with no advance for this long, the
/// follower RE-SENDS its latest boundary, so a member that is alive but not progressing keeps proving it
/// exists (Aeron's on-advance-OR-heartbeat shape). It is what gives the follower its first clock, and
/// [`crate::replication::FollowerNode`] reads it on the SAME cached-clock cadence this module already
/// runs — never per received frame.
///
/// # ★ THE DERIVATION — from the terms SPEC §10 records as MEASURED, never imported ★
///
/// The executable form is `conclave-core/tests/l51_derivation.rs`; this is the argument behind it.
/// Aeron's own 200 ms heartbeat interval is deliberately NOT imported: it is not the dominant term here.
///
///  * **Floor (physics, GATED).** `I` must exceed the SENDER's own duty-cycle resolution — the follower
///    runs a hard-wired [`crate::idle::IdleStrategy::backoff`] whose park caps at 1 ms — or the ladder,
///    not this constant, sets the heartbeat rate.
///  * **★ THE GOVERNING TERM, AND IT IS OURS: the sender's own OBSERVATION WINDOW, not the network. ★**
///    The follower samples its clock once per [`CLOCK_REFRESH_CYCLES`] duty cycles, and BOTH sides of the
///    comparison are cached values written at a sample (`cached_nanos` moves only there, and
///    `last_beat_nanos` is always assigned from it), so the elapsed span it can ever see is a whole number
///    of windows and the beat period it can actually HOLD is `ceil(I / window) × window`.
///
///    Two consequences, and the SECOND one is the finding:
///    (a) an `I` ABOVE one window ALIASES to two — a 1 s interval would beat every ~2 s;
///    (b) **every `I` in `(0, window]` emits at EXACTLY one beat per window, so on the product `backoff`
///    default `I = 100 ms` and `I = 500 ms` are BEHAVIOURALLY IDENTICAL on an idle link.** `I` cannot buy
///    detection speed there at all — **the WINDOW is the term to attack**, which is the same conclusion
///    the ≈4.6× ordering reaches from the detector's side: if detection latency disappoints, the fix is
///    our idle strategy (a D13 question the drift gate arbitrates), never the network.
///
///    One window is **≈985 ms DERIVED** from the shipped ladder and **1.08 s at its longest COMMITTED
///    measurement** (ENVELOPE §1d's runc/gVisor container venues, n=9 per arm). *(The macOS dev box
///    observes 1.29–1.32 s, but D10 excludes it as a venue and D3 records no artifact for it, so it is an
///    OBSERVATION — magnitude only — and parameterises nothing here.)*
///  * **Why 500 ms, then.** It is at or below the SMALLEST of those three windows, so on every venue an
///    idle follower beats at EVERY sample it takes — the finest cadence the ladder allows — and the 2×
///    margin under the derived window is what keeps that true when a window is SHORTENED by work.
///  * **The rung's OPEN question, and the REGIME its answer is scoped to** (NOT gated — rule 6: a guard on
///    the hypothesis deletes the finding). The L5 consult's opening `I ≈ 100 ms` was questioned because it
///    sits below both measured network floors — the Tail Loss Probe (~208–213 ms, the earliest a loss can
///    be probed for) and the RTO (~210–215 ms, the timeout that governs the repair) — so a heartbeat lost
///    in transit cannot be replaced any faster whatever `I` is.
///
///    ★ **THAT ARGUMENT OPERATES ONLY IN THE SHORT-WINDOW REGIME, and saying so is the point.** ★ It needs
///    `I` to govern the EMITTED rate, which the clause above says it does only when a window is short: a
///    SPINNING follower (the bench measurement peer, ~0.33 ms per window) or a busy-but-not-advancing
///    link. Under the product `backoff` default there is one beat per ~1 s window and a lost heartbeat is
///    repaired long before the next is due, so no loss can stack and the network floor is not the binding
///    term. ~~"A second heartbeat is due before the first has been repaired"~~ and ~~"nine of every ten
///    such frames could not change any verdict"~~ are **STRUCK**: both assume a beat rate that follows `I`,
///    which this constant's own ceiling clause forbids — the false rationale is kept struck rather than
///    deleted so it stays auditable (rule 1).
///
///    And the second one was backwards as well as inapplicable: [`crate::replication::FollowerLink`]
///    re-anchors on ANY arrival in a window, so extra beats inside one are **loss TOLERANCE**, not waste.
///    `I = 500 ms` is chosen for the window argument above; in the short-window regime it additionally
///    clears the measured RTO floor by 2.3×, which is where the consult's concern genuinely applies.
///
/// Cost on an idle link: one 24-byte control frame per WINDOW per link (~24 B/s under `backoff`), and zero
/// on the measured path — the check is a compare against a cached `u64`.
pub const HEARTBEAT_INTERVAL: Duration = Duration::from_millis(500);

/// `T` — the LEADER's per-link progress timeout (SPEC §10 L5.1-AC3): a link from which no control frame
/// has ARRIVED for this long leaves the quorum bag ([`crate::repl_node::LeaderNode`]). Its subject is the
/// PEER's silence — never this node's own unavailability (the v1.17 re-anchor rule, generalized to a peer
/// deadline in [`crate::replication::FollowerLink::close_progress_window`]).
///
/// # ★ THE DERIVATION ★
///
/// A `T` below the measured repair floor MANUFACTURES the failures it detects — one dropped segment would
/// evict a healthy follower, and at n ≥ 3 that is a self-inflicted majority loss. So the margin is
/// derived, not chosen, and every term NAMES THE EVENT it rests on:
///
/// | term | value | what it is |
/// |---|---|---|
/// | `2 × window` | 2 × 1.08 s = **2.16 s** | the sender's beat and the detector's observation ride the SAME [`CLOCK_REFRESH_CYCLES`] window and are INDEPENDENTLY PHASED, so a perfectly healthy IDLE peer's observed beat gap runs to two windows. A `T` below it falsely excludes EVERY idle member at once. Taken at the longest **COMMITTED, CITABLE** window — ENVELOPE §1d's container venues via `max_read_gap_ns`, n=9 per arm, quota-invariant to <0.4% because the loop is park-dominated — never at the derived 985 ms, because under-stating this term evicts a healthy member while over-stating it only delays a verdict |
/// | `+ RTO` | **215 ms** | a heartbeat lost in transit is PROBED for at the Tail Loss Probe and GOVERNED by the retransmit timeout. The bound rests on the **RTO**, never on the TLP: the probe can itself be lost, and the RTO is both the governing and the SLOWER mechanism, so deriving against the TLP would shave the margin. Worst (largest) end across the two captures: `max(215, 210) = 215 ms` |
/// | `+ 2 × RTO` | **430 ms** | …and if that repair is lost too, the next attempt is one DOUBLING away — the ×2 ladder the captures authenticate (`215 → 418`, `210 → 407`), taken at its worst end. **The two rows together are the GEOMETRIC sum `RTO + 2·RTO = 645 ms`, not two attempts at 215 ms**; writing it as `2 × RTO` alone would forget the very doubling this rung measured |
/// | **sum** | **2.805 s** | ratified at **4 s** — leaving **1.195 s** (≈30% of `T`) of headroom |
///
/// ★ **THE `2 × window` TERM IS WHAT DRIVES THIS NUMBER.** ★ The other two terms are the network's and
/// total 645 ms; this one is OURS and is 3.3× larger. It is why the rung's headline holds at the sender's
/// side as well as the detector's: if detection latency disappoints, the thing to attack is our idle
/// strategy (a D13 question the drift gate arbitrates), not the network.
///
/// ~~*"`l51_derivation.rs` gates `T >= cadence + RTO = 1.2 s`, weaker than this derivation by 2.7× — read
/// it as a floor under the floor."*~~ **STRUCK (FIND-4-4): that was true when written and the repair
/// retired it.** The AC5 clause now gates `T >= 2 × WORST_REFRESH_WINDOW + 3 × RTO_FLOOR` — the SAME shape
/// and the same terms as the table above, so the parameter is BOUND rather than merely disclosed. A
/// disclosure of a weakness has to be retired when the weakness is; leaving it would understate a
/// load-bearing test, which is the doc-vs-code divergence class in the direction nobody looks.
///
/// **Where the two still differ, and why this constant is the stricter of them:** the test's clause and
/// this table now take the same window figure. An earlier revision of this table took `2 × 1.32 s` from
/// the macOS dev box — **D10-excluded as a venue and D3-unrecorded as a number, so it could not
/// parameterise a shipped constant** (the same defect the suite repaired on its own side, arriving here
/// from the other direction). Re-based, the derivation is 2.805 s and `T = 4 s` clears it by 30%; it also
/// clears the dev box's own observed healthy gap (`2 × 1.32 = 2.64 s`, an OBSERVATION, magnitude only),
/// which is the venue these tests actually run on.
///
/// ★ **THE TWO RECOVERY MECHANISMS ARE NOT THE SAME QUANTITY, and *"first retransmit"* is NOT *"RTO
/// elapsed"*.** ★ Kernel counters separate them exactly (`TcpExtTCPLossProbes` 0→1 and `TcpExtTCPTimeouts`
/// 0→4 against 5 observed retransmits — `1 + 4 = 5`, no residual): the EARLIEST recovery attempt is a
/// **Tail Loss Probe** and the first true **RTO** is the one behind it. They land within ~2 ms of each
/// other on the measured loopback venue ONLY because its SRTT is microseconds, so each falls on its own
/// floor; that they would still agree on a larger-SRTT venue is a PREDICTION nobody has measured, and this
/// derivation gates on neither it nor the TLP.
///
/// # What a modest `T` costs, and why it is safe
///
/// Exclusion is REVOCABLE and it is not a close: the link keeps its socket, keeps being streamed to, and
/// re-enters the bag at the first sample after a frame arrives again. Worst-case detection latency for a
/// genuinely dead member is `T` + one window ≈ 5.3 s — inside [`DEFAULT_SESSION_TIMEOUT`]'s scale, and
/// far inside the ~50–89 ms CFS / 167–224 ms gVisor transients the rung exists to SURVIVE rather than
/// detect.
pub const LINK_PROGRESS_TIMEOUT: Duration = Duration::from_secs(4);

/// [`HEARTBEAT_INTERVAL`] in nanoseconds — the comparison the follower's duty cycle actually makes,
/// folded at compile time so no `Duration` arithmetic lands on a duty cycle.
pub(crate) const HEARTBEAT_INTERVAL_NANOS: u64 = HEARTBEAT_INTERVAL.as_nanos() as u64;

/// [`LINK_PROGRESS_TIMEOUT`] in nanoseconds — the same, for the leader's per-link deadline.
pub(crate) const LINK_PROGRESS_TIMEOUT_NANOS: u64 = LINK_PROGRESS_TIMEOUT.as_nanos() as u64;

/// One reading of the node's CACHED clock, plus the count of samples that produced it (L5.1).
///
/// The two are carried TOGETHER because either alone is unusable: the reading says WHAT time the node
/// believes it is, and the count says WHETHER a window closed — and with a clock that has not moved (a
/// throttled node, a manual clock in a test) the reading cannot answer the second question. A duty that
/// keyed a deadline on the reading alone would silently stop evaluating deadlines whenever time appeared
/// to stand still.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct ClockEpoch {
    /// How many real-clock samples this node has taken — monotone. A CHANGE means a cadence window (or a
    /// keep-alive's fresh read) CLOSED, which is the only moment a deadline may be evaluated.
    pub(crate) samples: u64,
    /// The cached reading the most recent sample installed. Read by a deadline instead of the real clock,
    /// which is what keeps `clock_gettime` off the duty cycle (SPEC §5 forbidden-pattern-2/6).
    pub(crate) nanos: u64,
}

/// The bounded no-progress budget on the back-pressure activity signal (round-2 finding FIND-4.6-5).
///
/// [`IngressActivity::BackPressured`] means "we are holding a complete, authenticated frame we refused",
/// which is evidence the client was alive WHEN IT SENT IT. It is not evidence the client is alive NOW,
/// and while the ABORT is pinned the node may be structurally unable to learn otherwise: if the client
/// has filled the whole bounded receive buffer there is no free tail, the ABORT path's EOF-detecting read
/// no-ops, and the peer's FIN becomes physically unobservable again
/// ([`crate::connection::ClientConnection::ingress_poll`]). An unfalsifiable "the peer is alive" held
/// forever is how a connection becomes an immortal zombie: a duty loop that never returns, a process a
/// supervisor never restarts, and — at this rung, where a node serves exactly one connection — a runtime
/// that can never serve anyone again.
///
/// So the signal is trusted for [`MAX_STALLED_ABORT_CYCLES`] consecutive cycles of demonstrable
/// non-progress and then stops being trusted, which hands the connection back to the ordinary D14
/// deadline. This is the PROGRESS-versus-LIVENESS split landed as a bounded budget rather than as a
/// second timer: "you are not draining" and "you are not there" are different failures, and only the
/// second one is what the session timeout is for.
///
/// ANY of these RESETS the budget, because each is evidence the pairing is not wedged: a dispatched frame
/// of any kind, a cycle with no client frame at all, or apply making forward progress. The last is what
/// makes it safe under `LogFull` — while a backlog is still draining, apply IS progressing, so a client
/// whose commands the node can still answer is never reclaimed with responses owed to it.
pub struct StalledAbortBudget {
    /// Consecutive cycles in which ingress did nothing but REFUSE a frame and apply applied nothing.
    /// Saturating, so a budget already spent stays spent until something resets it.
    stalled_cycles: u64,
}

impl Default for StalledAbortBudget {
    fn default() -> StalledAbortBudget {
        StalledAbortBudget::new()
    }
}

impl StalledAbortBudget {
    /// A fresh budget with nothing spent.
    pub fn new() -> StalledAbortBudget {
        StalledAbortBudget { stalled_cycles: 0 }
    }

    /// Fold one duty cycle's outcome into the budget and return the activity the liveness duty should
    /// see: `ingress` unchanged, except that a [`IngressActivity::BackPressured`] past the budget is
    /// reported as [`IngressActivity::None`] so the deadline governs again.
    ///
    /// `applied` is whether the apply duty made forward progress this cycle
    /// ([`crate::log::ApplyPoll::Applied`]). Cost on the measured path: one compare and one store — the
    /// `Command` arm takes the reset branch, so no clock, no syscall, no allocation, no lock/CAS.
    pub fn observe(&mut self, ingress: IngressActivity, applied: bool) -> IngressActivity {
        if ingress != IngressActivity::BackPressured || applied {
            self.stalled_cycles = 0;
            return ingress;
        }
        self.stalled_cycles = self.stalled_cycles.saturating_add(1);
        if self.stalled_cycles > MAX_STALLED_ABORT_CYCLES {
            IngressActivity::None
        } else {
            ingress
        }
    }
}

/// The liveness verdict for one duty cycle (design §5). [`Timeout`](LivenessAction::Timeout) is the
/// signal for [`crate::session_node::SessionNode`] to close the idle connection.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LivenessAction {
    /// The session has had client activity within its timeout window — keep it open.
    Alive,
    /// The session has been silent past its timeout — close it (the LOCAL, unlogged close decision).
    Timeout,
}

/// The cached-clock liveness manager (design §5). Holds the cached real-time reading, the last-activity
/// deadline anchor, the timeout span, the cadence counter, and the one-`bool` re-anchor flag — plain
/// fields (single-writer `&mut`, no lock/CAS, zero allocation). Seeded at construction from the injected
/// clock (the first, and only construction-time, real read).
pub struct SessionLiveness {
    /// The most recently sampled real-clock reading (refreshed on the [`CLOCK_REFRESH_CYCLES`] cadence and
    /// on every valid KEEPALIVE). The hot COMMAND path reads THIS, never the real clock.
    cached_nanos: u64,
    /// The cached reading at the last observed client frame — the liveness deadline anchor. A session
    /// times out when `cached_nanos - last_activity_nanos >= timeout_nanos`. Re-anchored to the fresh
    /// reading by the sample that closes a window in which a client frame was observed, so the anchor
    /// and the cache are never denominated in incomparable clock epochs (module docs).
    last_activity_nanos: u64,
    /// The configured idle timeout, in nanoseconds.
    timeout_nanos: u64,
    /// Duty cycles since the last real-clock sample; a sample fires (and this resets) at
    /// [`CLOCK_REFRESH_CYCLES`], and a KEEPALIVE's fresh read also resets it.
    cycles_since_sample: u64,
    /// Whether a complete, valid, authenticated client frame has been OBSERVED since the last real-clock
    /// sample — the re-anchor condition (module docs). Set by a COMMAND and by a back-pressure ABORT (one
    /// plain `bool` store: the whole cost of the invariant on the measured path — no clock read, no
    /// syscall, no allocation, no lock/CAS); cleared by every sample, which re-anchors the deadline to
    /// its fresh reading when it was set.
    client_frame_since_sample: bool,
    /// How many real-clock samples have been taken (the construction seed is sample 1). Monotone, and
    /// published through [`epoch`](SessionLiveness::epoch) so a SECOND duty — the leader's per-link
    /// progress timeout — can ride this cadence instead of reading the clock again (L5.1 AC4: the slice
    /// REUSES the `session-tcp-rt` / `session-tcp-repl-rt` curves rather than re-recording them, so it may
    /// not add a clock read to the duty cycle they priced).
    samples: u64,
}

impl SessionLiveness {
    /// Seed the liveness manager with `timeout`, taking the FIRST real-clock reading into the cache. The
    /// activity anchor is seeded to the clock BASELINE (`0`), NOT to this reading — the connection-level
    /// seed (Ambiguity Sweep axis 3): the idle-timeout is measured from connection-open, which is the
    /// clock's zero. For the production per-connection [`crate::clock::SystemClock`] the base IS
    /// ~construction, so the current reading is itself ~0 and the two agree; anchoring the deadline at the
    /// baseline additionally makes "a silent connection times out" independent of exactly WHEN
    /// construction happens to read the clock (a monotonic clock only advances, so a later real reading
    /// crossing `timeout` past the baseline is the honest elapsed span). A silent unauthenticated
    /// connection thereby also times out — the DoS defense for the hard cap of one session slot.
    pub fn new(timeout: Duration, clock: &impl Clock) -> SessionLiveness {
        SessionLiveness {
            cached_nanos: clock.now_nanos(),
            last_activity_nanos: 0,
            timeout_nanos: timeout.as_nanos() as u64,
            cycles_since_sample: 0,
            client_frame_since_sample: false,
            samples: 1, // the construction read above IS a sample
        }
    }

    /// This node's current [`ClockEpoch`] — the cached reading and the sample count that produced it.
    ///
    /// It exists so the leader's per-link progress timeout can ride the cadence this duty already runs
    /// ([`crate::repl_node::LeaderNode`]), which is what makes that timeout cost ZERO additional clock
    /// reads. A plain two-field load: no clock, no syscall, no allocation.
    pub(crate) fn epoch(&self) -> ClockEpoch {
        ClockEpoch {
            samples: self.samples,
            nanos: self.cached_nanos,
        }
    }

    /// Advance the liveness duty by one cycle (design §5), given what the ingress duty dispatched this
    /// cycle ([`IngressActivity`]), and return whether the session is still alive.
    ///
    /// Clock reads follow Aeron's CachedNanoClock rule, split by what was dispatched so ONE mechanism
    /// serves both a saturated command stream and a silent keep-alive'd session — and so a COMMAND (the
    /// MEASURED path) NEVER reads the clock:
    ///  * **Cadence (busy OR idle)** — the cache is refreshed at most once per [`CLOCK_REFRESH_CYCLES`]
    ///    duty cycles, so a saturated command stream reads the real clock ~once per that many commands
    ///    (never a per-command syscall — the co-equal structural drift oracle proves this). This same
    ///    cadence advances the cache during a genuinely idle stretch, so an idle session's timeout is
    ///    detected within [`CLOCK_REFRESH_CYCLES`] cycles of the deadline.
    ///  * **Keep-alive fresh read** — a valid [`IngressActivity::Keepalive`] is OFF the measured command
    ///    path (the `session-tcp-rt` probe sends none), so it reads the clock FRESH and anchors the
    ///    deadline to it — pinning a silent-but-kept-alive session's deadline EXACTLY, robust to cache lag
    ///    AND scheduler starvation. It is UNCONDITIONAL (not gated on any idle-cycle count), so it never
    ///    flakes under CPU contention, and it costs the reused baseline nothing (no keep-alive is ever
    ///    measured). This is the ONLY per-frame clock read.
    ///  * **Command cached refresh + a re-anchor obligation** — an [`IngressActivity::Command`] (a COMMAND
    ///    or a CONNECT — the MEASURED path) refreshes the deadline from the CACHED value with NO clock
    ///    read, and records (one plain `bool` store) that this window HAD a client frame. The next
    ///    [`sample`](SessionLiveness::sample) — the one that CLOSES that window — then RE-ANCHORS the
    ///    deadline to its fresh reading. Without that, a cache that leapt forward because the NODE was
    ///    off-CPU between the two samples would be compared against a pre-freeze anchor and would evict a
    ///    client whose commands this node just dispatched: the timeout's subject is the CLIENT's silence,
    ///    never the NODE's unavailability (module docs). The re-anchor keeps the command path free of any
    ///    clock read — what keeps the reused `session-tcp-rt` baseline honest.
    ///  * **Back-pressure ABORT — the SAME cached refresh** — an [`IngressActivity::BackPressured`] is a
    ///    complete, valid, authenticated command the node is REFUSING because it cannot accept it yet, so
    ///    it is positive evidence of the client's liveness and takes the identical path: cached refresh,
    ///    re-anchor obligation, NO clock read. It therefore adds ZERO clock reads to the command path, and
    ///    both the structural drift oracle and the reused `session-tcp-rt` baseline stay honest.
    ///
    /// So any observed client frame refreshes the deadline anchor — including one the node is holding
    /// under back-pressure, which is what stops a node that cannot commit from evicting the client it is
    /// throttling — while a session from which NO frame was observed in a window is not re-anchored and
    /// times out normally (a silent session, a silent pre-auth squatter, and a squatter dribbling an
    /// incomplete frame are all still closed: received BYTES are not a complete, validated FRAME). The
    /// timeout check runs every cycle off the cached value.
    ///
    /// The slack this introduces is BOUNDED and CONSERVATIVE: the deadline moves from "the sample that
    /// OPENED the frame's window" to "the sample that CLOSED it" — at most ONE [`CLOCK_REFRESH_CYCLES`]
    /// window, and always LATER, so a timeout can only ever be delayed, never fired early.
    pub fn on_cycle(&mut self, ingress: IngressActivity, clock: &impl Clock) -> LivenessAction {
        self.cycles_since_sample += 1;
        // CADENCE (busy OR idle): sample the real clock into the cache once per CLOCK_REFRESH_CYCLES duty
        // cycles. Under a saturated command stream this is ~one real read per CLOCK_REFRESH_CYCLES commands
        // (amortized ~0); during idle it still advances the cache so an idle timeout is detected within
        // CLOCK_REFRESH_CYCLES cycles.
        if self.cycles_since_sample >= CLOCK_REFRESH_CYCLES {
            self.sample(clock);
        }
        match ingress {
            // A valid KEEPALIVE is OFF the measured command path: mark it an observed client frame (the
            // re-anchor obligation, exactly as a COMMAND records it) and immediately CLOSE its window with a
            // fresh `sample` — which reads the clock FRESH and, seeing the obligation, anchors the deadline
            // to that fresh reading in a SINGLE store (no double write). So a keep-alive ALWAYS anchors to a
            // fresh read whether or not a command was already pending in the window, the deadline is EXACT
            // (no window of slack, robust to cache lag / scheduler starvation), and it is UNCONDITIONAL
            // (never gated on an idle-cycle count) ⇒ never flakes under contention. It costs the reused
            // baseline nothing (no keep-alive is ever measured) and is the ONLY per-frame clock read.
            IngressActivity::Keepalive => {
                self.client_frame_since_sample = true;
                self.sample(clock);
            }
            // A COMMAND / CONNECT is the MEASURED path: refresh the deadline from the CACHED value — NO
            // clock read (this is what keeps the reused session-tcp-rt baseline honest) — and record the
            // re-anchor obligation this window's closing sample must discharge (one plain bool store).
            //
            // A back-pressure ABORT takes the SAME arm, deliberately: we are holding a complete, valid,
            // authenticated frame from this client that we refused for our OWN reasons, which is evidence
            // the client is alive, not evidence that it went silent. Routing it through the CACHED refresh
            // (rather than a fresh read) is what keeps its cost at zero clock reads on the command path.
            IngressActivity::Command | IngressActivity::BackPressured => {
                self.last_activity_nanos = self.cached_nanos;
                self.client_frame_since_sample = true;
            }
            IngressActivity::None => {}
        }
        // `saturating_sub`: the anchor is a past cached value and the cache is monotonic (a monotonic
        // clock never runs backwards), so this never underflows.
        if self.cached_nanos.saturating_sub(self.last_activity_nanos) >= self.timeout_nanos {
            LivenessAction::Timeout
        } else {
            LivenessAction::Alive
        }
    }

    /// Take a FRESH real-clock reading into the cache, reset the cadence counter — and discharge the
    /// re-anchor obligation: if a complete, valid, authenticated client frame was OBSERVED in the window
    /// this sample closes, the deadline anchor is re-anchored to this fresh reading.
    ///
    /// This is the invariant that keeps the anchor and the cache in the SAME clock epoch (module docs).
    /// The anchor a COMMAND stamps is the cache — a reading taken at the window's OPENING sample — and
    /// the node may have gone off-CPU for an unbounded span before this closing sample, so the two
    /// readings can straddle a freeze. Re-anchoring on this reading means `cached - last_activity` always
    /// measures how long the CLIENT has been silent (at worst under-counting by the one window in which
    /// its frame is un-timestamped), never how long the NODE was unavailable — nor how long the node was
    /// unable to COMMIT, which is the same error arriving through a peer. A window in which no client
    /// frame was observed is NOT re-anchored, so a genuinely silent session still times out.
    fn sample(&mut self, clock: &impl Clock) {
        self.cached_nanos = clock.now_nanos();
        self.cycles_since_sample = 0;
        self.samples += 1;
        if self.client_frame_since_sample {
            self.last_activity_nanos = self.cached_nanos;
            self.client_frame_since_sample = false;
        }
    }
}
