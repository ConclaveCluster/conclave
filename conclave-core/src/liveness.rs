//! The thin-client LIVENESS duty — the cached-clock session-timeout manager (SPEC §12 rung L3.1b, §9;
//! L3.1b design §5).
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
//! The invariant that forbids it: **if any client frame was DISPATCHED in the window since the previous
//! clock sample, then the sample that closes that window RE-ANCHORS the deadline to its fresh reading**
//! ([`SessionLiveness::on_cycle`]). The node had direct, fresh evidence of that client's liveness — it
//! dispatched their frames — so their deadline is measured from the fresh epoch, never from a stranded
//! older one. The discriminator is a DISPATCHED FRAME (an [`IngressActivity::Command`] /
//! [`IngressActivity::Keepalive`]), never received bytes and never "the connection exists": a silent
//! session, a silent pre-auth squatter, and a squatter dribbling an incomplete frame all still time out
//! (the D14 safe default and the D15 one-slot DoS defense both depend on that close). It costs the
//! measured path one plain `bool` store — no clock read, no syscall, no allocation, no lock/CAS — and it
//! can only DELAY a timeout by at most one cadence window, never fire one early.
//!
//! Everything here is UNLOGGED (SPEC §9): keep-alives refresh a node-local `last_activity`, and an
//! idle-timeout is a LOCAL close decision — NOT a logged event at L3.1b (a logged `SessionCloseEvent`
//! becomes a consensus decision at L5/L9, per Aeron Cluster §1.5 "sessions are replicated state;
//! keep-alives are not"). The clock's value NEVER enters the log, a response, or the serialized applied
//! state — the byte-identical-replay contract from L2/L3.1a is unchanged.

use std::time::Duration;

use crate::clock::Clock;
use crate::connection::IngressActivity;

/// The D14 safe zero-config session timeout (the Aeron 10 s heartbeat-timeout family): a session that
/// dispatched no client frame for this long is closed. The subject is the CLIENT's silence — a node that
/// was itself off-CPU for this long does NOT close a client whose frames it then dispatches (the
/// re-anchor invariant, module docs). A safe default that needs no operator tuning; a deployment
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
    /// The cached reading at the last dispatched client frame — the liveness deadline anchor. A session
    /// times out when `cached_nanos - last_activity_nanos >= timeout_nanos`. Re-anchored to the fresh
    /// reading by the sample that closes a window in which a client frame was dispatched, so the anchor
    /// and the cache are never denominated in incomparable clock epochs (module docs).
    last_activity_nanos: u64,
    /// The configured idle timeout, in nanoseconds.
    timeout_nanos: u64,
    /// Duty cycles since the last real-clock sample; a sample fires (and this resets) at
    /// [`CLOCK_REFRESH_CYCLES`], and a KEEPALIVE's fresh read also resets it.
    cycles_since_sample: u64,
    /// Whether a client frame has been DISPATCHED since the last real-clock sample — the re-anchor
    /// condition (module docs). Set by a COMMAND (one plain `bool` store: the whole cost of the invariant
    /// on the measured path — no clock read, no syscall, no allocation, no lock/CAS); cleared by every
    /// sample, which re-anchors the deadline to its fresh reading when it was set.
    dispatched_since_sample: bool,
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
            dispatched_since_sample: false,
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
    ///    read, and records (one plain `bool` store) that this window HAD a dispatched client frame. The
    ///    next [`sample`](SessionLiveness::sample) — the one that CLOSES that window — then RE-ANCHORS the
    ///    deadline to its fresh reading. Without that, a cache that leapt forward because the NODE was
    ///    off-CPU between the two samples would be compared against a pre-freeze anchor and would evict a
    ///    client whose commands this node just dispatched: the timeout's subject is the CLIENT's silence,
    ///    never the NODE's unavailability (module docs). The re-anchor keeps the command path free of any
    ///    clock read — what keeps the reused `session-tcp-rt` baseline honest.
    ///
    /// So any dispatched client frame refreshes the deadline anchor — a client back-pressured on commands
    /// keeps its session alive with keep-alives alone — while a session that dispatched NO frame in a
    /// window is not re-anchored and times out normally (a silent session, a silent pre-auth squatter, and
    /// a squatter dribbling an incomplete frame are all still closed: received BYTES are not a dispatched
    /// FRAME). The timeout check runs every cycle off the cached value.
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
            // A valid KEEPALIVE is OFF the measured command path: mark it a dispatched client frame (the
            // re-anchor obligation, exactly as a COMMAND records it) and immediately CLOSE its window with a
            // fresh `sample` — which reads the clock FRESH and, seeing the obligation, anchors the deadline
            // to that fresh reading in a SINGLE store (no double write). So a keep-alive ALWAYS anchors to a
            // fresh read whether or not a command was already pending in the window, the deadline is EXACT
            // (no window of slack, robust to cache lag / scheduler starvation), and it is UNCONDITIONAL
            // (never gated on an idle-cycle count) ⇒ never flakes under contention. It costs the reused
            // baseline nothing (no keep-alive is ever measured) and is the ONLY per-frame clock read.
            IngressActivity::Keepalive => {
                self.dispatched_since_sample = true;
                self.sample(clock);
            }
            // A COMMAND / CONNECT is the MEASURED path: refresh the deadline from the CACHED value — NO
            // clock read (this is what keeps the reused session-tcp-rt baseline honest) — and record the
            // re-anchor obligation this window's closing sample must discharge (one plain bool store).
            IngressActivity::Command => {
                self.last_activity_nanos = self.cached_nanos;
                self.dispatched_since_sample = true;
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
    /// re-anchor obligation: if a client frame was DISPATCHED in the window this sample closes, the
    /// deadline anchor is re-anchored to this fresh reading.
    ///
    /// This is the invariant that keeps the anchor and the cache in the SAME clock epoch (module docs).
    /// The anchor a COMMAND stamps is the cache — a reading taken at the window's OPENING sample — and
    /// the node may have gone off-CPU for an unbounded span before this closing sample, so the two
    /// readings can straddle a freeze. Re-anchoring on this reading means `cached - last_activity` always
    /// measures how long the CLIENT has been silent (at worst under-counting by the one window in which
    /// its frame is un-timestamped), never how long the NODE was unavailable. A window with no dispatched
    /// frame is NOT re-anchored, so a genuinely silent session still times out.
    fn sample(&mut self, clock: &impl Clock) {
        self.cached_nanos = clock.now_nanos();
        self.cycles_since_sample = 0;
        if self.dispatched_since_sample {
            self.last_activity_nanos = self.cached_nanos;
            self.dispatched_since_sample = false;
        }
    }
}
