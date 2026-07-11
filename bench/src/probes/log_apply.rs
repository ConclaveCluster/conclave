//! The log/apply/respond round-trip floor probe (SPEC §12 rung L2, metric `log-apply-rt`).
//!
//! This measures a real cross-thread round-trip THROUGH THE NODE COMPOSITION ROOT
//! ([`conclave_core::node::Node`]) — the L2 product code — so the drift gate can diff *(commit-latch
//! ring + frame codec + append-only log + register-file apply)* against the L1 `framed-ring-rt`
//! prior layer (D4) AND the composed L0 `inproc-ring-rt` floor (D12, now GATING). It mirrors the L1
//! framed shape: two framing rings (request + response) plus the node thread running its duty loop.
//!
//! # The round trip (state-entangled anti-phantom, stronger than L1's identity echo)
//!
//! [`LogApplyProbe::round_trip`] frames `ADD key=0 operand=1` into the request ring; the node thread
//! ingress-appends it to the [`Log`](conclave_core::log::Log), apply-polls, applies (`reg[0] += 1`),
//! and responds with the POST-apply `reg[0]`; the driver reads the 8-byte response and verifies it
//! equals a driver-local monotonic `expected` counter (incremented once per round-trip). Because the
//! node applies `+1` each round, `reg[0]` IS the running count — so the response is entangled with the
//! applied STATE, not a constant echo. A phantom/constant echo returns the wrong value; a SKIPPED
//! apply leaves `reg[0]` behind the counter; a DUPLICATED/reordered apply runs ahead — all surface as
//! a token mismatch ([`ProbeError`], counted a `LostSample`, invalidating the rate — AC7 lineage).
//!
//! # Anti-phantom contract
//!
//! Verification is transform-UNAWARE: [`round_trip`](LogApplyProbe::round_trip) always expects the
//! monotonic counter. The production constructors run the REAL [`Node`](conclave_core::node::Node)
//! (identity apply). [`LogApplyProbe::with_apply_transform`] instead runs a corrupting node-side loop
//! that responds with `transform(reg[0])`; a corrupting transform (e.g. `|v| v.wrapping_add(1)`)
//! makes every response mismatch the expected counter — the proof the measured round-trip genuinely
//! crosses append + apply (the response depends on the applied state), not a stubbed constant.
//!
//! # Sizing the log to the whole workload (Step-1.5 refinement — REQUIRED)
//!
//! The log is non-wrapping and RETAINED (L2-AC1): `append_position` only grows, consumed frames are
//! never freed, and L2 has no truncation (L8). A floor sweep fires MILLIONS of round-trips (each
//! appends one 24-byte command frame), so the probe MUST size its log to hold the ENTIRE workload:
//! [`log_capacity_for_sweep`] computes `Σ_rates (warmup + samples_for_rate(rate, n)) × 24 + slack`
//! from the actual grid / `--n` / `--warmup`, and the `floor` binary passes it to
//! [`LogApplyProbe::with_log_capacity`]. [`LogApplyProbe::new`] uses a default sufficient for the
//! direct-probe tests. The log is PRE-TOUCHED at construction (Aeron `preTouch`, off the measured
//! path). A genuine `LogFull` (a bug/misconfig) is a terminal fail-closed lost sample; unbounded
//! PRODUCTION operation is served by L8 snapshot + truncation.
//!
//! # Determinism / clock-free (INV-CLOCKFREE)
//!
//! The measured `round_trip` reads NO clock on its fast path — the harness engine owns timing. The
//! response-wait deadline is seeded LAZILY (only after [`DEADLINE_CHECK_SPINS`] spins, by then already
//! stuck), so a sustained round-trip returns before the checkpoint and the hot spin is a bare `poll` +
//! `spin_loop` (the L1 `framed`/S0.4 `shm` lineage). Only a wedged node pays, becoming a `LostSample`.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use conclave_core::command::{ADD_OPCODE, Command, RESPONSE_LEN, State};
use conclave_core::frame::FRAME_HEADER_LEN;
use conclave_core::framing::{ClaimError, DecodeError, FrameReader, FrameRing, FrameWriter};
use conclave_core::idle::IdleStrategy;
use conclave_core::log::Log;
use conclave_core::node::Node;

use crate::harness::{Probe, ProbeError, samples_for_rate};

/// The metric id this probe records under — the artifact `metric`, the drift baseline filename
/// stem, and the `record-baseline`/`just ci` wiring key.
pub const LOG_METRIC: &str = "log-apply-rt";

/// The fixed offered-rate grid (round-trips/sec) the log/apply floor is swept over, strictly
/// ascending — the L1 framed grid (a log/apply round-trip is the same same-host cross-thread
/// CPU-class regime as the framed ring, so the D4 diff vs `framed-ring-rt` and the D12 diff vs
/// `inproc-ring-rt` are apples-to-apples). The committed baseline `bench/baselines/log-apply-rt.json`
/// is recorded on the D10 AUTHORITATIVE environment (SPEC §8 D10, two-stage N=7×M=3 median-of-medians
/// on an ephemeral pinned `c7g.xlarge`) under BusySpin, NOT a dev box, via
/// `just record-baseline log bench/baselines/log-apply-rt.json`.
///
/// - The sustained band (500k .. 2M) is the ring-class band a log/apply round-trip is expected to
///   hold; it forms the committed curve and the throughput edge a future candidate is diffed against.
/// - The 1.6M/1.8M points give the throughput axis RESOLUTION at the ring floor's D4-throughput
///   boundary (as at L1), so the D10 recording lands the throughput edge AT the decision boundary
///   rather than on a 1M→2M quantization cliff.
/// - The high band (4M, 8M) is UNSUSTAINABLE for a log/apply round-trip (heavier than the framed
///   ring, which already cannot sustain it), so it brackets the sustained ceiling AND exercises the
///   AC7 `RUN INVALID` (Unsustainable) validity gate in the real baseline.
pub const LOG_OFFERED_RATES_OPS_PER_SEC: &[u64] = &[
    500_000, 1_000_000, 1_600_000, 1_800_000, 2_000_000, 4_000_000, 8_000_000,
];

/// Both framing rings are 1 KiB (design §8) — the round-trip keeps exactly one frame in flight, so
/// the request/response rings never back-pressure for a single-in-flight round trip.
const RING_CAPACITY_BYTES: usize = 1024;

/// The command wire-record length in bytes (design §4: `opcode @0`, `key @1`, `_pad @2..8`,
/// `operand @8`). 16 bytes vs L1's 8-byte token — the honest ~8-byte log-append delta disclosed for
/// the cross-layer diff (design §4).
const COMMAND_BYTES: usize = 16;

/// A command frame is the 8-byte header + 16-byte command payload = 24 bytes (already 8-aligned), the
/// per-round-trip append size used to size the log to the whole workload.
const COMMAND_FRAME_BYTES: usize = FRAME_HEADER_LEN + COMMAND_BYTES;
// The command frame must be 8-aligned so it is its own aligned length (no padding accounting).
const _: () = assert!(COMMAND_FRAME_BYTES.is_multiple_of(8));

/// Slack added to the workload-sized log capacity — a safety margin over the exact
/// `Σ (warmup + samples) × 24` frame count (the count is an exact upper bound; this guards any
/// off-by-one and is trivially cheap on the c7g.xlarge / dev box).
const LOG_CAPACITY_SLACK_BYTES: usize = 64 * 1024;

/// Default log capacity for [`LogApplyProbe::new`] — sized for the direct-probe tests (the
/// `log_apply_crossing` 200-sample / `--n 2000` cases fire at most a few thousand round-trips ≈ tens
/// of KB); 8 MiB (≈ 349k round-trips) is generous margin, pre-touched in sub-millisecond time. The
/// `floor` binary never uses this default — it passes the workload-sized capacity from
/// [`log_capacity_for_sweep`].
const DEFAULT_LOG_CAPACITY_BYTES: usize = 8 * 1024 * 1024;

/// Hot spins between deadline checks in [`LogApplyProbe::round_trip`] (INV-CLOCKFREE). A power of two
/// so the `is_multiple_of` interval check folds to a mask.
const DEADLINE_CHECK_SPINS: u64 = 4096;

/// Upper bound on how long one round trip waits for the node's reply before recording a lost sample.
/// A same-host log/apply round-trip lands in nanoseconds, so this is only ever reached if the node
/// thread is dead or wedged — it turns a would-be hang into a `LostSample`.
const ROUND_TRIP_TIMEOUT: Duration = Duration::from_secs(1);

/// The workload-sized log capacity for a sweep (design §8, Step-1.5): enough retained bytes to hold
/// EVERY round-trip's 24-byte append across the whole grid — `Σ_rates (warmup + samples_for_rate(
/// rate, n_ceiling)) × 24 + slack`. The log never wraps/truncates at L2, so it must hold the entire
/// workload; the `floor` binary calls this and passes the result to [`LogApplyProbe::with_log_capacity`].
pub fn log_capacity_for_sweep(rates: &[u64], n_ceiling: u64, warmup: u64) -> usize {
    let round_trips: u64 = rates
        .iter()
        .map(|&rate| warmup.saturating_add(samples_for_rate(rate, n_ceiling)))
        .fold(0u64, |acc, count| acc.saturating_add(count));
    (round_trips as usize)
        .saturating_mul(COMMAND_FRAME_BYTES)
        .saturating_add(LOG_CAPACITY_SLACK_BYTES)
}

/// A real cross-thread log/apply/respond round-trip probe.
///
/// Owns the driver's ends of both framing rings (the request ring's writer, the response ring's
/// reader) and a handle to the node thread. Dropping the probe signals the node to stop and joins it,
/// so no thread leaks across the many probes a sweep creates.
pub struct LogApplyProbe {
    /// Driver → node: the request ring's single writer.
    request_writer: FrameWriter,
    /// Node → driver: the response ring's single reader.
    response_reader: FrameReader,
    /// Set on `Drop` (and on a full response ring during shutdown) so the node thread exits.
    stop: Arc<AtomicBool>,
    /// The node thread, joined on `Drop`.
    node_thread: Option<JoinHandle<()>>,
    /// The expected post-apply `reg[0]` — a driver-local monotonic counter incremented once per
    /// round-trip, mirroring the node's `reg[0] += 1` apply. The response must equal this.
    next_expected: u64,
}

impl LogApplyProbe {
    /// Production constructor: the REAL [`Node`](conclave_core::node::Node) with identity apply, a
    /// default-capacity log, and BusySpin idle (regime-matched to the L1 framed floor). This is what
    /// `floor --probe log` instantiates for the direct-probe tests.
    pub fn new() -> LogApplyProbe {
        Self::with_log_capacity_and_idle(DEFAULT_LOG_CAPACITY_BYTES, IdleStrategy::BusySpin)
    }

    /// Production constructor with a workload-SIZED log (Step-1.5): the `floor` binary computes
    /// `log_capacity` from the grid / `--n` / `--warmup` via [`log_capacity_for_sweep`] so a
    /// millions-of-round-trips sweep never hits `LogFull`. BusySpin idle (the committed baseline regime).
    pub fn with_log_capacity(log_capacity: usize) -> LogApplyProbe {
        Self::with_log_capacity_and_idle(log_capacity, IdleStrategy::BusySpin)
    }

    /// Production constructor with a sized log AND an injected idle strategy — the ruler's D13
    /// injection seam: `floor --probe log --idle spin` records the committed baseline (BusySpin),
    /// `--idle backoff` records the disclosed non-gating Backoff sweep for ENVELOPE.md.
    pub fn with_log_capacity_and_idle(log_capacity: usize, idle: IdleStrategy) -> LogApplyProbe {
        let (request_writer, request_reader) = FrameRing::with_capacity(RING_CAPACITY_BYTES);
        let (response_writer, response_reader) = FrameRing::with_capacity(RING_CAPACITY_BYTES);
        let log = Log::with_capacity(log_capacity);
        let state = State::default();

        let stop = Arc::new(AtomicBool::new(false));
        let node_stop = Arc::clone(&stop);
        let node_thread = std::thread::spawn(move || {
            let mut node = Node::new(request_reader, log, state, response_writer).with_idle(idle);
            node.run(&node_stop);
        });

        LogApplyProbe {
            request_writer,
            response_reader,
            stop,
            node_thread: Some(node_thread),
            next_expected: 0,
        }
    }

    /// Test-seam constructor (the anti-phantom mandatory negative): the node-side loop applies
    /// `transform` to the POST-apply register value before responding, so a corrupting transform
    /// (e.g. `|v| v.wrapping_add(1)`) makes every response mismatch the driver's transform-UNAWARE
    /// expected counter — surfacing as a lost sample. This proves the measured round-trip genuinely
    /// crosses append + apply (the response depends on the applied state), not a stubbed constant.
    pub fn with_apply_transform(transform: fn(u64) -> u64) -> LogApplyProbe {
        let (request_writer, request_reader) = FrameRing::with_capacity(RING_CAPACITY_BYTES);
        let (response_writer, response_reader) = FrameRing::with_capacity(RING_CAPACITY_BYTES);

        let stop = Arc::new(AtomicBool::new(false));
        let node_stop = Arc::clone(&stop);
        let node_thread =
            std::thread::spawn(move || corrupting_apply_loop(request_reader, response_writer, transform, &node_stop));

        LogApplyProbe {
            request_writer,
            response_reader,
            stop,
            node_thread: Some(node_thread),
            next_expected: 0,
        }
    }
}

impl Default for LogApplyProbe {
    fn default() -> Self {
        Self::new()
    }
}

impl Probe for LogApplyProbe {
    fn metric(&self) -> &str {
        LOG_METRIC
    }

    fn round_trip(&mut self) -> Result<(), ProbeError> {
        // Frame `ADD key=0 operand=1` into the request ring. One frame in flight, so the request ring
        // is empty at the start of each round-trip and the claim never back-pressures (a Backpressured
        // here would be a structural bug, surfaced as an error).
        match self.request_writer.try_claim(COMMAND_BYTES) {
            Ok(mut claim) => {
                claim.payload_mut().copy_from_slice(&add_one_command());
                claim.commit();
            }
            Err(error) => {
                return Err(ProbeError::new(&format!("log-apply request claim failed: {error}")));
            }
        }

        // The node applies `reg[0] += 1`, so the post-apply `reg[0]` is the running count of
        // round-trips — the value the response must carry (verification is transform-UNAWARE).
        self.next_expected = self.next_expected.wrapping_add(1);
        let expected = self.next_expected;

        // Poll the response ring until the node's reply is delivered, then verify it. The deadline is
        // seeded LAZILY (INV-CLOCKFREE): a sustained round-trip returns in a handful of spins, before
        // the first checkpoint, so the hot path reads no clock.
        let mut deadline: Option<Instant> = None;
        let mut spins: u64 = 0;
        loop {
            let mut decoded: Option<u64> = None;
            self.response_reader
                .poll(|_version, _typ, payload| decode_response(payload).map(|value| decoded = Some(value)));
            if let Some(value) = decoded {
                return if value == expected {
                    Ok(())
                } else {
                    Err(ProbeError::new(
                        "log-apply response did not match the applied register value",
                    ))
                };
            }

            spins = spins.wrapping_add(1);
            if spins.is_multiple_of(DEADLINE_CHECK_SPINS) {
                let deadline = *deadline.get_or_insert_with(|| Instant::now() + ROUND_TRIP_TIMEOUT);
                if Instant::now() >= deadline {
                    return Err(ProbeError::new(
                        "log-apply round-trip timed out: the node thread did not respond",
                    ));
                }
            }
            std::hint::spin_loop();
        }
    }
}

impl Drop for LogApplyProbe {
    fn drop(&mut self) {
        // Signal the node thread to exit and join it so no thread leaks across a sweep's many probes.
        // `Node::run` (and the corrupting loop) re-checks `stop` each duty iteration; back-pressure is
        // a non-blocking ABORT, so the node never wedges and always returns to the stop check.
        self.stop.store(true, Ordering::Release);
        if let Some(handle) = self.node_thread.take() {
            let _ = handle.join();
        }
    }
}

/// Build the 16-byte native-endian `ADD key=0 operand=1` command wire record (design §4). A tiny
/// stack array (no allocation) — the driver's per-op framing cost.
fn add_one_command() -> [u8; COMMAND_BYTES] {
    let mut command = [0u8; COMMAND_BYTES];
    command[0] = ADD_OPCODE;
    // key = 0 (command[1] stays 0); operand = 1, native-endian @8 (same-host at L2).
    command[8..16].copy_from_slice(&1u64.to_ne_bytes());
    command
}

/// Decode an 8-byte little-endian `u64` response (the post-apply register value) from a DATA-frame
/// payload, or a fail-closed [`DecodeError`] if it is not exactly 8 bytes (the poll already validated
/// `version`/`typ`).
fn decode_response(payload: &[u8]) -> Result<u64, DecodeError> {
    let bytes: [u8; RESPONSE_LEN] = payload
        .try_into()
        .map_err(|_| DecodeError::new("log-apply response is not the 8-byte register value"))?;
    Ok(u64::from_le_bytes(bytes))
}

/// The node-side CORRUPTING loop for the anti-phantom test seam ([`LogApplyProbe::with_apply_transform`]):
/// decode each request command, apply it to a register file, and respond with `transform(post_apply)`
/// — so a corrupting transform makes the response diverge from the applied state and surface as a lost
/// sample. Bench-local test infrastructure (the production constructors run the real
/// [`Node`](conclave_core::node::Node) instead).
fn corrupting_apply_loop(
    mut request_reader: FrameReader,
    mut response_writer: FrameWriter,
    transform: fn(u64) -> u64,
    stop: &AtomicBool,
) {
    let mut state = State::default();
    loop {
        if stop.load(Ordering::Acquire) {
            return;
        }

        let mut command: Option<Command> = None;
        request_reader.poll(|_version, _typ, payload| match Command::decode(payload) {
            Ok(decoded) => {
                command = Some(decoded);
                Ok(())
            }
            Err(_) => Err(DecodeError::new("corrupting loop: undecodable command")),
        });

        let Some(command) = command else {
            std::hint::spin_loop();
            continue;
        };

        // Apply, then respond with the CORRUPTED post-apply value (the anti-phantom perturbation).
        let corrupted = transform(state.apply(command));
        loop {
            match response_writer.try_claim(RESPONSE_LEN) {
                Ok(mut claim) => {
                    claim.payload_mut().copy_from_slice(&corrupted.to_le_bytes());
                    claim.commit();
                    break;
                }
                Err(ClaimError::Backpressured) => {
                    if stop.load(Ordering::Acquire) {
                        return;
                    }
                    std::hint::spin_loop();
                }
                // FrameTooLarge is impossible for an 8-byte response in a 1 KiB ring; exit cleanly.
                Err(_) => return,
            }
        }
    }
}
