//! The IDLE DUTY-CYCLE CADENCE probe (L3.C, DEBT-7's evidence), metric `node-cadence-idle`.
//!
//! It answers one question no other probe asks: **how long does ONE iteration of the node's duty loop
//! take, under this cell's CFS quota?** That `cycle_cost` fixes the coefficient the L3.1b liveness
//! oracle's margin rests on (dev box: `r_idle` ≈ 2.69 clock reads/ms ⇒ ≈ 363 ns/cycle; the oracle
//! false-FAILs below ≈ 223 ns at any load), and no `floor` sweep captures it — a sweep measures a
//! round-trip's LATENCY, not the loop's iteration cost while it waits.
//!
//! # Why it is CLIENT-FREE, and why that is the whole point
//!
//! The first plan was to ship the `session_liveness_clock_drift` TEST binary into the pod. That was
//! WRONG: that test drives a busy-spinning paced CLIENT and the node in ONE process, so under a
//! 0.5-CPU quota the client's spin would contend with the very duty loop being timed, **inside the same
//! cgroup** — M1 (the driver burning the node's quota) recurring one level down, *inside the instrument
//! built to fix M1*. It would have published a `cycle_cost` manufactured by its own client.
//!
//! So this probe runs the duty loop with NOTHING ELSE IN THE CGROUP: one thread, no client traffic, no
//! second thread of any kind, no child process.
//!
//! # CLIENT-free, not SOCKET-free
//!
//! It runs [`SessionNode::run`] — the production duty loop, unmodified — over a REAL connected peer.
//! That loop's idle iteration is `ingress_poll` (a **non-blocking recv on the client socket**) +
//! `poll_apply` + `egress_poll` + `liveness.on_cycle` + `idle`, and the recv syscall DOMINATES it —
//! which is precisely the cost gVisor's userspace netstack is expected to inflate (L3.C hypothesis (b)).
//! A socket-less imitation of the loop would be an order of magnitude cheaper per iteration and would
//! hand DEBT-7 a coefficient for a loop that does not exist. So the probe holds a real connected peer: a
//! bare, SILENT file descriptor this same thread owns and never touches again. It sends nothing, reads
//! nothing, and burns no CPU. M1's harm is CPU CONTENTION, not the existence of a file descriptor.
//!
//! # How the loop is counted, and how it STOPS, without a second thread
//!
//! The injected [`CountingClock`] does both jobs. The liveness duty already calls it on the
//! [`CLOCK_REFRESH_CYCLES`] cadence, so it is the loop's only window to the outside: it COUNTS its reads
//! (a client-free run dispatches no frame, so cadence reads are the ONLY reads, and
//! `iterations = clock_reads × CLOCK_REFRESH_CYCLES` is EXACT), and it flips the `stop` flag that
//! [`SessionNode::run`] already checks every cycle once the deadline passes. No stopper thread, no timer
//! thread, no second thread anywhere.
//!
//! **The node's own liveness timeout is NOT the stop mechanism**, and that is deliberate. Using
//! `with_timeout(duration)` would be CIRCULAR: timeout detection carries up to one cadence window of
//! slack, and the cadence is the very quantity being measured — the window boundary would be fuzzed by
//! the measurand. So the timeout is set **≫ duration** and the liveness duty never fires. That also
//! closes the M7 SELF-TRUNCATION trap: [`DEFAULT_SESSION_TIMEOUT`] is 10 s and this connection is silent
//! by design, so a node left at the default would close its OWN connection at 10 s and a `--duration 20`
//! cell would silently have measured 10 s.
//!
//! # `valid` — M7 made FAIL-CLOSED rather than fixed-by-construction
//!
//! A fix by construction is a fix somebody can silently undo, and a truncated run does NOT look wrong:
//! the rate divides by the REAL elapsed time, so its `cycle_cost` comes out identical to a healthy
//! cell's. Nothing about the number betrays it. So the report carries [`valid`](CadenceReport::valid) —
//! `iterations > 0` AND the loop really ran the window it was asked for — and an
//! [`invalid_reason`](CadenceReport::invalid_reason) naming what failed. `floor` derives its exit code
//! from it and `l3c-verify` REFUSES the cell, instead of publishing half a window as if it were whole.

use std::cell::Cell;
use std::io;
use std::net::{Ipv4Addr, TcpListener, TcpStream};
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use conclave_core::clock::{Clock, SystemClock};
use conclave_core::idle::IdleStrategy;
use conclave_core::liveness::CLOCK_REFRESH_CYCLES;
use conclave_core::log::Log;
use conclave_core::session::ConstantToken;
use conclave_core::session_node::SessionNode;

use crate::drift::CpuStatDelta;
use crate::probes::session_tcp::SESSION_TOKEN;

/// The metric id this probe records under (the `floor --probe cadence` artifact's `metric`).
pub const CADENCE_METRIC: &str = "node-cadence-idle";

/// The idle node's log capacity. The client never sends a command, so nothing is ever appended and the
/// log's only job is to exist: a page or two, pre-touched in microseconds.
const IDLE_LOG_CAPACITY_BYTES: usize = 64 * 1024;

/// Headroom by which the injected session timeout EXCEEDS the measured window, so the liveness duty
/// NEVER fires during a cadence run (the M7 self-truncation trap). An hour on top of ten times the
/// requested duration: unreachable for any duration a cadence cell would ever ask for, while still
/// exercising the real, unmodified liveness duty on every cycle (its per-cycle cost is PART of
/// `cycle_cost`, so it must not be disabled — only kept from firing).
const LIVENESS_HEADROOM: Duration = Duration::from_secs(3600);

/// What one cadence run observed. Every field is MEASURED or derived from a measured field — nothing
/// here is assumed (D3: no fabricated figures).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CadenceReport {
    /// Whether this run may be published: `iterations > 0` AND the loop really ran the window it was
    /// asked for. See the module docs — the second clause is what makes the M7 self-truncation trap
    /// FAIL-CLOSED instead of merely fixed-by-construction.
    pub valid: bool,
    /// Names WHICH condition failed when [`valid`](CadenceReport::valid) is false. A bare `false` read a
    /// year from now is a mystery, not evidence.
    pub invalid_reason: Option<String>,
    /// Wall-clock nanoseconds the duty loop actually ran (from before the clock's base to after
    /// [`SessionNode::run`] returned). NOT the requested duration: the stop flag is raised on the
    /// cadence, so the loop runs slightly past the deadline — and every rate below is divided by the
    /// time that really elapsed, never by the time we asked for.
    pub wall_ns: u64,
    /// Real clock reads the duty loop performed during the run — the raw observable. With a silent
    /// client this is exactly the number of cadence samples.
    pub clock_reads: u64,
    /// Duty-loop iterations the reads imply: `clock_reads × CLOCK_REFRESH_CYCLES` (EXACT for a
    /// client-free run — a keep-alive is the only other thing that reads the clock, and there is no
    /// client to send one).
    pub iterations: u64,
    /// Duty-loop iterations per WALL-second — the headline number.
    pub iterations_per_sec: u64,
    /// Nanoseconds per duty-loop iteration (`1e9 / iterations_per_sec`) — DEBT-7's `cycle_cost`.
    ///
    /// `None` when the iteration RATE rounds to zero, which is the only way this division has no answer.
    /// **Never `0`** — "one duty-loop iteration costs zero nanoseconds" is a plausible-looking lie of
    /// exactly the kind this module already refuses for [`KernelWitness::cpu_cycle_cost_ns`], and a
    /// fabricated zero on a `valid: true` artifact is the whole of CLAUDE.md rule 5 (`absent ≠ null ≠ 0`).
    /// A run that reaches it is also marked INVALID, so the gate refuses it rather than publishing the
    /// hole.
    pub cycle_cost_ns: Option<u64>,
    /// The LARGEST gap between two consecutive real-clock reads.
    ///
    /// **THIS IS A SPIN-CELL INSTRUMENT, and reading it on a backoff cell manufactures a finding.** Under
    /// `spin` a cadence window is ~372 µs, so a ~50 ms CFS throttle stall dominates the gap and this
    /// measures precisely the WORST-CASE liveness detection slack that hypothesis (c) asks about — which
    /// the AVERAGE gap (`wall / clock_reads`) would hide completely, since the stall is ~68× the mean.
    ///
    /// Under `backoff` the ladder parks up to 1 ms per idle call, so ONE 1024-cycle window is **~1.02
    /// SECONDS**: the number then measures THE PARK LADDER, not any stall, and a reader who takes it at
    /// face value records a catastrophic detection slack that is entirely the intended idle strategy.
    ///
    /// It is the same asymmetry as the conservation identity (`wall − cpu − throttled ≈ 0` is a SPIN
    /// property; on backoff the residual IS the intended park, large and correct). Disclosed, never gated,
    /// and interpreted by the operator — who is told, in the probe's own output, which regime produced it.
    pub max_read_gap_ns: u64,
}

/// The kernel's own account of the same window — the SECOND WITNESS.
///
/// [`CadenceReport::cycle_cost_ns`] is SELF-witnessed: the probe divides its OWN wall clock by its OWN
/// iteration count. In the pod there is no prior to check it against (characterizing the container's
/// difference is the whole point of L3.C), so the artifact carries a second derivation from `cpu.stat`'s
/// `usage_usec`:
///
/// ```text
/// cpu_cycle_cost_ns   = Δusage_usec × 1000 / iterations     (the kernel's CPU accounting)
/// identity_residual   = wall_ns − cpu_ns − throttled_ns     (the conservation law)
/// ```
///
/// # WHAT THIS DERIVATION IS **NOT**: it is a CROSS-CHECK, not a tooth against the sandbox
///
/// It is tempting to say this catches a LYING OR VIRTUALIZED WALL CLOCK — that the `Instant` is
/// sandbox-provided while `usage_usec` comes from the host kernel. **That is FALSE and the claim is
/// retracted.** `floor` reads `cpu.stat` from `/sys/fs/cgroup` INSIDE the container, which under gVisor is
/// the sandbox's own virtualized cgroupfs — the very source M6 declared untrustworthy. So BOTH terms come
/// from the sandbox, and by the cancellation identity
///
/// ```text
/// cpu_cycle_cost_ns / cycle_cost_ns  ==  usage_usec(sandbox) / wall_ns(sandbox)
/// ```
///
/// **the sandbox cancels out of the ratio built to catch the sandbox.** A detector sourced from the thing
/// it detects is not a detector.
///
/// The version with teeth is re-derived from the HOST facts by `l3c-verify` (`host_witness`), where
/// `usage_usec` is read OUTSIDE the sandbox by the privileged collector and only `wall_ns` comes from the
/// cell — two different sources, so a disagreeing sandbox clock finally has somewhere to show up. What is
/// computed HERE is kept as the DISCLOSED CROSS-CHECK it actually is.
///
/// What it still buys, honestly:
///  1. **A CONTAMINATED WALL DENOMINATOR.** `cycle_cost = wall / iterations` charges the loop for time it
///     was not running. Under spin-and-unthrottled, `cpu ≈ wall` is a physical necessity, so a gap means
///     the wall figure is polluted — throttling, vCPU steal, swap, a descheduled loop. Real, likely in a
///     pod, and invisible to everything else in the suite.
///  2. **D13 as a kernel-attested fact** (`backoff` ⇒ `cpu ≪ wall`) — stronger than the iteration-rate
///     check, because a fake `--idle` could fudge a number the probe computes, but cannot make the kernel
///     report CPU seconds the process never spent.
///  3. **Unaccounted time is a FINDING.** "Where did the time go?" must always have an answer, and "we
///     don't know" is itself evidence.
///
/// The `iterations` denominator CANCELS in the ratio of the two costs, so this can never be a statement
/// about which loop ran or how many times it ran — only about TIME ACCOUNTING.
///
/// DISCLOSED, NEVER GATED. A non-closing identity is expected under gVisor and is precisely the anomaly
/// the pod run exists to see; refusing on it would discard the finding. And for a BACKOFF cell the
/// residual is dominated by the INTENDED park — large, correct, and expected — so the conservation law is
/// a SPIN-cell property that the operator, not the gate, interprets.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct KernelWitness {
    /// The kernel-derived cost of one duty-loop iteration. `None` when the kernel exposed no `cpu.stat`
    /// (the dev box, any un-containerised run) — NEVER `0`, which would read as "this loop consumed no
    /// CPU per iteration", a plausible-looking lie that would corrupt every comparison made against it.
    pub cpu_cycle_cost_ns: Option<u64>,
    /// `wall_ns − cpu_ns − throttled_ns`, the conservation law's residual. Signed: the kernel's accounting
    /// can legitimately exceed the wall window's rounding. `None` when there is no kernel accounting.
    pub identity_residual_ns: Option<i64>,
    /// Whether the residual is small enough for `wall ≈ cpu + throttled` to be said to CLOSE.
    pub identity_closes: Option<bool>,
}

/// How much of the wall window may go unaccounted before the conservation identity is declared NOT to
/// close: 5%. A disclosure threshold, never a gate — it decides whether the operator is TOLD LOUDLY, not
/// whether the cell publishes.
const IDENTITY_TOLERANCE_PERCENT: u64 = 5;

/// Derive the [`KernelWitness`] for a completed run from the kernel's `cpu.stat` delta.
///
/// Total and honest about absence: no `cpu.stat` ⇒ every field is `None`, never a fabricated zero.
pub fn kernel_witness(report: &CadenceReport, cpu_stat_delta: Option<CpuStatDelta>) -> KernelWitness {
    const ABSENT: KernelWitness = KernelWitness {
        cpu_cycle_cost_ns: None,
        identity_residual_ns: None,
        identity_closes: None,
    };
    // No cgroup at all, or a `cpu.stat` that does not expose `usage_usec` — which a VIRTUALIZED cgroupfs
    // may well not. Absence is NOT zero: a zeroed numerator would report `cpu_cycle_cost_ns = 0` and an
    // identity residual of 100% of the window, and the disclosure tells the operator to read exactly that
    // as "a sandbox is burning CPU on our behalf". A missing field must not MANUFACTURE the finding.
    let (Some(delta), Some(usage_usec)) = (cpu_stat_delta, cpu_stat_delta.and_then(|d| d.usage_usec)) else {
        return ABSENT;
    };
    let Some(iterations) = (report.iterations > 0).then_some(report.iterations) else {
        return ABSENT;
    };

    let cpu_ns = u128::from(usage_usec) * 1000;
    let throttled_ns = u128::from(delta.throttled_usec) * 1000;
    let cpu_cycle_cost_ns = u64::try_from(cpu_ns / u128::from(iterations)).ok();
    // i128 so neither term can overflow or wrap before the (signed) residual is formed.
    let residual = i128::from(report.wall_ns) - cpu_ns as i128 - throttled_ns as i128;
    let tolerance = i128::from(report.wall_ns) * i128::from(IDENTITY_TOLERANCE_PERCENT) / 100;
    KernelWitness {
        cpu_cycle_cost_ns,
        identity_residual_ns: i64::try_from(residual).ok(),
        identity_closes: Some(residual.abs() <= tolerance),
    }
}

/// A [`Clock`] that COUNTS its reads, reports the real monotonic time, and STOPS the duty loop when the
/// measurement window closes.
///
/// It is the loop's only window to the outside: the liveness duty samples it once per
/// [`CLOCK_REFRESH_CYCLES`] cycles, so the read count IS the iteration count (scaled), and raising the
/// stop flag from inside a read is what ends the run without a second thread.
///
/// `Rc<Cell<_>>` for the counter (never an atomic): the whole probe is single-threaded by construction,
/// and an atomic would put a synchronisation edge inside the loop being timed. The stop flag is an
/// `AtomicBool` only because [`SessionNode::run`] takes one.
struct CountingClock {
    /// The real monotonic clock the node would otherwise hold (the production [`SystemClock`]).
    inner: SystemClock,
    /// Reads so far — shared with the caller, which reads it after the loop returns.
    reads: Rc<Cell<u64>>,
    /// The previous reading, so each read can measure the gap since the last one.
    last_read_ns: Rc<Cell<u64>>,
    /// The LARGEST gap between two consecutive clock reads — the WORST-CASE liveness detection slack.
    max_read_gap_ns: Rc<Cell<u64>>,
    /// The measurement window, in this clock's own nanoseconds. Once a reading reaches it, the run ends.
    deadline_ns: u64,
    /// The flag `SessionNode::run` polls every cycle; raised by the first reading past the deadline.
    stop: Rc<AtomicBool>,
}

impl Clock for CountingClock {
    fn now_nanos(&self) -> u64 {
        self.reads.set(self.reads.get() + 1);
        let now = self.inner.now_nanos();
        // The MAX inter-sample gap, not the average — and the distinction is the whole point. The liveness
        // duty's detection slack is bounded by how long it can go WITHOUT sampling the clock, and under a
        // CFS quota the worst window is not the mean window: a single ~50 ms throttle stall is ~68× the
        // average gap, and an average would hide it completely. This is Aeron's `DutyCycleTracker`
        // discipline (a max-cycle-time tracker on the duty loop) applied to the sample the slack rests on.
        // It costs one compare inside a read the loop already performs.
        let previous = self.last_read_ns.replace(now);
        let gap = now.saturating_sub(previous);
        if gap > self.max_read_gap_ns.get() {
            self.max_read_gap_ns.set(gap);
        }
        if now >= self.deadline_ns {
            self.stop.store(true, Ordering::Release);
        }
        now
    }
}

/// Run the REAL node duty loop IDLE for `duration` and report its iteration cadence.
///
/// Fails CLOSED rather than reporting a number it cannot stand behind: a run that completed no cadence
/// sample has no cadence to report, and a run whose window was cut short measured something other than
/// what it was asked to (see [`CadenceReport::valid`]).
pub fn measure_idle_cadence(idle: IdleStrategy, duration: Duration) -> io::Result<CadenceReport> {
    // A connected loopback pair, both ends owned by THIS thread. The client end is bound to a local and
    // never touched again: it exists so the duty loop's ingress poll is the REAL non-blocking recv the
    // production loop performs, and it consumes no CPU (nothing sends, nothing reads).
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0))?;
    let silent_client = TcpStream::connect(listener.local_addr()?)?;
    let (server, _peer) = listener.accept()?;
    drop(listener);

    // `started` is taken BEFORE the clock's base, so the externally measured wall time can never come out
    // SHORTER than the loop's own elapsed reading. Without that ordering a healthy run could report
    // `wall_ns` a few hundred ns under the requested window and mark itself truncated.
    let started = Instant::now();
    let reads = Rc::new(Cell::new(0u64));
    let max_read_gap_ns = Rc::new(Cell::new(0u64));
    let stop = Rc::new(AtomicBool::new(false));
    let clock = CountingClock {
        inner: SystemClock::new(),
        reads: Rc::clone(&reads),
        last_read_ns: Rc::new(Cell::new(0u64)),
        max_read_gap_ns: Rc::clone(&max_read_gap_ns),
        deadline_ns: duration.as_nanos().min(u128::from(u64::MAX)) as u64,
        stop: Rc::clone(&stop),
    };

    // The REAL production composition root: the same SessionNode `conclave-node` runs, with the cell's
    // idle strategy. The session timeout is set FAR beyond the window (module docs): the liveness duty
    // must still run every cycle — its cost is part of `cycle_cost` — but must never FIRE, or it would
    // close this deliberately silent connection and truncate the run.
    let mut node = SessionNode::new(
        server,
        Log::with_capacity(IDLE_LOG_CAPACITY_BYTES),
        ConstantToken::new(SESSION_TOKEN.to_vec()),
        clock,
    )
    .with_idle(idle)
    .with_timeout(duration.saturating_mul(10).saturating_add(LIVENESS_HEADROOM));

    // Reads taken during CONSTRUCTION (the liveness seed + the timeout re-seed) are not duty cycles, and
    // the gaps between them are not duty-loop gaps either — so the max-gap tracker is reset here, at the
    // moment the loop actually starts.
    let reads_before = reads.get();
    max_read_gap_ns.set(0);
    node.run(&stop);
    let wall = started.elapsed();

    // The silent peer outlived the loop it was there to keep honest.
    drop(silent_client);

    let wall_ns = wall.as_nanos().min(u128::from(u64::MAX)) as u64;
    let clock_reads = reads.get().saturating_sub(reads_before);
    let iterations = clock_reads.saturating_mul(CLOCK_REFRESH_CYCLES);
    // Integer arithmetic throughout (u128 intermediates, so a fast loop cannot overflow the product).
    let iterations_per_sec = if wall_ns == 0 {
        0
    } else {
        (u128::from(iterations) * 1_000_000_000 / u128::from(wall_ns)).min(u128::from(u64::MAX)) as u64
    };
    // NEVER `unwrap_or(0)`. A zero here would publish "one duty-loop iteration costs zero nanoseconds" on
    // an otherwise-valid artifact — the identical lie this module refuses for `cpu_cycle_cost_ns`, and the
    // exact shape of CLAUDE.md rule 5. There is no honest number when the rate rounds to zero, so there is
    // no number: `None`, and the run is marked INVALID below so the gate refuses it.
    let cycle_cost_ns = 1_000_000_000u64.checked_div(iterations_per_sec);

    // The ways a run can be worthless, each NAMED. A truncated run is the dangerous one: its cycle_cost
    // looks EXACTLY like a healthy cell's (the rate divides by real elapsed time), so nothing about the
    // number gives it away — only this check does.
    let duration_ns = duration.as_nanos().min(u128::from(u64::MAX)) as u64;
    let invalid_reason = if iterations == 0 {
        Some(format!(
            "no cadence sample completed in {wall_ns} ns: the duty loop never reached one \
             CLOCK_REFRESH_CYCLES window, so there is no cycle_cost to report"
        ))
    } else if cycle_cost_ns.is_none() {
        Some(format!(
            "the iteration rate rounds to ZERO ({iterations} iterations in {wall_ns} ns), so there is no \
             cycle_cost to divide out. Reporting 0 ns/iteration would be a fabricated number on a run that \
             measured nothing usable"
        ))
    } else if wall_ns < duration_ns {
        Some(format!(
            "self-truncated: wall_ns {wall_ns} is short of the requested duration ({duration_ns} ns). The \
             duty loop stopped before its window closed — a cycle_cost derived from a window we did not \
             measure is not evidence, however plausible the number looks"
        ))
    } else {
        None
    };

    Ok(CadenceReport {
        valid: invalid_reason.is_none(),
        invalid_reason,
        max_read_gap_ns: max_read_gap_ns.get(),
        wall_ns,
        clock_reads,
        iterations,
        iterations_per_sec,
        cycle_cost_ns,
    })
}
