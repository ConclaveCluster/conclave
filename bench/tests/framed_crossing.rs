//! L1-AC5 (anti-phantom) — the framed round-trip must ACTUALLY cross the thread
//! boundary through the framing rings; the echoed token must depend on the request.
//!
//! These drive the REAL production `FramedRingProbe` (the same type `floor --probe
//! framed` instantiates) through the real `measure_rate` engine, and assert on the
//! engine's observable verdict. This mirrors `ring_crossing.rs` exactly, on the framed
//! surface: a probe configured with a known echo transform proves the token made the
//! round trip (the response depends on the request), so a no-op / phantom echo would
//! fail. That is only meaningful if `round_trip` genuinely ENCODES the token into a DATA
//! frame, the echo thread DECODES it (validating version + typ + the 8-byte length) and
//! re-frames the SAME token, and the driver DECODES the reply and verifies it equals the
//! token sent (production echo = identity ⇒ the token must return UNCHANGED). Verification
//! is transform-UNAWARE: the transform lives ONLY in the echo thread, so the driver cannot
//! "know" it and must observe the decoded reply to detect a mismatch.
//!
//! Intended RED: does not compile until Step 3 lands `conclave_bench::probes::framed`
//! with `FramedRingProbe::new()` (production, identity echo) and a transform-injecting
//! test constructor (`FramedRingProbe::with_echo_transform`). The exact constructor NAMES
//! are a coordination point with the implementer; the un-fakeable SEMANTICS asserted here
//! are design-mandated: `round_trip` decodes and verifies the echoed token, so a corrupt
//! echo is detected and a phantom echo cannot be. Stronger than the raw-ring probe: a
//! constant-returning phantom echo also fails the version/typ/length decode checks.

use conclave_bench::harness::{InvalidReason, Validity, measure_rate};
use conclave_bench::probes::framed::FramedRingProbe;

/// PROVES (positive control): the REAL production framed probe (`FramedRingProbe::new()`,
/// identity echo) round-trips every one of the scheduled tokens through the request +
/// response framing rings with no loss — the honest baseline case.
///
/// ANTI-FAKE: this is the counterweight to the corruption test. An over-eager
/// `round_trip` that ALWAYS reports a mismatch (to pass the corruption test) would lose
/// every sample here and fail. So the two together pin `round_trip` to REAL token
/// correspondence through the frame codec: right on identity, wrong on corruption.
/// 20_000 round-trips/second is a 50µs period — far above any plausible in-process framed
/// round-trip — and with strictly one frame in flight neither ring can back-pressure, so
/// a genuine loss cannot occur; `LostSample` here would mean `round_trip` mis-decoded a
/// correct echo. Asserting no `LostSample` (rather than fully `Valid`) keeps this robust
/// to host jitter that could make timing occasionally `Unsustainable` without any token
/// actually lost; `point.n == 200` is likewise robust — the engine records every
/// completed sample regardless of the sustain verdict, so it drops below 200 only if a
/// round-trip was genuinely lost.
#[test]
fn real_framed_probe_completes_every_round_trip_with_an_identity_echo() {
    let mut probe = FramedRingProbe::new();
    let run = measure_rate(&mut probe, 20_000, 200, 0);

    assert!(
        !matches!(run.verdict, Validity::Invalid(InvalidReason::LostSample)),
        "the real identity-echo framed probe must not lose any round-trip — every token \
         must encode, cross the request ring, decode, re-frame, cross the response ring, \
         and decode back UNCHANGED"
    );
    assert_eq!(
        run.point.n, 200,
        "with no sample lost, every scheduled framed round-trip must be recorded"
    );
}

/// PROVES (L1-AC5, the anti-phantom teeth / THE MANDATORY NEGATIVE TEST): the framed
/// round-trip genuinely decodes the token the echo thread re-frames — a corrupting echo
/// is DETECTED as a lost sample.
///
/// ANTI-FAKE: the echo thread here re-frames `token + 1` instead of `token`. If
/// `round_trip` really frames the token, crosses both rings, and decodes the reply to
/// verify it equals the token sent, EVERY sample mismatches and the run is
/// `Invalid(LostSample)`. A PHANTOM `round_trip` — one that returns `Ok` without framing/
/// decoding, or that ignores the decoded reply and returns the locally-remembered token,
/// or a constant/no-op echo — can never observe the corruption and would report the run
/// valid, failing this assertion. This is the proof that the measured round-trip is a
/// real cross-thread dependency THROUGH THE FRAME CODEC (the response depends on the
/// request), not a stubbed constant. It is the mandatory negative test for this slice:
/// change the new component's behavior (corrupt the echo) and the observable verdict flips.
#[test]
fn a_corrupting_echo_is_detected_so_the_framed_round_trip_really_crosses_the_rings() {
    let mut probe = FramedRingProbe::with_echo_transform(|token| token.wrapping_add(1));
    let run = measure_rate(&mut probe, 20_000, 200, 0);

    assert!(
        matches!(run.verdict, Validity::Invalid(InvalidReason::LostSample)),
        "a corrupting echo (re-frames request+1) must be detected as LostSample; a run \
         reported valid here proves round_trip never decoded the echoed frame (a phantom \
         round-trip that did not actually cross the framing rings)"
    );
}
