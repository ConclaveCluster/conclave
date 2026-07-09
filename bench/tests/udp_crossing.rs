//! S0.2 AC3 + AC7 (anti-phantom) — the UDP-loopback round-trip must ACTUALLY cross
//! the socket; the response must depend on the request.
//!
//! These drive the REAL production `UdpProbe` (the same type `floor --probe udp`
//! instantiates) through the real `measure_rate` engine, and assert on the engine's
//! observable verdict. This mirrors `ring_crossing.rs` exactly, on the UDP surface:
//! the design's required proof is that a probe configured with a known echo transform
//! proves the token made the round trip (the response depends on the request), so a
//! no-op / phantom echo would fail. That is only meaningful if `round_trip` genuinely
//! READS the 8 bytes the echo thread sent back and verifies they decode to the exact
//! token it sent (production echo = identity ⇒ the token must return UNCHANGED). A
//! corrupting echo then MUST be detected. Verification is transform-UNAWARE: the
//! transform lives ONLY in the echo thread, so the client cannot "know" it and must
//! observe the returned bytes to detect a mismatch.
//!
//! Intended RED: does not compile until Step 3 lands `conclave_bench::probes::udp`
//! with `UdpProbe::new()` (production, identity echo, fallible ⇒ `io::Result`) and a
//! transform-injecting test constructor (`UdpProbe::with_echo_transform`). The exact
//! constructor NAMES are a coordination point with the implementer; the un-fakeable
//! SEMANTICS asserted here are design-mandated: `round_trip` verifies the echoed
//! token, so a corrupt echo is detected and a phantom echo cannot be.

use conclave_bench::harness::{InvalidReason, Validity, measure_rate};
use conclave_bench::probes::udp::UdpProbe;

/// PROVES (positive control): the REAL production UDP probe (`UdpProbe::new()`,
/// identity echo) round-trips every one of the scheduled tokens across the loopback
/// socket with no loss — the honest baseline case.
///
/// ANTI-FAKE: this is the counterweight to the corruption test. An over-eager
/// `round_trip` that ALWAYS reports a mismatch (to pass the corruption test) would
/// lose every sample here and fail. So the two together pin `round_trip` to REAL
/// token correspondence: right on identity, wrong on corruption. 20_000 round-trips
/// per second is a 50µs period — far above any plausible same-host loopback RTT — and
/// with strictly one datagram in flight the kernel has nothing to overflow, so a
/// genuine drop cannot occur; `LostSample` here would mean `round_trip` mis-verified
/// a correct echo. Asserting no `LostSample` (rather than fully `Valid`) keeps this
/// robust to host jitter that could make timing occasionally `Unsustainable` without
/// any token actually lost; `point.n == 200` is likewise robust — the engine records
/// every completed sample regardless of the sustain verdict, so it drops below 200
/// only if a datagram was genuinely lost.
#[test]
fn real_udp_completes_every_round_trip_with_an_identity_echo() {
    let mut probe = UdpProbe::new().expect("binding two loopback UDP sockets on 127.0.0.1:0 must succeed");
    let run = measure_rate(&mut probe, 20_000, 200, 0);

    assert!(
        !matches!(run.verdict, Validity::Invalid(InvalidReason::LostSample)),
        "the real identity-echo UDP probe must not lose any round-trip — every token \
         must return unchanged across the loopback socket"
    );
    assert_eq!(
        run.point.n, 200,
        "with no sample lost, every scheduled round-trip must be recorded"
    );
}

/// PROVES (AC3 + AC7, the anti-phantom teeth / THE MANDATORY NEGATIVE TEST): the UDP
/// round-trip genuinely reads the 8 bytes the echo thread returns — a corrupting echo
/// is DETECTED as a lost sample.
///
/// ANTI-FAKE: the echo thread here reflects `token + 1` instead of `token`. If
/// `round_trip` really sends the token across the socket and verifies the reply
/// decodes to the token sent, EVERY sample mismatches and the run is
/// `Invalid(LostSample)`. A PHANTOM `round_trip` — one that returns `Ok` without
/// actually sending/receiving, or that ignores the received bytes and returns the
/// locally-remembered token, or a constant/no-op echo — can never observe the
/// corruption and would report the run valid, failing this assertion. This is the
/// proof that the measured round-trip is a real cross-socket dependency (the response
/// depends on the request), not a stubbed constant. It is the mandatory negative test
/// for this slice: change the new component's behavior (corrupt the echo) and the
/// observable verdict must flip.
#[test]
fn a_corrupting_echo_is_detected_so_the_round_trip_really_crosses_the_socket() {
    let mut probe = UdpProbe::with_echo_transform(|token| token.wrapping_add(1))
        .expect("binding two loopback UDP sockets on 127.0.0.1:0 must succeed");
    let run = measure_rate(&mut probe, 20_000, 200, 0);

    assert!(
        matches!(run.verdict, Validity::Invalid(InvalidReason::LostSample)),
        "a corrupting echo (reflects request+1) must be detected as LostSample; a run \
         reported valid here proves round_trip never read the echoed datagram (a \
         phantom round-trip that did not actually cross the socket)"
    );
}
