//! The leader node composition (SPEC §12 rungs L4/L5, §9; §8 D8/D20) — the client session path,
//! replication, and the majority-commit watermark.
//!
//! A [`LeaderNode`] is the leader runtime: ONE thread running the client-facing [`SessionNode`] duty
//! cycle (ingress → append → apply → respond — byte-for-byte L3.1a/L3.1b) PLUS the follower-facing
//! [`FollowerLink`] duties (`replicate_poll` + `ack_poll`) over EVERY configured follower connection. The
//! client PATH gains nothing per command (no clock/alloc/lock/copy); the duty CYCLE gains the two polls
//! per link and one quorum computation over `<= N` plain `u64`s.
//!
//! **At L5 the client's response means "held by a majority", not "applied on one process"** (D8). Each
//! cycle recomputes the quorum estimate — the `k`-th largest of the leader's own append position and the
//! `follower_durable` of every link that has NOT failed closed, with `k` fixed at construction from the
//! CONFIGURED cluster size ([`crate::quorum`]) — and raises the monotone commit watermark to it. That
//! watermark is the apply bound the client path is threaded, so `follower_durable` — observed but never
//! consumed since L4.1a — gains its first PRODUCT consumer here. At D7's weakest setting, "held by a
//! majority" means IN MEMORY on a majority; L6 strengthens it.
//!
//! ```text
//! loop {
//!     commit = max(commit, quorum(append_position ∪ counting links' follower_durable, k))
//!     let work = session.service_cycle(commit)   // client: ingress + apply-to-COMMIT + egress + liveness
//!              + Σ link.replicate_poll(log)      // stream the retained log to each follower
//!              + Σ link.ack_poll(log);           // consume each follower's JOIN handshake + ACKs
//!     link_progress_cycle();                     // L5.1: per-link deadlines, AFTER the acks (AC3/AC4)
//!     if stop { return; }
//!     if session.is_closed() { return; }         // the client is gone/timed out — the leader's purpose
//!     idle.idle(work);                           // D13: back off when there is no work
//! }
//! ```
//!
//! # L5.1: a link stops counting when its FRAMES stop — not when its POSITION stops
//!
//! "Counting links" above is L5.1's addition. A link leaves the quorum bag for two DIFFERENT reasons: it
//! failed CLOSED (EOF / a malformed frame / a refused JOIN — permanent), or no control frame has ARRIVED
//! from it for [`crate::liveness::LINK_PROGRESS_TIMEOUT`] (revocable). The discriminator is the ARRIVAL
//! ([`FollowerLink::frames_arrived`]) and never the work count, because since L5.0 a heartbeat ack and
//! total silence report the same `0` work — so a detector keyed on work (or on the frontier advancing, or
//! on commit moving) would evict exactly the members a container routinely makes unresponsive-but-alive.
//! **A live-but-throttled member stays in the bag at its stale position; at n ≥ 3 excluding it is a
//! self-inflicted majority loss.**
//!
//! # A lost majority BENDS the leader; it never BREAKS it (D17)
//!
//! A dead follower link fails CLOSED and is EXCLUDED from the quorum bag — a frozen in-memory ack dies
//! with its process, so it must stop counting toward NEW commits. With fewer than `k` positions left the
//! estimate is 0, which cannot lower a monotone watermark, so commit STALLS: commands still reach the log,
//! apply stops, the pending-seq FIFO stops draining, ingress ABORT/redelivers at its in-flight cap, and
//! the client's own socket back-pressures. The CLIENT session is never closed for a follower's death, and
//! no ACCEPTED command is lost — once a majority acks again, the backlog drains to full conservation.
//! Exclusion lowers the ESTIMATE, never the WATERMARK: a regression is COUNTED (once per distinct
//! backtrack) and never applied.
//!
//! **"Once a majority acks again" is deliberately not "on rejoin".** L5.0 ships no reconnect path: a
//! [`FollowerLink`]'s closed flag is permanent, `links` is fixed at construction, and nothing re-accepts a
//! follower connection. Recovery here means a still-open link whose acks resume (or, in a wider cluster,
//! a different member's) — never a dead link coming back. Re-JOIN of a closed link lands with the
//! reconnect path at L7.
//!
//! **Never closed INCLUDES the idle-timeout, and that takes a mechanism, not a hope.** A stall outlasting
//! the session timeout is routine in a container (a rolling restart, a reschedule, a drain, a spot
//! preemption), and the ingress ABORT above is the node REFUSING a frame it is holding — so it is reported
//! as [`crate::connection::IngressActivity::BackPressured`] and refreshes the liveness deadline exactly as
//! a dispatched frame does. Without that the leader would evict the very client it is back-pressuring,
//! measuring its OWN inability to commit as its CLIENT's silence.
//!
//! The follower runtime is [`crate::replication::FollowerNode`].

use std::net::TcpStream;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use crate::clock::Clock;
use crate::idle::IdleStrategy;
use crate::liveness::LINK_PROGRESS_TIMEOUT_NANOS;
use crate::log::{Log, Position};
use crate::quorum::{quorum_position, quorum_threshold};
use crate::replication::FollowerLink;
use crate::session::Authenticator;
use crate::session_node::{CommitBound, SessionNode};

/// The leader runtime composition root (design §D20 + the L5 commit core): a client-facing
/// [`SessionNode`] + one follower-facing [`FollowerLink`] per configured follower + the majority-commit
/// watermark + an idle strategy, driven on ONE thread. The client path is byte-for-byte the L3.1a/L3.1b
/// code (composed via [`SessionNode::service_cycle`]); the added replication duties run on the same cycle,
/// bounded by `MAX_REPL_BURST` so they cannot starve the client duties.
pub struct LeaderNode<A: Authenticator, C: Clock> {
    /// The client-facing session (owns the log the leader appends to, applies, and streams).
    session: SessionNode<A, C>,
    /// The follower-facing replication duties, one per configured follower connection.
    links: Vec<FollowerLink>,
    /// The majority threshold `k`, fixed at construction from the CONFIGURED cluster size
    /// (`links.len() + 1`). ★ NEVER recomputed from the links currently open ★ — see [`crate::quorum`]
    /// for the defect that would be (a majority-dead cluster silently reverting to leader-local commit).
    quorum_threshold: usize,
    /// The quorum bag, reused every cycle: the leader's append position plus each OPEN link's
    /// `follower_durable`. Pre-allocated to the configured cluster size, so the per-cycle refill is
    /// `clear` + `push` with no heap traffic (SPEC §5 forbidden-pattern 1).
    ///
    /// Zero heap traffic here holds by INVARIANT, not by construction of the type — `push` on a `Vec`
    /// emits a `RawVec::grow_one` call site whatever the capacity — so it rests on three things at once:
    /// the capacity reserved at construction, `clear()` preserving it, and `links` being fixed. **Mechanism:**
    /// `conclave-core/tests/l5_quorum_zero_alloc.rs` counts process-wide allocations across real
    /// `service_cycle` calls in two regimes, cold and steady; its header carries the measured mutation
    /// table. When membership change lands at L7 and a link can be appended at runtime, that is the guard
    /// that sees it.
    positions: Vec<Position>,
    /// The descending ranked scratch the quorum computation ranks into — allocated ONCE here at
    /// `quorum_threshold` slots and zeroed per call (Aeron's `rankedPositions`,
    /// `ConsensusModuleAgent.java:241`), never per cycle.
    ranked: Vec<Position>,
    /// The MONOTONE commit watermark: the frontier a majority of the configured cluster holds, and the
    /// apply bound the client path is threaded. Only ever raised.
    commit: Position,
    /// The commit position at which a quorum backtrack was last OBSERVED — Aeron's
    /// `lastQuorumBacktrackCommitPosition` guard (`ConsensusModuleAgent.java:2853-2859`), which is what
    /// makes [`quorum_backtracks`](LeaderNode::quorum_backtracks) count DISTINCT backtracks rather than
    /// duty cycles spent in a backtracked state.
    last_backtrack_commit: Position,
    /// How many DISTINCT quorum backtracks have been observed. Reported, never applied.
    quorum_backtracks: u64,
    /// The client session's clock SAMPLE COUNT as of the previous duty cycle. A change means a cadence
    /// window closed, which is the only moment the per-link progress deadlines are evaluated (L5.1) — so
    /// the whole timeout costs a busy cycle one `u64` load and one compare, and costs the node ZERO
    /// additional clock reads (it rides the sample the session liveness duty already takes).
    last_clock_samples: u64,
    /// How the duty loop waits when there is no work (D13). Defaults to [`IdleStrategy::backoff`].
    idle: IdleStrategy,
}

impl<A: Authenticator, C: Clock> LeaderNode<A, C> {
    /// Assemble a TWO-member leader node (this leader + one follower, so `k = 2`) over a connected
    /// `client` stream, a connected `follower` stream, an append-only `log`, an injected `authenticator`
    /// (the D15 seam), and an injected `clock` (the L3.1b liveness source). The client session is built
    /// exactly as a standalone [`SessionNode`] (the client path is unchanged); the follower link is set
    /// non-blocking internally. The idle strategy defaults to the product-default
    /// [`IdleStrategy::backoff`] (override with [`with_idle`](LeaderNode::with_idle)).
    pub fn new(client: TcpStream, follower: TcpStream, log: Log, authenticator: A, clock: C) -> LeaderNode<A, C> {
        Self::with_link(client, FollowerLink::new(follower), log, authenticator, clock)
    }

    /// Assemble a TWO-member leader node over an ALREADY-CONSTRUCTED [`FollowerLink`] — the same
    /// composition as [`new`](LeaderNode::new), for a caller that had to drive the link BEFORE the client
    /// existed.
    ///
    /// The bench leader child is exactly that caller: it must dial its follower and complete the JOIN
    /// handshake *before* it connects back to its driver (the L4.1b §4 measurement rendezvous — a cell
    /// whose replication link never came up would otherwise publish a plausible curve that measured a
    /// plain [`SessionNode`]). Validating that JOIN needs the `log`, and the client stream does not exist
    /// yet, so the link is built and joined first and handed over here.
    pub fn with_link(client: TcpStream, link: FollowerLink, log: Log, authenticator: A, clock: C) -> LeaderNode<A, C> {
        Self::with_links(client, vec![link], log, authenticator, clock)
    }

    /// Assemble a leader node over N ALREADY-CONSTRUCTED [`FollowerLink`]s — the general composition, and
    /// the one the CONFIGURED cluster size comes from: `configured_members == links.len() + 1`, so
    /// `k = quorum_threshold(links.len() + 1)` is fixed HERE, once, and never revised from how many links
    /// are open at any later moment ([`crate::quorum`] works the defect that would be).
    ///
    /// The ranked scratch is allocated here too (Aeron allocates `rankedPositions` once at construction,
    /// `ConsensusModuleAgent.java:241`), so the per-cycle commit computation touches the heap never.
    ///
    /// # ★ THIS IS THE DOOR TO n >= 3, AND TWO OBLIGATIONS ARE OWED BEFORE IT SHIPS (L5.3) ★
    ///
    /// The commit ARITHMETIC is general and exercised at n=3 by
    /// `conclave-core/tests/l5_three_node_quorum.rs`. What is not yet general is the pair of properties
    /// that hold at n=2 only because commit and the single follower's cursor COINCIDE there — and this
    /// constructor is where a future composer passing three links first leaves that coincidence. Both are
    /// stated at their own sites; they are pointed at from here because this is the call that reaches them:
    ///
    ///  * **[`crate::replication::FollowerLink::ack_poll`]'s work-count floor.** Work must follow a change
    ///    in COMMIT, never one link's cursor. At n=2 those are the same quantity; at n >= 3 a laggard
    ///    ratcheting strictly below the watermark reports work on every ack while moving commit not at all.
    ///  * **[`crate::replication::walks_to_boundary`]'s per-call ceiling.** Self-bounding at n=2 (ingress
    ///    caps `append − commit` at `MAX_IN_FLIGHT`); at n >= 3 commit is the *fastest* majority, so a
    ///    laggard's gap is unbounded and its next ack walks all of it. A per-cycle cap plus a catch-up
    ///    measurement cell are owed.
    ///
    /// Neither is reachable from production at L5.0 — the only production root is
    /// [`with_link`](LeaderNode::with_link), n=2, and the leader DIALS, so there is no inbound follower
    /// port — which is why no code change is owed yet and why the panic below is the current boundary.
    ///
    /// # Panics
    /// Panics if `links` is EMPTY. A leader with no followers is a configured single-member cluster and
    /// belongs in a standalone [`SessionNode`]; composing it here would read the apply frontier BEFORE
    /// ingress and cost every command a duty cycle (see the assertion's comment).
    pub fn with_links(
        client: TcpStream,
        mut links: Vec<FollowerLink>,
        log: Log,
        authenticator: A,
        clock: C,
    ) -> LeaderNode<A, C> {
        // A leader with NO links is a configured SINGLE-member cluster, and it must be composed as a
        // standalone `SessionNode` instead — not because the arithmetic breaks (k = 1 and the quorum IS
        // the append position, which is correct), but because of WHEN this type reads it: the commit
        // recompute runs BEFORE `session.service_cycle`, so a zero-link leader would hand the client path
        // the PREVIOUS cycle's append cursor and re-introduce the one-cycle apply delay that
        // `CommitBound::OwnAppend` exists to prevent (`session_node.rs`, and the oracle in
        // `conclave-core/tests/l5_commit_read_order.rs`). For every MULTI-member cluster the read order is
        // immaterial — the leader's append cursor is always the maximum of the offered positions and
        // raising a maximum cannot change the k-th largest for k >= 2 — so the ordering is only wrong in
        // exactly this configuration. A panic rather than a silent slow path: there is no production
        // caller, and a caller that arrives should be told, not quietly penalised.
        assert!(
            !links.is_empty(),
            "LeaderNode::with_links needs at least one follower link — a configured single-member cluster \
             is a standalone SessionNode, whose apply frontier is read AFTER ingress"
        );
        let configured_members = links.len() + 1;
        let threshold = quorum_threshold(configured_members);
        let session = SessionNode::new(client, log, authenticator, clock);
        // Seed every link's progress deadline from the session's CONSTRUCTION sample (L5.1) — no extra
        // clock read. Without it the anchors would sit at the clock's zero while the cache holds "now",
        // and a link built and JOINed BEFORE its leader (the bench leader child's measurement rendezvous
        // dials and hand-shakes its follower before the client stream exists) would be counted as silent
        // for time that passed before this leader began serving at all.
        let epoch = session.clock_epoch();
        for link in links.iter_mut() {
            link.seed_progress_anchor(epoch.nanos);
        }
        LeaderNode {
            session,
            links,
            quorum_threshold: threshold,
            positions: Vec::with_capacity(configured_members),
            ranked: vec![0; threshold],
            commit: 0,
            last_backtrack_commit: 0,
            quorum_backtracks: 0,
            last_clock_samples: epoch.samples,
            idle: IdleStrategy::backoff(),
        }
    }

    /// Override the duty loop's idle strategy (the ruler injects [`IdleStrategy::BusySpin`] to record a
    /// baseline — a parked leader would inflate the client round-trip tail; the product default stays
    /// [`IdleStrategy::backoff`]). The L4.1b client-edge cell is diffed against the committed
    /// `session-tcp-rt` baseline, which was recorded under BusySpin, so the leader must be able to run in
    /// that same regime or the two curves would differ by the idle strategy rather than by replication.
    pub fn with_idle(mut self, idle: IdleStrategy) -> LeaderNode<A, C> {
        self.idle = idle;
        self
    }

    /// Override the CLIENT session's idle timeout (forwarded to [`SessionNode::with_timeout`]). The bench
    /// leader child injects a large measurement timeout so the L3.1b liveness duty never closes a session
    /// mid-recording — the same regime the committed `session-tcp-rt` baseline was recorded under.
    pub fn with_timeout(mut self, timeout: Duration) -> LeaderNode<A, C> {
        self.session = self.session.with_timeout(timeout);
        self
    }

    /// Run the composed duty cycle until `stop` is set (Acquire) OR the CLIENT connection fails closed (a
    /// protocol violation, an idle-timeout, or client EOF — the leader's purpose is serving the client). A
    /// dead FOLLOWER does not end the loop (D17): the link closes, the leader keeps consuming its client
    /// and appending, and — once the surviving members are fewer than `k` — commit stalls until a majority
    /// returns. It BENDS; it does not break.
    pub fn run(&mut self, stop: &AtomicBool) {
        loop {
            let work = self.service_cycle();
            if stop.load(Ordering::Acquire) {
                return;
            }
            if self.session.is_closed() {
                return;
            }
            self.idle.idle(work);
        }
    }

    /// One iteration of the composed leader duty cycle — the commit recompute, the client `service_cycle`,
    /// and `replicate_poll`/`ack_poll` on every link — returning the work count, WITHOUT the stop/idle
    /// wait. The client path is byte-for-byte the L3.1a/L3.1b code; the commit recompute and the
    /// replication polls are the only additions to the cycle.
    ///
    /// The ORDER is the shipped L4 order — the commit watermark is refreshed, then the client is served,
    /// then the links are polled — so the leader still streams a frame in the very cycle it appended it
    /// and the committed `session-tcp-repl-rt` streaming geometry is untouched. The acks consumed by this
    /// cycle's `ack_poll` are therefore honoured by the NEXT cycle's watermark; the alternative order
    /// (links first) merely moves that one cycle from the commit leg to the streaming leg, so it buys
    /// nothing and perturbs a committed measurement.
    pub fn service_cycle(&mut self) -> usize {
        self.recompute_commit();
        let client = self.session.service_cycle(CommitBound::Quorum(self.commit));
        let work = client + self.replication_cycle();
        // ★ THE LIVENESS TICK RUNS AFTER THE ACKS ARE CONSUMED, AND THE ORDER IS THE LOAD-BEARING PART
        // (L5.1 AC4). ★ A leader recovering from its OWN freeze resumes holding a stale cached clock, and
        // the very first cycle can be the one whose cadence sample closes a window: if the deadlines were
        // evaluated BEFORE `replication_cycle`, that sample would install a reading that leapt by the
        // whole frozen span and compare it against anchors stamped pre-freeze, while the peers' frames sat
        // unread in this node's own receive buffer — evicting every live peer in one cycle, which at
        // n >= 3 is a self-inflicted total loss of quorum. Consuming first means those frames are OBSERVED
        // in the window the sample closes, so the v1.17 re-anchor rule fires and the deadline goes on
        // measuring the PEER's silence. Crediting an arrival consumed in this cycle to the window this
        // cycle's sample closed can only DELAY a timeout by at most one window — the conservative
        // direction, and the same one the client's cached-clock duty already takes.
        self.link_progress_cycle();
        work
    }

    /// Whether the CLIENT connection has failed closed (the signal [`run`](LeaderNode::run) exits on).
    pub fn is_closed(&self) -> bool {
        self.session.is_closed()
    }

    /// Whether the FIRST follower connection has failed closed (EOF / a malformed control frame / a
    /// refused JOIN) — the observation handle of the two-member [`new`](LeaderNode::new) /
    /// [`with_link`](LeaderNode::with_link) composition, whose single link this is. A closed link never
    /// impairs the client CONNECTION (D17); with fewer than `k` members left it does stall COMMIT, which
    /// is the point of the rung. For a wider cluster use
    /// [`closed_follower_links`](LeaderNode::closed_follower_links).
    pub fn follower_link_closed(&self) -> bool {
        self.links.first().is_some_and(FollowerLink::is_closed)
    }

    /// How many of the configured follower links have failed CLOSED — the count of members EXCLUDED from
    /// the quorum bag. The observation the fixed-`k` proofs poll: a dead-but-not-yet-excluded link merely
    /// FREEZES its position, which stalls commit under a dynamic-`k` implementation too, so a stall is
    /// only a majority-safety observation once the deaths have been OBSERVED.
    pub fn closed_follower_links(&self) -> usize {
        self.links.iter().filter(|link| link.is_closed()).count()
    }

    /// One iteration of the REPLICATION duties ONLY (`replicate_poll` + `ack_poll` on every link) — the
    /// client path and the commit watermark are not touched. [`run`](LeaderNode::run) never calls it (its
    /// cycle already includes both polls); it exists for a caller that must pump replication while the
    /// client is not being served.
    ///
    /// The bench leader child uses it at EXIT: the client closes, the duty loop returns, and the acks for
    /// the last streamed frames are still in flight. Without a bounded post-run pump the child's report
    /// would print the cursor as it happened to stand at the instant the client hung up — a number that
    /// says more about the follower's idle strategy than about whether replication worked.
    ///
    /// It deliberately returns NOTHING, unlike every `poll` in the runtime: a work count exists to feed an
    /// idle strategy, and this pump's only caller drains against a cursor and a deadline instead. Returning
    /// a count nobody reads would be a contract nothing holds.
    pub fn follower_cycle(&mut self) {
        self.replication_cycle();
    }

    /// The last frame-boundary [`Position`] the FIRST follower link has acked — the observation handle the
    /// bench leader child's exit report publishes, and the two-member composition's only link. It is a
    /// PRODUCT input from L5 on: it is one of the positions the commit watermark is the k-th largest of.
    pub fn follower_durable(&self) -> Position {
        self.links.first().map_or(0, FollowerLink::follower_durable)
    }

    /// The leader's own append cursor — every byte its client's command stream committed. The exit
    /// report's denominator: `follower_durable` means nothing without the append it is chasing.
    pub fn append_position(&self) -> Position {
        self.session.append_position()
    }

    /// The MONOTONE majority-commit watermark: the frontier a quorum of the CONFIGURED cluster holds, and
    /// the bound the client path applies (and therefore responds) to. Never regresses — a lowered estimate
    /// is counted by [`quorum_backtracks`](LeaderNode::quorum_backtracks) and discarded.
    pub fn commit_position(&self) -> Position {
        self.commit
    }

    /// How many DISTINCT quorum backtracks have been OBSERVED — a lowered estimate (a member excluded, or
    /// a majority lost entirely) while the watermark held. Counted ONCE per distinct backtrack, never once
    /// per duty cycle: a per-cycle counter would be a spin-rate meter and could not tell one exclusion
    /// from a hundred.
    pub fn quorum_backtracks(&self) -> u64 {
        self.quorum_backtracks
    }

    /// Recompute the quorum estimate from plain `u64` fields and raise the monotone watermark to it —
    /// once per duty cycle, with NO clock, NO allocation, NO lock/CAS, NO syscall and NO copy (SPEC §5).
    ///
    /// `k` is the CONFIGURED majority, fixed at construction. The bag is this leader's append position
    /// plus the `follower_durable` of every link that has not failed CLOSED — an in-memory ack dies with
    /// its process, so a dead link's frozen position must stop counting toward NEW commits (the inherent
    /// Branch-B window — ack, then die, after commit — is D7's priced risk, not this rung's bug).
    /// Exclusion therefore lowers the ESTIMATE; it never lowers the WATERMARK, because a lowered watermark
    /// would UN-COMMIT a command the client has already been answered for.
    fn recompute_commit(&mut self) {
        let append = self.session.append_position();
        self.positions.clear();
        self.positions.push(append);
        for link in &self.links {
            // Two reasons a member's position leaves the bag, and they are DIFFERENT facts: the link
            // FAILED CLOSED (EOF / malformed / refused JOIN — permanent), or no control frame has ARRIVED
            // from it for `LINK_PROGRESS_TIMEOUT` (L5.1 AC3 — revocable the moment its frames resume). A
            // member that is merely THROTTLED is neither: it heartbeats at its stale position and stays,
            // because excluding it at n >= 3 is a self-inflicted majority loss.
            if !link.is_closed() && !link.is_progress_stalled() {
                self.positions.push(link.follower_durable());
            }
        }
        let estimate = quorum_position(&self.positions, self.quorum_threshold, &mut self.ranked);
        if estimate > self.commit {
            self.commit = estimate;
        } else if estimate < self.commit && self.commit > self.last_backtrack_commit {
            // Aeron's `lastQuorumBacktrackCommitPosition` guard: report the regression ONCE for this
            // watermark, then stay quiet until the watermark has moved on (`ConsensusModuleAgent.java:2853`).
            self.last_backtrack_commit = self.commit;
            self.quorum_backtracks += 1;
        }
    }

    /// Advance the per-link PROGRESS deadlines (L5.1 AC3/AC4) — but only on a cycle whose clock sample
    /// CLOSED a window, which is the only moment a cached-clock deadline may be evaluated at all.
    ///
    /// The cost on every other cycle is one `u64` load and one compare, and the cost on a sampling cycle
    /// is one compare per configured link. **Zero clock reads either way**: the reading comes from the
    /// session liveness duty's existing cadence, which is what lets this slice REUSE the `session-tcp-rt`
    /// / `session-tcp-repl-rt` curves instead of paying to re-record them (a baseline reused over a
    /// changed hot path is a fabricated number). The oracle is
    /// `conclave-core/tests/l51_reanchor.rs::the_per_link_progress_timeout_adds_no_clock_read_to_the_client_command_path`.
    ///
    /// Keying on the SAMPLE COUNT rather than on the reading is deliberate: a node whose clock has not
    /// moved (a manual clock, a stopped VM) still closes windows, and a duty that keyed on the reading
    /// would silently stop evaluating deadlines exactly when time appears to stand still.
    fn link_progress_cycle(&mut self) {
        let epoch = self.session.clock_epoch();
        if epoch.samples == self.last_clock_samples {
            return; // the window is still open — nothing to decide
        }
        self.last_clock_samples = epoch.samples;
        for link in self.links.iter_mut() {
            link.close_progress_window(epoch.nanos, LINK_PROGRESS_TIMEOUT_NANOS);
        }
    }

    /// Drive `replicate_poll` + `ack_poll` on every configured link, returning the total work count. A
    /// closed link's polls are no-ops, so a dead follower costs the cycle nothing.
    fn replication_cycle(&mut self) -> usize {
        let log = self.session.log();
        let mut work = 0usize;
        for link in self.links.iter_mut() {
            work += link.replicate_poll(log);
            work += link.ack_poll(log);
        }
        work
    }
}
