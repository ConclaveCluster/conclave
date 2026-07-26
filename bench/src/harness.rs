//! The probe-agnostic benchmark engine (SPEC §10 AC1, AC7): an open-loop,
//! coordinated-omission-corrected, tail-only measurement of any [`Probe`].
//!
//! # The measurement model
//!
//! One [`measure_rate`] call is the atomic unit: `n` samples fired at a single
//! offered rate `R`, open-loop and CO-corrected. Sample `i` has a fixed *intended*
//! send time `t_i = t0 + floor(i * 1e9 / R)` (integer division truncates); the engine
//! busy-**spins** (never sleeps — a sleep would inject its own latency) until
//! `now >= t_i`, runs one
//! [`Probe::round_trip`], and records the RAW latency `now_after - t_i`. Measuring
//! from the *intended* time is the coordinated-omission correction itself, so we
//! record the raw value (no `record_correct`, which would double-count).
//!
//! A rate is **valid** (AC7) iff every scheduled sample completed and was recorded
//! (no lost/errored sample) **and** the achieved rate `n / (last_completion - t0)`
//! held within the sustain tolerance (`SUSTAIN_TOLERANCE_PERCENT`) of the offered
//! rate. Otherwise it is [`InvalidReason::LostSample`] (a lost sample takes
//! precedence) or [`InvalidReason::Unsustainable`], and the point is excluded.
//!
//! # The instrument must not inflate the floor
//!
//! The per-sample inner loop allocates nothing: the histogram and every buffer are
//! pre-allocated, the token is a `Copy` value, and scheduling is a busy-spin. The
//! engine MAY read the clock — it is measurement, not the replicated state machine.

use std::time::{Duration, Instant};

use hdrhistogram::Histogram;

use crate::drift::{CurvePoint, Provenance, RunArtifact};

/// The artifact schema version this engine emits (matches the S0 emitter/differ
/// contract in [`crate::drift`]).
///
/// `pub(crate)` so the DECOUPLED pipelined engine ([`crate::pipelined`], L4.1b/DEBT-16) emits the
/// SAME artifact schema the gate already consumes. It sits BESIDE this engine and shares its
/// vocabulary; it does not modify [`measure_rate`] / [`run_probe`], through which every committed
/// baseline was recorded.
pub(crate) const SCHEMA_VERSION: u32 = 1;

/// Unit of every recorded latency: nanoseconds. `pub(crate)`: see [`SCHEMA_VERSION`].
pub(crate) const UNIT_NS: &str = "ns";

/// Highest latency the histogram tracks, in ns (60s) — generously above any
/// plausible round-trip so a real host stall is recorded, not rejected. Values
/// above this saturate to it (a huge tail), never an error. `pub(crate)`: see [`SCHEMA_VERSION`].
pub(crate) const HI_NS: u64 = 60_000_000_000;

/// Histogram significant-figure precision (3 ⇒ ~0.1% quantile resolution). `pub(crate)`: see
/// [`SCHEMA_VERSION`].
pub(crate) const SIGFIG: u8 = 3;

/// Sustained-rate tolerance, in percent: a rate counts as sustained if the achieved
/// rate is at least `(100 - SUSTAIN_TOLERANCE_PERCENT)%` of the offered rate. `2` ⇒
/// within 2% (the design's `SUSTAIN_TOLERANCE ≈ 0.02`).
const SUSTAIN_TOLERANCE_PERCENT: u64 = 2;

/// Per-rate wall-clock cap, in seconds, that bounds how long any single offered rate is
/// measured ([`samples_for_rate`]). Chosen so every current committed mid-band rate stays
/// at the recording ceiling (`500_000 * 30 = 15_000_000 > 10⁶`) and only the slow low
/// anchors cap (shm 2k → 60k, udp 10k → 300k). Without it a low grid anchor costs
/// `ceiling / rate` seconds (shm 2k at n = 10⁶ = 500 s of a single sweep).
const MAX_MEASURE_SECONDS: u64 = 30;

/// Lower bound on the per-rate sample count ([`samples_for_rate`]), so the tail percentiles
/// D4/D12 gate TODAY (p99 / p99.9) stay statistically supported (50 samples above the
/// 99.9th). The outer `min(n_ceiling, …)` guarantees the result NEVER exceeds the requested
/// ceiling, so a small-ceiling caller (the ring e2e's `--n 2000`, fdatasync's `--n 5000`)
/// is byte-identical to today's flat-n.
const SAMPLE_FLOOR: u64 = 50_000;

/// A same-host round-trip source the engine measures. Implementors own their
/// transport; the engine only schedules and times [`round_trip`](Probe::round_trip).
pub trait Probe {
    /// Stable id of the layer being measured (e.g. `"inproc-ring-rt"`); becomes the
    /// artifact's `metric`.
    fn metric(&self) -> &str;

    /// Perform exactly one round-trip. `Ok(())` on a completed, verified round-trip;
    /// `Err` on a lost or corrupted one (which invalidates the whole rate as
    /// [`InvalidReason::LostSample`]).
    fn round_trip(&mut self) -> Result<(), ProbeError>;
}

/// A failed round-trip (a lost, timed-out, or corrupted sample). Carries a human
/// message for diagnostics; the engine treats any error as a lost sample.
#[derive(Debug, Clone)]
pub struct ProbeError {
    message: String,
}

impl ProbeError {
    /// Construct a probe error with a diagnostic message.
    pub fn new(message: &str) -> ProbeError {
        ProbeError {
            message: message.to_string(),
        }
    }
}

impl std::fmt::Display for ProbeError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}", self.message)
    }
}

impl std::error::Error for ProbeError {}

/// The result of measuring one offered rate: the recorded tail [`point`](RateRun::point)
/// and the [`verdict`](RateRun::verdict) deciding whether it may enter the curve.
#[derive(Debug, Clone)]
pub struct RateRun {
    /// The recorded tail summary at this offered rate.
    pub point: CurvePoint,
    /// AC7 validity verdict for this rate.
    pub verdict: Validity,
}

/// AC7 verdict for a single measured rate.
#[derive(Debug, Clone, PartialEq)]
pub enum Validity {
    /// Every sample completed and the offered rate was sustained.
    Valid,
    /// The rate is unusable; the point is excluded from the curve.
    Invalid(InvalidReason),
}

/// Why a measured rate is invalid (AC7).
#[derive(Debug, Clone, PartialEq)]
pub enum InvalidReason {
    /// A scheduled round-trip errored or returned a corrupted response.
    LostSample,
    /// The probe could not keep up with the offered rate; `achieved_ops_per_sec` is the real
    /// measured rate, strictly below the offered rate.
    Unsustainable {
        /// The real achieved rate, in ops/sec (strictly below the offered rate).
        achieved_ops_per_sec: u64,
    },
}

/// Measure one offered rate: fire `n` samples open-loop at `rate_ops_per_sec`, CO-corrected,
/// after `warmup` unrecorded round-trips. Allocates only the pre-sized histogram;
/// the per-sample inner loop is allocation-free.
///
/// Never panics for any `rate_ops_per_sec >= 1` and any `n` (the grid supplies `rate_ops_per_sec >= 1`).
pub fn measure_rate(probe: &mut impl Probe, rate_ops_per_sec: u64, n: u64, warmup: u64) -> RateRun {
    let mut histogram =
        Histogram::<u64>::new_with_bounds(1, HI_NS, SIGFIG).expect("histogram bounds are valid constants");

    // Warmup: unrecorded round-trips to warm caches / the echo peer. A warmup error
    // means the probe is already broken → the rate is a lost sample.
    for _ in 0..warmup {
        if probe.round_trip().is_err() {
            return RateRun {
                point: point_from(&histogram, rate_ops_per_sec),
                verdict: Validity::Invalid(InvalidReason::LostSample),
            };
        }
    }

    let t0 = Instant::now();
    let mut last_completion_ns: u64 = 0;

    for i in 0..n {
        let intended = t0 + Duration::from_nanos(intended_offset_ns(i, rate_ops_per_sec));
        // Busy-spin to the intended send time (never sleep — a sleep is its own latency).
        while Instant::now() < intended {
            std::hint::spin_loop();
        }

        if probe.round_trip().is_err() {
            return RateRun {
                point: point_from(&histogram, rate_ops_per_sec),
                verdict: Validity::Invalid(InvalidReason::LostSample),
            };
        }

        let now = Instant::now();
        // CO correction: latency is measured from the INTENDED send time, so a stall
        // backlogs the whole schedule into the tail. Record RAW (already corrected).
        let latency_ns = now.saturating_duration_since(intended).as_nanos() as u64;
        histogram.saturating_record(latency_ns);
        last_completion_ns = now.saturating_duration_since(t0).as_nanos() as u64;
    }

    let verdict = sustain_verdict(n, rate_ops_per_sec, last_completion_ns);
    RateRun {
        point: point_from(&histogram, rate_ops_per_sec),
        verdict,
    }
}

/// The per-rate sample budget: how many samples one offered rate is measured with, given
/// `n_ceiling` (the caller's `--n`, now interpreted as a CEILING rather than a flat count).
///
/// `min(n_ceiling, max(SAMPLE_FLOOR, rate_ops_per_sec * MAX_MEASURE_SECONDS))` — a rate is
/// measured for at most [`MAX_MEASURE_SECONDS`] worth of samples, never fewer than
/// [`SAMPLE_FLOOR`], and never more than `n_ceiling`. The `rate * MAX_MEASURE_SECONDS`
/// product uses `saturating_mul` so an extreme rate clamps to `u64::MAX` instead of
/// wrapping (the outer `min` then selects `n_ceiling` regardless).
///
/// The three regimes:
///  * a low rate whose `rate * MAX_MEASURE_SECONDS` sits below the ceiling is CAPPED to that
///    product (shm 2k → 60k, udp 10k → 300k), so it no longer costs `n_ceiling / rate`
///    seconds to sweep;
///  * a mid/high rate whose product exceeds the ceiling is measured with exactly the
///    ceiling (the outer `min` dominates) — UNCHANGED from flat-n;
///  * a rate so slow its product falls below [`SAMPLE_FLOOR`] is lifted back up to the
///    floor, so the gated tail percentiles stay supported.
///
/// When `n_ceiling <= SAMPLE_FLOOR` the outer `min` returns the ceiling for EVERY rate, so
/// the artifact is byte-identical to the old flat-n one — the contract the small-`--n`
/// callers (ring e2e `--n 2000`, fdatasync `--n 5000`) depend on.
///
/// D4 and D12 gate p99 / p99.9 TODAY; D12 additionally RESERVES gating the EXTREME
/// percentiles (p99.99 / p99.999) "where n and the D10 reproducibility bar support them"
/// (SPEC §8 D12). So capping a low anchor makes its extreme percentiles n-limited —
/// disclosed via that point's recorded `n` (like the already-shipped fdatasync floor at
/// n = 5000) — AND forecloses that reserved extreme-gate option at that anchor on a future
/// re-record. On a future recording-scale `--n 1_000_000` re-record only two committed
/// points cap (rate < `1_000_000 / MAX_MEASURE_SECONDS` = 33_333): shm 2k → 60k and udp
/// 10k → 300k; every other committed rate stays at the ceiling. udp 10k's p99.999
/// (~4.03 ms) is SPEC-load-bearing — §11's "no sub-ms p99.999 promise" and D12 both cite
/// that ~4 ms loopback excursion — so a future udp re-record MUST either EXEMPT 10k from
/// the cap (raise its per-rate `n`) or re-affirm the excursion from the preserved n = 1e6
/// artifact; likewise a future extreme-percentile gate at any capped low anchor must
/// exempt it.
pub fn samples_for_rate(rate_ops_per_sec: u64, n_ceiling: u64) -> u64 {
    n_ceiling.min(SAMPLE_FLOOR.max(rate_ops_per_sec.saturating_mul(MAX_MEASURE_SECONDS)))
}

/// Sweep the fixed offered-rate `rates` grid, measuring each with [`measure_rate`],
/// and assemble the [`RunArtifact`] from the VALID points (ascending; the grid is
/// ascending so curve order is grid order). Returns the artifact plus one
/// ready-to-print machine line per rate (`RUN VALID …` / `RUN INVALID …`), the exact
/// text the `floor` binary prints verbatim.
///
/// `n_ceiling` is the per-rate sample CEILING (the caller's `--n`), not a flat count:
/// each rate is measured with [`samples_for_rate`]`(rate, n_ceiling)` samples, so a slow
/// low anchor is capped to [`MAX_MEASURE_SECONDS`] instead of costing `n_ceiling / rate`
/// seconds. When `n_ceiling <= SAMPLE_FLOOR` every rate collapses to the ceiling, so the
/// artifact is byte-identical to the old flat-n one.
///
/// `valid` is `!curve.is_empty()`; `max_throughput_ops_per_sec` is the highest sustained rate.
pub fn run_probe(
    probe: &mut impl Probe,
    rates: &[u64],
    n_ceiling: u64,
    warmup: u64,
    provenance: Provenance,
) -> (RunArtifact, Vec<String>) {
    let metric = probe.metric().to_string();
    let mut curve: Vec<CurvePoint> = Vec::with_capacity(rates.len());
    let mut lines: Vec<String> = Vec::with_capacity(rates.len());

    for &rate in rates {
        let n_rate = samples_for_rate(rate, n_ceiling);
        let run = measure_rate(&mut *probe, rate, n_rate, warmup);
        match run.verdict {
            Validity::Valid => {
                lines.push(valid_line(&metric, &run.point));
                curve.push(run.point);
            }
            Validity::Invalid(reason) => {
                lines.push(invalid_line(&metric, rate, &reason));
            }
        }
    }

    let max_throughput_ops_per_sec = curve.last().map(|p| p.offered_ops_per_sec).unwrap_or(0);
    let artifact = RunArtifact {
        schema_version: SCHEMA_VERSION,
        metric,
        unit: UNIT_NS.to_string(),
        valid: !curve.is_empty(),
        provenance,
        max_throughput_ops_per_sec,
        curve,
    };
    (artifact, lines)
}

/// Intended send-time offset of sample `i` at `rate_ops_per_sec`, in ns: `floor(i * 1e9 / R)`
/// (integer division truncates toward zero). Integer arithmetic in `u128` so there
/// are no intermediate overflows and no float drift.
pub(crate) fn intended_offset_ns(i: u64, rate_ops_per_sec: u64) -> u64 {
    (i as u128 * 1_000_000_000u128 / rate_ops_per_sec as u128) as u64
}

/// Decide the AC7 sustain verdict from the achieved rate. A lost sample is handled
/// upstream (this is only reached when every sample completed). Sustained iff
/// `achieved_ops_per_sec >= rate_ops_per_sec * (1 - SUSTAIN_TOLERANCE)`, evaluated in exact integer
/// form (`100 * achieved >= (100 - tol%) * rate`).
pub(crate) fn sustain_verdict(n: u64, rate_ops_per_sec: u64, last_completion_ns: u64) -> Validity {
    // Guard the degenerate window (n == 0, or all samples inside 1ns): treat as
    // sustained. The production grid never yields this.
    let elapsed_ns = last_completion_ns.max(1);
    // Saturating cast: for an absurd `n` the u128 quotient could exceed u64::MAX; clamp
    // rather than wrap (a wrapped achieved rate could false-pass the sustain check).
    let achieved_ops_per_sec = (n as u128 * 1_000_000_000u128 / elapsed_ns as u128).min(u64::MAX as u128) as u64;

    let floor_num = (100 - SUSTAIN_TOLERANCE_PERCENT) as u128 * rate_ops_per_sec as u128;
    if achieved_ops_per_sec as u128 * 100 >= floor_num {
        Validity::Valid
    } else {
        Validity::Invalid(InvalidReason::Unsustainable { achieved_ops_per_sec })
    }
}

/// Read the tail summary out of the pre-allocated histogram. hdrhistogram guarantees
/// `min() <= value_at_quantile(q) <= max()` and monotonicity in `q`, so the emitted
/// point is tail-ordered by construction.
pub(crate) fn point_from(histogram: &Histogram<u64>, rate_ops_per_sec: u64) -> CurvePoint {
    CurvePoint {
        offered_ops_per_sec: rate_ops_per_sec,
        n: histogram.len(),
        min: histogram.min(),
        p99: histogram.value_at_quantile(0.99),
        p99_9: histogram.value_at_quantile(0.999),
        p99_99: histogram.value_at_quantile(0.9999),
        p99_999: histogram.value_at_quantile(0.99999),
        max: histogram.max(),
    }
}

/// The `RUN VALID …` machine line for a sustained rate (printed verbatim by `floor`).
pub(crate) fn valid_line(metric: &str, point: &CurvePoint) -> String {
    format!(
        "RUN VALID metric={metric} offered_ops_per_sec={} n={} min={} p99={} p99_9={} p99_99={} p99_999={} max={}",
        point.offered_ops_per_sec, point.n, point.min, point.p99, point.p99_9, point.p99_99, point.p99_999, point.max
    )
}

/// The `RUN INVALID …` machine line for an unusable rate, naming the reason.
pub(crate) fn invalid_line(metric: &str, rate_ops_per_sec: u64, reason: &InvalidReason) -> String {
    match reason {
        InvalidReason::LostSample => {
            format!("RUN INVALID metric={metric} offered_ops_per_sec={rate_ops_per_sec} reason=LostSample")
        }
        InvalidReason::Unsustainable { achieved_ops_per_sec } => {
            format!(
                "RUN INVALID metric={metric} offered_ops_per_sec={rate_ops_per_sec} reason=Unsustainable achieved_ops_per_sec={achieved_ops_per_sec}"
            )
        }
    }
}
