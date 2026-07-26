//! The DECOUPLED `offer` / `poll_completions` benchmark engine (L4.1b, closes **DEBT-16**) — the
//! instrument the D17 saturation oracle needs, and the first honest PIPELINED ceiling this repo can
//! record (`deploy/l4/L4.1b-RIG-DESIGN.md` §3, §F3).
//!
//! # Why it sits BESIDE [`crate::harness`], not inside it
//!
//! [`crate::harness::measure_rate`] measures a BLOCKING round-trip: exactly one sample is in flight,
//! so its "achieved rate" is a concurrency-1 pacer fixed point (DEBT-15) and it cannot express the
//! replication leg at all — an ack covers a RANGE, so many samples complete at once. This engine
//! decouples the two halves. **Every committed baseline was recorded through `harness::run_probe`, and
//! that path is not modified**: this module only REUSES its verdict vocabulary ([`Validity`],
//! [`InvalidReason`]), its artifact schema, its per-rate sample budget ([`samples_for_rate`], DEBT-4)
//! and its `RUN VALID` / `RUN INVALID` machine lines, so a pipelined sweep's stdout and JSON are the
//! ones the gate and the campaign runner already consume. (The VALID line is byte-identical; an INVALID
//! line can carry ADDITIVE `drain=`/`achieved_ops_per_sec=`/`pending=` tokens the blocking engine never
//! emits — see [`invalid_drain_line`].)
//!
//! # The measurement model (the CO correction is unchanged — D3)
//!
//! Sample `i` still has a fixed intended send time `t_i = t0 + floor(i * 1e9 / R)` and its latency is
//! still measured from THAT instant — the coordinated-omission correction itself. The only change is
//! WHEN a sample completes: instead of returning from a blocking round-trip, it completes when the
//! SUT's monotonic completion frontier reaches the boundary the sample was keyed on. One frontier
//! advance therefore completes every pending sample in its range, each recorded against its OWN
//! schedule — so a stall backlogs the whole schedule into the tail exactly as `measure_rate` does.
//!
//! **The completion key is the frame END boundary** (design §2/C2, and this is a VERIFIED off-by-one,
//! not a style choice): `Log::append` returns the frame's START position while an ack carries the
//! APPLIED END boundary, so a sample keyed on the start value would count complete one frame early —
//! and at the drain the FINAL append would count complete while its frame was un-acked, greening a lost
//! tail frame under the very oracle D17 rests on. [`PipelinedProbe::offer`] therefore returns the END.
//!
//! # The rig's THREE bounds, and which of them can originate a verdict (CLAUDE.md rule 4)
//!
//! Be precise here, because the loose form of this claim ("no verdict can originate in the rig") is
//! FALSE and the repo ships a test proving it. **The ENGINE has exactly three bounds** (a PROBE adds a
//! fourth — see the note below them):
//!
//!  1. **The pending FIFO's capacity — CANNOT bind, and therefore cannot originate a verdict.** It is
//!     PRE-ALLOCATED to the rate's full sample count; each sample enqueues exactly once and `n` are
//!     offered, so `|FIFO| <= n` always. Blocking on a full FIFO would be coordinated omission (the D3
//!     sin) and dropping would be a lost scheduled sample; neither can arise. The pre-allocation is also
//!     what keeps the offer path allocation-free (SPEC §5 forbidden-pattern 1) — and it is
//!     **PRE-TOUCHED as well as pre-allocated** (L41B-011), because `with_capacity` returns untouched
//!     anonymous pages and the offer path would otherwise walk the buffer once and minor-fault every page
//!     in it. Both halves are measured, not asserted: see [`Window::new`].
//!  2. **The drain's STALL deadline — CAN originate a `LostSample`, and that is the point.** It fires
//!     only on ZERO frontier progress, i.e. when the SUT stopped completing work: the D17 **BREAK**.
//!  3. **The drain's ABSOLUTE cap — CAN originate a `LostSample`, on a drain that was still
//!     ADVANCING.** That is a rig-side bound ending a legitimate beyond-ceiling backlog, so it is the
//!     D17 **BEND** and it is DISCLOSED with the measured drain rate (`drain=absolute_cap
//!     achieved_ops_per_sec=…`), never read as a break. It is not removed (rule 1b: it bounds a paid
//!     box), it is made distinguishable.
//!
//! **A fourth path is the PROBE's, not the engine's:** any `Err` from `offer` / `poll_completions` is a
//! `LostSample` too ([`DrainOutcome::ProbeError`]). It is listed with the other three in
//! [`DrainOutcome`] — which is why that enum has four variants — and it is deliberately NOT an engine
//! bound: it fires only when the SUT or its link genuinely failed, which is the D17 BREAK and exactly
//! what the instrument should refuse to publish. `ReplAckProbe` raises it on a closed link and on an ack
//! past its own append cursor (design claim register row 5b).
//!
//! **And a FIFTH, on the other verdict — `Unsustainable` is rig-influenced too** (design claim register
//! row 3(e)). The enumeration above is about `LostSample`; it does not cover the sustain check.
//! [`crate::harness::sustain_verdict`] divides `n` by `last_completion − t0`, and `last_completion` is
//! stamped when the gap-pump OBSERVES the frontier, not when the SUT advanced it — so it carries one pump
//! quantum, the quantity the design declares UNMEASURED. **The direction is conservative:** a late
//! observation makes `achieved` lower and the rate MORE likely to be ruled unsustainable, which lowers
//! `max_throughput_ops_per_sec` and can only make the D4 throughput axis stricter against the candidate.
//! It cannot manufacture a passing number. The identical quantum exists in `harness::measure_rate`'s
//! blocking `last_completion_ns`, so the two engines are biased the same way, not differentially.
//!
//! # The drain, and why an un-drained sample invalidates the rate
//!
//! After the last offer the engine keeps pumping until the FIFO is empty, under the two independent
//! deadlines of [`DrainPolicy`]: a **progress-re-armed stall deadline** beneath an **absolute per-rate
//! cap**. Either expiring with samples still pending is [`InvalidReason::LostSample`] — never a silently
//! truncated curve, because truncation would delete precisely the slowest in-flight samples, i.e. the CO
//! tail — and the machine line names WHICH bound fired so the pre-registered D17 read-out is executable
//! rather than ambiguous. The stall deadline is progress-re-armed on purpose: beyond the ceiling a
//! legitimate backlog can take tens of seconds to drain, and D17 WANTS that drain observed (a deliberate
//! divergence from Aeron `LoadTestRig`'s fixed 3 s receive deadline).

use std::collections::VecDeque;
use std::time::{Duration, Instant};

use hdrhistogram::Histogram;

use crate::drift::{CurvePoint, Provenance, RunArtifact};
use crate::harness::{
    HI_NS, InvalidReason, ProbeError, RateRun, SCHEMA_VERSION, SIGFIG, UNIT_NS, Validity, intended_offset_ns,
    invalid_line, point_from, samples_for_rate, sustain_verdict, valid_line,
};
use conclave_core::log::Position;

/// A pipelined sample source: `offer` publishes work, `poll_completions` pumps the SUT and reports how
/// far its completion frontier has advanced. The engine owns the schedule, the pending FIFO and the
/// histogram; the probe owns the transport and the SUT's duties.
pub trait PipelinedProbe {
    /// Stable id of the layer being measured (e.g. `"repl-ack-rt"`); becomes the artifact's `metric`.
    fn metric(&self) -> &str;

    /// Offer one sample, returning the completion key: the frame **END** boundary that completes it —
    /// the POST-append `Log::append_position()`, **never** the START position `Log::append` returns
    /// (design §2/C2). `Err` invalidates the rate as [`InvalidReason::LostSample`].
    fn offer(&mut self) -> Result<Position, ProbeError>;

    /// Pump the SUT's duties and return its CURRENT completion frontier, which must be MONOTONIC. This
    /// is BOTH the gap-filler and the completion source (Aeron INVOKER `ThreadingMode`): the engine
    /// calls it at least once per sample and continuously while spinning to the next intended send
    /// time, so the SUT's duties genuinely run on this thread. `Err` invalidates the rate.
    fn poll_completions(&mut self) -> Result<Position, ProbeError>;
}

/// The two INDEPENDENT deadlines that end an end-of-rate drain (design §F3(ii)).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DrainPolicy {
    /// Give up after this much time with ZERO frontier progress. RE-ARMED by every advance, so a slow
    /// but genuinely progressing drain is observed rather than invalidated.
    pub stall_deadline: Duration,
    /// The absolute per-rate drain cap: however much progress is being made, the drain ends here.
    pub absolute_cap: Duration,
}

/// The ratified production drain policy (design §F3(ii)): **5 s of zero frontier progress**, under a
/// **60 s absolute per-rate drain cap**. Used by [`run_pipelined_probe`] — the sweep entry point
/// `floor --probe repl` calls.
pub const DEFAULT_DRAIN_POLICY: DrainPolicy = DrainPolicy {
    stall_deadline: Duration::from_secs(5),
    absolute_cap: Duration::from_secs(60),
};

/// One pending sample: the completion key (its frame's END boundary) and its OWN intended send time.
struct Pending {
    /// The frame END boundary that completes this sample: it completes when the frontier reaches it.
    end: Position,
    /// The sample's intended send time — the instant its latency is measured FROM (the CO correction).
    intended: Instant,
}

/// The engine's mutable measurement state for one offered rate: the pending FIFO, the histogram, and
/// the last completion instant the sustain verdict is computed from.
struct Window {
    /// Samples offered but not yet completed, in offer order (so completion keys ascend).
    pending: VecDeque<Pending>,
    /// The recorded, CO-corrected latencies.
    histogram: Histogram<u64>,
    /// The highest frontier observed so far — monotonic even if a probe reports a regression.
    frontier: Position,
    /// The last SAMPLE COMPLETION instant, including the drain: the sustain verdict's denominator.
    last_completion: Option<Instant>,
}

impl Window {
    /// A window whose pending FIFO is PRE-ALLOCATED **and PRE-TOUCHED** to hold `samples` entries.
    ///
    /// ★ The pre-allocation is not a nicety — it is the reason the FIFO can be on the measured path at
    /// all. ★ Every sample enqueues exactly once and `samples` are offered, so `|FIFO| <= samples` always;
    /// pre-sizing to that bound means the offer path never reallocates. A `VecDeque::new()` would instead
    /// double ~18 times over a 200 000-sample rate, and each doubling is an allocation plus a memcpy of
    /// the whole live queue — landing squarely inside the CO-corrected tail it is supposed to be
    /// measuring (SPEC §5 forbidden-pattern 1: no unjustified heap allocation on a measured hot path).
    /// [`the_pending_fifo_is_preallocated_to_the_rates_full_sample_count`] binds it.
    ///
    /// # ★ PRE-ALLOCATED IS NOT ENOUGH — the pages must also be TOUCHED (L41B-011) ★
    ///
    /// `with_capacity` returns fresh ANONYMOUS pages, and an anonymous page costs a MINOR FAULT (plus the
    /// kernel's zeroing) on its FIRST write. The `k`-th `push_back` writes one `Pending` at a monotonically
    /// advancing index, so **the offer path would walk the whole buffer exactly once and fault every page
    /// in it** — the reallocation was removed and the first-touch was left behind.
    ///
    /// The derivation, in terms rather than an asserted µs figure: one fault per
    /// `page_size / size_of::<Pending>()` samples. `Pending` is **24 B** (a `u64` boundary + a 16-byte
    /// `Instant`) on both the aarch64 D10 venue and the dev box, so at the campaign's `--n 200000` over
    /// 4 KiB pages that is `4096/24 = 170.7` ⇒ a fault on **0.59 % of samples** — inside the p99 band the
    /// gate reads, outside p99.99. The per-fault cost is UNMEASURED and is deliberately not asserted here.
    ///
    /// Direction is conservative (a fault delays the loop, inflating the candidate's OWN tail — it cannot
    /// manufacture a D4 pass), but the spine says overhead is a defect rather than a tradeoff, there is no
    /// §8 row buying it, and **the repo's own precedent is to eliminate it**: `conclave_core::log`
    /// pre-touches its region for exactly this reason. So the buffer is walked HERE, at construction,
    /// before `t0` — a few ms at n = 200 000, off every measured window. Deliberately NOT by widening
    /// `conclave-core`'s API to export its `pre_touch` for a bench concern (D9 / forbidden-pattern 11):
    /// this is eight lines against a `VecDeque` the bench crate owns.
    ///
    /// `capacity()` rather than `samples` is walked so every page of the ALLOCATION is faulted in — that
    /// makes the property independent of where `clear()` leaves the ring's head, which is an
    /// implementation detail and not a documented guarantee. Pushing exactly `capacity()` entries cannot
    /// itself reallocate (a `VecDeque` grows only when `len == capacity` AT a push), and
    /// [`the_pending_fifo_is_pre_touched_so_the_offer_path_never_faults`] MEASURES both halves: that the
    /// walk really does fault an un-touched buffer, and that it does not fault this one.
    fn new(samples: u64) -> Window {
        let mut pending: VecDeque<Pending> = VecDeque::with_capacity(samples as usize);
        // One clock read, at construction, reused for every entry: this is setup, never a measured path.
        let touch = Instant::now();
        for _ in 0..pending.capacity() {
            pending.push_back(Pending {
                end: 0,
                intended: touch,
            });
        }
        // The residue MUST go, and this is load-bearing rather than tidy: `end: 0` is `<=` the initial
        // frontier of 0, so a surviving entry would be COMPLETED by the first `absorb` and recorded as a
        // sample timed against `touch`. `a_fully_acked_rate_records_every_sample_and_the_fifo_originates_
        // nothing` asserts `point.n == n`, which is what would red.
        pending.clear();
        Window {
            pending,
            histogram: Histogram::<u64>::new_with_bounds(1, HI_NS, SIGFIG)
                .expect("histogram bounds are valid constants"),
            frontier: 0,
            last_completion: None,
        }
    }

    /// Admit an observed frontier (clamped monotonic) and complete every pending sample whose frame END
    /// boundary it covers, recording `now - intended` for each — RAW, because measuring from the
    /// INTENDED time IS the coordinated-omission correction (`record_correct` would double-count).
    ///
    /// `record` is false during warmup: the samples still complete and leave the FIFO (so the measured
    /// window opens on an EMPTY FIFO), but nothing enters the histogram.
    fn absorb(&mut self, observed: Position, now: Instant, record: bool) {
        self.frontier = self.frontier.max(observed);
        while self.pending.front().is_some_and(|p| p.end <= self.frontier) {
            let sample = self.pending.pop_front().expect("front was just observed to exist");
            if record {
                self.histogram
                    .saturating_record(now.saturating_duration_since(sample.intended).as_nanos() as u64);
            }
            self.last_completion = Some(now);
        }
    }
}

/// Measure one offered rate, pipelined: `warmup` unrecorded samples (fully drained before `t0`), then
/// `n` samples fired open-loop at `rate_ops_per_sec` with completions collected asynchronously, then
/// the end-of-rate drain under `drain`.
///
/// The verdict is [`InvalidReason::LostSample`] on any probe error or any drain shortfall, else the
/// existing sustain check against `achieved = n / (last_completion - t0)` — where `last_completion` is
/// the last SAMPLE COMPLETION *including the drain*, so a beyond-ceiling rate falls out carrying the
/// measured stream drain rate rather than the offered one echoed back (design §F3(ii)).
pub fn measure_rate_pipelined(
    probe: &mut impl PipelinedProbe,
    rate_ops_per_sec: u64,
    n: u64,
    warmup: u64,
    drain: DrainPolicy,
) -> RateRun {
    measure_rate_reported(probe, rate_ops_per_sec, n, warmup, drain).0
}

/// [`measure_rate_pipelined`] plus the [`DrainReport`] the sweep discloses beside the verdict.
///
/// The two are separate functions because the VERDICT vocabulary is deliberately not widened: a
/// cap-bound drain and a stalled one are both genuinely `LostSample` (a scheduled sample never
/// completed), and the pre-written acceptance suite pins that — `an_absolute_cap_ends_a_progressing_drain_
/// the_stall_deadline_never_would` asserts `Validity::Invalid(InvalidReason::LostSample)` for the CAP, and
/// `an_undrained_rate_is_run_invalid_lostsample_and_is_never_truncated_into_the_curve` pins the STALL's
/// machine line by exact equality. What the D17 read-out needs is not a different verdict but the ability
/// to tell the two APART and to see the measured drain rate, so that travels beside the verdict and is
/// rendered into the machine line's trailing fields (see [`invalid_drain_line`]).
fn measure_rate_reported(
    probe: &mut impl PipelinedProbe,
    rate_ops_per_sec: u64,
    n: u64,
    warmup: u64,
    drain: DrainPolicy,
) -> (RateRun, DrainReport) {
    let mut window = Window::new(warmup.max(n));

    // ── WARMUP: offer, then drain to a FIFO that is EMPTY before t0. A warmup completion leaking past
    //    t0 would complete at the first measured frontier advance and pollute the tail with a sample
    //    timed against a pre-t0 schedule (Aeron resets its transceiver + histogram after warmup).
    if warmup > 0 {
        let warmup_start = Instant::now();
        for i in 0..warmup {
            let intended = warmup_start + Duration::from_nanos(intended_offset_ns(i, rate_ops_per_sec));
            if pump_until(probe, &mut window, intended, false).is_err() {
                return lost(&window, rate_ops_per_sec, DrainOutcome::ProbeError, warmup_start);
            }
            match probe.offer() {
                Ok(end) => window.pending.push_back(Pending { end, intended }),
                Err(_) => return lost(&window, rate_ops_per_sec, DrainOutcome::ProbeError, warmup_start),
            }
        }
        let outcome = drain_pending(probe, &mut window, drain, false);
        if outcome != DrainOutcome::Complete {
            return lost(&window, rate_ops_per_sec, outcome, warmup_start);
        }
        // The warmup's completions are discarded wholesale: the measured window starts from zero.
        window = Window::new(n);
    }

    // ── THE MEASURED WINDOW.
    let t0 = Instant::now();
    for i in 0..n {
        let intended = t0 + Duration::from_nanos(intended_offset_ns(i, rate_ops_per_sec));
        // The gap-filler IS the pump (Aeron INVOKER mode): at least one poll per sample even when the
        // pacer is already behind schedule, so the SUT's duties never stop running just because the
        // offer path fell behind.
        if pump_until(probe, &mut window, intended, true).is_err() {
            return lost(&window, rate_ops_per_sec, DrainOutcome::ProbeError, t0);
        }
        match probe.offer() {
            Ok(end) => window.pending.push_back(Pending { end, intended }),
            Err(_) => return lost(&window, rate_ops_per_sec, DrainOutcome::ProbeError, t0),
        }
    }

    // ── THE DRAIN. An un-drained sample is a LOST sample, never a truncated curve.
    let outcome = drain_pending(probe, &mut window, drain, true);
    if outcome != DrainOutcome::Complete {
        return lost(&window, rate_ops_per_sec, outcome, t0);
    }

    let last_completion_ns = window
        .last_completion
        .map_or(0, |at| at.saturating_duration_since(t0).as_nanos() as u64);
    (
        RateRun {
            point: point_from(&window.histogram, rate_ops_per_sec),
            verdict: sustain_verdict(n, rate_ops_per_sec, last_completion_ns),
        },
        DrainReport {
            outcome: DrainOutcome::Complete,
            achieved_ops_per_sec: achieved_rate(&window, t0),
            pending: 0,
        },
    )
}

/// Sweep `rates` with [`measure_rate_pipelined`] under [`DEFAULT_DRAIN_POLICY`], assembling the SAME
/// [`RunArtifact`] and the same `RUN VALID` / `RUN INVALID` machine-line VOCABULARY
/// [`crate::harness::run_probe`] emits — so the gate, the differ and the campaign runner consume a
/// pipelined sweep unchanged. The VALID line is byte-identical; an INVALID line can carry additive
/// `drain=`/`pending=` tokens (see [`invalid_drain_line`]), which every existing consumer ignores.
///
/// `n_ceiling` is the per-rate sample CEILING (the caller's `--n`): each rate is measured with
/// [`samples_for_rate`]`(rate, n_ceiling)` samples (DEBT-4). `valid` is `!curve.is_empty()`;
/// `max_throughput_ops_per_sec` is the highest sustained rate.
pub fn run_pipelined_probe(
    probe: &mut impl PipelinedProbe,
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
        let (run, report) = measure_rate_reported(&mut *probe, rate, n_rate, warmup, DEFAULT_DRAIN_POLICY);
        match run.verdict {
            Validity::Valid => {
                lines.push(valid_line(&metric, &run.point));
                curve.push(run.point);
            }
            Validity::Invalid(reason) => lines.push(invalid_drain_line(&metric, rate, &reason, &report)),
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

/// Pump the SUT until `intended`, absorbing completions — ALWAYS at least once, so a pacer that is
/// already behind schedule still drives the SUT's duties. `Err` on a probe error (the caller then
/// invalidates the rate as a lost sample).
fn pump_until(
    probe: &mut impl PipelinedProbe,
    window: &mut Window,
    intended: Instant,
    record: bool,
) -> Result<(), ProbeError> {
    loop {
        let observed = probe.poll_completions()?;
        let now = Instant::now();
        window.absorb(observed, now, record);
        if now >= intended {
            return Ok(());
        }
        std::hint::spin_loop();
    }
}

/// How an end-of-rate drain ended. **A TOTAL enumeration**: every drain returns exactly one of these.
/// THREE of the four carry an explicit `drain=` token on the machine line; the STALL deadline is the BARE
/// form, deliberately — its exact text is pinned by the acceptance suite, so it could not gain a token
/// without changing an assertion. Its meaning is therefore ASSERTED rather than inferred from silence, by
/// [`the_three_drain_outcomes_are_distinguishable_on_the_machine_line`], which exercises all three arms.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum DrainOutcome {
    /// Every pending sample completed.
    Complete,
    /// The STALL deadline expired: ZERO frontier progress for `stall_deadline`, with samples still
    /// pending. The SUT stopped completing work — the D17 **BREAK**.
    StallDeadline,
    /// The ABSOLUTE per-rate cap expired while the frontier was still ADVANCING. The SUT was draining a
    /// legitimate beyond-ceiling backlog and simply did not finish inside the cap — the D17 **BEND**,
    /// disclosed with the measured drain rate rather than mistaken for a break.
    AbsoluteCap,
    /// The probe errored (a dead link, a full log, a lost/corrupt reply) — the D17 **BREAK**.
    ProbeError,
}

impl DrainOutcome {
    /// The machine-line token for this outcome. TWO invalid lines carry none: the bare STALL form
    /// (whose exact text is pinned by the acceptance suite — see [`invalid_drain_line`]) and an
    /// `Unsustainable` rate, whose drain ended `Complete` and which carries `achieved_ops_per_sec=`
    /// instead. `Complete` therefore never reaches a token on an INVALID line; its arm exists so this
    /// mapping stays total over the enum rather than needing a catch-all.
    fn token(self) -> &'static str {
        match self {
            DrainOutcome::Complete => "complete",
            DrainOutcome::StallDeadline => "stall_deadline",
            DrainOutcome::AbsoluteCap => "absolute_cap",
            DrainOutcome::ProbeError => "probe_error",
        }
    }
}

/// What the drain observed, disclosed beside the verdict: WHICH bound ended it, the drain rate actually
/// achieved, and how many samples were still pending.
struct DrainReport {
    /// Which bound ended the drain. NOT "one of the three rig-side bounds": the FIFO bound can never end
    /// a drain at all (it cannot bind), and `ProbeError` is the PROBE's path rather than an engine bound
    /// (module doc, "a fourth path"). So the reachable values here are the stall deadline, the absolute
    /// cap, a probe error, and `Complete`.
    outcome: DrainOutcome,
    /// `completed / elapsed` — the MEASURED drain rate. On a cap-bound drain this is the honest
    /// pipelined ceiling the D17 read-out wants; on a complete drain it is the sustained rate.
    achieved_ops_per_sec: u64,
    /// Samples still un-completed when the drain ended.
    pending: u64,
}

/// Drain the pending FIFO under `policy`'s two independent deadlines: the progress-re-armed stall
/// deadline and the absolute per-rate cap.
fn drain_pending(
    probe: &mut impl PipelinedProbe,
    window: &mut Window,
    policy: DrainPolicy,
    record: bool,
) -> DrainOutcome {
    let started = Instant::now();
    let mut last_progress = started;
    while !window.pending.is_empty() {
        let observed = match probe.poll_completions() {
            Ok(observed) => observed,
            Err(_) => return DrainOutcome::ProbeError,
        };
        let now = Instant::now();
        // Progress is the FRONTIER advancing, not a sample completing: a frontier that keeps moving
        // through a coalesced range is exactly the beyond-ceiling backlog D17 exists to observe.
        if observed > window.frontier {
            last_progress = now;
        }
        window.absorb(observed, now, record);
        if window.pending.is_empty() {
            return DrainOutcome::Complete;
        }
        // The two bounds are reported SEPARATELY, and that separation is the whole D17 read-out: a
        // stalled frontier is a BREAK, a still-advancing one that ran out of cap is a BEND.
        if now.saturating_duration_since(last_progress) >= policy.stall_deadline {
            return DrainOutcome::StallDeadline;
        }
        if now.saturating_duration_since(started) >= policy.absolute_cap {
            return DrainOutcome::AbsoluteCap;
        }
        std::hint::spin_loop();
    }
    DrainOutcome::Complete
}

/// The [`InvalidReason::LostSample`] verdict, carrying whatever was genuinely recorded before the loss
/// plus the [`DrainReport`] naming WHICH bound ended it and the drain rate actually achieved.
fn lost(window: &Window, rate_ops_per_sec: u64, outcome: DrainOutcome, t0: Instant) -> (RateRun, DrainReport) {
    (
        RateRun {
            point: point_from(&window.histogram, rate_ops_per_sec),
            verdict: Validity::Invalid(InvalidReason::LostSample),
        },
        DrainReport {
            outcome,
            achieved_ops_per_sec: achieved_rate(window, t0),
            pending: window.pending.len() as u64,
        },
    )
}

/// The MEASURED completion rate: samples recorded divided by the elapsed window — where the window is
/// `last_completion - t0`, i.e. the WHOLE rate (offers and drain together), never the drain interval
/// alone. Never the offered rate echoed back: on a cap-bound drain this IS the pipelined ceiling the
/// campaign publishes, and averaging over the whole window is what makes it a sustained-rate figure
/// rather than a burst measured after the offers stopped.
fn achieved_rate(window: &Window, t0: Instant) -> u64 {
    let elapsed_ns = window
        .last_completion
        .map_or(0, |at| at.saturating_duration_since(t0).as_nanos() as u64)
        .max(1);
    (window.histogram.len() as u128 * 1_000_000_000u128 / elapsed_ns as u128).min(u64::MAX as u128) as u64
}

/// The `RUN INVALID …` machine line for a pipelined rate, with the drain forensics appended.
///
/// ★ WHY THE OUTCOME IS A TRAILING FIELD AND NOT A NEW `InvalidReason` VARIANT. ★ Both a stalled and a
/// cap-bound drain genuinely ARE `LostSample` — a scheduled sample never completed — and the acceptance
/// suite pins exactly that for both (`an_absolute_cap_ends_a_progressing_drain_the_stall_deadline_never_
/// would` asserts the CAP is `InvalidReason::LostSample`; `an_undrained_rate_is_run_invalid_lostsample_
/// and_is_never_truncated_into_the_curve` asserts the STALL's line by EXACT equality with the bare form,
/// and that one offered rate yields exactly ONE line). So the verdict stays, the bare stall line stays
/// byte-identical, and the forensics ride as additive `key=value` tokens — exactly how `Unsustainable`
/// already carries `achieved_ops_per_sec=`.
///
/// The encoding is TOTAL, so nothing is inferred from an absence:
///  * `reason=LostSample` with NO `drain=` field ⇒ the STALL deadline ⇒ the D17 **BREAK**;
///  * `… drain=absolute_cap achieved_ops_per_sec=<measured> pending=<k>` ⇒ the drain was still
///    ADVANCING when the per-rate cap fired ⇒ the D17 **BEND**, with the measured ceiling published;
///  * `… drain=probe_error …` ⇒ the SUT/link failed ⇒ the D17 **BREAK**.
///
/// [`the_three_drain_outcomes_are_distinguishable_on_the_machine_line`] exercises all three arms, so the
/// bare form's meaning is asserted by a test rather than assumed from silence.
fn invalid_drain_line(metric: &str, rate_ops_per_sec: u64, reason: &InvalidReason, report: &DrainReport) -> String {
    let base = invalid_line(metric, rate_ops_per_sec, reason);
    match report.outcome {
        DrainOutcome::Complete | DrainOutcome::StallDeadline => base,
        outcome => format!(
            "{base} drain={} achieved_ops_per_sec={} pending={}",
            outcome.token(),
            report.achieved_ops_per_sec,
            report.pending
        ),
    }
}

#[cfg(test)]
mod engine_bounds_tests {
    //! The rig's OWN bounds, bound by tests — the three claims of the module doc's "THREE bounds"
    //! section, plus the probe-error path the acceptance suite's scripted probe cannot reach (it never
    //! returns `Err`, and the scripted socket follower never closes early).
    //!
    //! These are UNIT tests of the engine, deliberately separate from `bench/tests/l41b_pipelined_rig.rs`
    //! (which asserts only OUTSIDE-observables of the engine and must stay that way). The FIFO's
    //! pre-allocation is not an outside-observable at all — that is exactly why it was claimed in five
    //! documents and implemented in none — so it is asserted here, at the one construction site.

    use super::*;

    /// A probe that offers uniform 24-byte frames, publishes whatever frontier the script says, and can
    /// be made to ERROR after a chosen number of `poll_completions` calls.
    struct BoundsProbe {
        offers: u64,
        /// Publish the END boundary of every sample offered so far (a follower keeping up).
        follow: bool,
        /// Error on the `poll_completions` call with this index (0-based), if any.
        error_after_polls: Option<u64>,
        polls: u64,
    }

    impl BoundsProbe {
        fn following() -> BoundsProbe {
            BoundsProbe {
                offers: 0,
                follow: true,
                error_after_polls: None,
                polls: 0,
            }
        }

        fn erroring_after(polls: u64) -> BoundsProbe {
            BoundsProbe {
                offers: 0,
                follow: true,
                error_after_polls: Some(polls),
                polls: 0,
            }
        }

        fn frozen() -> BoundsProbe {
            BoundsProbe {
                offers: 0,
                follow: false,
                error_after_polls: None,
                polls: 0,
            }
        }
    }

    impl PipelinedProbe for BoundsProbe {
        fn metric(&self) -> &str {
            "engine-bounds-rt"
        }

        fn offer(&mut self) -> Result<Position, ProbeError> {
            self.offers += 1;
            Ok(self.offers * 24)
        }

        fn poll_completions(&mut self) -> Result<Position, ProbeError> {
            self.polls += 1;
            if self.error_after_polls.is_some_and(|limit| self.polls > limit) {
                return Err(ProbeError::new("the scripted SUT failed"));
            }
            Ok(if self.follow { self.offers * 24 } else { 0 })
        }
    }

    fn provenance() -> Provenance {
        Provenance {
            harness: "pipelined engine-bounds unit tests".to_string(),
            environment: "offline".to_string(),
            run: "engine-bounds".to_string(),
            env_facts: None,
            instrument_env_facts: None,
        }
    }

    /// PROVES (**bound 1**, the claim five documents made and the code did not): the pending FIFO is
    /// PRE-ALLOCATED to the rate's full sample count, so the measured offer path never reallocates.
    ///
    /// ANTI-FAKE: asserted at the ONE construction site every measured window goes through, against a
    /// capacity a `VecDeque::new()` cannot satisfy (it starts at 0 and would need ~18 doublings to reach
    /// 200 000 — each an allocation plus a memcpy of the live queue, landing inside the CO-corrected tail).
    ///
    /// The last two assertions are the STRUCTURAL half of the L41B-011 pre-touch (its measured half is
    /// [`the_pending_fifo_is_pre_touched_so_the_offer_path_never_faults`]), and neither is cosmetic. The
    /// pre-touch fills the buffer to `capacity()`, so: (a) it must leave the FIFO EMPTY, because a
    /// surviving `end: 0` entry is `<=` the initial frontier and would be completed by the first `absorb`
    /// and recorded as a sample timed against construction; and (b) it must not itself have grown the
    /// allocation, or the fix would have reintroduced the very reallocation the pre-allocation removes.
    #[test]
    fn the_pending_fifo_is_preallocated_to_the_rates_full_sample_count() {
        for samples in [1u64, 5, 20_000, 200_000] {
            let window = Window::new(samples);
            assert!(
                window.pending.capacity() >= samples as usize,
                "the pending FIFO must be pre-allocated to hold all {samples} samples of the rate; it \
                 holds {}. A growing FIFO allocates and memcpys ON THE MEASURED PATH",
                window.pending.capacity()
            );
            assert!(
                window.pending.is_empty(),
                "the pre-touch must leave NO residue: an entry with `end: 0` is at or below the initial \
                 frontier, so the first `absorb` would complete it and record a sample timed against \
                 construction — {} entries survived",
                window.pending.len()
            );
            assert_eq!(
                window.pending.capacity(),
                VecDeque::<Pending>::with_capacity(samples as usize).capacity(),
                "the pre-touch must fault the pages IN PLACE, never grow the allocation — a walk that \
                 reallocated would put back exactly the cost the pre-allocation exists to remove"
            );
        }
    }

    /// PROVES (**L41B-011**): the pending FIFO is PRE-TOUCHED, so walking it — which is exactly what the
    /// offer path does — faults NO pages. MEASURED against `getrusage`'s minor-fault counter, not argued.
    ///
    /// # The construction, and why each half is needed
    ///
    /// This is a ONE-VARIABLE differential over the same buffer size and the same walk:
    ///
    ///  * **CONTROL** — a plain `VecDeque::with_capacity(N)`, the shape before this fix. Its walk is
    ///    expected to fault roughly one page per `page_size / size_of::<Pending>()` entries. This arm is
    ///    also the **POSITIVE CONTROL for the instrument** (RC8): if `ru_minflt` were unpopulated or the
    ///    counter unreadable, this arm reads zero and the test FAILS — a silent zero can never be mistaken
    ///    for "the fix worked", which is the exact shape of an unauthenticated null.
    ///  * **TREATMENT** — the real [`Window::new`]. Its walk must fault essentially nothing, because
    ///    construction already paid for those pages BEFORE `t0`.
    ///
    /// The expectation is DERIVED at runtime from `size_of::<Pending>()` and the live page size, never
    /// hard-coded — pages are 4 KiB on the aarch64 D10 venue but 16 KiB on Apple silicon, so a literal
    /// would be wrong by 4× on the box this was written on. The bounds are deliberately loose (half the
    /// derived count; an eighth of the control) because the claim under test is a total separation, not a
    /// precise count. When it ran, the derived and observed control counts agreed to ~1 % and the treated
    /// arm faulted ZERO; deleting the pre-touch moves the treated arm to exactly the derived count.
    ///
    /// # ★ THE MEASUREMENT RUNS IN A CHILD PROCESS, and that is the fix for a real flake (FIND-12-1) ★
    ///
    /// `getrusage(RUSAGE_SELF)` aggregates **every thread in the process**, while the claim is about ONE
    /// buffer on ONE thread — and `cargo test` runs a binary's tests CONCURRENTLY in one process. The
    /// dominant interferer was the sibling in this very module: `the_pending_fifo_is_preallocated_to_the_
    /// rates_full_sample_count` builds the identical 4.8 MB `Window::new(200_000)`, a burst of ~293 faults
    /// on 16 KiB pages and **~1172 on the 4 KiB aarch64 D10 venue**, against a treated bound of
    /// `control_faults / 8`. It reproduced at roughly 1 % on a quiet box, failing on the TREATMENT arm —
    /// a FALSE "the pre-touch did not take".
    ///
    /// It was also unsound in the *safe* direction, which is worse than it sounds: contamination during
    /// the CONTROL walk inflates `control_faults`, which simultaneously raises the treated bound AND
    /// satisfies the positive-control floor. So the instrument could be blinded while still reporting a
    /// pass — in a REGISTERED must-survive guard whose whole claim is "this is the only test that can see
    /// it".
    ///
    /// **Serialising against the sibling would not have been enough** (it was the offered in-idiom
    /// minimum): ~20 other tests share this binary, including one that `read_to_string`s every source
    /// under `bench/src`. The residual would have been documented rather than removed, and CLAUDE.md's
    /// standard is zero flaky tests root-caused by construction. So the SCOPE of the counter is fixed
    /// instead: the measurement re-invokes this test binary for THIS TEST ALONE, and reads the numbers
    /// back off the child's stdout. In that child no sibling test exists to contaminate the count, and the
    /// deltas are taken around the walks so process startup is excluded. The positive control still fires
    /// on an untouched buffer, inside the child, exactly as before.
    ///
    /// The bound is UNCHANGED (`control / 8`). Loosening it would have been the sham-fix direction: the
    /// numbers are 296 vs 0, so a bound that a contaminated run can satisfy is not a bound.
    #[test]
    #[cfg(unix)]
    fn the_pending_fifo_is_pre_touched_so_the_offer_path_never_faults() {
        // The CHILD role: one test, one process, an uncontaminated `RUSAGE_SELF`.
        //
        // ★ Selected from ARGV, never from the environment (FIND-14-4). ★ An earlier revision keyed the
        // role off an env var, which is INHERITABLE: any `cargo test` run whose ambient environment
        // happened to carry it would put the TOP-LEVEL invocation into the child role — measure, print,
        // and return having asserted NOTHING, while libtest reported a pass. A fail-open in the one guard
        // registered with the hazard "this is the only test that can see it". Argv is set by the parent
        // per-exec and cannot leak in. The marker rides as an inert `--skip` pattern (libtest accepts it
        // and it matches no test name — verified against the real binary), so it needs no flag of its own.
        if std::env::args().any(|arg| arg == PRETOUCH_CHILD_MARKER) {
            let m = measure_pretouch();
            // ★ The child asserts TOO, so the role is never assertion-free. ★ Belt and braces with the
            // argv selector: even if some future caller reached this arm by another route, it cannot be
            // reached WITHOUT the assertions running.
            assert_pretouch(&m);
            println!(
                "PRETOUCH control={} treated={} derived={} page={} entry={}",
                m.control_faults, m.treated_faults, m.derived_pages, m.page_bytes, m.entry_bytes
            );
            return;
        }

        // The PARENT role: re-invoke this binary, filtered to this test alone.
        let exe = std::env::current_exe().expect("the running test binary must have a path");
        let child = std::process::Command::new(&exe)
            .args([
                PRETOUCH_TEST_NAME,
                "--skip",
                PRETOUCH_CHILD_MARKER,
                "--nocapture",
                "--test-threads",
                "1",
            ])
            .output()
            .unwrap_or_else(|e| panic!("re-invoking {} must succeed: {e}", exe.display()));
        let stdout = String::from_utf8_lossy(&child.stdout).to_string();
        assert!(
            child.status.success(),
            "the isolated child run failed ({}). stdout:\n{stdout}\nstderr:\n{}",
            child.status,
            String::from_utf8_lossy(&child.stderr)
        );
        assert!(
            stdout.contains("1 passed"),
            "the child must have run EXACTLY this one test — if the filter {PRETOUCH_TEST_NAME:?} stopped \
             matching (a rename), the measurement silently would not run at all. stdout:\n{stdout}"
        );

        // Located by MARKER, not by line start: under `--nocapture` libtest writes `test <name> ... `
        // without a newline before the test body runs, so the child's `println!` lands appended to that
        // progress line rather than on one of its own.
        let line = stdout
            .lines()
            .find_map(|l| l.find("PRETOUCH ").map(|at| &l[at..]))
            .unwrap_or_else(|| panic!("the child must print its measurement line. stdout:\n{stdout}"));
        let field = |key: &str| -> i64 {
            line.split_whitespace()
                .find_map(|tok| tok.strip_prefix(key))
                .unwrap_or_else(|| panic!("the child's measurement line must carry {key:?}: {line:?}"))
                .parse()
                .unwrap_or_else(|e| panic!("{key} must parse from {line:?}: {e}"))
        };
        assert_pretouch(&PreTouchMeasurement {
            control_faults: field("control="),
            treated_faults: field("treated="),
            derived_pages: field("derived="),
            page_bytes: field("page="),
            entry_bytes: field("entry="),
        });
    }

    /// The two verdicts, applied by BOTH roles (FIND-14-4) — the child over what it measured, the parent
    /// over what it parsed back. Shared so the two can never drift into asserting different things.
    #[cfg(unix)]
    fn assert_pretouch(m: &PreTouchMeasurement) {
        let (control_faults, treated_faults, derived_pages) = (m.control_faults, m.treated_faults, m.derived_pages);
        let (page, entry) = (m.page_bytes, m.entry_bytes);
        assert!(
            control_faults >= derived_pages / 2,
            "POSITIVE CONTROL FAILED: walking an UNTOUCHED FIFO faulted only {control_faults} pages, \
             against a derived expectation of ~{derived_pages} ({entry} B per entry, {page} B pages). \
             Either the fault counter is not populated on this platform or the walk did not happen — and \
             an instrument that cannot see a fault cannot prove their absence either (RC8: a null from a \
             probe that never produced a positive is the probe's silence)"
        );
        assert!(
            treated_faults <= control_faults / 8,
            "the pre-touch did NOT take: walking the pre-touched FIFO still faulted {treated_faults} \
             pages against the untouched control's {control_faults}. Every one of those faults would land \
             on the OFFER path, inside the p99 band the D4 gate reads — `with_capacity` removes the \
             reallocation but leaves the first-touch behind, which is the whole point of this test"
        );
    }

    /// The ARGV marker that puts the pre-touch test in its CHILD role. Passed as an inert `--skip`
    /// pattern (it matches no test name), so it needs no flag libtest would reject — and, unlike an env
    /// var, it cannot be inherited into a top-level run (FIND-14-4).
    #[cfg(unix)]
    const PRETOUCH_CHILD_MARKER: &str = "conclave-pretouch-child-marker";

    /// The libtest filter the parent passes to select exactly the pre-touch test in the child. A literal
    /// rather than `module_path!()`: libtest registers names WITHOUT the crate segment, and the parent
    /// asserts `1 passed`, so a rename fails loudly instead of measuring nothing.
    #[cfg(unix)]
    const PRETOUCH_TEST_NAME: &str = "the_pending_fifo_is_pre_touched_so_the_offer_path_never_faults";

    /// What the isolated child measured.
    #[cfg(unix)]
    struct PreTouchMeasurement {
        control_faults: i64,
        treated_faults: i64,
        derived_pages: i64,
        page_bytes: i64,
        entry_bytes: i64,
    }

    /// Walk an untouched FIFO and a pre-touched one, counting this process's MINOR FAULTS across each.
    /// Called ONLY from the child role, where no sibling test can perturb the process-wide counter.
    #[cfg(unix)]
    fn measure_pretouch() -> PreTouchMeasurement {
        const N: u64 = 200_000; // the campaign's `--n`

        /// This process's minor-fault count so far.
        fn minor_faults() -> i64 {
            // SAFETY: `getrusage` writes a fully-initialised `rusage` on success; the struct is
            // zero-initialised first so a partial write on an unexpected platform still reads as zero,
            // which the positive control turns into a LOUD failure rather than a silent pass.
            let mut usage: libc::rusage = unsafe { std::mem::zeroed() };
            let rc = unsafe { libc::getrusage(libc::RUSAGE_SELF, &mut usage) };
            assert_eq!(rc, 0, "getrusage(RUSAGE_SELF) must succeed to measure minor faults");
            usage.ru_minflt as i64
        }

        /// Fill `fifo` to its capacity exactly as the offer path fills it — one `push_back` per sample.
        fn walk(fifo: &mut VecDeque<Pending>) {
            let touch = Instant::now();
            for _ in 0..fifo.capacity() {
                fifo.push_back(Pending {
                    end: 0,
                    intended: touch,
                });
            }
        }

        let reported = unsafe { libc::sysconf(libc::_SC_PAGESIZE) };
        assert!(
            reported > 0,
            "the live page size must be readable to derive the expectation"
        );
        let page = reported as u64;
        // `u64::div_ceil` (signed `div_ceil` is still unstable): pages are 4 KiB on the aarch64 D10 venue
        // and 16 KiB on Apple silicon, so the count is derived, never a literal.
        let derived_pages = (N * std::mem::size_of::<Pending>() as u64).div_ceil(page) as i64;

        // ── CONTROL: the pre-fix shape. The faults land on the WALK, i.e. on the measured path.
        let mut control: VecDeque<Pending> = VecDeque::with_capacity(N as usize);
        let before = minor_faults();
        walk(&mut control);
        let control_faults = minor_faults() - before;

        // ── TREATMENT: `Window::new` walked the buffer at construction, before this measurement began.
        let mut treated = Window::new(N);
        let before = minor_faults();
        walk(&mut treated.pending);
        let treated_faults = minor_faults() - before;

        PreTouchMeasurement {
            control_faults,
            treated_faults,
            derived_pages,
            page_bytes: page as i64,
            entry_bytes: std::mem::size_of::<Pending>() as i64,
        }
    }

    /// PROVES (**bound 1**, the consequence): with the whole stream acked, the engine records every
    /// sample and originates NO verdict of its own.
    #[test]
    fn a_fully_acked_rate_records_every_sample_and_the_fifo_originates_nothing() {
        const N: u64 = 500;
        let mut probe = BoundsProbe::following();
        let run = measure_rate_pipelined(&mut probe, 50_000, N, 0, DEFAULT_DRAIN_POLICY);
        assert_eq!(run.point.n, N, "every offered sample must be recorded");
        assert_ne!(
            run.verdict,
            Validity::Invalid(InvalidReason::LostSample),
            "with the whole stream acked, a LostSample could only have come from the instrument's own cap"
        );
    }

    /// PROVES (**W5**, the probe-error path the acceptance suite cannot reach): a probe that ERRORS
    /// mid-run invalidates the rate as `LostSample` and the machine line names `drain=probe_error`.
    ///
    /// ANTI-FAKE: mutating the engine's `Err(_) => …` arm to swallow the error (returning the last
    /// frontier instead) leaves the whole acceptance suite green — `ScriptedProbe` never returns `Err`
    /// and the scripted socket follower never closes early. This is the only test that reds against it.
    #[test]
    fn a_probe_error_invalidates_the_rate_and_names_itself_on_the_machine_line() {
        const N: u64 = 200;
        let mut probe = BoundsProbe::erroring_after(3);
        let run = measure_rate_pipelined(&mut probe, 20_000, N, 0, DEFAULT_DRAIN_POLICY);
        assert_eq!(
            run.verdict,
            Validity::Invalid(InvalidReason::LostSample),
            "a SUT that errored mid-run lost a scheduled sample; swallowing the error would publish a \
             curve for a run whose link was dead"
        );
        assert!(
            run.point.n < N,
            "the error stopped the run, so strictly fewer than {N} samples can have been recorded; got {}",
            run.point.n
        );

        let mut probe = BoundsProbe::erroring_after(3);
        let (artifact, lines) = run_pipelined_probe(&mut probe, &[20_000], N, 0, provenance());
        assert!(
            lines[0].contains("reason=LostSample") && lines[0].contains("drain=probe_error"),
            "the machine line must NAME the probe error, so a dead link is never read as the D17 bend; \
             got {:?}",
            lines[0]
        );
        assert!(!artifact.valid, "a run whose SUT errored publishes no curve");
    }

    /// PROVES (**B4**, the D17 read-out is EXECUTABLE): the three drain outcomes are distinguishable on
    /// the machine line, and the cap-bound one publishes the MEASURED drain rate.
    ///
    /// ANTI-FAKE: all three arms run here, so the bare stall form's meaning is asserted rather than
    /// inferred from an absence (the encoding is total). Folding the cap and the stall into one
    /// indistinguishable line — the shape this replaces — makes the second assertion red, and the
    /// pre-registered rule (*beyond-ceiling `Unsustainable` is the BEND; a `LostSample` there is the
    /// BREAK*) becomes inapplicable to a real campaign artifact.
    #[test]
    fn the_three_drain_outcomes_are_distinguishable_on_the_machine_line() {
        const N: u64 = 8;
        const RATE: u64 = 1_000;

        // (a) STALL — a frozen frontier, the bare pinned form.
        let mut probe = BoundsProbe::frozen();
        let (_, stall) = run_pipelined_probe(&mut probe, &[RATE], N, 0, provenance());
        assert_eq!(
            stall[0],
            format!("RUN INVALID metric=engine-bounds-rt offered_ops_per_sec={RATE} reason=LostSample"),
            "a stalled drain keeps the BARE machine line — its exact text is pinned by the acceptance \
             suite, and its bareness is what marks the D17 BREAK"
        );

        // (b) ABSOLUTE CAP. The cap is what ends this drain, which is the property under test — the
        //     frontier is FROZEN here and the 10 s stall deadline is simply out of reach of a 200 ms cap,
        //     so the outcome is unambiguous and the test costs 200 ms. (The genuinely-ADVANCING-but-
        //     unfinished drain the cap exists for is exercised by the acceptance suite's
        //     `an_absolute_cap_ends_a_progressing_drain_the_stall_deadline_never_would`, which pins the
        //     same outcome against a `OneFramePer` frontier; what is asserted HERE is that the outcome is
        //     rendered DISTINGUISHABLY, which does not depend on how the drain was progressing.)
        let mut probe = BoundsProbe::frozen();
        let policy = DrainPolicy {
            stall_deadline: Duration::from_secs(10),
            absolute_cap: Duration::from_millis(200),
        };
        let (run, report) = measure_rate_reported(&mut probe, RATE, N, 0, policy);
        assert_eq!(run.verdict, Validity::Invalid(InvalidReason::LostSample));
        assert_eq!(
            report.outcome,
            DrainOutcome::AbsoluteCap,
            "with a 10 s stall deadline only the 200 ms absolute cap can end this drain"
        );
        let capped = invalid_drain_line("engine-bounds-rt", RATE, &InvalidReason::LostSample, &report);
        assert!(
            capped.contains("drain=absolute_cap")
                && capped.contains("achieved_ops_per_sec=")
                && capped.contains(&format!("pending={N}")),
            "a cap-bound drain must NAME the cap, publish the MEASURED drain rate, and disclose how many \
             samples were still pending — that triple is the D17 BEND read-out; got {capped:?}"
        );
        assert_ne!(
            capped, stall[0],
            "★ the whole point: a cap-bound drain and a stalled one must NOT render the same line, or the \
             pre-registered bend/break rule cannot be applied to a campaign artifact ★"
        );

        // (c) PROBE ERROR — covered by its own test above; asserted here only to be DISTINCT from both.
        let error_report = DrainReport {
            outcome: DrainOutcome::ProbeError,
            achieved_ops_per_sec: 0,
            pending: N,
        };
        let errored = invalid_drain_line("engine-bounds-rt", RATE, &InvalidReason::LostSample, &error_report);
        assert_ne!(errored, stall[0], "a probe error must be distinguishable from a stall");
        assert_ne!(errored, capped, "a probe error must be distinguishable from a cap hit");
    }
}
