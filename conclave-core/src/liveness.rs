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
//! Everything here is UNLOGGED (SPEC §9): keep-alives refresh a node-local `last_activity`, and an
//! idle-timeout is a LOCAL close decision — NOT a logged event at L3.1b (a logged `SessionCloseEvent`
//! becomes a consensus decision at L5/L9, per Aeron Cluster §1.5 "sessions are replicated state;
//! keep-alives are not"). The clock's value NEVER enters the log, a response, or the serialized applied
//! state — the byte-identical-replay contract from L2/L3.1a is unchanged.

use std::time::Duration;

use crate::clock::Clock;
use crate::connection::IngressActivity;

/// The D14 safe zero-config session timeout (the Aeron 10 s heartbeat-timeout family): an idle session
/// with no client traffic for this long is closed. A safe default that needs no operator tuning; a
/// deployment overrides it via [`crate::session_node::SessionNode::with_timeout`].
pub const DEFAULT_SESSION_TIMEOUT: Duration = Duration::from_secs(10);

/// The cadence bound: the real clock is sampled into the cache at most once per this many duty cycles,
/// busy OR idle (the single-thread analogue of Aeron's ~1 ms CachedNanoClock refresh). This is the sole
/// clock read a COMMAND-only stream ever performs — so a saturated stream reads the real clock ~once per
/// this many commands, the "get out of the way" property the structural drift oracle enforces (no
/// per-command syscall). The SAME cadence advances the cache during a genuinely idle stretch, so an idle
/// session's timeout is DETECTED within this many cycles of the deadline (the cache staleness — hence the
/// detection slack — is ≤ this many cycles, always ≪ the seconds-scale timeout, so it never false-fires
/// and the wall-time interval between samples varying with load is the correct COARSE-liveness behavior;
/// a precise timer through the log is L9).
const CLOCK_REFRESH_CYCLES: u64 = 1024;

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
/// deadline anchor, the timeout span, and the cadence counter — all plain `u64`s (single-writer `&mut`,
/// no lock/CAS, zero allocation). Seeded at construction from the injected clock (the first, and only
/// construction-time, real read).
pub struct SessionLiveness {
    /// The most recently sampled real-clock reading (refreshed on the [`CLOCK_REFRESH_CYCLES`] cadence and
    /// on every valid KEEPALIVE). The hot COMMAND path reads THIS, never the real clock.
    cached_nanos: u64,
    /// The cached reading at the last dispatched client frame — the liveness deadline anchor. A session
    /// times out when `cached_nanos - last_activity_nanos >= timeout_nanos`.
    last_activity_nanos: u64,
    /// The configured idle timeout, in nanoseconds.
    timeout_nanos: u64,
    /// Duty cycles since the last real-clock sample; a sample fires (and this resets) at
    /// [`CLOCK_REFRESH_CYCLES`], and a KEEPALIVE's fresh read also resets it.
    cycles_since_sample: u64,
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
    ///  * **Command cached refresh** — an [`IngressActivity::Command`] (a COMMAND or a CONNECT — the
    ///    MEASURED path) refreshes the deadline from the CACHED value with NO clock read. Commands arrive
    ///    frequently, so the ≤ [`CLOCK_REFRESH_CYCLES`] cache lag is immaterial to a seconds-scale timeout
    ///    (and conservative — it can only delay a timeout slightly, never false-fire). This is what keeps
    ///    the reused `session-tcp-rt` baseline honest: a command never reads the clock.
    ///
    /// So any dispatched client frame refreshes the deadline anchor — a client back-pressured on commands
    /// keeps its session alive with keep-alives alone. The timeout check runs every cycle off the cached
    /// value.
    pub fn on_cycle(&mut self, ingress: IngressActivity, clock: &impl Clock) -> LivenessAction {
        self.cycles_since_sample += 1;
        // CADENCE (busy OR idle): sample the real clock into the cache once per CLOCK_REFRESH_CYCLES duty
        // cycles. Under a saturated command stream this is ~one real read per CLOCK_REFRESH_CYCLES commands
        // (amortized ~0); during idle it still advances the cache so an idle timeout is detected within
        // CLOCK_REFRESH_CYCLES cycles.
        if self.cycles_since_sample >= CLOCK_REFRESH_CYCLES {
            self.cached_nanos = clock.now_nanos();
            self.cycles_since_sample = 0;
        }
        match ingress {
            // A valid KEEPALIVE is OFF the measured command path: read FRESH so the deadline is exact and
            // robust to cache lag / scheduler starvation. Unconditional (never gated on an idle-cycle
            // count) ⇒ never flakes under contention; free to the reused baseline (never measured).
            IngressActivity::Keepalive => {
                self.cached_nanos = clock.now_nanos();
                self.cycles_since_sample = 0;
                self.last_activity_nanos = self.cached_nanos;
            }
            // A COMMAND / CONNECT is the MEASURED path: refresh the deadline from the CACHED value — NO
            // clock read (this is what keeps the reused session-tcp-rt baseline honest).
            IngressActivity::Command => {
                self.last_activity_nanos = self.cached_nanos;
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
}
