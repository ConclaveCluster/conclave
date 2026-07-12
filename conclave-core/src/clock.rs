//! The injected monotonic clock (SPEC §12 rung L3.1b, §1/§6; L3.1b design §4).
//!
//! L3.1b introduces the node's FIRST clock read. The correctness spine (SPEC §1/§6) forbids a clock on
//! the apply/replay path, and the operator's "reuse the `session-tcp-rt` baseline" directive additionally
//! forbids a per-command clock read on the measured command path. This module supplies ONLY the reading
//! primitive; the [`crate::liveness`] cached-clock manager is what keeps the read OFF the hot path (it
//! samples this clock on a bounded cadence, never per command). Reading a clock here is a
//! liveness/management concern only: its value NEVER enters the log, a response, or the byte-identical-
//! replay contract.
//!
//! The clock is INJECTED as a generic parameter of [`crate::session_node::SessionNode`] (the Aeron
//! `Authenticator`-lineage injection): production and the ruler inject [`SystemClock`]; tests inject
//! their own [`Clock`] impls (a settable manual clock, a read-counting clock), so no test-only variant
//! pollutes the production type.

use std::time::Instant;

/// Monotonic nanoseconds since an arbitrary base. Off the apply path (SPEC §1/§6): reading it is a
/// liveness/management concern only; it NEVER enters the log or the byte-identical-replay contract.
///
/// Implementors MUST be monotonic non-decreasing (the [`crate::liveness`] timeout arithmetic relies on
/// it: a later read is `>=` an earlier one, so an elapsed span never appears negative). A `u64` of
/// nanoseconds spans ~584 years — far beyond any process lifetime.
pub trait Clock {
    /// The current monotonic reading, in nanoseconds since this clock's base.
    fn now_nanos(&self) -> u64;
}

/// The production default clock: a monotonic [`Instant`]-based reading (immune to wall-clock jumps — NOT
/// [`std::time::SystemTime`]). D11-safe: on Linux/gVisor `clock_gettime(CLOCK_MONOTONIC)` is served
/// through the vDSO (no syscall, no io_uring), so a cadence-sampled read is not a hot-path syscall.
/// Reports nanoseconds since the `base` captured at construction; the `u64` wraps only after ~584 years
/// (irrelevant).
pub struct SystemClock {
    /// The monotonic base captured at construction; every reading is the elapsed span since it.
    base: Instant,
}

impl SystemClock {
    /// Construct a monotonic clock based at "now" (the moment of construction).
    pub fn new() -> SystemClock {
        SystemClock { base: Instant::now() }
    }
}

impl Default for SystemClock {
    fn default() -> SystemClock {
        SystemClock::new()
    }
}

impl Clock for SystemClock {
    /// Nanoseconds elapsed since `base`. Monotonic (an [`Instant`] never runs backwards); truncating the
    /// `u128` nanos to `u64` is lossless for any real process lifetime (~584-year range).
    fn now_nanos(&self) -> u64 {
        self.base.elapsed().as_nanos() as u64
    }
}
