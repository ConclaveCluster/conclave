//! The framed round-trip floor probe (SPEC §12 rung L1, metric `framed-ring-rt`).
//!
//! This measures a framed round-trip THROUGH THE COMMIT-LATCH RING ([`conclave_core::framing`]) — the
//! L1 product code — so the cross-layer drift gate can diff *(our commit-latch ring + frame
//! codec)* against the raw `rtrb` ring floor (`inproc-ring-rt`, S0.1) under D4. It mirrors the
//! S0.1 ring RT shape: two framing rings (request + response) plus a real echo THREAD.
//!
//! # The round trip
//!
//! [`FramedRingProbe::round_trip`] encodes a monotonic `u64` token as an 8-byte DATA-frame
//! payload into the request ring ([`FrameWriter::try_claim`] → write token LE → [`Claim::commit`]);
//! the echo thread [`FrameReader::poll`]s the request ring, decodes (the poll validates
//! `version` + `typ`; the handler validates the 8-byte length), and re-frames the SAME token into
//! the response ring; the driver `poll`s the response ring, decodes, and identity-verifies the
//! token `== sent`. A mismatch/decode error is a [`ProbeError`] (the engine counts it a
//! `LostSample`, invalidating the rate — AC7 lineage). The payload is pinned at 8 bytes — the ring
//! floor's `u64` token — so the cross-layer diff isolates FRAMING overhead from copy cost.
//!
//! # Anti-phantom contract
//!
//! [`FramedRingProbe::round_trip`] identity-verifies the echoed token ALWAYS — it is
//! transform-UNAWARE. The optional echo transform in [`FramedRingProbe::with_echo_transform`] lives
//! ONLY in the echo thread; a corrupting transform (e.g. `|t| t.wrapping_add(1)`) surfaces as a
//! token mismatch (a lost sample) — the proof the round-trip genuinely crosses the framing rings
//! rather than returning a constant. Stronger than the raw-ring probe: a constant/phantom echo also
//! fails the poll's `version`/`typ`/length decode checks.
//!
//! # Determinism / clock-free (INV-CLOCKFREE)
//!
//! The measured `round_trip` reads NO clock on its fast path — the harness engine owns timing. A
//! bounded response-wait deadline is seeded LAZILY (only after a round-trip has spun past
//! [`DEADLINE_CHECK_SPINS`], by then already stuck), so a sustained-band round trip returns before
//! the checkpoint and the hot spin is a bare `poll` + `spin_loop` with zero clock reads — the same
//! discipline as [`crate::probes::shm`], which evicted a per-op `Instant::now()` at the S0.4 drift
//! seat. Only a wedged echo pays, becoming a `LostSample` instead of a hang.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use conclave_core::framing::{ClaimError, DecodeError, FrameReader, FrameRing, FrameWriter};

use crate::harness::{Probe, ProbeError};

/// The metric id this probe records under — the artifact `metric`, the drift baseline filename
/// stem, and the `record-baseline`/`just ci` wiring key.
pub const FRAMED_METRIC: &str = "framed-ring-rt";

/// The fixed offered-rate grid (round-trips/sec) the framed floor is swept over, strictly
/// ascending — the ring floor's grid (a framed round-trip is the same same-host cross-thread
/// CPU-class regime as the bare ring, so the bands are comparable and the cross-layer diff is
/// apples-to-apples). The committed baseline `bench/baselines/framed-ring-rt.json` is recorded on
/// the D10 AUTHORITATIVE environment (SPEC §8 D10, spec v1.5 two-stage N=7×M=3 median-of-medians on
/// an ephemeral pinned `c7g.xlarge`), NOT a dev box, via
/// `just record-baseline framed bench/baselines/framed-ring-rt.json`.
///
/// - The sustained band (500k .. 2M) is the ring-class band a framed round-trip is expected to hold
///   (framing adds only the commit store the ring needed anyway — the Aeron hypothesis the drift
///   gate validates); it forms the committed curve and the throughput edge a future candidate is
///   diffed against.
/// - The 1.6M and 1.8M points give the throughput axis RESOLUTION at the ring floor's D4-throughput
///   boundary. The ring floor's max throughput is 2M and D4's throughput threshold is 80% ⇒ 1.6M;
///   a framed round-trip's small fixed framing add likely lands its sustainable throughput in the
///   1.6M..1.9M band, which is WITHIN D4's 80%. Without these points the grid jumps 1M→2M, so a
///   framed layer that genuinely sustains ~1.7M (within budget) would be recorded as sustaining
///   only 1M (50% ⇒ a FALSE D4 breach on a 1M-vs-2M quantization cliff). The extra points let the
///   D10 recording land the throughput edge AT the decision boundary and adjudicate D4-throughput
///   honestly; they do NOT weaken D4 (the 80% threshold is unchanged — the grid just samples finer).
/// - The high band (4M, 8M) is UNSUSTAINABLE for a framed round-trip (heavier than the bare ring,
///   which already cannot sustain it), so it brackets the sustained ceiling AND exercises the AC7
///   `RUN INVALID` (Unsustainable) validity gate in the real baseline.
///
/// The 500k/1M/2M/4M/8M points are SHARED with the ring prior-layer grid by construction (the
/// emitter side of the cross-layer disjoint-grid guard); the 1.6M/1.8M points are framed-only
/// throughput-resolution samples (a candidate rate with no matching prior point is simply not
/// tail-compared, so the extra points refine the throughput edge without affecting the D4 tail diff).
pub const FRAMED_OFFERED_RATES_OPS_PER_SEC: &[u64] = &[
    500_000, 1_000_000, 1_600_000, 1_800_000, 2_000_000, 4_000_000, 8_000_000,
];

/// Both framing rings are 1 KiB — the round-trip keeps exactly one 16-byte frame in flight
/// (an 8-byte token frame), so 1024 bytes is ~64 frames of headroom: the request/response rings
/// structurally never back-pressure for a single-in-flight round trip. This probe measures the
/// NON-WRAPPING fast path: a 16-byte frame tiles a 1024-byte power-of-two ring EXACTLY
/// (`remaining_to_end` is always a multiple of 16, never `< 16`), so the writer's wrap/padding
/// branch is never taken here. Wrap/padding CORRECTNESS coverage lives in the `framing_ring.rs`
/// AC2 unit test (a 128-byte ring, 48-byte frames, which forces a straddle); this probe times the
/// common non-wrapping claim/commit/poll cost against the ring floor.
const RING_CAPACITY_BYTES: usize = 1024;

/// The token payload size — the ring floor's `u64`, so the cross-layer diff isolates framing
/// overhead from copy cost.
const TOKEN_BYTES: usize = 8;

/// Hot spins between deadline checks in [`FramedRingProbe::round_trip`] (mirrors
/// [`crate::probes::shm`]): the deadline read runs only once per this many spins, keeping the
/// steady-state response wait a bare `poll` + `spin_loop` (INV-CLOCKFREE). A power of two so the
/// `is_multiple_of` interval check folds to a mask.
const DEADLINE_CHECK_SPINS: u64 = 4096;

/// Upper bound on how long one round trip waits for the echo's reply before recording a lost
/// sample. A same-host framed round-trip lands in nanoseconds, so this is only ever reached if the
/// echo thread is dead or wedged — it turns a would-be hang into a `LostSample`. Mirrors
/// [`crate::probes::shm`]'s `ROUND_TRIP_TIMEOUT` / [`crate::probes::udp`]'s read timeout.
const ROUND_TRIP_TIMEOUT: Duration = Duration::from_secs(1);

/// A real cross-thread framed round-trip probe.
///
/// Owns the driver's ends of both framing rings (the request ring's writer, the response ring's
/// reader) and a handle to the echo thread. Dropping the probe signals the echo to stop and joins
/// it, so no thread leaks across the many probes a sweep creates.
pub struct FramedRingProbe {
    /// Driver → echo: the request ring's single writer.
    request_writer: FrameWriter,
    /// Echo → driver: the response ring's single reader.
    response_reader: FrameReader,
    /// Set on `Drop` (and on a full request ring during shutdown) so the echo thread exits.
    stop: Arc<AtomicBool>,
    /// The echo thread, joined on `Drop`.
    echo: Option<JoinHandle<()>>,
    /// Monotonic token framed onto each request so the echo can be identity-verified.
    next_token: u64,
}

impl FramedRingProbe {
    /// Production constructor: an identity echo (the echo thread re-frames each token UNCHANGED).
    /// This is what `floor --probe framed` instantiates.
    pub fn new() -> FramedRingProbe {
        Self::with_echo_transform(|token| token)
    }

    /// Test-seam constructor: the echo thread applies `transform` to each token before re-framing
    /// it. A corrupting transform (e.g. `|t| t.wrapping_add(1)`) makes every echo mismatch the
    /// identity expectation, surfacing as a lost sample — the anti-phantom proof that the round-trip
    /// really crosses the framing rings (the framed analogue of
    /// [`crate::probes::ring::RingProbe::with_echo_transform`]).
    pub fn with_echo_transform(transform: fn(u64) -> u64) -> FramedRingProbe {
        let (request_writer, request_reader) = FrameRing::with_capacity(RING_CAPACITY_BYTES);
        let (response_writer, response_reader) = FrameRing::with_capacity(RING_CAPACITY_BYTES);

        let stop = Arc::new(AtomicBool::new(false));
        let echo_stop = Arc::clone(&stop);
        let echo = std::thread::spawn(move || echo_loop(request_reader, response_writer, transform, &echo_stop));

        FramedRingProbe {
            request_writer,
            response_reader,
            stop,
            echo: Some(echo),
            next_token: 1,
        }
    }
}

impl Default for FramedRingProbe {
    fn default() -> Self {
        Self::new()
    }
}

impl Probe for FramedRingProbe {
    fn metric(&self) -> &str {
        FRAMED_METRIC
    }

    fn round_trip(&mut self) -> Result<(), ProbeError> {
        let token = self.next_token;
        self.next_token = self.next_token.wrapping_add(1);

        // Frame the token into the request ring. The round-trip keeps exactly one frame in flight,
        // so the request ring is empty at the start of each round-trip and the claim never
        // back-pressures (a Backpressured here would be a structural bug, surfaced as an error).
        match self.request_writer.try_claim(TOKEN_BYTES) {
            Ok(mut claim) => {
                claim.payload_mut().copy_from_slice(&token.to_le_bytes());
                claim.commit();
            }
            Err(error) => {
                return Err(ProbeError::new(&format!("framed request claim failed: {error}")));
            }
        }

        // Poll the response ring until the echo's reply is delivered, then identity-verify it. The
        // deadline is seeded LAZILY (INV-CLOCKFREE): a sustained round-trip returns in a handful of
        // spins, before the first `DEADLINE_CHECK_SPINS` checkpoint, so the hot path reads no clock.
        let mut deadline: Option<Instant> = None;
        let mut spins: u64 = 0;
        loop {
            let mut decoded: Option<u64> = None;
            self.response_reader
                .poll(|_version, _typ, payload| decode_token(payload).map(|token| decoded = Some(token)));
            if let Some(echoed) = decoded {
                return if echoed == token {
                    Ok(())
                } else {
                    Err(ProbeError::new("framed echo token mismatch"))
                };
            }

            spins = spins.wrapping_add(1);
            if spins.is_multiple_of(DEADLINE_CHECK_SPINS) {
                let deadline = *deadline.get_or_insert_with(|| Instant::now() + ROUND_TRIP_TIMEOUT);
                if Instant::now() >= deadline {
                    return Err(ProbeError::new(
                        "framed round-trip timed out: the echo thread did not respond",
                    ));
                }
            }
            std::hint::spin_loop();
        }
    }
}

impl Drop for FramedRingProbe {
    fn drop(&mut self) {
        // Signal the echo thread to exit and join it so no thread leaks across a sweep's many
        // probes. The echo re-checks `stop` each spin (and on a full response ring during shutdown).
        self.stop.store(true, Ordering::Release);
        if let Some(handle) = self.echo.take() {
            let _ = handle.join();
        }
    }
}

/// The echo half of the round-trip, run on the echo thread: `poll` the request ring and, for each
/// delivered token, re-frame `transform(token)` into the response ring — until `stop` is set. The
/// identity `transform` is production; a corrupting transform is the anti-phantom test seam.
fn echo_loop(
    mut request_reader: FrameReader,
    mut response_writer: FrameWriter,
    transform: fn(u64) -> u64,
    stop: &AtomicBool,
) {
    loop {
        if stop.load(Ordering::Acquire) {
            return;
        }

        let mut request_token: Option<u64> = None;
        request_reader.poll(|_version, _typ, payload| decode_token(payload).map(|token| request_token = Some(token)));

        let Some(token) = request_token else {
            std::hint::spin_loop();
            continue;
        };

        // Re-frame the (transformed) token into the response ring, spinning on the (in practice
        // impossible for one-in-flight) back-pressure and bailing if the driver is shutting down.
        let echoed = transform(token);
        loop {
            match response_writer.try_claim(TOKEN_BYTES) {
                Ok(mut claim) => {
                    claim.payload_mut().copy_from_slice(&echoed.to_le_bytes());
                    claim.commit();
                    break;
                }
                Err(ClaimError::Backpressured) => {
                    if stop.load(Ordering::Acquire) {
                        return;
                    }
                    std::hint::spin_loop();
                }
                // FrameTooLarge is impossible for an 8-byte token in a 1 KiB ring; exit cleanly.
                Err(_) => return,
            }
        }
    }
}

/// Decode an 8-byte little-endian `u64` token from a DATA-frame payload, or a fail-closed
/// [`DecodeError`] if the payload is not exactly 8 bytes (the poll already validated `version`/`typ`).
fn decode_token(payload: &[u8]) -> Result<u64, DecodeError> {
    let bytes: [u8; TOKEN_BYTES] = payload
        .try_into()
        .map_err(|_| DecodeError::new("framed payload is not the 8-byte token"))?;
    Ok(u64::from_le_bytes(bytes))
}
