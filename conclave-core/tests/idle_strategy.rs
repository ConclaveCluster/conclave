//! L2-AC6 (D13) — the injected idle strategy's escalation ladder, proven at its observable
//! boundary: the WALL-CLOCK TIME the strategy actually spends. `Backoff` escalates on repeated
//! zero-work (spin → yield → park, doubling), so a burst of zero-work `idle` calls spends real,
//! growing PARK time (the CPU-yield contract that matters under a container's CFS quota, D11);
//! and it RESETS on `work_count > 0`, so a work→idle cadence never parks. `BusySpin` never
//! parks.
//!
//! Time here is the strategy's REAL WORK (the park is what the ladder DOES), not a
//! synchronization sleep — measuring it is the same discipline as the fdatasync floor measuring
//! a real syscall's latency, not a `sleep()` used to wait for a condition (which the workflow
//! forbids). The ESCALATE assertion is a jitter-MONOTONE lower bound: host preemption can only
//! INFLATE parked time, never deflate it, so it cannot flake low (the co-correction-backlog
//! lesson). The RESET / spin CEILINGS carry deliberately large headroom (30 ms vs an expected
//! few microseconds of pure spinning) so scheduler preemption on a loaded box cannot trip these
//! upper bounds (FIND-4-1); each ceiling still sits far below the escalate FLOOR, so a
//! never-resetting impl that parks is still caught.
//!
//! INTENDED RED until Step 3 (design §6). Coordination seams (names open, SEMANTICS
//! design-mandated):
//!   * `conclave_core::idle::IdleStrategy` — an enum with `BusySpin` and a `Backoff` variant.
//!   * `IdleStrategy::backoff() -> IdleStrategy` — the DEFAULT Aeron ladder (10 spins → 20 yields
//!     → park 1 µs doubling to 1 ms). (`::BusySpin` is the pure-spin variant.)
//!   * `IdleStrategy::idle(&mut self, work_count: usize)` — escalates when `work_count == 0`,
//!     resets when `work_count > 0`.

use std::time::Instant;

use conclave_core::idle::IdleStrategy;

/// Zero-work `idle` calls in the escalate burst. After the first 30 spin/yield calls (10 spins +
/// 20 yields) the remaining 210 calls PARK (ramping 1 µs → 1 ms then holding at 1 ms), so the
/// cumulative GUARANTEED parking is ~201 ms (design ladder: 1+2+…+512 ≈ 1 ms ramp, then ~200 ×
/// 1 ms = 200 ms) — far above the 100 ms floor asserted below. Widened from 80 (FIND-4-1): the
/// larger guaranteed park opens a big gap over the raised no-park ceiling. The burst runs in
/// ~200 ms.
const ESCALATE_CALLS: usize = 240;

/// Lower bound on the escalate burst's elapsed time — the jitter-MONOTONE teeth (parking can only
/// inflate elapsed, never deflate it). The design ladder guarantees ~201 ms of parking across
/// `ESCALATE_CALLS`, so 100 ms sits ~2× below the guaranteed sum (never above it) and still
/// leaves comfortable margin; a spin/yield-only (never-park) impl completes in microseconds and
/// fails this — the primary teeth. Raised from 10 ms with `ESCALATE_CALLS` (FIND-4-1) so it stays
/// strictly ABOVE the widened no-park ceiling.
const ESCALATE_FLOOR_MS: u128 = 100;

/// Ceiling on the reset / pure-spin bursts. They never park, so they complete in microseconds;
/// 30 ms is deliberately generous headroom (widened from 5 ms, FIND-4-1) so scheduler preemption
/// on a loaded box cannot trip this upper bound. It stays STRICTLY BELOW `ESCALATE_FLOOR_MS`
/// (100 ms), so a broken reset (which keeps escalating into the park phase, ≥ the escalate floor)
/// still blows past it — the ceiling keeps its reset teeth.
const NO_PARK_CEILING_MS: u128 = 30;

/// PROVES (L2-AC6, escalation to parking on repeated zero-work): repeated `idle(0)` drives the
/// `Backoff` ladder into its PARK phase, spending real, accumulating blocking time — the
/// CPU-yield behavior that distinguishes a backoff from a busy-spin.
///
/// ANTI-FAKE: the elapsed-time lower bound (>= 100 ms across 240 zero-work calls) can be met ONLY
/// by an impl that actually PARKS after the spin/yield phases — a `Backoff` that just spun
/// (never escalated) completes the 240 calls in microseconds and fails. The bound is jitter-
/// monotone (host load only lengthens the parks), so it cannot flake low. Contrast with
/// `BusySpin`, measured in the same test: the SAME 240 zero-work calls on `BusySpin` stay under
/// 30 ms (pure `spin_loop`), so `escalate_elapsed` must also be strictly GREATER than the spin
/// baseline — pinning that the extra time is escalation, not ambient slowness.
#[test]
fn backoff_escalates_to_real_parking_on_repeated_zero_work() {
    // Baseline: BusySpin never parks — `ESCALATE_CALLS` zero-work calls are pure spinning.
    let mut spin = IdleStrategy::BusySpin;
    let t = Instant::now();
    for _ in 0..ESCALATE_CALLS {
        spin.idle(0);
    }
    let spin_elapsed = t.elapsed().as_millis();
    assert!(
        spin_elapsed < NO_PARK_CEILING_MS,
        "BusySpin must never park — {ESCALATE_CALLS} zero-work spins should take well under \
         {NO_PARK_CEILING_MS} ms; got {spin_elapsed} ms"
    );

    // Backoff: the same burst must escalate into the park phase and spend real blocking time.
    let mut backoff = IdleStrategy::backoff();
    let t = Instant::now();
    for _ in 0..ESCALATE_CALLS {
        backoff.idle(0);
    }
    let escalate_elapsed = t.elapsed().as_millis();
    assert!(
        escalate_elapsed >= ESCALATE_FLOOR_MS,
        "Backoff must escalate to PARKING on repeated zero-work: {ESCALATE_CALLS} consecutive \
         idle(0) calls must accumulate >= {ESCALATE_FLOOR_MS} ms of real blocking (the design \
         ladder parks ~201 ms across these). A spin/yield-only impl finishes in microseconds and \
         fails here; got {escalate_elapsed} ms"
    );
    assert!(
        escalate_elapsed > spin_elapsed,
        "the Backoff burst ({escalate_elapsed} ms) must take strictly longer than the identical \
         BusySpin burst ({spin_elapsed} ms) — the extra time IS the escalation to parking, not \
         ambient host slowness affecting both equally"
    );
}

/// PROVES (L2-AC6, escalation RESETS on work): interleaving a `work_count > 0` call before each
/// `idle(0)` keeps the ladder in its cheap spin phase forever — it never reaches the park phase,
/// so the whole burst stays fast.
///
/// ANTI-FAKE: each `idle(0)` here is the FIRST zero-work call after a reset, so a CORRECT ladder
/// only ever executes its first spin step and never parks; 240 such pairs finish in microseconds
/// (< 30 ms). An impl whose `idle` IGNORES `work_count` (never resets) would keep escalating on
/// the `idle(0)` calls, reach the park phase, and blow past the 30 ms ceiling — so the ceiling is
/// the reset teeth. The relative check (reset burst strictly faster than the escalate burst)
/// double-guards it: without reset the two bursts would be comparably slow.
#[test]
fn backoff_resets_out_of_parking_when_work_is_reported() {
    // First measure an escalate burst (parks) to compare against.
    let mut escalating = IdleStrategy::backoff();
    let t = Instant::now();
    for _ in 0..ESCALATE_CALLS {
        escalating.idle(0);
    }
    let escalate_elapsed = t.elapsed().as_millis();

    // Now a work→idle cadence on a fresh ladder: the reset before each idle(0) keeps it in the
    // spin phase, so it never parks.
    let mut resetting = IdleStrategy::backoff();
    let t = Instant::now();
    for _ in 0..ESCALATE_CALLS {
        resetting.idle(3); // work happened → reset the escalation
        resetting.idle(0); // first zero-work after a reset → cheap spin phase, never parks
    }
    let reset_elapsed = t.elapsed().as_millis();

    assert!(
        reset_elapsed < NO_PARK_CEILING_MS,
        "reporting work (idle(work>0)) must RESET the ladder so the following idle(0) never \
         parks — {ESCALATE_CALLS} work→idle pairs must stay under {NO_PARK_CEILING_MS} ms. An \
         impl that ignores work_count keeps escalating into the park phase and fails; got \
         {reset_elapsed} ms"
    );
    assert!(
        reset_elapsed < escalate_elapsed,
        "the reset cadence ({reset_elapsed} ms) must be strictly faster than the pure-escalate \
         burst ({escalate_elapsed} ms) — proving work_count > 0 genuinely resets the ladder"
    );
}
