//! S0.1 AC2 (anti-phantom) — the ring round-trip must ACTUALLY cross the thread
//! boundary; the response must depend on the request.
//!
//! These drive the REAL production `RingProbe` (the same type `floor` instantiates)
//! through the real `measure_rate` engine, and assert on the engine's observable
//! verdict. The design's required proof: "a probe configured with a known echo
//! transform proves the token made the round trip (the response depends on the
//! request), so a no-op/phantom echo would fail." That is only meaningful if
//! `round_trip` genuinely READS the token the echo thread sent back and verifies it
//! corresponds to the token it sent (production echo = identity ⇒ the token must
//! return UNCHANGED). A corrupting echo then MUST be detected.
//!
//! Intended RED: does not compile until Step 3 lands `conclave_bench::probes::ring`
//! with `RingProbe::new()` (production, identity echo) and a transform-injecting
//! test constructor (`RingProbe::with_echo_transform`). The exact constructor NAME is
//! a coordination point with the implementer; the un-fakeable SEMANTICS asserted here
//! are design-mandated: `round_trip` verifies the echoed token, so a corrupt echo is
//! detected and a phantom echo cannot be.

use conclave_bench::harness::{InvalidReason, Validity, measure_rate};
use conclave_bench::probes::ring::RingProbe;

/// PROVES (positive control): the REAL production ring (`RingProbe::new()`, identity
/// echo) round-trips every one of the scheduled tokens with no loss — the honest
/// baseline case.
///
/// ANTI-FAKE: this is the counterweight to the corruption test. An over-eager
/// `round_trip` that ALWAYS reports a mismatch (to pass the corruption test) would
/// lose every sample here and fail. So the two together pin `round_trip` to REAL
/// token correspondence: right on identity, wrong on corruption. Asserting no
/// `LostSample` (rather than fully `Valid`) keeps this robust to host jitter that
/// could make timing occasionally `Unsustainable` without any token actually lost.
#[test]
fn real_ring_completes_every_round_trip_with_an_identity_echo() {
    let mut probe = RingProbe::new();
    let run = measure_rate(&mut probe, 20_000, 200, 0);

    assert!(
        !matches!(run.verdict, Validity::Invalid(InvalidReason::LostSample)),
        "the real identity-echo ring must not lose any round-trip — every token \
         returns unchanged across the thread boundary"
    );
    assert_eq!(
        run.point.n, 200,
        "with no sample lost, every scheduled round-trip must be recorded"
    );
}

/// PROVES (AC2, the anti-phantom teeth): the ring round-trip genuinely reads the
/// token the echo thread returns — a corrupting echo is DETECTED.
///
/// ANTI-FAKE: the echo thread here returns `token + 1` instead of `token`. If
/// `round_trip` really crosses the ring and verifies the response corresponds to the
/// request, EVERY sample mismatches and the run is `Invalid(LostSample)`. A PHANTOM
/// `round_trip` — one that returns `Ok` without waiting for / reading the cross-thread
/// response, or a no-op echo — can never observe the corruption and would report the
/// run valid, failing this assertion. This is the proof that the measured round-trip
/// is a real cross-thread dependency, not a stubbed constant.
#[test]
fn a_corrupting_echo_is_detected_so_the_round_trip_really_crosses_the_ring() {
    let mut probe = RingProbe::with_echo_transform(|token| token.wrapping_add(1));
    let run = measure_rate(&mut probe, 20_000, 200, 0);

    assert!(
        matches!(run.verdict, Validity::Invalid(InvalidReason::LostSample)),
        "a corrupting echo (returns request+1) must be detected as LostSample; a run \
         reported valid here proves round_trip never read the echoed token (a phantom \
         round-trip)"
    );
}
