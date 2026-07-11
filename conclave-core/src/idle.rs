//! The injected idle strategy (SPEC §12 L2-AC6, §8 D13).
//!
//! D13 (binds here — the first duty loop): a node's duty-cycle runner ([`crate::node`]) calls
//! [`IdleStrategy::idle`] once per iteration with the work count it just did; the strategy decides
//! how to wait when there is no work. Two variants, injected by constructor argument (Rust's
//! equivalent of Aeron's interface injection):
//!  * [`BusySpin`](IdleStrategy::BusySpin) — a bare `spin_loop` every call (lowest latency, a whole
//!    core; the floor probe records the committed baseline under this, regime-matched to the L1
//!    framed floor's spinning echo).
//!  * [`Backoff`](IdleStrategy::backoff) — Aeron's shipped ladder (10 spins → 20 yields → park 1 µs
//!    doubling to 1 ms), the **product default** ([`crate::node::Node::new`]): it yields the CPU
//!    under sustained idle, which matters under a container's CFS quota (D11). Escalation RESETS the
//!    moment work is reported.
//!
//! An enum (not a trait object): both variants are known, so the branch is monomorphic and there is
//! no vtable on the duty loop (D1, get-out-the-way).

use std::thread;
use std::time::Duration;

/// The default backoff ladder's spin count (Aeron's shipped default).
const DEFAULT_MAX_SPINS: u64 = 10;
/// The default backoff ladder's yield count (Aeron's shipped default).
const DEFAULT_MAX_YIELDS: u64 = 20;
/// The default backoff ladder's minimum park, in ns (1 µs).
const DEFAULT_PARK_MIN_NS: u64 = 1_000;
/// The default backoff ladder's maximum park, in ns (1 ms).
const DEFAULT_PARK_MAX_NS: u64 = 1_000_000;
/// Upper bound on the park-doubling shift, so `1u64 << shift` can never overflow (the park caps at
/// `park_max_ns` far below this shift; the clamp only guards a pathologically long idle).
const MAX_PARK_SHIFT: u64 = 60;

/// How a duty-cycle runner waits when it has no work (D13). See the module docs.
pub enum IdleStrategy {
    /// Never yields the CPU — a bare `spin_loop` every call, whatever the work count. Lowest latency
    /// (the floor probe's regime); a whole core.
    BusySpin,
    /// Aeron's escalating backoff ladder: spin, then yield, then park (doubling from `park_min_ns` to
    /// `park_max_ns`), resetting on any reported work. Constructed via [`IdleStrategy::backoff`].
    Backoff {
        /// Consecutive zero-work calls spent spinning before escalating to yielding.
        max_spins: u64,
        /// Consecutive zero-work calls spent yielding before escalating to parking.
        max_yields: u64,
        /// The first park duration, in ns; each further park call doubles it (capped at `park_max_ns`).
        park_min_ns: u64,
        /// The maximum park duration, in ns (the ladder holds here once reached).
        park_max_ns: u64,
        /// Consecutive zero-work calls so far (the escalation position); reset to 0 on reported work.
        idle_count: u64,
    },
}

impl IdleStrategy {
    /// The product-default backoff ladder (Aeron's shipped default: 10 spins → 20 yields → park 1 µs
    /// doubling to 1 ms), starting un-escalated.
    pub fn backoff() -> IdleStrategy {
        IdleStrategy::Backoff {
            max_spins: DEFAULT_MAX_SPINS,
            max_yields: DEFAULT_MAX_YIELDS,
            park_min_ns: DEFAULT_PARK_MIN_NS,
            park_max_ns: DEFAULT_PARK_MAX_NS,
            idle_count: 0,
        }
    }

    /// Idle for one duty-cycle iteration, given the `work_count` the runner just did. `work_count >
    /// 0` RESETS the backoff ladder to its cheapest step (the duty loop is keeping up); `work_count
    /// == 0` escalates one step along the ladder ([`BusySpin`](IdleStrategy::BusySpin) never
    /// escalates — it always spins).
    pub fn idle(&mut self, work_count: usize) {
        match self {
            IdleStrategy::BusySpin => std::hint::spin_loop(),
            IdleStrategy::Backoff {
                max_spins,
                max_yields,
                park_min_ns,
                park_max_ns,
                idle_count,
            } => {
                if work_count > 0 {
                    *idle_count = 0;
                    return;
                }
                let count = *idle_count;
                if count < *max_spins {
                    std::hint::spin_loop();
                } else if count < *max_spins + *max_yields {
                    thread::yield_now();
                } else {
                    let shift = (count - (*max_spins + *max_yields)).min(MAX_PARK_SHIFT);
                    let park_ns = (*park_min_ns).saturating_mul(1u64 << shift).min(*park_max_ns);
                    thread::sleep(Duration::from_nanos(park_ns));
                }
                *idle_count = count.saturating_add(1);
            }
        }
    }
}
