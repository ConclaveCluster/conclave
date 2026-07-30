//! The L4.1 replication-LAYER measurement surface (SPEC §12 rung L4, §8 D18/D19/D20/D21;
//! `deploy/l4/L4.1b-RIG-DESIGN.md` §F1, §F4, §3, §4).
//!
//! Three things live here, and they are three parts of one cell pair:
//!
//!  1. **[`ReplAckProbe`]** — the box-A rig for cell 1 (`repl-ack-rt`): a [`Log`] + a [`FollowerLink`]
//!     and NOTHING else (design §F1). It measures `append → D18 stream → follower splice + boundary/
//!     apply walk → ack encode → leader consume`, so the D4 delta against the committed
//!     `tcp-crossnode-rt` floor (an 8-byte ping-pong on the same wire) isolates replication machinery
//!     **± ONE WAIT-REGIME RESIDUAL whose sign is UNMEASURED** (design claim-register row 4b): the basis
//!     BLOCKS at both ends and pays a kernel wake each way, while this layer SPINS at both ends, because
//!     the D20 duty model multiplexes replicate and ack on one thread and cannot block. The residual's
//!     MAGNITUDE is `UNVERIFIED` as well as its sign (FIND-5-7: an earlier "single-digit µs" here was an
//!     assertion over terms the design declares unmeasured, and is withdrawn; the pump-cadence figure
//!     recorded at Commit B is the measurable half). Both being unknown is precisely why the §5
//!     forbidden-pattern trace — not the number alone — is this cell's load-bearing oracle.
//!     Deliberately NOT a `LeaderNode`: that structurally
//!     requires a connected client stream, and an idle client is not free (a failing `read()` per duty
//!     cycle plus the liveness duty) — the delta would then carry a SECOND unfloored variable on top of
//!     that residual, and unlike the residual this one has no bound at all. The composed `LeaderNode` is what CELL 2 measures, against the right
//!     basis (`session-tcp-rt`). The rig's leader runs NO `poll_apply`: there is no client, nothing
//!     consumes leader responses, and leader apply is not on the append→ack quantity.
//!  2. **The DERIVED metric table** ([`repl_ack_metric`] / [`session_repl_metric`]) — an application of
//!     the frozen D19/RC8 rule, not a new decision. A single fixed metric name is the pre-L4.0
//!     `tcp-pod2pod-rt` collapsed-bucket hazard; the name comes out of the already-audited
//!     [`venue_metric`] derivation over both ends' physically-authenticated IMDS identity, never from a
//!     flag. A loopback curve wearing the cross-node name would diff beautifully against the 48–86 µs
//!     wire floor and PASS — the perfect phantom.
//!  3. **The box-B stateful peer** ([`follower_listen`], the `conclave-follower` binary) and the
//!     **cross-process capacity oracle**. `tcp-echo` is stateless and cannot serve the replication leg.
//!     And the launcher passing `--log-capacity` to both ends is a *shell* agreement, not an executable
//!     one (CLAUDE.md rule 7's exact gap): if box B's region is smaller than the sweep needs,
//!     `ReplError::Overflow` fails it closed MID-SWEEP and burns a paid cell. So the follower ANNOUNCES
//!     its region capacity in its preamble and the rig REFUSES to start a sweep whose required bytes
//!     exceed it — two processes, one arithmetic, checked by code BEFORE any measurement.
//!
//! # The preamble, and why it is not on the D20 wire
//!
//! The D20 follower→leader channel carries ONLY control frames; a text identity line there would decode
//! as a malformed control frame and fail the link closed. So the follower writes its two bench-layer
//! preamble lines (identity, then capacity) BEFORE constructing [`FollowerNode`] (whose constructor
//! sends `REPL_JOIN`), and the rig consumes them with the existing bounded readers BEFORE wrapping the
//! stream in a [`FollowerLink`]. Bench-layer only; **zero bytes of D20 wire change**.

use std::io;
use std::net::{SocketAddr, TcpListener};
use std::time::{Duration, Instant};

use conclave_core::clock::SystemClock;
use conclave_core::command::ADD_OPCODE;
use conclave_core::frame::FRAME_HEADER_LEN;
use conclave_core::idle::IdleStrategy;
use conclave_core::log::{Log, Position};
use conclave_core::replication::{FollowerLink, FollowerNode};

use crate::harness::{ProbeError, samples_for_rate};
use crate::pipelined::PipelinedProbe;
use crate::probes::tcp::{
    IDENTITY_PREAMBLE_TIMEOUT, ImdsField, TCP_CROSSAZ_METRIC, TCP_CROSSNODE_METRIC, TCP_METRIC, VenueIdentity,
    VenueRefusal, accept_external, canonical_ip, connect_with_retry, identity_preamble_line, is_wildcard,
    parse_identity_fields, read_peer_identity, read_preamble_line, read_venue_identity, render_identity_fields,
    venue_metric,
};

// ─── The DERIVED metric table (design §F4 — an application of frozen D19/RC8) ────────────────────────────

/// Cell 1, same-AZ cross-node: the GATING replication-leg layer id, diffed D4 against the committed
/// `tcp-crossnode-rt` wire floor.
pub const REPL_ACK_METRIC: &str = "repl-ack-rt";

/// Cell 1, both ends LOOPBACK: the `$0` rule-3b chain proof's id. A DISTINCT name is one of the three
/// independent guards that stop a laptop curve being read as a cross-node one (the others are the
/// differ's unconditional `MetricMismatch` and the launcher's `EXPECT_METRIC` grep).
pub const REPL_ACK_LOOPBACK_METRIC: &str = "repl-ack-loopback-rt";

/// Cell 1, cross-AZ: **NAME RESERVED** (design §F4). No cross-AZ replication arm runs under the L4.1b
/// campaign — the LAUNCHER refuses it — but the instrument derives honestly rather than hard-coding a
/// refusal, so a future cross-AZ arm (basis: `tcp-crossaz-rt`) changes only the launcher's expectation.
pub const REPL_ACK_CROSSAZ_METRIC: &str = "repl-ack-crossaz-rt";

/// Cell 2, same-AZ cross-node, **LEADER-LOCAL commit**: the CLIENT-EDGE re-gate recorded on the leader
/// WITH replication actively streaming, diffed D4 against the committed `session-tcp-rt`. The client PATH
/// is byte-identical but the duty CYCLE is not (it gained two polls), which is why baseline-reuse is not
/// claimed at L4.1.
///
/// ★ NO GEOMETRY THIS TREE CAN COMPOSE STILL DERIVES THIS ID. ★ It is the name the committed L4.1b
/// baseline wears, and it is kept so that baseline keeps its name — but every `--follower-peer` cell now
/// configures a 2-member cluster, so [`CommitRule::for_configured_members`] returns `Quorum` and the
/// derivation yields [`SESSION_REPL_QUORUM_METRIC`] instead. See [`CommitRule`] for why that matters.
pub const SESSION_REPL_METRIC: &str = "session-tcp-repl-rt";

/// Cell 2, both ends LOOPBACK, **LEADER-LOCAL commit**: the client-edge id the `$0` chain proof and the
/// offline cell-2 suite recorded under before L5.0. Same status as [`SESSION_REPL_METRIC`].
pub const SESSION_REPL_LOOPBACK_METRIC: &str = "session-tcp-repl-loopback-rt";

/// Cell 2, same-AZ cross-node, **QUORUM commit** — what a re-run of the session-repl arm records under
/// from L5.0 on.
///
/// Deliberately NOT `session-tcp-commit-rt`: that id is reserved for the L5.2 campaign, which measures the
/// commit-gated client edge against its own recomposed basis on its own grid (design §4 "Forward"). This
/// one names the L4.1b cell-2 RIG under the new commit rule, which is a different thing from L5.2's cell.
pub const SESSION_REPL_QUORUM_METRIC: &str = "session-tcp-repl-quorum-rt";

/// Cell 2, both ends LOOPBACK, **QUORUM commit** — the id the `$0` chain proof and the offline cell-2
/// suite record under from L5.0 on.
pub const SESSION_REPL_QUORUM_LOOPBACK_METRIC: &str = "session-tcp-repl-quorum-loopback-rt";

/// How a composed cell COMMITS — the SECOND axis of the cell-2 metric, alongside the venue.
///
/// # Why the venue alone is not enough to name a cell-2 curve (round-2 drift finding F3)
///
/// The committed `session-tcp-repl-rt` bytes were recorded at L4.1b, when a leader answered its client at
/// its OWN append position and the follower was an observer. L5.0 changed that expression: the same
/// invocation, over the same wire, now gates every response on a majority ack, so it measures a
/// round-trip with a whole replication leg inside it. **The bytes would be a different measurement under
/// the same name** — and the label check that is supposed to catch exactly this
/// (`scripts/measure-cloud-pair.sh`'s `EXPECT_METRIC` grep) compared the recorded id against a constant
/// the probe also hard-coded, so it would have printed OK. That is CLAUDE.md rule 8's FIELD INFIDELITY:
/// the field read is not the field that identifies the thing.
///
/// The consequence was not hypothetical. A `just record-baseline` / `assemble-baseline` pass over a
/// re-run would have overwritten `bench/baselines/session-tcp-repl-rt.json` with the commit-gated
/// geometry UNDER THE SAME NAME — corrupting the very basis L5.2's D4 diff is recomposed from, with the
/// launcher reporting OK throughout. `l5_committed_baselines_untouched.rs` pins the FILE, so it fires
/// only AFTER the overwrite, where it reads as a stale pin rather than as a corrupted baseline.
///
/// So the commit rule is an INPUT to the derivation, and it is derived from the configured cluster size
/// rather than asserted, exactly as the runtime fixes `k`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CommitRule {
    /// The client's response means "applied on this process" — the L4.1b rule the committed
    /// `session-tcp-repl-rt` baseline was recorded under. No geometry in this tree composes it any more;
    /// the variant exists so the derivation states the rule instead of assuming it, and so the committed
    /// baseline's name still has a derivation that produces it.
    LeaderLocal,
    /// The client's response means "held by a majority" (L5.0 on): `k >= 2`, so a response waits for a
    /// follower ack and the measured round trip contains a replication leg.
    Quorum,
}

impl CommitRule {
    /// Derive the rule from the CONFIGURED cluster size — the same `(n >> 1) + 1` the runtime fixes `k`
    /// from (`conclave_core::quorum::quorum_threshold`), so the label and the behaviour cannot disagree.
    /// `k >= 2` is precisely "a response needs someone else's ack".
    pub fn for_configured_members(configured_members: usize) -> CommitRule {
        if (configured_members >> 1) + 1 >= 2 {
            CommitRule::Quorum
        } else {
            CommitRule::LeaderLocal
        }
    }
}

/// The configured cluster size a cell-2 child composes: `--follower-peer` takes exactly ONE peer and
/// hands it to `LeaderNode::with_link`, which configures `links.len() + 1` members. Named here, once, so
/// the metric derivation and the geometry cannot drift apart in separate literals.
pub const CELL2_CONFIGURED_MEMBERS: usize = 2;

/// Why a REPLICATION venue was refused. A NEW error type rather than a new [`VenueRefusal`] variant: the
/// L4.0 enum is frozen and matched exhaustively by `bench/tests/l4_crossnode_venue.rs`.
#[derive(Debug)]
pub enum ReplVenueRefusal {
    /// The underlying venue authentication refused (same instance, or a failed/incoherent IMDS read).
    Venue(VenueRefusal),
    /// The venue is cross-AZ and this cell has no cross-AZ arm at L4.1b (design §F4: "child refuses").
    /// Publishing a cross-AZ client-edge curve against the same-AZ `session-tcp-rt` basis would price
    /// the wider wire as layer overhead.
    CrossAzUnsupported,
}

impl std::fmt::Display for ReplVenueRefusal {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            ReplVenueRefusal::Venue(refusal) => write!(f, "the replication venue was refused: {refusal:?}"),
            ReplVenueRefusal::CrossAzUnsupported => write!(
                f,
                "the replication client-edge cell has no cross-AZ arm at L4.1b (design §F4)"
            ),
        }
    }
}

impl std::error::Error for ReplVenueRefusal {}

/// Derive **cell 1**'s metric from both ends' physically-authenticated venue identity, by MAPPING the
/// already-audited [`venue_metric`] onto the replication layer's names (design §F4). It never
/// re-derives the venue itself — a second, unaudited authenticator is the RC8 hazard again.
pub fn repl_ack_metric(local: &VenueIdentity, peer: &VenueIdentity) -> Result<&'static str, ReplVenueRefusal> {
    match authenticated_venue(local, peer)? {
        TCP_METRIC => Ok(REPL_ACK_LOOPBACK_METRIC),
        TCP_CROSSNODE_METRIC => Ok(REPL_ACK_METRIC),
        TCP_CROSSAZ_METRIC => Ok(REPL_ACK_CROSSAZ_METRIC),
        // A venue id this mapping does not know is not a venue this layer can label. Fail CLOSED rather
        // than emit a plausible name for a physical path nobody has mapped (rule 5's posture: a hole is
        // never a benign default).
        _ => Err(ReplVenueRefusal::Venue(VenueRefusal::LookupFailed)),
    }
}

/// Derive **cell 2**'s metric from BOTH axes — the authenticated venue AND the [`CommitRule`] the
/// composed cluster runs under — with ONE divergence from cell 1: a cross-AZ venue is REFUSED
/// ([`ReplVenueRefusal::CrossAzUnsupported`]) rather than given a reserved name, because the client-edge
/// cell's D4 basis (`session-tcp-rt`) is a same-AZ measurement.
///
/// The commit rule is a parameter and not a constant here for the reason [`CommitRule`] works out: a
/// curve's id has to identify the GEOMETRY it measured, and after L5.0 the venue no longer does that on
/// its own. `rule` must be DERIVED from the composed cluster
/// ([`CommitRule::for_configured_members`]), never asserted at the call site.
pub fn session_repl_metric(
    local: &VenueIdentity,
    peer: &VenueIdentity,
    rule: CommitRule,
) -> Result<&'static str, ReplVenueRefusal> {
    match (authenticated_venue(local, peer)?, rule) {
        (TCP_METRIC, CommitRule::LeaderLocal) => Ok(SESSION_REPL_LOOPBACK_METRIC),
        (TCP_METRIC, CommitRule::Quorum) => Ok(SESSION_REPL_QUORUM_LOOPBACK_METRIC),
        (TCP_CROSSNODE_METRIC, CommitRule::LeaderLocal) => Ok(SESSION_REPL_METRIC),
        (TCP_CROSSNODE_METRIC, CommitRule::Quorum) => Ok(SESSION_REPL_QUORUM_METRIC),
        (TCP_CROSSAZ_METRIC, _) => Err(ReplVenueRefusal::CrossAzUnsupported),
        _ => Err(ReplVenueRefusal::Venue(VenueRefusal::LookupFailed)),
    }
}

/// The one call into the audited venue authenticator, lifting its refusal into [`ReplVenueRefusal`].
fn authenticated_venue(local: &VenueIdentity, peer: &VenueIdentity) -> Result<&'static str, ReplVenueRefusal> {
    venue_metric(local, peer).map_err(ReplVenueRefusal::Venue)
}

/// A LOOPBACK end's identity: no cross-node identity BY CONSTRUCTION — a fact, never a failed read
/// (rule 5: `absent != null != 0`, and the two states derive DIFFERENT outcomes).
fn loopback_identity() -> VenueIdentity {
    VenueIdentity {
        instance_id: ImdsField::AbsentByConstruction,
        az: ImdsField::AbsentByConstruction,
    }
}

/// Derive the venue metric for a peer at `peer_addr` whose announced identity is `peer_identity`,
/// through `map` (the cell's name mapping).
///
/// A LOOPBACK peer ADDRESS is the authoritative fact and is checked BEFORE any IMDS read, so the `$0`
/// chain proof runs on a box with no IMDS at all and can never refuse (design §F4, the loopback row).
/// A ROUTABLE peer is a cross-node venue: THIS box's own IMDS identity is combined with the peer's
/// authenticated announcement, and a failed / incoherent / same-instance venue REFUSES the run.
pub(crate) fn derive_venue(
    peer_addr: SocketAddr,
    peer_identity: &VenueIdentity,
    // `impl Fn`, not a bare `fn` pointer: cell 2's mapping takes a second axis (the `CommitRule` its
    // composed cluster derives to), and the caller supplies it by capture. A `fn` pointer would force
    // that axis to become a call-site literal — which is the hard-coded label this seam exists to refuse.
    map: impl Fn(&VenueIdentity, &VenueIdentity) -> Result<&'static str, ReplVenueRefusal>,
) -> io::Result<&'static str> {
    // Canonicalised: `[::ffff:127.0.0.1]` is not `::1`, so a naive `is_loopback()` would send a mapped
    // loopback peer down the IMDS path and REFUSE it. That fails closed, but it is still the wrong
    // classification, and the two tests must agree on what an address denotes.
    let (local, peer) = if canonical_ip(peer_addr.ip()).is_loopback() {
        (loopback_identity(), loopback_identity())
    } else {
        (read_venue_identity(), peer_identity.clone())
    };
    map(&local, &peer).map_err(|refusal| {
        io::Error::new(
            io::ErrorKind::InvalidInput,
            format!(
                "REFUSING the replication cell: the venue could not be authenticated ({refusal}). The \
                 metric a replication curve records under is DERIVED from both ends' IMDS identity, never \
                 a flag — a same-instance pair (one box), a failed IMDS read, or an incoherent identity is \
                 not a measurable cross-node venue (design §F4, RC8)"
            ),
        )
    })
}

// ─── The cross-process capacity oracle (design §3, CLAUDE.md rule 7) ─────────────────────────────────────

/// The bench-layer capacity preamble's field prefix. Deliberately distinct from the identity line's
/// fields so a mis-ordered preamble fails the parse rather than decoding as the wrong fact.
const CAPACITY_FIELD: &str = "capacity=";

/// One appended sample is a 24-byte DATA frame: the 8-byte L1 header + a 16-byte command record,
/// already 8-aligned. The per-sample append size BOTH ends' capacity arithmetic must agree on.
const COMMAND_FRAME_BYTES: usize = FRAME_HEADER_LEN + COMMAND_RECORD_LEN;

/// The 16-byte command record every offered sample appends.
const COMMAND_RECORD_LEN: usize = 16;

/// Slack added to the sweep-sized capacity — a safety margin over the exact append count (the
/// `session_log_capacity_for_sweep` discipline).
const LOG_CAPACITY_SLACK_BYTES: usize = 64 * 1024;

/// Refuse a log capacity outside [`Log::with_capacity`]'s two DOCUMENTED PRECONDITIONS, fail-closed,
/// before any allocation or socket work.
///
/// `Log::with_capacity` `assert!`s both; an assert is a PANIC, and a panic on a paid box is not a
/// refusal — it is a burnt cell with a backtrace. This is the mirror for the entry point that computes
/// its capacity in code, and it is bound to the constructor by
/// `the_capacity_pre_check_refuses_exactly_what_the_log_constructor_panics_on` (a biconditional, in both
/// directions).
///
/// The sibling CLI mirrors are NOT all equally tight, and the asymmetry is stated rather than implied:
/// `conclave-follower` and `conclave-node` check BOTH bounds (`< FRAME_HEADER_LEN` and `> i32::MAX`),
/// while the LAUNCHER mirrors only the UPPER one exactly (`-le 2147483647`) and the lower one merely as
/// `^[1-9][0-9]*$` — "at least 1", not "at least `FRAME_HEADER_LEN`". A capacity in `1..8` therefore
/// passes the launcher and is refused HERE, on box A, before any measurement: fail-closed, one step
/// later than it could be.
pub fn check_log_capacity(capacity_bytes: usize) -> io::Result<()> {
    if capacity_bytes < FRAME_HEADER_LEN {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            format!(
                "a log capacity must hold at least one frame header ({FRAME_HEADER_LEN} bytes); got \
                 {capacity_bytes}"
            ),
        ));
    }
    if capacity_bytes > i32::MAX as usize {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            format!(
                "a log capacity must fit the i32 frame-length word (at most {}); got {capacity_bytes}",
                i32::MAX
            ),
        ));
    }
    Ok(())
}

/// Render the follower's capacity announcement: a NEWLINE-TERMINATED second preamble line, written
/// after the identity line and before any D20 wire byte.
pub fn render_capacity_preamble(capacity_bytes: usize) -> String {
    format!("{CAPACITY_FIELD}{capacity_bytes}\n")
}

/// Parse a capacity announcement, FAIL-CLOSED on a missing or garbled field.
///
/// A default here would silently disable the whole cross-process oracle: a benign fallback would either
/// refuse every sweep or admit every one, and the second is the paid-cell burn (`ReplError::Overflow`
/// mid-sweep) this oracle exists to prevent. A non-conforming peer is not a measurable venue.
pub fn parse_capacity_preamble(line: &str) -> io::Result<usize> {
    let malformed = || {
        io::Error::new(
            io::ErrorKind::InvalidData,
            format!("the follower's capacity preamble is malformed (expected `{CAPACITY_FIELD}<bytes>`): {line:?}"),
        )
    };
    line.trim()
        .strip_prefix(CAPACITY_FIELD)
        .ok_or_else(malformed)?
        .parse::<usize>()
        .map_err(|_| malformed())
}

/// The bytes the WHOLE sweep appends: `Σ_rates (warmup + samples_for_rate(rate, n_ceiling)) × 24 +
/// slack` (the `session_log_capacity_for_sweep` discipline).
///
/// Load-bearing on BOTH ends: the log NEVER wraps and `LogFull` is terminal, so the leader's log must
/// hold every frame of the whole sweep — and **box B's region must be at least as large**, or
/// `ReplError::Overflow` fails the follower closed mid-sweep and burns a paid cell.
pub fn repl_log_capacity_for_sweep(rates: &[u64], n_ceiling: u64, warmup: u64) -> usize {
    let appends: u64 = rates
        .iter()
        .map(|&rate| warmup.saturating_add(samples_for_rate(rate, n_ceiling)))
        .fold(0u64, |acc, count| acc.saturating_add(count));
    (appends as usize)
        .saturating_mul(COMMAND_FRAME_BYTES)
        .saturating_add(LOG_CAPACITY_SLACK_BYTES)
}

// ─── The box-A rig: a Log + a FollowerLink, and nothing else (design §F1) ────────────────────────────────

/// The cell-1 replication-leg rig: it owns the leader's [`Log`] and ONE [`FollowerLink`], and drives
/// exactly those two duties.
///
/// [`offer`](PipelinedProbe::offer) appends one command frame and returns its **END** boundary — the
/// post-append `append_position()`, never the START position `Log::append` returns (design §2/C2).
/// [`poll_completions`](PipelinedProbe::poll_completions) runs one `replicate_poll` + `ack_poll` cycle
/// and reports the follower's acked frontier: BOTH the gap-filler and the completion source, because
/// without it the leader never streams and the follower never acks — they are duties on this thread.
pub struct ReplAckProbe {
    /// The leader's retained log — pre-sized to the whole sweep (it never wraps; `LogFull` is terminal).
    log: Log,
    /// The leader-side replication duty over the one follower connection.
    link: FollowerLink,
    /// The DERIVED metric this rig's curve records under (design §F4), never a flag.
    metric: &'static str,
    /// The highest acked frontier observed so far — clamped monotonic, since the engine's completion
    /// rule requires a monotonic frontier and a peer is not trusted to be well-behaved.
    frontier: Position,
    /// The 16-byte command record every sample appends (`ADD key=0 operand=1`) — a reused `Copy` array,
    /// so the measured offer path allocates nothing.
    record: [u8; COMMAND_RECORD_LEN],
}

impl ReplAckProbe {
    /// Connect OUT to a `conclave-follower` peer, consume its two bench-layer preamble lines, REFUSE the
    /// sweep if the peer's announced region is smaller than `required_bytes`, derive the venue metric,
    /// and hand back the rig.
    ///
    /// The refusal happens BEFORE any measurement — a rig that started the sweep and only discovered the
    /// shortfall mid-stream is exactly the `ReplError::Overflow` that burns a paid cell.
    ///
    /// FAIL-CLOSED throughout: `connect_timeout` bounds a RETRY of a REFUSED connection only (box B may
    /// still be re-binding between runs — the same race `floor --listen-timeout` exists for); every
    /// other error returns at once, since a retry loop that swallowed every error would turn a real
    /// fault into a slow timeout.
    pub fn connect_to_peer(
        peer: SocketAddr,
        required_bytes: usize,
        connect_timeout: Duration,
    ) -> io::Result<ReplAckProbe> {
        // `Log::with_capacity` ASSERTS both of these, and a panic on a paid box is not a refusal: every
        // sibling path (`conclave-follower`'s CLI, `conclave-node`'s CLI, the launcher's validation)
        // refuses fail-closed instead, and so does this one — BEFORE any socket work.
        check_log_capacity(required_bytes)?;
        let stream = connect_with_retry(peer, connect_timeout)?;
        stream.set_nonblocking(false)?;
        stream.set_nodelay(true)?;
        // The preamble is read on a BLOCKING socket with a bounded read timeout, before the link goes
        // non-blocking: one identity line, then one capacity line, then the D20 wire is untouched.
        stream.set_read_timeout(Some(IDENTITY_PREAMBLE_TIMEOUT))?;
        let peer_identity = read_peer_identity(&stream)?;
        let announced = parse_capacity_preamble(&read_preamble_line(&stream)?)?;
        if announced < required_bytes {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                format!(
                    "REFUSING the sweep before measuring: the follower peer at {peer} announced a log region \
                     of {announced} bytes, but this sweep appends {required_bytes} bytes. Raise box B's \
                     `--log-capacity` to at least {required_bytes}. (A sweep started against an undersized \
                     region fails closed MID-STREAM with ReplError::Overflow — a burnt cell, not a refusal.)"
                ),
            ));
        }
        let metric = derive_venue(peer, &peer_identity, repl_ack_metric)?;
        // The rig's log holds the WHOLE sweep: it never wraps and `LogFull` is terminal.
        Ok(ReplAckProbe {
            log: Log::with_capacity(required_bytes),
            link: FollowerLink::new(stream),
            metric,
            frontier: 0,
            record: command_record(),
        })
    }
}

/// The 16-byte `ADD key=0 operand=1` command record every offered sample appends (opcode @0, key @1,
/// require-zero pad @2..8, LE operand @8..16) — the same per-sample shape the session probe submits, so
/// the frame the replication leg carries is the frame a real client command produces.
fn command_record() -> [u8; COMMAND_RECORD_LEN] {
    let mut record = [0u8; COMMAND_RECORD_LEN];
    record[0] = ADD_OPCODE;
    record[1] = 0; // key 0
    record[8..16].copy_from_slice(&1u64.to_le_bytes());
    record
}

impl PipelinedProbe for ReplAckProbe {
    fn metric(&self) -> &str {
        self.metric
    }

    fn offer(&mut self) -> Result<Position, ProbeError> {
        self.log
            .append(&self.record)
            .map_err(|_| ProbeError::new("the leader log is FULL — the sweep out-ran its pre-sized region"))?;
        // ★ THE COMPLETION KEY IS THE FRAME **END** BOUNDARY (design §2/C2). ★ `append` returns the
        // frame's START, but an ack carries the APPLIED END boundary — so keying on the return value
        // would mark every sample complete one frame early, and at the drain the LAST append would count
        // complete while its frame was un-acked, greening a lost tail frame under the D17 zero-loss
        // oracle. `append_position()` after the append IS that END.
        Ok(self.log.append_position())
    }

    fn poll_completions(&mut self) -> Result<Position, ProbeError> {
        self.link.replicate_poll(&self.log);
        self.link.ack_poll(&self.log);
        if self.link.is_closed() {
            // EOF / a malformed control frame / a refused JOIN / a semantically invalid ack. The link can
            // never ack again, so waiting out the drain deadline would only delay an outcome already
            // decided: the rate is a lost sample. (The PRODUCT does not BREAK on a dead follower — D17: it
            // keeps consuming and appending its client's commands, and from L5.0 a 2-member cluster that
            // lost its follower stops ANSWERING them until a majority returns. This is the instrument
            // refusing to publish a leg it can no longer measure, not a product failure.)
            return Err(ProbeError::new(
                "the follower link closed (EOF, a malformed or invalid control frame, or a refused JOIN)",
            ));
        }
        let durable = self.link.follower_durable();
        // ★ THE INSTRUMENT'S OWN CLAMP, on top of the link's fail-closed validation. ★ A frontier past
        // what this leader has APPENDED would complete every pending sample at once and manufacture an
        // impossibly fast curve — and the drift gate is ONE-SIDED (D4 fails a curve that is too slow,
        // never one that is too fast), so nothing downstream would refuse it. Refusing here turns the
        // whole rate into `RUN INVALID reason=LostSample` instead. This is defence in depth, not a
        // duplicate: the link's check bounds an ack by what was SENT, this one by what was APPENDED, and
        // a regression that fails either one open still cannot publish.
        if durable > self.log.append_position() {
            return Err(ProbeError::new(
                "the follower acked a position beyond the leader's append cursor — refusing to complete \
                 samples against bytes that were never appended",
            ));
        }
        self.frontier = self.frontier.max(durable);
        Ok(self.frontier)
    }
}

// ─── The box-B stateful peer (design §4) ─────────────────────────────────────────────────────────────────

/// The box-B peer's WAIT REGIME — the D13 choice, carried as a `Copy` selector rather than a built
/// [`IdleStrategy`] so each accepted connection gets a FRESH one.
///
/// The freshness is a real property, not a borrow-checker workaround: `IdleStrategy::Backoff` carries its
/// escalation position (`idle_count`), so a strategy reused across the re-accept loop would start
/// connection 2 already deep in the park ladder — an artefact of connection 1's tail leaking into
/// connection 2's first cycles, on a peer whose whole contract is to be fresh per connection.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FollowerIdle {
    /// Never yield the CPU. The MEASUREMENT default: the D4 basis `tcp-crossnode-rt`'s peer blocks in
    /// `read_exact` and is kernel-woken, so a parked peer would add its park to the gated percentiles.
    Spin,
    /// The product-default backoff ladder (D13). Selectable because whether the follower duty should spin
    /// or park under a CFS quota is D13's OPEN question (DEBT-17), and a peer that could not vary it
    /// would leave the hypothesis untestable while appearing covered.
    Backoff,
}

impl FollowerIdle {
    /// A FRESH strategy for one connection.
    fn strategy(self) -> IdleStrategy {
        match self {
            FollowerIdle::Spin => IdleStrategy::BusySpin,
            FollowerIdle::Backoff => IdleStrategy::backoff(),
        }
    }
}

/// Serve the box-B replication peer: bind `addr`, announce it, and run a re-accept loop of EXACTLY
/// `count` iterations, constructing a **FRESH [`FollowerNode`] per accepted connection**.
///
/// # Why EXACTLY `count`, and why fresh each time
///
/// The launcher drives one full-size warmup plus M measured runs as SEPARATE box-A processes, i.e.
/// `1 + M` sequential connections, and reaps this loop's exit status as the "the peer served every run
/// cleanly" verdict (`measure-cloud-pair.sh`). A peer that exited early would let a campaign publish
/// runs that were never served; a peer that lingered would hang the launcher's `wait` past the
/// cloud-init self-destruct backstop.
///
/// **Fresh per connection** is the shape L4.1a's design §C4 established as production reconnect at L4:
/// `FollowerNode::new` unconditionally sends `REPL_JOIN {0,0}`, and `Follower::rejoin_at` has no
/// production caller. Reusing one follower across the loop is invisible at `count == 1` and then
/// corrupts run #2 of a paid pair — connection 2's bytes would splice at the carried
/// `append_position`, so the leader would complete samples against a frontier covering bytes it never
/// sent (or the fresh leader's `validate_join` would refuse the carried position and starve the ack).
///
/// # ★ Why the peer's WAIT REGIME is an injected parameter and not a constant ★
///
/// `idle` is how this peer waits when it has no work, and it is a MEASUREMENT variable of the same class
/// as the leader's. The D4 basis for cell 1 is `tcp-crossnode-rt`, whose box-B peer BLOCKS in
/// `read_exact` on a blocking socket (`probes::tcp::echo_listen`) and is woken by the kernel the instant
/// a byte lands. A peer that instead parks on Aeron's arrival-blind backoff ladder adds up to its park
/// cap to the wake — and the committed floor's gated band has 100 µs–1 ms inter-arrival gaps against a
/// p99.9 of 68–86 µs, so that park lands directly on the gated percentiles while being INVISIBLE to both
/// D4 axes (at saturation the ladder never escalates, so the regression only shows in the low-rate
/// points the campaign also publishes). The measurement peer therefore defaults to BusySpin — the
/// `conclave-node --idle` precedent — and the launcher passes the regime EXPLICITLY so it is stamped in
/// provenance rather than inherited from a constructor default.
///
/// # The per-connection LIVENESS bound (and what "never a hang" actually means here)
///
/// A leader that connects and then goes silent — a wedged box A, a half-open connection a middlebox
/// dropped — would otherwise hold this loop until TCP keepalive noticed, which is ~2 hours by default:
/// long past the launcher's `wait` and past the cloud-init self-destruct backstop. So each connection
/// carries `connection_idle_timeout`: if NEITHER duty does work for that long, the peer fails CLOSED and
/// the launcher refuses the cell. The bound lives HERE, in the bench peer, and not in `FollowerNode`,
/// because the follower is CLOCK-FREE on the replication path by design (D20/D21) — the harness owns
/// every clock it needs.
///
/// The WILDCARD is refused before any socket is opened, like `tcp-echo --listen`: a box binds the ONE
/// address the driver will reach it on, never every address on the host (SPEC §7).
///
/// FAIL-CLOSED: a driver that never arrives inside `accept_timeout`, or that arrives and then goes
/// silent for `connection_idle_timeout`, is an error — never a hang and never a fake success.
pub fn follower_listen(
    addr: SocketAddr,
    count: u64,
    log_capacity: usize,
    accept_timeout: Duration,
    connection_idle_timeout: Duration,
    idle: FollowerIdle,
) -> io::Result<()> {
    // `is_wildcard`, not `is_unspecified`: `[::ffff:0.0.0.0]` is NOT unspecified by that test and the
    // kernel binds the TRUE wildcard for it — which for this peer means an unauthenticated,
    // state-applying D20 listener on every interface (see `probes::tcp::canonical_ip`).
    if is_wildcard(addr.ip()) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            format!(
                "conclave-follower --listen {addr} is the WILDCARD: bind the ONE address the driver will \
                 reach this peer on (its own private IP), never every address on the host"
            ),
        ));
    }
    let listener = TcpListener::bind(addr)?;
    // Read THIS peer's authenticated venue identity from IMDS ONCE, off the measured path, BEFORE
    // announcing anything — so both stdout lines are produced together (see the single-write note below).
    let identity = read_venue_identity();

    // ★ BOTH announcement lines in ONE stdout write, and that is load-bearing. ★ `LISTEN addr=<ip:port>`
    // is this binary's DATA output and MUST come first (an ephemeral `:0` port has no other way of
    // reaching the driver); `LISTEN identity …` carries the IMDS-authenticated venue the launcher
    // cross-checks against the control plane's ground-truth placement (the L4.0 `tcp-echo --listen`
    // discipline). A driver that reads only the FIRST line and then closes its end of the pipe makes a
    // SECOND, LATER write fail EPIPE, and the peer DIES between announcing and accepting.
    //
    // ★ THE STRING IS BUILT FIRST, THEN WRITTEN ONCE — and `print!` is NOT equivalent. ★ An earlier
    // revision used a single `print!` with interpolated arguments and a comment claiming that was one
    // underlying write. **It is two, and it was MEASURED to kill this peer.** `write_fmt` calls
    // `write_str` once per format PIECE, and the middle piece here is `"\nLISTEN identity "` — stdout is
    // a `LineWriter`, so it flushes at that embedded newline. Syscall 1 emits `LISTEN addr=…\n`; syscall 2
    // emits the identity line, any scheduling delay later. A driver that reads line 1 and drops its
    // reader in between gets a dead peer, which is exactly how a `just ci` run failed with
    // `failed printing to stdout: Broken pipe (os error 32)` and a follower that was gone by the time the
    // leader dialled it. Building the whole buffer and issuing ONE `write_all` is a single syscall (the
    // `LineWriterShim` writes through to the LAST newline in the buffer, and this buffer ends with one).
    //
    // It also returns an `io::Result` instead of panicking: a driver that has already gone away is a
    // fail-closed refusal, not a `stdio` panic in this peer's `main`.
    let announcement = format!(
        "LISTEN addr={}\nLISTEN identity {}\n",
        listener.local_addr()?,
        render_identity_fields(&identity)
    );
    io::Write::write_all(&mut io::stdout().lock(), announcement.as_bytes())?;

    for _ in 0..count {
        let mut stream = accept_external(&listener, accept_timeout)?;
        stream.set_nodelay(true)?;
        // The bench-layer preamble goes out BEFORE `FollowerNode::new` (whose constructor writes the
        // first D20 wire bytes): identity, then the capacity announcement the rig's oracle consumes.
        let preamble = format!(
            "{}{}",
            identity_preamble_line(&identity),
            render_capacity_preamble(log_capacity)
        );
        std::io::Write::write_all(&mut stream, preamble.as_bytes())?;

        // ★ A FRESH follower per connection ★ — a fresh log, `REPL_JOIN {0,0}`.
        let mut follower = FollowerNode::new(stream, log_capacity)?;
        serve_one_connection(&mut follower, connection_idle_timeout, idle)?;
    }
    Ok(())
}

/// Drive ONE leader connection to completion: pump the follower's duty cycle under the INJECTED idle
/// strategy until the connection ends, failing CLOSED if it goes silent for `idle_timeout`.
///
/// The loop is the harness's rather than [`FollowerNode::run`]'s for two reasons, both measurement
/// properties the product must not carry: the wait REGIME is an injected variable (see
/// [`follower_listen`]), and this per-connection DEADLINE is a harness bound — the follower's own clock
/// (L5.1) serves the heartbeat arm and nothing else, and a product follower must never abandon a leader
/// that has merely gone quiet. The duties themselves are the product's, unchanged:
/// [`FollowerNode::service_cycle`] is the exact body `run` loops.
///
/// ★ The deadline survives L5.1's heartbeat arm because a heartbeat flush reports ZERO work ★ — a
/// self-timed frame is not this loop keeping up with anything, so it cannot re-arm the bound below. Were
/// it counted, this guard could never fire again and a wedged or half-open leader connection would hold
/// this peer open until TCP keepalive noticed.
fn serve_one_connection(
    follower: &mut FollowerNode<SystemClock>,
    idle_timeout: Duration,
    idle: FollowerIdle,
) -> io::Result<()> {
    let mut idle = idle.strategy();
    let mut last_work = Instant::now();
    loop {
        let work = follower.service_cycle();
        if follower.is_closed() {
            // EOF (the leader's run finished — the normal exit), a socket error, or a fail-closed
            // follower. `follower_listen`'s caller sees the loop's own exit status either way; a
            // fail-closed follower has already refused the bytes, so nothing is published from it.
            return Ok(());
        }
        if work > 0 {
            last_work = Instant::now();
        } else if last_work.elapsed() >= idle_timeout {
            return Err(io::Error::new(
                io::ErrorKind::TimedOut,
                format!(
                    "the leader connected and then sent nothing for {idle_timeout:?} — refusing to hold \
                     this peer open on a wedged or half-open connection (TCP keepalive would take hours, \
                     long past the launcher's wait and the cloud-init self-destruct backstop)"
                ),
            ));
        }
        idle.idle(work);
    }
}

// ─── The box-A leader child's follower seam (cell 2, design §4) ──────────────────────────────────────────

/// How long a cell-2 leader child waits for its follower peer's `REPL_JOIN` handshake before failing
/// CLOSED, and how long the DRIVER must allow for that whole rendezvous on top of its own.
///
/// Generous — the handshake is the peer's very next write after its preamble, so this only bounds a peer
/// that connected and then went silent. It is deliberately NOT `--connect-timeout` (whose default is
/// ZERO: a zero JOIN wait would refuse a healthy peer on its first cycle). Shared here rather than kept
/// in the binary because the DRIVER'S accept deadline must be composed from it (`session_tcp.rs`): the
/// child cannot connect back until this rendezvous finishes, and a driver whose accept deadline is
/// shorter blames the wrong process for a slow box B.
pub const FOLLOWER_JOIN_TIMEOUT: Duration = Duration::from_secs(30);

/// The follower peer a leader child dialled: the connected link, the CELL-2 venue metric derived from
/// both ends' authenticated identity, and the peer's ANNOUNCED identity (which the child re-announces to
/// its driver, so the artifact's label is derived from the same authenticated fact).
pub struct DialledFollower {
    /// The leader-side link, not yet joined — the caller pumps it against its own log.
    pub link: FollowerLink,
    /// The cell-2 metric this venue derives to ([`session_repl_metric`]).
    pub metric: &'static str,
    /// The peer's announced venue identity, verbatim as it authenticated itself.
    pub identity: VenueIdentity,
    /// The log region size the peer ANNOUNCED — the cross-process capacity oracle's peer-side number.
    ///
    /// Published in the child's exit report (`follower_capacity=`) and asserted against box B's actual
    /// `--log-capacity` by the cell-2 driver suite. That is what makes the oracle's peer-side half
    /// OBSERVABLE: without it, "box B announced enough" is a claim only the child's own silence supports,
    /// and a launcher reading the report cannot tell an oracle that ran from one that was skipped.
    pub announced_capacity: usize,
}

/// Dial the box-B follower peer from a LEADER child: connect, consume the two bench-layer preamble
/// lines, REFUSE a peer whose announced region is below `required_bytes`, and derive the cell-2 venue
/// metric — all before the child connects back to its driver (the §4 measurement rendezvous).
pub fn dial_follower_peer(
    peer: SocketAddr,
    required_bytes: usize,
    connect_timeout: Duration,
) -> io::Result<DialledFollower> {
    let stream = connect_with_retry(peer, connect_timeout)?;
    stream.set_nonblocking(false)?;
    stream.set_nodelay(true)?;
    stream.set_read_timeout(Some(IDENTITY_PREAMBLE_TIMEOUT))?;
    let identity = read_peer_identity(&stream)?;
    let announced_capacity = parse_capacity_preamble(&read_preamble_line(&stream)?)?;
    if announced_capacity < required_bytes {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            format!(
                "REFUSING the client-edge cell before serving: the follower peer at {peer} announced a log \
                 region of {announced_capacity} bytes, but this run appends up to {required_bytes} bytes. \
                 Raise box B's `--log-capacity` to at least {required_bytes}"
            ),
        ));
    }
    // The commit rule is DERIVED from the cluster this child composes (one `--follower-peer` link ⇒
    // `CELL2_CONFIGURED_MEMBERS`), never asserted — see `CommitRule`.
    let rule = CommitRule::for_configured_members(CELL2_CONFIGURED_MEMBERS);
    let metric = derive_venue(peer, &identity, |local, peer| session_repl_metric(local, peer, rule))?;
    Ok(DialledFollower {
        link: FollowerLink::new(stream),
        metric,
        identity,
        announced_capacity,
    })
}

/// The stdout line prefix a cell-2 leader child uses to re-announce the follower peer's AUTHENTICATED
/// venue identity to its own driver.
pub const PEER_IDENTITY_PREFIX: &str = "REPL-PEER ";

/// Render the child→driver venue announcement: `REPL-PEER instance=<tok> az=<tok>`.
///
/// Only the CHILD talks to box B, but the DRIVER writes the artifact — so the driver needs box B's
/// identity to DERIVE the cell-2 metric. What travels this seam is the authenticated FACT, not the
/// label: the driver runs [`session_repl_metric`] itself, over its own IMDS read and this announcement,
/// so the derivation stays in ONE audited place and a child cannot hand its driver a metric NAME
/// (RC8 — facts travel, labels are derived).
pub fn render_peer_identity_line(identity: &VenueIdentity) -> String {
    format!("{PEER_IDENTITY_PREFIX}{}", render_identity_fields(identity))
}

/// Parse a [`render_peer_identity_line`] announcement back to the peer's [`VenueIdentity`] — FAIL-CLOSED
/// on a missing prefix or a missing field, so a child that announced nothing usable refuses the cell
/// rather than letting the driver label an unauthenticated venue.
pub fn parse_peer_identity_line(line: &str) -> io::Result<VenueIdentity> {
    let fields = line.trim().strip_prefix(PEER_IDENTITY_PREFIX.trim_end()).ok_or_else(|| {
        io::Error::new(
            io::ErrorKind::InvalidData,
            format!("the leader child's peer-identity announcement is missing the `{PEER_IDENTITY_PREFIX}` prefix: {line:?}"),
        )
    })?;
    parse_identity_fields(fields)
}

/// Pump ONLY the follower link — never client ingress — until its `REPL_JOIN` handshake has been
/// received and validated against `log`, bounded by `timeout`.
///
/// This is the cell-2 RC8 seam (design §4): *"I passed `--follower-peer`" is a fact about the
/// INVOCATION, not about whether replication streamed.* The failure is directional — the link dies at
/// t=0, D17 CORRECTLY keeps the client CONNECTION alive, and the cell publishes a plausible
/// `session-tcp-repl-rt` curve that measured a plain `SessionNode`, a null shaped exactly like the
/// hypothesis. So the child refuses to proceed to its client until the JOIN is in.
///
/// This is a MEASUREMENT gate, not a product one: a `LeaderNode` never CLOSES its client for a follower's
/// death (D17 — it bends, it does not break). What L5.0 changed is that it also stops ANSWERING once the
/// surviving members are fewer than `k`, which is why a cell whose link died would now measure a stalled
/// leader rather than a leader-local one — a different wrong curve, refused for the same reason.
pub fn join_follower_link(link: &mut FollowerLink, log: &Log, timeout: Duration) -> io::Result<()> {
    let deadline = Instant::now() + timeout;
    while !link.is_joined() {
        link.ack_poll(log);
        if link.is_closed() {
            return Err(io::Error::new(
                io::ErrorKind::ConnectionAborted,
                "the follower link failed closed before joining (EOF, a malformed control frame, or a \
                 refused REPL_JOIN) — refusing to serve a client under a replication label with no \
                 replication",
            ));
        }
        if Instant::now() >= deadline {
            return Err(io::Error::new(
                io::ErrorKind::TimedOut,
                format!(
                    "the follower peer did not send its REPL_JOIN handshake within {timeout:?} — refusing to \
                     serve a client under a replication label with no replication"
                ),
            ));
        }
        std::hint::spin_loop();
    }
    Ok(())
}

#[cfg(test)]
mod peer_liveness_tests {
    //! The box-B peer's per-connection LIVENESS BOUND (fix round W8 / FIND-2-4).
    //!
    //! The bound is a MEASUREMENT property, not a product one — a product follower must never abandon a
    //! leader that has merely gone quiet — so the deadline lives in this harness. (`FollowerNode` does own
    //! a clock from L5.1, but it serves the heartbeat arm alone; a heartbeat flush reports ZERO work, so
    //! it cannot re-arm the deadline this module tests.) It is unit-tested HERE rather than through the
    //! binary because the shipped `CONNECTION_IDLE_TIMEOUT` is 120 s: a process-level test would either
    //! take two minutes or need a flag invented purely for the test.

    use super::*;
    use std::io::Write;
    use std::net::{TcpListener, TcpStream};

    /// A short deadline for the test, so the bound is exercised in milliseconds rather than minutes.
    ///
    /// ★ IT IS DELIBERATELY BELOW `HEARTBEAT_INTERVAL`, WHICH IS EXACTLY WHY IT CANNOT SEE THE L5.1
    /// HAZARD. ★ At 300 ms the deadline fires before the follower's first heartbeat is even due, so these
    /// two arms would pass whether or not a heartbeat counts as work. The SHIPPED configuration is the
    /// opposite way round (a 120 s `CONNECTION_IDLE_TIMEOUT` against a 500 ms interval), and
    /// [`a_deadline_longer_than_the_heartbeat_interval_still_fires`] is the arm that covers it.
    const TEST_IDLE_TIMEOUT: Duration = Duration::from_millis(300);

    /// A deadline LONGER than [`conclave_core::liveness::HEARTBEAT_INTERVAL`] — the shipped relation, at a
    /// test's timescale.
    const LONG_IDLE_TIMEOUT: Duration = Duration::from_millis(1500);

    /// The bound on the long-deadline arm's wait. It exists ONLY so the defect it hunts fails LOUDLY
    /// rather than hanging the suite: a peer whose deadline can never fire spins forever.
    const LONG_ARM_BOUND: Duration = Duration::from_secs(8);

    /// A connected loopback pair: (the LEADER end, a `FollowerNode` over the other end).
    fn connected_follower() -> (TcpStream, FollowerNode<SystemClock>) {
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind loopback");
        let addr = listener.local_addr().expect("local addr");
        let leader = TcpStream::connect(addr).expect("connect loopback");
        let (peer, _) = listener.accept().expect("accept loopback");
        let follower = FollowerNode::new(peer, 1 << 16).expect("the follower connects and JOINs");
        (leader, follower)
    }

    /// PROVES (**W8**): a leader that CONNECTS and then sends nothing fails the connection CLOSED at the
    /// idle deadline, instead of holding the peer's re-accept loop open until TCP keepalive notices.
    ///
    /// ANTI-FAKE: without the bound this call never returns — the follower's `service_cycle` finds no
    /// work forever, `is_closed()` stays false, and a real campaign would wedge box B for ~2 hours, long
    /// past the launcher's `wait` and past the cloud-init self-destruct backstop. The elapsed assertion
    /// pins that the deadline is what ended it (not an immediate error), and the DIFFERENTIAL CONTROL
    /// below pins that a peer doing real work is NOT killed by the same deadline.
    #[test]
    fn a_connected_but_silent_leader_fails_the_connection_closed_at_the_idle_deadline() {
        let (_leader, mut follower) = connected_follower();
        let started = Instant::now();
        let outcome = serve_one_connection(&mut follower, TEST_IDLE_TIMEOUT, FollowerIdle::Spin);
        let elapsed = started.elapsed();

        let error = outcome.expect_err(
            "a leader that connected and then went silent must fail the connection CLOSED — without the \
             bound this peer holds its re-accept loop open until TCP keepalive (~2 h), hanging the \
             launcher and outliving the cloud-init self-destruct backstop",
        );
        assert_eq!(
            error.kind(),
            io::ErrorKind::TimedOut,
            "the refusal must name the idle deadline as its cause: {error}"
        );
        assert!(
            elapsed >= TEST_IDLE_TIMEOUT,
            "the peer must have WAITED the deadline before giving up; it returned after {elapsed:?}"
        );
    }

    /// PROVES (**W8 at the SHIPPED relation, and the L5.1 hazard the two arms around it cannot see**): a
    /// per-connection deadline LONGER than the follower's heartbeat interval still fires on a silent
    /// leader — because a heartbeat flush reports ZERO work and therefore cannot re-arm it.
    ///
    /// ANTI-FAKE — ★ WRITE THE SCHEDULE, NOT THE INTENT. ★ The sibling arms run at a 300 ms deadline,
    /// which is BELOW `HEARTBEAT_INTERVAL` (500 ms): they fire before the first heartbeat is due, so they
    /// pass identically whether or not a heartbeat counts as work, and the shipped
    /// `CONNECTION_IDLE_TIMEOUT` (120 s) is on the other side of that relation. MEASURED, one variable, in
    /// a throwaway copy of this tree: with the flush reporting `1` this call did NOT return within 8 s (the
    /// deadline is re-armed every interval and can never fire again); with the shipped `0` it returned
    /// `TimedOut` after 1.500 s. That is the difference between a wedged or half-open leader connection
    /// being reclaimed and box B being held open until TCP keepalive notices, ~2 h later — past the
    /// launcher's `wait` and past the cloud-init self-destruct backstop.
    ///
    /// The call runs on its own thread against a BOUNDED wait so the defect is a LOUD failure rather than
    /// a hung suite; the leader end is held alive inside that thread, so what the peer sees is silence and
    /// never EOF.
    #[test]
    fn a_deadline_longer_than_the_heartbeat_interval_still_fires() {
        let (sender, receiver) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            // `_leader` is held for the whole call: dropping it would deliver EOF and end the connection
            // for a reason that has nothing to do with the deadline under test.
            let (_leader, mut follower) = connected_follower();
            let started = Instant::now();
            let outcome = serve_one_connection(&mut follower, LONG_IDLE_TIMEOUT, FollowerIdle::Spin);
            let _ = sender.send((
                outcome.map_or_else(|error| error.kind(), |()| io::ErrorKind::Other),
                started.elapsed(),
            ));
        });

        let (kind, elapsed) = receiver.recv_timeout(LONG_ARM_BOUND).unwrap_or_else(|_| {
            panic!(
                "★ THE PEER'S IDLE DEADLINE CAN NEVER FIRE. ★ A silent leader held this connection for \
                 more than {LONG_ARM_BOUND:?} against a {LONG_IDLE_TIMEOUT:?} deadline. The follower \
                 heartbeats every HEARTBEAT_INTERVAL, so a heartbeat flush that reports WORK re-arms this \
                 deadline on the follower's own schedule and the guard is disarmed for good — at the \
                 shipped 120 s CONNECTION_IDLE_TIMEOUT it would hold box B open until TCP keepalive \
                 noticed. A self-timed frame is not this loop keeping up with anything"
            )
        });
        assert_eq!(
            kind,
            io::ErrorKind::TimedOut,
            "the refusal must name the idle deadline as its cause"
        );
        assert!(
            elapsed >= LONG_IDLE_TIMEOUT,
            "the peer must have WAITED the deadline before giving up; it returned after {elapsed:?}"
        );
    }

    /// PROVES (**W8, the DIFFERENTIAL CONTROL**): a leader that STREAMS and then closes ends the
    /// connection normally — the deadline does not fire on a peer that is doing work.
    ///
    /// ANTI-FAKE: without this arm, a `serve_one_connection` that returned `TimedOut` unconditionally
    /// would pass the test above. The leader here writes real log bytes (so `receive_poll` reports work
    /// and re-arms the deadline) and then closes, which is the NORMAL end of a measured run — the peer
    /// must read that as EOF and return `Ok`, not as a liveness failure.
    #[test]
    fn a_leader_that_streams_and_then_closes_ends_the_connection_normally() {
        let (mut leader, mut follower) = connected_follower();
        // The leader's own committed bytes — the D20 wire is the log's bytes verbatim.
        let mut log = Log::with_capacity(1 << 16);
        for _ in 0..4 {
            log.append(&command_record()).expect("the log holds four frames");
        }
        leader
            .write_all(log.committed_bytes())
            .expect("the leader must be able to stream its log bytes");
        drop(leader); // …then the run ends, exactly as a measured sweep ends: EOF.

        let started = Instant::now();
        let outcome = serve_one_connection(&mut follower, TEST_IDLE_TIMEOUT, FollowerIdle::Spin);
        assert!(
            outcome.is_ok(),
            "a leader that streamed and then closed is the NORMAL end of a run — the peer must read EOF \
             and return Ok, never treat it as a liveness failure: {outcome:?}"
        );
        assert!(
            started.elapsed() < TEST_IDLE_TIMEOUT,
            "the connection ended on EOF, so it must return well inside the idle deadline rather than \
             waiting it out"
        );
    }
}
