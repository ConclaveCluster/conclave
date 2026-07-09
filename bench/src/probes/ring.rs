//! The in-process SPSC ring round-trip floor probe (SPEC §10 AC2).
//!
//! This measures the speed of light for a same-host, single-writer, lock-free
//! hand-off: a `u64` token pushed onto a request ring, popped by an echo thread that
//! pushes it back onto a response ring, popped and verified by the caller. It is a
//! REAL cross-thread round-trip — exactly one writer each direction (`rtrb` SPSC),
//! no lock or CAS on the data path, no allocation per sample (the token is `Copy`).
//!
//! # Anti-phantom contract
//!
//! [`RingProbe::round_trip`] verifies the echoed token against an **identity**
//! expectation ALWAYS — it is transform-UNAWARE. The optional echo transform in
//! [`RingProbe::with_echo_transform`] lives ONLY in the echo thread; a corrupting
//! transform therefore surfaces as a token mismatch (a lost sample), which is what
//! proves the round-trip genuinely crosses the ring rather than returning a constant.

use rtrb::RingBuffer;

use crate::harness::{Probe, ProbeError};

/// The metric id this probe records under — the artifact `metric` and the drift
/// baseline filename stem.
const RING_METRIC: &str = "inproc-ring-rt";

/// The fixed offered-rate grid (ops/sec) the ring floor is swept over, strictly
/// ascending. Tuned by measurement on the AUTHORITATIVE baseline environment
/// (SPEC §8 D10, spec v1.3): an ephemeral pinned `c7g.xlarge`, NOT the darwin dev
/// box (whose tails were not reproducible within D4's 2×). The committed baseline
/// `bench/baselines/inproc-ring-rt.json` is recorded there via `just record-baseline`
/// (the TWO-STAGE median-of-medians reducer, N=7 boxes × M=3 runs: `measure-cloud.sh`
/// fans out over N ephemeral boxes, each recording M runs, which `assemble-baseline --box`
/// reduces per-box then across boxes), never a local run; `just measure-cloud` is a single
/// ad-hoc run.
///
/// - The sustained band (500k .. 2M ops/sec) reproduces within D4's 2× on the isolated
///   box: at 2M ops/sec the round-trip still leaves ~33% period headroom (drift review),
///   so `floor` records a non-empty curve and exits 0 every run, and the throughput edge
///   — the number a future candidate is diffed against — is stable, not flaky.
/// - 250k ops/sec was DROPPED. Even on the pinned `c7g.xlarge` its p99.9 tail is not
///   reproducible within D4's 2×: at that low rate the idle-spin warmup plus residual
///   preemption dominate the round-trip, giving a bimodal cold-start with residual
///   outliers rather than a stable floor.
/// - The high band (4M, 8M ops/sec) is reproducibly UNSUSTAINABLE (achieved rate stays
///   under the back-to-back round-trip ceiling), so it brackets the sustained ceiling
///   AND exercises the AC7 `RUN INVALID` validity gate in the real baseline.
///
/// A fixed grid also guarantees baseline and candidate share offered rates by
/// construction (the emitter side of the disjoint-grid guard).
pub const RING_OFFERED_RATES_OPS_PER_SEC: &[u64] = &[500_000, 1_000_000, 2_000_000, 4_000_000, 8_000_000];

/// Ring capacity. The protocol keeps exactly one token in flight (push one, wait for
/// its echo, then push the next), so any capacity `>= 2` suffices; a small power of
/// two leaves generous headroom without meaningful memory cost.
const RING_CAPACITY: usize = 64;

/// A real cross-thread SPSC ring round-trip probe.
///
/// Owns the caller's end of both rings (single-writer on the request ring, single-
/// reader on the response ring) and a handle to the echo thread. Dropping the probe
/// drops both ring ends; the echo thread observes the abandonment and exits.
pub struct RingProbe {
    /// Caller → echo: the request ring's producer (single writer).
    request_tx: rtrb::Producer<u64>,
    /// Echo → caller: the response ring's consumer (single reader).
    response_rx: rtrb::Consumer<u64>,
    /// Monotonic token stamped onto each request so the echo can be verified.
    next_token: u64,
}

impl RingProbe {
    /// Production constructor: an identity echo (the echo thread returns each token
    /// UNCHANGED). This is what `floor` instantiates.
    pub fn new() -> RingProbe {
        Self::with_echo_transform(|token| token)
    }

    /// Test-seam constructor: the echo thread applies `transform` to each token
    /// before returning it. A corrupting transform (e.g. `|t| t.wrapping_add(1)`)
    /// makes every echo mismatch the identity expectation, surfacing as a lost
    /// sample — the anti-phantom proof that the round-trip really crosses the ring.
    pub fn with_echo_transform(transform: fn(u64) -> u64) -> RingProbe {
        let (request_tx, mut request_rx) = RingBuffer::<u64>::new(RING_CAPACITY);
        let (mut response_tx, response_rx) = RingBuffer::<u64>::new(RING_CAPACITY);

        std::thread::spawn(move || {
            loop {
                match request_rx.pop() {
                    Ok(token) => {
                        let echoed = transform(token);
                        // Push the echo back; spin if the response ring is briefly
                        // full. Exit if the caller has dropped its response consumer.
                        while response_tx.push(echoed).is_err() {
                            if response_tx.is_abandoned() {
                                return;
                            }
                            std::hint::spin_loop();
                        }
                    }
                    Err(_) => {
                        // No request pending. Exit once the caller has dropped its
                        // request producer (the probe was dropped); otherwise spin.
                        if request_rx.is_abandoned() {
                            return;
                        }
                        std::hint::spin_loop();
                    }
                }
            }
        });

        RingProbe {
            request_tx,
            response_rx,
            next_token: 1,
        }
    }
}

impl Default for RingProbe {
    fn default() -> Self {
        Self::new()
    }
}

impl Probe for RingProbe {
    fn metric(&self) -> &str {
        RING_METRIC
    }

    fn round_trip(&mut self) -> Result<(), ProbeError> {
        let token = self.next_token;
        self.next_token = self.next_token.wrapping_add(1);

        // Push the request; spin if briefly full (the one-in-flight protocol keeps
        // the ring near-empty, so this effectively never spins).
        while self.request_tx.push(token).is_err() {
            std::hint::spin_loop();
        }

        // Spin-pop the echoed token and verify it against the IDENTITY expectation.
        // This is transform-UNAWARE by design: a corrupting echo returns a value !=
        // the token we sent and is therefore detected as a lost sample.
        loop {
            match self.response_rx.pop() {
                Ok(echoed) => {
                    return if echoed == token {
                        Ok(())
                    } else {
                        Err(ProbeError::new("ring echo token mismatch"))
                    };
                }
                Err(_) => std::hint::spin_loop(),
            }
        }
    }
}
