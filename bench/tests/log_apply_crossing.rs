//! L2-AC7 (anti-phantom) — the `log-apply-rt` round-trip must ACTUALLY cross append + apply;
//! the response must be the STATE the node applied, not a constant echo. Stronger than L1's
//! identity echo: the response is entangled with the applied register value, so a skipped,
//! duplicated, or reordered apply — not just a corrupted echo — is detected.
//!
//! These drive the REAL production `LogApplyProbe` (the same type `floor --probe log`
//! instantiates) through the real `measure_rate` engine and assert on the engine's observable
//! verdict. The probe frames `ADD key=0 operand=1` into the request ring; the node thread
//! ingress-appends it to the log, apply-polls, applies (`reg[0] += 1`), and responds with the
//! post-apply `reg[0]`; the driver verifies the response equals a driver-local monotonic
//! `expected` counter. Verification is transform-UNAWARE (the transform lives only inside the
//! node), so a corrupting transform that perturbs the applied value makes every response
//! mismatch the expected counter — surfacing as `LostSample`.
//!
//! INTENDED RED until Step 3 lands `conclave_bench::probes::log_apply` (design §8). Coordination
//! seams (names open, SEMANTICS design-mandated):
//!   * `LogApplyProbe::new()` — production, identity apply (`reg[0] += operand`, response =
//!     post-apply reg[0]); metric `log-apply-rt`.
//!   * `LogApplyProbe::with_apply_transform(transform: fn(u64) -> u64)` — perturbs the applied
//!     value / response (the `with_echo_transform` analogue), so a corrupt apply is detected.

use conclave_bench::harness::{InvalidReason, Validity, measure_rate};
use conclave_bench::probes::log_apply::LogApplyProbe;

/// PROVES (positive control): the REAL production log-apply probe (`LogApplyProbe::new()`,
/// identity apply) round-trips every scheduled command through the request ring → log append →
/// apply → response ring with no loss — the honest baseline case.
///
/// ANTI-FAKE: this is the counterweight to the corruption test. A `round_trip` that ALWAYS
/// reported a mismatch (to pass the corruption test) would lose every sample here and fail. So
/// the two together pin `round_trip` to REAL state correspondence: the response must equal the
/// monotonic applied `reg[0]`. 20_000 round-trips/sec is a 50 µs period — far above any
/// plausible in-process append+apply round-trip — and with one command in flight neither ring
/// back-pressures, so a `LostSample` here would mean the round-trip mis-tracked a correct
/// applied value. Asserting no `LostSample` (not full `Valid`) stays robust to host jitter that
/// could make timing `Unsustainable` without any sample lost; `point.n == 200` is likewise
/// robust — the engine records every completed sample regardless of the sustain verdict.
#[test]
fn real_log_apply_probe_completes_every_round_trip_with_identity_apply() {
    let mut probe = LogApplyProbe::new();
    let run = measure_rate(&mut probe, 20_000, 200, 0);

    assert!(
        !matches!(run.verdict, Validity::Invalid(InvalidReason::LostSample)),
        "the real identity-apply log probe must not lose any round-trip — every command must \
         frame into the request ring, append to the log, apply, and respond with the post-apply \
         reg[0] matching the driver's expected monotonic counter"
    );
    assert_eq!(
        run.point.n, 200,
        "with no sample lost, every scheduled append+apply round-trip must be recorded"
    );
}

/// PROVES (L2-AC7, the state-entangled anti-phantom / THE MANDATORY NEGATIVE): the round-trip
/// genuinely crosses append + apply — a transform that perturbs the applied value is DETECTED as
/// a lost sample, because the response is the STATE the node applied, not a constant echo.
///
/// ANTI-FAKE: the node here applies a corrupting transform (`|v| v.wrapping_add(1)`) to the
/// value it responds with. If `round_trip` really frames the command, the node appends + applies
/// it, and the driver verifies the response equals its monotonic `expected` counter, EVERY
/// sample mismatches and the run is `Invalid(LostSample)`. A PHANTOM `round_trip` — one that
/// returns `Ok` without a real append/apply, echoes a constant, or returns the locally-remembered
/// value — can never observe the corruption and would report the run valid, failing this. This is
/// the proof the measured round-trip is a real append+apply dependency (the response depends on
/// the applied state), not a stubbed constant. Deleting/altering the apply so the response no
/// longer tracks the state flips this verdict — the mandatory negative for the slice.
#[test]
fn a_corrupting_apply_is_detected_so_the_round_trip_really_crosses_append_and_apply() {
    let mut probe = LogApplyProbe::with_apply_transform(|value| value.wrapping_add(1));
    let run = measure_rate(&mut probe, 20_000, 200, 0);

    assert!(
        matches!(run.verdict, Validity::Invalid(InvalidReason::LostSample)),
        "a corrupting apply transform (perturbs the applied value) must be detected as \
         LostSample; a run reported valid here proves round_trip never observed the applied \
         state (a phantom round-trip that did not actually cross append + apply)"
    );
}
