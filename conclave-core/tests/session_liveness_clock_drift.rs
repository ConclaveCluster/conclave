//! L3.1b — the CO-EQUAL drift oracle (SPEC §6; L3.1b design §11), STRUCTURAL form. L3.1b reuses the
//! committed `session-tcp-rt` baseline with NO new D10 recording (operator directive), so the drift
//! oracle is not a new tail-percentile benchmark but a hard STRUCTURAL proof that the added liveness
//! work is OFF the measured command path: under a saturated, pipelined command burst the node reads the
//! REAL clock FAR fewer times than it processes commands — proving there is NO per-command clock read
//! (a syscall/vDSO call a batch/cache avoids, forbidden-pattern-2/6) on the measured path, so the reused
//! baseline stays honest.
//!
//! The mechanism (design §5/§11, Aeron's CachedNanoClock): the hot loop reads a CACHED `u64` and samples
//! the real clock only on a bounded cadence (`CLOCK_REFRESH_CYCLES`) or when idle. This test injects a
//! `Clock` that COUNTS `now_nanos()` calls; a writer thread pipelines a large command burst while a
//! reader thread drains the responses (so the node's ingress is saturated — work>0 nearly every cycle,
//! the busy cadence, not the idle cadence); the clock-read count accrued WHILE the burst is in flight
//! must be `≪ commands`. A naive per-command (or per-cycle-with-work) clock read accrues `≥ commands` and
//! FAILS. This is the co-equal oracle the implementer may not weaken.
//!
//! SECOND ARM (L3.1b-002, the MEASURED-regime wire-level oracle): the saturated burst above runs under
//! `backoff` idle with ~0 inter-command gap — a DIFFERENT regime from the committed `session-tcp-rt`
//! baseline, which is a SYNCHRONOUS ping-pong under `BusySpin` at the 10k/50k open-loop rates (a genuine
//! idle gap between commands). A per-command clock read that only fires AFTER an idle gap is INVISIBLE to
//! the saturated arm yet present in the measured regime (the drift reviewer measured the round-1 defect at
//! ~1.0 reads/command at a ~100µs gap while the saturated arm saw ~0.001/command). The second test
//! therefore drives a ping-pong under `BusySpin` with a ~100µs idle gap (the 10k rate) IN THE REGIME THE
//! BASELINE WAS RECORDED, and proves the per-command-read invariant with a BOX-INDEPENDENT DIFFERENTIAL.
//!
//! Why a differential (DEBT-5 resolved): the node's correct clock-read count in this regime is
//! CADENCE-denominated — the real clock is sampled once per `CLOCK_REFRESH_CYCLES` duty cycles, and the
//! number of cycles that fit into the test's fixed idle gaps scales with the box's per-cycle speed. So a
//! FIXED, COMMAND-denominated budget (the original `reads < commands/2`) could false-FAIL a CORRECT run on
//! a box materially faster per cycle. The fix CANCELS that box term algebraically: run TWO windows over the
//! SAME wall-duration `T` — window A with N commands one `PACING_GAP` apart, window B with N/2 commands at
//! DOUBLE the gap (so B spans the same `T`) — so the cadence reads (a function of `T`, identical in both)
//! SUBTRACT OUT. What survives `reads_A − reads_B` is purely the per-command term: correct code gives a
//! SMALL residual ≪ N/4 (two near-cancelling effects — window A's larger command count gives it a bit more
//! total wall-time ⇒ a few more cadence reads, while window B's higher idle-spin fraction gives it a higher
//! read RATE; measured ≈ +29–213 across 38 samples on the dev box, isolated AND under 6-spinner load, vs the
//! N/4 = 1000 ceiling — and box-STABLE because it is a round-trip-to-poll work ratio, not an absolute count),
//! while a per-command read adds a decisive ≈ +N/2 that no box speed cancels. Asserting `reads_A − reads_B < N/4` is therefore
//! box-independent to first order — the DOMINANT box-scaling term (the unbounded 1/c_idle cadence-over-pacing
//! term) cancels, leaving only a box-STABLE ratio residual (ρ=RTT/c_idle), ~5.6× from the false-FAIL corner
//! **for a CLEAN pair** — but do NOT read that 5.6× as this oracle's headroom: post-DEBT-6 the BINDING route
//! is a maximally-admitted DISTURBED pair, which false-FAILs at `c_idle < ~223ns` at ANY ρ, i.e. **~1.63× on
//! this box** (see `STARVATION_WINDOW_NUMER` / DEBT-7). The pair carries an AC7-style validity guard with TWO
//! wall-time-only conditions (`admit_pair`) — SUSTAINED (neither window absolutely starved, which caps ρ) and,
//! since DEBT-6, COMPARABLE (`0 ≤ T_A − T_B ≤ 2.5 × [(T_B − paced_B) + PACING_GAP]`, i.e. 2.5× window B's OWN
//! measured round-trip time — a direct bound on the residual's sole driver, the A/B wall-time skew; the two
//! windows are systematically ~50–60ms apart because A runs 2× the round-trips, and only EXCESS skew is
//! disturbance). A pair failing either is RUN-INVALID-skipped, never false-FAILed. Both conditions read only
//! WALL-TIMES, so a per-command clock read cannot move them: **a skip can never hide a defect of this class**
//! (scope — and the one class it could not catch — in `admit_pair`'s docs).
//! The always-on box-independent backstop remains the deterministic single-thread oracle
//! `liveness_stale_anchor::a_command_cycle_reads_no_clock_and_the_clock_cadence_stays_bounded` (a
//! `Cell`-clock, no sockets/threads, that CANNOT flake and asserts the invariant on EVERY run). This arm
//! makes the reuse of `session-tcp-rt` honest in the recorded regime.
//!
//! INTENDED RED until Step 3. Asserts on an injected-clock read COUNT (a wire-external observable of the
//! node's syscall behavior) and on wire responses — never a node internal field.

#[path = "session_wire/mod.rs"]
mod wire;

use std::io::{Read, Write};
use std::net::TcpStream;
use std::time::{Duration, Instant};

use conclave_core::idle::IdleStrategy;
use conclave_core::liveness::CLOCK_REFRESH_CYCLES;

use wire::{
    FRAME_VERSION, REASON_OPEN, TYP_SESSION_EVENT, TYP_SESSION_RESPONSE, add_cmd, command_payload, frame,
    start_split_counting,
};

/// Commands in the pipelined burst — large so `burst / CLOCK_REFRESH_CYCLES` (the expected correct
/// number of real clock reads during the burst) is tiny relative to the burst, giving the assertion a
/// wide, non-flaky margin. Matched to the back-pressure burst so the pipeline is genuinely saturated.
const BURST: u64 = 50_000;

/// Log capacity sized to hold the whole burst's appends with headroom (the L2 log never wraps).
const LOG_CAPACITY: usize = 8 * 1024 * 1024;

/// The structural budget: real clock reads accrued DURING the burst must be below a quarter of the
/// command count. A correct cached-clock impl accrues `≈ burst / CLOCK_REFRESH_CYCLES` (design pins
/// `CLOCK_REFRESH_CYCLES = 1024`, so ≈ 49) plus a handful of idle-cadence reads (bounded by the injected
/// `backoff` idle strategy, which parks rather than spinning the count up). A naive per-command clock
/// read accrues `≥ BURST` — 4× above this ceiling — and FAILS. The wide margin (≈ 49 expected vs a 12 500
/// ceiling) is why this is a hard, non-flaky structural oracle rather than a fragile exact count.
const MAX_CLOCK_READS_DURING_BURST: u64 = BURST / 4;

/// A timeout far above the counting clock's fixed reported value, so the node never times out mid-burst
/// (the subject is the READ COUNT, not the timeout).
const NO_TIMEOUT: Duration = Duration::from_secs(3600);

/// Commands in WINDOW A of the box-independent differential (design §2) — the full-rate arm of the
/// SYNCHRONOUS ping-pong that reproduces the MEASURED `session-tcp-rt` regime (design §11, L3.1b-002): `N`
/// commands one `PACING_GAP` apart, spanning the target wall-duration `T ≈ N · PACING_GAP`. Large enough
/// that the per-command-read defect's `+N/2` differential stands well clear of the `N/4` ceiling; small
/// enough that each window is well under a second.
const PINGPONG_COMMANDS: u64 = 4_000;

/// Commands in WINDOW B: HALF of window A's. Run at DOUBLE the gap (`2 · PACING_GAP`), window B spans the
/// SAME wall-duration `T` as window A (`(N/2) · 2·PACING_GAP = N · PACING_GAP = T`). Holding `T` fixed while
/// halving the command count is what makes the wall-time-driven cadence reads identical in both windows so
/// they CANCEL in the `reads_A − reads_B` differential — leaving only the per-command term the oracle tests.
const PINGPONG_COMMANDS_B: u64 = PINGPONG_COMMANDS / 2;

/// Window A's inter-command idle gap: ~one 10k-offered-rate period (100µs), the rate the committed
/// `session-tcp-rt` baseline was recorded at under `BusySpin` (the drift reviewer measured the round-1
/// quiet-transition defect at ~1.0 clock reads/command at this gap). Window B doubles it (`2 · PACING_GAP`)
/// to span the SAME wall-duration `T` with half the commands. This is PACING to reproduce the open-loop
/// regime — NOT synchronization (the blocking response read is the sync barrier). Applied via a precise
/// spin-wait (`pace`), never `thread::sleep`, so a coarse OS timer cannot overshoot the gap and inflate a
/// window's wall-time (which would break the `T_A ≈ T_B` premise the differential's cancellation rests on).
const PACING_GAP: Duration = Duration::from_micros(100);

/// The box-independent differential ceiling (design §2). The two windows are paced to the SAME wall-duration
/// `T`, so the correct code's clock reads — CADENCE-denominated, a function of `T` and NOT of command count
/// (design §5: the real clock is sampled once per `CLOCK_REFRESH_CYCLES`=1024 duty cycles; a COMMAND uses
/// the CACHED value with NO read) — are equal in both windows and CANCEL in `reads_A − reads_B`. That
/// cancellation removes the LOAD- and BOX-sensitive term entirely (`≈ T / (cycle_cost · CLOCK_REFRESH_CYCLES)`
/// scales with the box's per-cycle speed, but appears in BOTH windows), which is exactly the fixed-budget
/// fragility DEBT-5 recorded. What survives the subtraction is purely the per-command term: a per-command
/// clock read adds `N` reads to window A and `N/2` to window B ⇒ `reads_A − reads_B ≈ +N/2`, while correct
/// cadence-only code gives a SMALL residual ≪ N/4 — near zero, box-STABLE (it is a round-trip-to-poll work
/// ratio, `≈ (N/2)·ρ/1024` for `ρ` = duty-loop iterations per command round-trip, which scales with neither
/// box speed nor an absolute count), measured ≈ +100–260 (isolated & lightly-loaded) on the dev box. The ceiling is set at `N/4`, cleanly
/// between the two: a per-command defect (`+N/2` = 2000) FAILS, correct code (a small residual ≪ 1000)
/// PASSES, and — the point of the fix — there is NO absolute, command-denominated budget left to
/// false-FAIL a faster-per-cycle box.
/// L3.1b reuses the byte-identical committed `session-tcp-rt.json` baseline with NO new recording, so the
/// baseline REUSE is honest, and this differential now proves it box-independently in the recorded regime.
const DIFFERENTIAL_CLOCK_READ_CEILING: u64 = PINGPONG_COMMANDS / 4;

/// How many times the paced ping-pong window PAIR (window A then window B) is ATTEMPTED to obtain a
/// representative (non-starved) sample pair of the measured 10k regime before this arm declares the box
/// environmentally oversubscribed and skips — the SAME discipline the floor harness applies at AC7: an
/// unsustainable measurement is `RUN INVALID`,
/// excluded, NEVER a FAIL (gating on placement/oversubscription noise would violate the D10 reproducibility
/// bar). An environmental skip here leaves the per-command-read invariant fully proven this run anyway: the
/// always-on deterministic sibling oracle
/// (`liveness_stale_anchor::a_command_cycle_reads_no_clock_and_the_clock_cadence_stays_bounded`, a
/// single-thread `Cell`-clock with zero sockets/threads that CANNOT flake) asserts it on EVERY run.
const PINGPONG_ATTEMPTS: u32 = 3;

/// The rational multiple (`_NUMER`/`_DENOM` = 1.8×) of the intended window duration past which a ping-pong
/// window is treated as STARVED and excluded. This is the ABSOLUTE-SLOWNESS cap, and it is NOT (any longer)
/// the cross-window comparability bound — that is `COMPARABILITY_*` below, and the two do DIFFERENT jobs.
///
/// ITS JOB (do not delete it as redundant): it bounds each window's absolute stretch. A window is
/// `commands · RTT + (commands−1) · gap`, so `T_A ≤ 1.8 × 400ms = 720ms` ⇒ `4000 · RTT ≤ 320ms` ⇒
/// **`RTT ≤ 80µs`**. Two things follow, and only this ceiling delivers either:
///
///  * It caps the box ratio `ρ = RTT/cycle_cost` that a CLEAN pair's residual scales with (`≈ (N/2)·ρ/1024`).
///    The 80µs above is precisely the upper edge of the "`RTT` in a ~51–80µs band" corner the DEBT-5 drift
///    review derived its `ρ > 512` false-FAIL from — that corner analysis PRESUMES this cap.
///  * It is the ONLY guard that sees a UNIFORMLY slow client: both windows stretch equally, so the pair stays
///    symmetric and the comparability bound below is blind to it BY DESIGN.
///
/// **BUT `ρ > 512` IS NO LONGER THE BINDING FALSE-FAIL ROUTE** (Step-4.5 FIND-DEBT6-R2-002 — do not let the
/// ρ figure reassure you the way "2.1×" did). `ρ > 512` was derived for a pair whose skew is the SYSTEMATIC
/// one. A maximally-admitted DISTURBED pair carries the joint-region worst skew of ~228.8ms (see
/// `COMPARABILITY_NUMER`), whose residual is `skew/(cycle_cost·1024)` — so it false-FAILs whenever
/// **`cycle_cost < ~223ns`, at ANY `ρ`.** That skew is JITTER-driven, not RTT-driven, so a fast box with a
/// FAST RTT (i.e. a LOW ρ) is just as exposed. Post-DEBT-6 the operative corner is an absolute cycle-cost
/// threshold (~1.6× faster per duty cycle than this box's ~363ns), not a ρ band.
///
/// DEBT-7 RESOLVED at L3.C-4 (D16 container data): the value is ratified UNCHANGED. The false-FAIL line
/// re-derives from the three constants to **223 ns** (`the_debt7_false_fail_line_derivation_pins_the_canary_margin`),
/// and the FASTEST legitimate box the D16 campaign measured is `runc` `cpu:max` at **320 ns/cycle** (ENVELOPE
/// §1d / `d16-floorlogs`, N=3×M=3) — **1.43× above the line** at the worst-admitted corner, and ~3.8× in
/// practice (the actually-observed residual ≈ +100–260 vs the N/4 = 1000 ceiling). TIGHTENING STARVATION to
/// 8/5 (1.6×) was REJECTED on SLOW-RTT COVERAGE — the ceiling's SECOND job: a clean pair is skipped once
/// `4000 · RTT` eats its headroom, so 1.8× admits `RTT ≤ 80 µs` (720 ms cap − ~400 ms paced ⇒ 4000·RTT ≤
/// 320 ms) but 1.6× admits only `RTT ≤ 60 µs` (640 ms − ~400 ms ⇒ ≤ 240 ms). gVisor's userspace netstack
/// inflates RTT — MEASURED in §1d (min TCP RTT 46 µs vs runc 10 µs, a 16–67× tail) — so a 60 µs ceiling would
/// risk a PERMANENT skip in the gVisor container venue, repeating DEBT-5's original sin of calibrating a
/// constant on ONE box. (NOT rejected on dev-box jitter grounds: FIND-DEBT6-R2-001 RETRACTED that argument — it
/// rested on a contaminated `T_A ≈ 656 ms` dev-box measurement, ENVELOPE §1f, which "provably fails the D10
/// bar" and must NOT set a constant.) A runtime fast-box canary
/// (`CANARY_THRESHOLD_NS`) skips a box measured below the validated envelope rather than trusting a FAIL there.
/// gVisor IDENTITY: this oracle reads WALL-clock and paces with wall-time ONLY — it never touches the
/// per-thread CPU clock, so gVisor's 9/9-absent `cpu_cycle_cost_ns` cannot affect it; and gVisor's RTT
/// inflation (§1d min TCP RTT 46 µs vs 10 µs) pushes each window toward the 80 µs `sustained` cap, so this arm
/// is EXPECTED to starvation-skip under gVisor — a designed, safe-direction exclusion the deterministic
/// sibling backstops.
const STARVATION_WINDOW_NUMER: u32 = 9;
const STARVATION_WINDOW_DENOM: u32 = 5;

/// The dimensionless multiple (`_NUMER`/`_DENOM` = 2.5×) of the window pair's own EXPECTED wall-time
/// asymmetry past which the pair is treated as NOT COMPARABLE and excluded — the direct bound on the
/// differential's actual driver (DEBT-6).
///
/// WHY (the DEBT-6 defect): the residual that survives the differential is `≈ (T_A − T_B) / (cycle_cost ·
/// 1024)` — it is driven by `T_A − T_B` and by nothing else. But the guard used to check each window against
/// `STARVATION_WINDOW_*` INDEPENDENTLY, which never bounds their DIFFERENCE: a pair at `T_A = 720ms` (right
/// at the ceiling) and `T_B = 460ms` (perfectly clean) passed, giving a `T_A − T_B = 260ms` skew against a
/// ~60ms systematic expectation. Worse, the old guard's WORST admitted skew was `720 − paced_B` = **320ms**,
/// whose residual lands *at* the `N/4` = 1000 ceiling — a REACHABLE false FAIL, not merely a thin margin.
/// That is a latent flake of exactly DEBT-5's class, one level down.
///
/// THE BOUND: window A performs exactly TWICE window B's round-trips (`N` vs `N/2`) over the SAME paced `T`,
/// so on a comparable pair A must exceed B by ~the round-trip time B itself spent — and by nothing more:
///
/// ```text
///     0  ≤  T_A − T_B  ≤  2.5 × [ (T_B − paced_B) + PACING_GAP ]
///                            └──────── window B's OWN measured round-trip time ────────┘
/// ```
///
/// `(T_B − paced_B)` is `(N/2) · RTT` MEASURED on this box this run, so the bound self-calibrates and the
/// multiple stays a pure dimensionless ratio — no absolute, box-dependent constant is introduced (which is
/// what DEBT-6 flagged as the risk of a hasty fix, and is why the pre-DEBT-5 fixed budget was fragile).
///
/// TIMING-ONLY, NEVER READ-DERIVED — the load-bearing property. It is tempting to bound the residual
/// directly in its own units (`(T_A − T_B) × reads_B / T_B`). That would be WRONG: a per-command clock read
/// INFLATES `reads_B / T_B` (~2.7× — the defect's `N/2` reads swamp the cadence reads), so a defective run
/// could push its OWN pair past the guard and be SKIPPED instead of FAILED — the guard would hide the very
/// defect it screens for. Every quantity here is a WALL-TIME, and a vDSO clock read (~25ns) is ~0.1% of a
/// ~27µs round-trip, so no defect can measurably move any of them. The guard is therefore DEFECT-BLIND *for
/// this defect class*: a per-command clock read always lands inside the comparable region and always faces
/// the strict differential, so **a skip can never hide a per-command clock read.** (Scope, stated honestly: a
/// hypothetical per-command cost above ~53µs WOULD push `T_A` past the `sustained` ceiling and be skipped
/// rather than failed. That is ~2000× a vDSO read, would breach the drift gate on its own, and follows from
/// the pre-existing starvation ceiling rather than from this bound — but the blindness claim is about a clock
/// read, not about every conceivable defect.) Do not re-derive this guard from `reads`.
///
/// THE MULTIPLE (measured, not guessed — 38 samples across two reviewers on the dev box): the ratio
/// `(T_A − T_B) / expected` runs **0.79–1.45 isolated** and **0.08–1.33 under 6-spinner load** — load pushes
/// it DOWN, never up, because a descheduled client inflates window B's round-trip time (the denominator) at
/// least as much as the asymmetry. 2.5× sits **~1.7× above the worst observed**, so a representative pair is
/// not spuriously skipped (the Step-4 seat measured **20/20 strict path, zero exclusions**, isolated and
/// under load), while the 720/460ms pathology above (ratio **4.31**) is REJECTED.
///
/// WHAT THIS DOES *NOT* BUY — the honest worst case (Step-4 FIND P1-2; do not restate the nominal-point
/// number here, that was the original over-claim): `comparability_ceiling` is PROPORTIONAL to `round_trip_b`,
/// so it GROWS with `T_B` — the worst admitted pair is therefore NOT at the nominal `T_B`. Optimising over the
/// joint admissible region (`T_A ≤ 720ms`, `skew ≤ 2.5 × expected`) puts it at **`T_A` = 720ms / `T_B` =
/// 491ms ⇒ a 228.8ms skew** (~1.5× the nominal-point figure), i.e. a worst-admitted residual of ~550–710 vs
/// the 1000 ceiling: a **≈1.4–1.8× margin** (the spread is the box's cadence coefficient, 2.6–3.1 reads/ms).
/// Down from the old guard's REACHABLE false FAIL — a real fix — but not more than that.
///
/// WHY 2.5 AND NOT TIGHTER: tightening K DOES narrow the worst admitted skew (K = 1.5 ⇒ 228.8ms → 192.2ms,
/// margin 1.41× → 1.67×) — it is not a free lunch to leave it loose. It is rejected because the SKIP side
/// pays for it: K = 1.5 leaves only **1.03×** headroom over the 1.45 worst ratio actually observed, so
/// representative pairs would start being excluded and the oracle would stop asserting. A guard that skips is
/// worse than a thin-but-safe margin. The bulk of the remaining margin is the STARVATION CEILING's to give,
/// not this multiple's. DEBT-7 RESOLVED at L3.C-4 with K UNCHANGED — and the resolution DELIBERATELY does not
/// touch K: the D16 container cells never ran THIS oracle (a synchronous BusySpin ping-pong is not a matrix
/// cell), so K's basis stays the existing 38-sample dev-box measurement of `(T_A − T_B)/expected`. The
/// container campaign resolved the STARVATION corner (the cycle-cost envelope, `STARVATION_WINDOW_NUMER`),
/// which is ORTHOGONAL to K's A/B-skew ratio — borrowing container authority for K would be unfounded. See
/// `the_debt7_false_fail_line_derivation_pins_the_canary_margin`.
const COMPARABILITY_NUMER: u32 = 5;
const COMPARABILITY_DENOM: u32 = 2;

/// DEBT-7 RESOLVED (L3.C-4, by MEASUREMENT — not a constant change). The three guard constants above
/// (`STARVATION_WINDOW_*`, `COMPARABILITY_*`, and the `N/4` = `DIFFERENTIAL_CLOCK_READ_CEILING` residual
/// ceiling) jointly imply a per-duty-cycle FALSE-FAIL LINE: the `cycle_cost` below which the WORST pair the
/// admission guard admits drives a CORRECT node's cadence residual to the `N/4` ceiling. That line is
/// **223 ns** (re-derived from the constants by `the_debt7_false_fail_line_derivation_pins_the_canary_margin`
/// so it can never drift out from under this margin analysis). DEBT-7 asked whether a real (faster) box could
/// sit below it: the D16 container campaign's FASTEST legitimate box is `runc` `cpu:max`, measured at
/// **320 ns/cycle** (ENVELOPE §1d / `d16-floorlogs`, N=3×M=3) — **1.43× above the 223 ns line** — so the
/// deferral resolves with the constants UNCHANGED. Two mechanisms make the resolution durable rather than a
/// note: the derivation test (rule 7 — any future edit to the three constants re-derives the line and
/// re-checks the ordering below), and a runtime FAST-BOX CANARY that skips this arm on a box measured below
/// the validated envelope rather than trusting a FAIL there.
///
/// `CANARY_THRESHOLD_NS` (250) sits ABOVE the 223 ns line (a 27 ns guard band) and BELOW the 320 ns fastest
/// measured box, so it fires only on a box faster than anything the campaign observed. A fired canary is a
/// fail-safe SKIP: the always-on deterministic sibling
/// `liveness_stale_anchor::a_command_cycle_reads_no_clock_and_the_clock_cadence_stays_bounded` still binds
/// the per-command-read invariant on EVERY run regardless.
const CANARY_THRESHOLD_NS: u64 = 250;

/// The fastest legitimate per-duty-cycle cost the D16 container campaign measured — `runc` `cpu:max`, N=3×M=3
/// (ENVELOPE §1d / `d16-floorlogs`). 320 ns is 1.43× above the 223 ns false-FAIL line and above
/// `CANARY_THRESHOLD_NS`, so no legitimate box the campaign characterised trips the canary; the derivation
/// test pins `320 > 250 > 223` so a future constant change cannot silently invert that ordering.
const MEASURED_FASTEST_LEGITIMATE_CYCLE_COST_NS: u64 = 320;

/// Ordering (iii) of the DEBT-7 margin, as a COMPILE-TIME assertion (the file's `const _: () = assert!` idiom):
/// the fastest legitimate box measured must stay above the canary, so the canary excludes only the
/// sub-envelope regime. A pure-constant relationship, so it is checked at build time — any edit that inverts
/// it fails to COMPILE, stronger than a runtime check. Orderings (i) line ≈ 223 ns and (ii) canary > line
/// (both against the RUN-DERIVED line) live in `the_debt7_false_fail_line_derivation_pins_the_canary_margin`.
const _: () = assert!(
    MEASURED_FASTEST_LEGITIMATE_CYCLE_COST_NS > CANARY_THRESHOLD_NS,
    "DEBT-7 ENVELOPE INVERTED: the fastest measured legitimate box is not above CANARY_THRESHOLD_NS — the \
     canary would skip a box the D16 campaign proved legitimate. Re-derive the canary against the envelope."
);

/// The COMMAND-FREE settle over which the fast-box canary measures this box's idle duty-cycle cost. Long
/// enough to log a stable cadence-read count on the boxes the envelope covers (~269 reads at the dev box's
/// ~363 ns/cycle; ~305 at the 320 ns fastest-legit box; a gVisor cpu05 box at ~15 µs/cycle logs only ~6, and
/// slower boxes may log 0 — handled by the zero-reads guard, never a skip). ~100 ms is a non-cost against the
/// arm's multi-window run, and under `NO_TIMEOUT` the node cannot idle-timeout during it.
const CANARY_CALIBRATION: Duration = Duration::from_millis(100);

/// Read one complete frame from a raw stream, or `None` on EOF/timeout/error.
fn read_frame(stream: &mut TcpStream) -> Option<(u8, u8, Vec<u8>)> {
    let mut header = [0u8; 8];
    stream.read_exact(&mut header).ok()?;
    let len = i32::from_le_bytes([header[0], header[1], header[2], header[3]]);
    if len < 8 {
        return None;
    }
    let mut payload = vec![0u8; (len as usize) - 8];
    stream.read_exact(&mut payload).ok()?;
    Some((header[4], header[5], payload))
}

/// PROVES (SPEC §6 / L3.1b design §11, the STRUCTURAL drift oracle — no per-command clock read on the
/// measured path): under a saturated pipelined burst of `BURST` commands, the node reads the injected
/// real clock FAR fewer than `BURST` times (below `MAX_CLOCK_READS_DURING_BURST`), while still answering
/// every command — so the liveness work is off the measured command path and the reused `session-tcp-rt`
/// baseline stays valid.
///
/// ANTI-FAKE: the injected `CountingClock` counts every `now_nanos()` the node performs; the count is a
/// wire-EXTERNAL observable of the node's syscall behavior, not an internal field. The burst is
/// pipelined (a writer thread outruns the reader) so the node's ingress is saturated — `total_work > 0`
/// nearly every cycle — which is exactly the busy cadence where a correct cached-clock samples the real
/// clock only once per `CLOCK_REFRESH_CYCLES`. The reads accrued WHILE the burst is in flight (between
/// the first and last response) must stay under a quarter of the command count. A naive implementation
/// that reads the clock once per command (or once per cycle-with-work — the forbidden per-command
/// syscall) accrues `≥ BURST`, 4× above the ceiling, and FAILS. The `backoff` idle strategy bounds any
/// idle-cadence reads (it parks on sustained zero-work) so the count cannot be inflated by ambient
/// spinning. Every command is also answered exactly once with the correct running-sum value, so the low
/// clock-read count is not achieved by dropping work. This oracle is co-equal with the behavioral tests;
/// the implementer may not weaken it.
#[test]
fn the_node_reads_the_real_clock_far_fewer_times_than_commands_under_a_pipelined_burst() {
    let (mut client, _stopper, clock) =
        start_split_counting(wire::NODE_TOKEN, LOG_CAPACITY, NO_TIMEOUT, IdleStrategy::backoff());
    client
        .set_read_timeout(Some(Duration::from_secs(20)))
        .expect("client read timeout");

    // Handshake synchronously so the writer and reader share the assigned session_id.
    client
        .write_all(&frame(wire::TYP_SESSION_CONNECT, wire::NODE_TOKEN))
        .expect("send SESSION_CONNECT");
    let (version, typ, payload) = read_frame(&mut client).expect("node must answer the handshake with a SESSION_EVENT");
    assert_eq!(version, FRAME_VERSION, "event frame version");
    assert_eq!(typ, TYP_SESSION_EVENT, "handshake reply must be a SESSION_EVENT");
    assert_eq!(payload[8], REASON_OPEN, "the correct token must OPEN the session");
    let session_id = u64::from_le_bytes(payload[0..8].try_into().unwrap());
    assert_ne!(session_id, 0, "an OPEN session_id must be non-zero");

    // Writer thread: pipeline the whole burst back-to-back so the node's ingress stays saturated.
    let mut writer = client.try_clone().expect("clone client for the writer thread");
    let writer_handle = std::thread::spawn(move || -> u64 {
        let mut written = 0u64;
        for seq in 1..=BURST {
            let operand = (seq % 97) + 1; // varying → the response value is the order-sensitive running sum
            let f = frame(
                wire::TYP_SESSION_COMMAND,
                &command_payload(session_id, seq, add_cmd(operand)),
            );
            if writer.write_all(&f).is_err() {
                break;
            }
            written += 1;
        }
        let _ = writer.flush();
        written
    });

    // Reader (main thread): drain every response. Snapshot the clock-read count at the FIRST response
    // (the node is now mid-burst, busy) and at the LAST — so the measured window is dominated by the
    // saturated busy phase and excludes pre-burst / post-burst idle sampling.
    let mut reads_at_first = 0u64;
    let mut running: u64 = 0;
    for seq in 1..=BURST {
        running = running.wrapping_add((seq % 97) + 1);
        let (echoed, value) = read_frame(&mut client)
            .and_then(|(_v, t, p)| {
                if t != TYP_SESSION_RESPONSE || p.len() != 16 {
                    return None;
                }
                let echoed = u64::from_le_bytes(p[0..8].try_into().unwrap());
                let value = u64::from_le_bytes(p[8..16].try_into().unwrap());
                Some((echoed, value))
            })
            .unwrap_or_else(|| {
                panic!("expected a SESSION_RESPONSE for seq={seq} — the node dropped/closed under the burst")
            });
        assert_eq!(
            echoed, seq,
            "responses must arrive in order, one per command (seq {seq})"
        );
        assert_eq!(
            value, running,
            "response value for seq={seq} must be the running register sum {running} — the low clock-read \
             count must not be bought by skipping/duplicating apply work"
        );
        if seq == 1 {
            reads_at_first = clock.read_count();
        }
    }
    let reads_at_last = clock.read_count();

    let written = writer_handle.join().expect("writer thread must not panic");
    assert_eq!(
        written, BURST,
        "the writer must have delivered ALL {BURST} commands (the pipeline was saturated)"
    );

    // The clock is a real, live production source: the node seeds liveness from it at construction and
    // samples it on the duty loop, so it must have been read at least once.
    assert!(
        reads_at_last >= 1,
        "the node must actually READ the injected clock (seed at construction + duty-loop sampling) — a \
         zero count means the clock/liveness duty is not wired at all"
    );

    // THE STRUCTURAL BUDGET: reads accrued during the saturated burst must be ≪ commands.
    let reads_during_burst = reads_at_last - reads_at_first;
    assert!(
        reads_during_burst < MAX_CLOCK_READS_DURING_BURST,
        "STRUCTURAL DRIFT: the node read the real clock {reads_during_burst} times while processing \
         {BURST} pipelined commands — it must stay below {MAX_CLOCK_READS_DURING_BURST} (≈ \
         BURST/CLOCK_REFRESH_CYCLES). A per-command clock read accrues ≥ {BURST} and fails here; a \
         per-command syscall on the measured path invalidates the reused session-tcp-rt baseline (design §11)"
    );
}

/// Precise spin-wait of `dur` on the CLIENT thread to PACE the next command — reproducing the open-loop
/// offered-rate idle gap the `session-tcp-rt` baseline was recorded under (a genuine ~100µs node idle
/// between commands, the 10k rate). This is PACING, not synchronization: the real sync barrier is the
/// blocking `read_exact` of each response. A spin-wait — never `thread::sleep` — so the gap is PRECISE; a
/// coarse-timer sleep can overshoot to ~1ms, which would inflate the node's per-gap cadence reads and make
/// the CORRECT (cadence-only) code spuriously exceed the budget.
fn pace(dur: Duration) {
    let deadline = Instant::now() + dur;
    while Instant::now() < deadline {
        std::hint::spin_loop();
    }
}

/// This box's idle duty-cycle cost (ns), inferred from a COMMAND-FREE cadence-read settle: the node idles on
/// BusySpin firing the cadence once per [`CLOCK_REFRESH_CYCLES`], so `calibration / (idle_reads ·
/// CLOCK_REFRESH_CYCLES)` is the per-duty-cycle nanoseconds — the SAME idle-spin cost the DEBT-7 false-FAIL
/// residual is denominated in (the residual accrues during the A/B skew, which is idle-spin wall-time).
///
/// `None` when `idle_reads == 0`: a box too slow to log even one cadence read in the settle has an UNBOUNDED
/// (immeasurably large) cost, which must NEVER become a fast-box skip — slow is SAFE on the differential (the
/// starvation ceiling is slowness's guard, and a slow box moves the residual AWAY from the ceiling). It is
/// also the only guard against a divide-by-zero.
///
/// DEFECT-BLIND — the point of the (B) command-free form (DEBT-7): a per-COMMAND clock-read defect adds reads
/// only while a command is in flight, so it cannot inflate this command-free settle. The canary therefore
/// keeps the `admit_pair` timing-only discipline — a defective node cannot deflate its own cost below the
/// threshold and self-skip, so **the ping-pong still FAILS a per-command defect** (proven by
/// `a_per_command_read_defect_neither_trips_the_canary_nor_escapes_the_strict_differential`).
///
/// RESIDUE (honest scope): this is blind to a per-CYCLE (unconditional, every-duty-cycle) clock read — that
/// class inflates the IDLE reads too and WOULD deflate this apparent cost toward a false skip. It is not a
/// hole: the deterministic sibling `a_command_cycle_reads_no_clock_and_the_clock_cadence_stays_bounded` asserts
/// the per-cycle cadence bound (`reads ≤ CYCLES/256`) on EVERY run, so a per-cycle read is caught there
/// regardless of this arm.
fn idle_cycle_cost_ns(idle_reads: u64, calibration: Duration) -> Option<u64> {
    (idle_reads > 0).then(|| calibration.as_nanos() as u64 / (idle_reads * CLOCK_REFRESH_CYCLES))
}

/// Run ONE paced synchronous `BusySpin` ping-pong window of `commands` commands, each `gap` apart, over
/// `client`, CONTINUING the session's monotonic `seq` and running register sum (the node fail-closes a
/// non-monotonic `seq`, so a subsequent window — window B, or a retried pair — EXTENDS the same command
/// stream; it is never reset to `seq = 1`). Every response is checked to be the order-sensitive running
/// register sum, so a low clock-read count can never be bought by dropping / duplicating / reordering apply
/// work. Returns the injected real-clock reads the node accrued DURING the window (bracketed
/// first-response..last-response, excluding pre/post-window idle sampling — the same bracketing the
/// saturated arm uses) and the window's wall-clock duration.
///
/// The two windows of the differential call this with `(N, PACING_GAP)` and `(N/2, 2·PACING_GAP)`, so both
/// span the SAME paced wall-duration `T`. The returned duration is the STARVATION observable: a
/// representative window lands near its intended open-loop pacing time `T`, while a window whose CLIENT
/// thread was descheduled runs many multiples of it (the caller excludes such a window as an AC7-style
/// unsustainable sample — never a FAIL). Both windows are the same `T`, so the node's wall-time-driven
/// cadence reads are equal in both and cancel in the caller's `reads_A − reads_B` differential.
fn run_pingpong_window(
    client: &mut TcpStream,
    clock: &wire::CountingClock,
    session_id: u64,
    seq: &mut u64,
    running: &mut u64,
    commands: u64,
    gap: Duration,
) -> (u64, Duration) {
    let mut reads_at_first = 0u64;
    let window_start = Instant::now();
    for i in 1..=commands {
        *seq += 1;
        let operand = (*seq % 97) + 1; // varying → the response value is the order-sensitive running sum
        *running = running.wrapping_add(operand);

        client
            .write_all(&frame(
                wire::TYP_SESSION_COMMAND,
                &command_payload(session_id, *seq, add_cmd(operand)),
            ))
            .unwrap_or_else(|e| panic!("send command seq={}: {e}", *seq));

        // SYNC BARRIER: block on this command's response before pacing the next one (this blocking read —
        // NOT the pace below — is the synchronization).
        let (echoed, value) = read_frame(client)
            .and_then(|(_v, t, p)| {
                if t != TYP_SESSION_RESPONSE || p.len() != 16 {
                    return None;
                }
                let echoed = u64::from_le_bytes(p[0..8].try_into().unwrap());
                let value = u64::from_le_bytes(p[8..16].try_into().unwrap());
                Some((echoed, value))
            })
            .unwrap_or_else(|| {
                panic!(
                    "expected a SESSION_RESPONSE for seq={} — the node dropped/closed under the ping-pong",
                    *seq
                )
            });
        assert_eq!(
            echoed, *seq,
            "ping-pong responses must arrive one-per-command in order (seq {})",
            *seq
        );
        assert_eq!(
            value, *running,
            "response value for seq={} must be the running register sum {} — the low clock-read count must \
             not be bought by skipping/duplicating/reordering apply work",
            *seq, *running
        );

        if i == 1 {
            reads_at_first = clock.read_count();
        }
        // PACE (not sync): let the node GENUINELY IDLE one open-loop period (`gap`) before the next command,
        // so it accrues a real idle gap like the recorded open-loop regime. No pace after the final command
        // — the window closes at the last response.
        if i < commands {
            pace(gap);
        }
    }
    let reads_during_window = clock.read_count().saturating_sub(reads_at_first);
    (reads_during_window, window_start.elapsed())
}

/// The admission verdict for ONE differential window pair, and the two conditions behind it.
#[derive(Clone, Copy)]
struct PairAdmission {
    /// Neither window is ABSOLUTELY starved (each ≤ `starvation_ceiling`). Caps each window's stretch, and
    /// with it `ρ = RTT/cycle_cost` — the box ratio the residual scales with. Blind to a UNIFORMLY slow
    /// client (which inflates both windows equally and so leaves the pair symmetric).
    sustained: bool,
    /// The A/B wall-time skew is the EXPECTED one: `0 ≤ T_A − T_B ≤ 2.5 × expected_skew` (DEBT-6). Bounds the
    /// residual's SOLE driver. Blind to a symmetric stretch (correctly — a symmetric stretch cancels).
    comparable: bool,
    skew: Duration,
    expected_skew: Duration,
    comparability_ceiling: Duration,
}

impl PairAdmission {
    /// A pair feeds the strict differential only if BOTH conditions hold — they bound different pathologies
    /// (absolute stretch vs. asymmetry) and neither subsumes the other.
    fn valid(&self) -> bool {
        self.sustained && self.comparable
    }
}

/// Decide whether a window pair is a VALID sample of the differential — a PURE function of WALL-TIMES, which
/// is the property the whole guard rests on.
///
/// DEFECT-BLIND BY CONSTRUCTION (for the clock-read class): it never sees `reads` — the signature takes only
/// `Duration`s. A per-command clock read (~25ns vDSO) is ~0.1% of a ~27µs round-trip, so a defective node
/// cannot measurably move any input here. It therefore always lands in the admitted region and always faces
/// the strict assertion — **an environmental skip can never hide a per-command clock read.** Stronger still
/// (Step-4 seat): a per-command cost `c` inflates `skew` by `(N/2)·c` AND `expected_skew` by `(N/2)·c` (since
/// `round_trip_b = T_B − paced_b` absorbs it), so the RATIO converges to 1.0 as `c` grows — the guard does not
/// merely ignore a per-command defect, it NEUTRALISES it. (Scope: a `c` above ~53µs would push `T_A` past the
/// `sustained` ceiling and be skipped rather than failed — 2000× a vDSO read, and a consequence of the
/// pre-existing ceiling, not of this bound.)
///
/// Deriving the guard from `reads` instead (e.g. bounding the residual directly as `skew × reads_B/T_B`)
/// would DESTROY that property: the defect's own `N/2` extra reads inflate `reads_B/T_B` ~2.7×, letting a
/// defective run push its own pair out of bounds and be SKIPPED rather than FAILED. Do not do it.
///
/// Being pure and wall-time-only also makes the guard deterministically testable with no node, socket, or
/// thread — see `the_admission_guard_rejects_the_debt6_asymmetric_pair`, which pins the exact pathology
/// DEBT-6 recorded.
fn admit_pair(
    window_a: Duration,
    window_b: Duration,
    paced_a: Duration,
    paced_b: Duration,
    starvation_ceiling: Duration,
) -> PairAdmission {
    let sustained = window_a <= starvation_ceiling && window_b <= starvation_ceiling;

    // Window B's OWN round-trip time, measured this run: its wall-time minus the time it spent PACING. Window
    // A performs exactly TWICE window B's round-trips, so a comparable A exceeds B by ~that same round-trip
    // time (plus the one-`PACING_GAP` difference in the two windows' pacing) — and by nothing more. Measuring
    // the expectation from the pair itself is what keeps the multiple a DIMENSIONLESS ratio: no absolute,
    // box-dependent constant is introduced (the fragility DEBT-5 removed and DEBT-6 warned against re-adding).
    let round_trip_b = window_b.saturating_sub(paced_b);
    let expected_skew = round_trip_b + paced_a.saturating_sub(paced_b);
    let comparability_ceiling = expected_skew * COMPARABILITY_NUMER / COMPARABILITY_DENOM;

    let skew = window_a.saturating_sub(window_b);
    // Two-sided ON PURPOSE. Upper: excess skew inflates the residual toward a false FAIL (DEBT-6). Lower
    // (`window_a >= window_b`): A does strictly MORE round-trip work, so a pair where B ran longer is
    // disturbed — and a sufficiently negative skew SHRINKS the differential, the one channel by which skew
    // could mask a defect. Bounding both ends closes it.
    let comparable = window_a >= window_b && skew <= comparability_ceiling;

    PairAdmission {
        sustained,
        comparable,
        skew,
        expected_skew,
        comparability_ceiling,
    }
}

/// PROVES (DEBT-6, the regression pin) that the pair-admission guard bounds the differential's ACTUAL driver
/// — the A/B wall-time skew — and not merely each window's absolute length.
///
/// Deterministic and box-independent: `admit_pair` is a pure function of wall-times, so this runs with no
/// node, socket, thread, or clock and CANNOT flake. It pins the exact pathology DEBT-6 recorded: a pair at
/// `T_A = 720ms` (right at the 1.8× starvation ceiling) and `T_B = 460ms` (perfectly clean) passes BOTH
/// independent per-window ceilings — the pre-DEBT-6 guard admitted it — yet its 260ms skew is ~4.3× the ~60ms
/// the pair itself predicts, which drives the residual to ≈650–810 reads against the `N/4` = 1000 ceiling.
/// (And this pair is not even the OLD guard's worst: that was a 320ms skew, whose residual lands *at* the
/// ceiling — a REACHABLE false FAIL. See `COMPARABILITY_NUMER` and the joint-region search below; never
/// characterise the old guard by this single pair's margin.) The comparability bound must REJECT it while
/// still admitting the real pairs measured on this box (~500/450ms, skew ~50–60ms).
#[test]
fn the_admission_guard_rejects_the_debt6_asymmetric_pair() {
    let gap_b = PACING_GAP * 2;
    let intended = PACING_GAP * (PINGPONG_COMMANDS as u32);
    let ceiling = intended * STARVATION_WINDOW_NUMER / STARVATION_WINDOW_DENOM;
    let paced_a = PACING_GAP * (PINGPONG_COMMANDS as u32 - 1);
    let paced_b = gap_b * (PINGPONG_COMMANDS_B as u32 - 1);
    let admit = |a: Duration, b: Duration| admit_pair(a, b, paced_a, paced_b, ceiling);

    assert_eq!(ceiling, Duration::from_millis(720), "the 1.8× starvation ceiling");

    // A REAL pair, as measured on the dev box (window A ~2× window B's round-trips ⇒ a ~50ms systematic
    // skew). Must be ADMITTED — the fix must not turn the oracle into a permanent skip.
    let real = admit(Duration::from_micros(501_012), Duration::from_micros(448_206));
    assert!(
        real.valid(),
        "a REPRESENTATIVE pair measured on this box must still reach the strict differential — skew {:?} vs \
         expected {:?} (ceiling {:?}); if this fails the oracle has been silently disabled",
        real.skew,
        real.expected_skew,
        real.comparability_ceiling
    );

    // THE DEBT-6 PATHOLOGY: window A stretched to the starvation ceiling while window B stayed clean. Both
    // windows individually satisfy the old per-window check — `sustained` is TRUE — yet the pair is NOT a
    // valid differential sample, because the skew the residual scales with is ~4.3× its expectation.
    let pathological = admit(Duration::from_millis(720), Duration::from_millis(460));
    assert!(
        pathological.sustained,
        "PREMISE of DEBT-6: both windows clear the per-window starvation ceiling — which is exactly why the \
         OLD guard admitted this pair. If this is false the test no longer pins the recorded defect."
    );
    assert!(
        !pathological.comparable,
        "DEBT-6 REGRESSION: a 720ms/460ms pair has a {:?} skew against a {:?} expectation (~4.3×), driving \
         the residual to ≈650–810 reads vs the N/4 = 1000 ceiling (at this box's 2.6–3.1 reads/ms cadence). \
         The comparability bound ({:?}) must REJECT it. NB: do not read a margin for the GUARD off this one \
         pair — the guard's worst case is found over the joint region (see the grid search below), and the \
         OLD guard's worst was a 320ms skew whose residual lands AT the ceiling.",
        pathological.skew, pathological.expected_skew, pathological.comparability_ceiling
    );
    assert!(
        !pathological.valid(),
        "an incomparable pair must never feed the strict differential"
    );

    // DIRECTION: window B longer than window A is disturbed (A does strictly more round-trip work), and a
    // negative skew shrinks the differential — the only channel by which skew could MASK a defect.
    let reversed = admit(Duration::from_millis(450), Duration::from_millis(520));
    assert!(
        !reversed.comparable,
        "a pair where window B ran LONGER than window A must be rejected"
    );

    // SYMMETRIC STRETCH: both windows slowed by the same absolute amount. The skew is untouched, so the
    // cadence terms still cancel and the pair stays COMPARABLE — but it is caught by `sustained`, which is
    // the condition that exists for exactly this (a uniformly slow client inflates RTT and hence ρ). This
    // pins the two conditions as COMPLEMENTS: neither alone covers both pathologies.
    let uniformly_slow = admit(Duration::from_millis(1_200), Duration::from_millis(1_140));
    assert!(
        uniformly_slow.comparable,
        "a symmetric stretch leaves the skew (and so the cadence cancellation) intact — comparability is \
         blind to it BY DESIGN"
    );
    assert!(
        !uniformly_slow.sustained,
        "…so `sustained` must be the condition that catches it — removing the per-window ceilings as \
         redundant would reopen the uniformly-slow-client hole and invalidate the ρ ≤ 512 corner derivation"
    );
    assert!(!uniformly_slow.valid());

    // THE JOINT-REGION BOUND (Step-4 FIND P1-2 — the pin on the mistake this fix originally made). The
    // comparability ceiling is PROPORTIONAL to `round_trip_b`, so it GROWS with `T_B`: the worst admitted skew
    // is NOT the ceiling evaluated at a nominal `T_B`. It must be found by optimising over the WHOLE
    // admissible region, or the margin is over-claimed — which is the very error class DEBT-6 exists to fix,
    // committed one level down. Grid-search the region and pin the true worst case so no future edit to
    // COMPARABILITY_* or STARVATION_WINDOW_* can quietly widen it.
    const GRID_STEP: Duration = Duration::from_micros(100);
    let mut worst = Duration::ZERO;
    let mut worst_at = (Duration::ZERO, Duration::ZERO);
    let mut t_b = paced_b; // window B cannot be shorter than the time it spends PACING
    while t_b <= ceiling {
        // The longest window A this `t_b` admits: capped by BOTH conditions at once.
        let t_a = ceiling.min(t_b + admit(ceiling, t_b).comparability_ceiling);
        let pair = admit(t_a, t_b);
        if pair.valid() && pair.skew > worst {
            worst = pair.skew;
            worst_at = (t_a, t_b);
        }
        t_b += GRID_STEP;
    }
    assert!(
        worst <= Duration::from_millis(230),
        "JOINT-REGION REGRESSION: the widest skew the guard admits anywhere in its admissible region is {:?} \
         (at T_A={:?}, T_B={:?}) — above the 230ms this oracle's margin was derived from. The residual scales \
         with the skew (~2.6–3.1 reads/ms), so a wider admitted skew walks the false FAIL back toward the \
         N/4 = 1000 ceiling. Recompute the margin over the FULL region before loosening either constant.",
        worst,
        worst_at.0,
        worst_at.1
    );
    // …and the comparability ceiling must stay SELF-CALIBRATING (proportional to the pair's own measured
    // round-trip time) rather than an absolute constant — DEBT-6's own row warned that a hasty box-dependent
    // absolute is what made the pre-DEBT-5 budget fragile, and this is the executable guard on that.
    //
    // WHY THIS ASSERTION PINS THAT, and NOT "K is the binding constraint" (Step-4 R2-3 — the naive reading is
    // a non-sequitur): with a self-calibrating ceiling the worst skew is `min(ceiling − T_B, K · expected(T_B))`
    // — a min of a DECREASING and an INCREASING function — so the maximum sits exactly where they CROSS, and
    // there `T_A = T_B + (ceiling − T_B) = ceiling` IDENTICALLY, for EVERY K. So this can never fire on a
    // change to K (and K does still move the worst SKEW: 2.5× → 1.5× narrows it 228.8ms → 192.2ms). What it
    // DOES catch is the ceiling ceasing to scale with the pair: swap in an absolute constant `C < 320.2ms`
    // and the worst pair jumps to `T_B = paced_b`, `T_A = paced_b + C` — strictly BELOW the ceiling ⇒ FIRES.
    assert!(
        worst_at.0 + GRID_STEP >= ceiling,
        "SELF-CALIBRATION REGRESSION: the worst admitted pair sits at T_A={:?}, more than one {GRID_STEP:?} \
         grid step below the {ceiling:?} starvation ceiling. With a ceiling proportional to the pair's own \
         round-trip time the worst case sits AT the starvation ceiling for every multiple (the two constraints \
         cross there), so a worst case BELOW it means the comparability ceiling is no longer self-calibrating \
         — i.e. a box-dependent ABSOLUTE has been reintroduced, the exact fragility DEBT-5/DEBT-6 removed.",
        worst_at.0
    );
}

/// PROVES (DEBT-7 closure, rule 7 — the ratification made durable) that the three admission-guard constants
/// and the residual ceiling still imply the ~223 ns false-FAIL line the fast-box canary's 250 ns threshold was
/// chosen to clear, and that the canary sits BETWEEN that line and the fastest legitimate box the D16 campaign
/// measured. Deterministic — no node, socket, thread, or clock. It RE-DERIVES the line FROM the constants, so
/// any future edit to `STARVATION_WINDOW_*`, `COMPARABILITY_*`, `DIFFERENTIAL_CLOCK_READ_CEILING`, or the two
/// canary constants auto-re-checks the ordering `320 > 250 > 223`: the constants can never drift out from
/// under their own margin analysis (the DEBT-5/DEBT-6 failure mode, one level up).
///
/// THE DERIVATION: the worst pair the guard admits sits at `T_A = cap = paced × STARVATION`, with `T_B` at the
/// crossover of the two admission constraints (`T_A ≤ cap` and `skew ≤ K × expected`, `K = COMPARABILITY`), so
/// the worst admitted skew is `cap − (cap + paced·K)/(1+K)`. A CORRECT node's cadence residual over that skew
/// is `skew / (cycle_cost · CLOCK_REFRESH_CYCLES)` (design §5), which reaches the `N/4` ceiling exactly when
/// `cycle_cost = skew / (CLOCK_REFRESH_CYCLES · N/4)` — the false-FAIL line. `CLOCK_REFRESH_CYCLES` is IMPORTED
/// from `conclave_core::liveness` (never duplicated — liveness.rs pins that the two must not diverge).
#[test]
fn the_debt7_false_fail_line_derivation_pins_the_canary_margin() {
    // `paced` — the intended paced wall-time BOTH windows share, from which `cap` is built (mirrors the
    // ping-pong arm's `intended = PACING_GAP × PINGPONG_COMMANDS`, `starvation_ceiling = intended × 9/5`).
    let paced_ns = PACING_GAP.as_nanos() as u64 * PINGPONG_COMMANDS;
    let cap_ns = paced_ns * STARVATION_WINDOW_NUMER as u64 / STARVATION_WINDOW_DENOM as u64;

    // The worst admitted skew, integer-exact: `cap − (cap + paced·K)/(1+K)`, `K = NUMER/DENOM`, so the
    // crossover `T_B = (cap·DENOM + paced·NUMER)/(DENOM + NUMER)` (where `T_A ≤ cap` meets `skew ≤ K·expected`).
    let k_numer = COMPARABILITY_NUMER as u64;
    let k_denom = COMPARABILITY_DENOM as u64;
    let crossover_t_b_ns = (cap_ns * k_denom + paced_ns * k_numer) / (k_denom + k_numer);
    let worst_skew_ns = cap_ns - crossover_t_b_ns;

    // The false-FAIL line: the cycle_cost at which that worst skew's residual reaches the N/4 ceiling.
    // `black_box` keeps it a RUNTIME value — the whole derivation is a chain of `let`s over `const` inputs, so
    // without this barrier the compiler could const-fold the line and clippy would flag assertions (i)/(ii) as
    // `assertions_on_constants` (an assert on a compile-time-known value). This is deliberately a RUNTIME
    // re-derivation that fails with the diagnostic below on any constant drift (the pure-constant ordering
    // (iii) is the `const _: () = assert!` up by the constants).
    let residual_ceiling = DIFFERENTIAL_CLOCK_READ_CEILING; // N/4 = 1000, the guard's own ceiling.
    let false_fail_line_ns = std::hint::black_box(worst_skew_ns / (CLOCK_REFRESH_CYCLES * residual_ceiling));

    // (i) The line pins to the guard's own math at ~223 ns (±a few ns of integer rounding).
    assert!(
        (220..=226).contains(&false_fail_line_ns),
        "DEBT-7 DERIVATION DRIFT: the false-FAIL line re-derived from the admission constants is \
         {false_fail_line_ns} ns, not ~223 ns. worst_skew = cap − (cap + paced·K)/(1+K) = {worst_skew_ns} ns \
         (cap {cap_ns}, paced {paced_ns}, K = {COMPARABILITY_NUMER}/{COMPARABILITY_DENOM}); line = worst_skew \
         / (CLOCK_REFRESH_CYCLES {CLOCK_REFRESH_CYCLES} × N/4 {residual_ceiling}). A constant moved and the \
         canary's margin analysis must be redone — do NOT just widen this range."
    );

    // (ii) The canary threshold clears the line — it must SKIP before a correct node can false-FAIL.
    assert!(
        CANARY_THRESHOLD_NS > false_fail_line_ns,
        "DEBT-7 CANARY UNDERCUT: CANARY_THRESHOLD_NS ({CANARY_THRESHOLD_NS}) is not above the \
         {false_fail_line_ns} ns false-FAIL line — a box between them would false-FAIL a CORRECT node instead \
         of skipping. Raise the canary above the re-derived line."
    );

    // (iii) — the fastest legitimate box measured stays above the canary — is the COMPILE-TIME
    // `const _: () = assert!(MEASURED_FASTEST_LEGITIMATE_CYCLE_COST_NS > CANARY_THRESHOLD_NS)` next to the
    // constants (a pure-constant ordering, so it fails to BUILD rather than at test time).
}

/// PROVES (DEBT-7 (B), the `:827-832` invariant made EXECUTABLE — "a skip can never hide a per-command clock
/// read") that the fast-box canary does NOT let a per-command clock-read defect self-skip the ping-pong. Both
/// halves of the preserved invariant, in one deterministic test (no node, socket, thread, or clock — it drives
/// the SAME `idle_cycle_cost_ns` the arm uses and the SAME `differential < ceiling` the arm asserts, on the
/// defect's arithmetic effect the differential docstring pins: `+N` reads to window A, `+N/2` to window B):
///
///   (i)  the canary is DEFECT-BLIND — its cost comes from the COMMAND-FREE settle, so the defect adds ZERO to
///        the canary's input and a legitimate box (even the 320 ns fastest-legit corner) stays above the
///        threshold ⇒ NO skip;
///   (ii) the SAME defect still crosses the `N/4` ceiling in the window differential ⇒ the strict assertion
///        FAILS it.
///
/// This is precisely the invariant a WINDOW-reads cost (form (A)) would have silently broken: the defect's
/// per-command reads deflate a window-reads cost below the threshold and self-skip — hiding the defect the
/// timing-only design exists to catch.
#[test]
fn a_per_command_read_defect_neither_trips_the_canary_nor_escapes_the_strict_differential() {
    // (i) THE CANARY DOES NOT SKIP A LEGITIMATE BOX — and cannot be deflated by a defect. The calibration is
    //     COMMAND-FREE, so a per-command defect contributes NONE of these reads: the canary's input is the same
    //     for a correct and a defective run. Take the tightest legitimate box the envelope covers (320 ns).
    let legit_idle_reads =
        CANARY_CALIBRATION.as_nanos() as u64 / (MEASURED_FASTEST_LEGITIMATE_CYCLE_COST_NS * CLOCK_REFRESH_CYCLES);
    let cost = idle_cycle_cost_ns(legit_idle_reads, CANARY_CALIBRATION)
        .expect("a legitimate box logs a non-zero cadence-read count over the settle");
    assert!(
        cost >= CANARY_THRESHOLD_NS,
        "DEBT-7 CANARY REGRESSION: the fastest LEGITIMATE box \
         ({MEASURED_FASTEST_LEGITIMATE_CYCLE_COST_NS} ns) computes a canary cost of {cost} ns < \
         CANARY_THRESHOLD_NS ({CANARY_THRESHOLD_NS}) — the canary would skip a legitimate box. Because the \
         calibration is command-free this holds for a DEFECTIVE run on that box too, so the defect must be \
         FAILED by the differential below, never skipped."
    );

    // (ii) THE SAME DEFECT STILL FAILS THE STRICT DIFFERENTIAL. A correct node's cadence reads ~cancel (a small
    //      residual well under the ceiling); a per-command read adds N to window A and N/2 to window B, so
    //      `reads_A − reads_B` gains +N/2 and reaches the N/4 ceiling.
    let correct_residual: i64 = 200; // representative of the observed +100..260 clean dev-box residual
    assert!(
        correct_residual < DIFFERENTIAL_CLOCK_READ_CEILING as i64,
        "premise: a CORRECT node's residual ({correct_residual}) is under the N/4 = {} ceiling ⇒ it PASSES",
        DIFFERENTIAL_CLOCK_READ_CEILING
    );
    let defect_extra = PINGPONG_COMMANDS as i64 - PINGPONG_COMMANDS_B as i64; // +N − (+N/2) = +N/2
    let defective_differential = correct_residual + defect_extra;
    assert!(
        defective_differential >= DIFFERENTIAL_CLOCK_READ_CEILING as i64,
        "DEBT-7 INVARIANT BROKEN: a per-command clock-read defect adds +N/2 = {defect_extra} to the \
         differential (⇒ {defective_differential}), which must reach the N/4 = {} ceiling and FAIL. The strict \
         assertion must catch the defect the canary (correctly, being command-free) does not skip — this is \
         the `:827-832` invariant that form (A) would have broken.",
        DIFFERENTIAL_CLOCK_READ_CEILING
    );
}

/// PROVES (SPEC §6 / L3.1b design §11, the MEASURED-regime drift oracle — no per-command clock read on the
/// path the reused `session-tcp-rt` baseline was recorded in): a SYNCHRONOUS ping-pong under `BusySpin` with
/// a ~100µs inter-command idle gap (the 10k open-loop rate) reads the injected real clock a number of times
/// that scales with WALL-TIME, not command count — proven by a BOX-INDEPENDENT DIFFERENTIAL — while
/// answering every command with the correct running-sum value, so a COMMAND never triggers a clock read and
/// the baseline reuse is honest in its OWN regime.
///
/// THE DIFFERENTIAL (design §2 — the DOMINANT box term cancelled (box-stable residual ratio remains), resolving DEBT-5): the node's correct
/// clock-read count here is CADENCE-denominated (design §5: sampled once per `CLOCK_REFRESH_CYCLES`=1024
/// duty cycles; a COMMAND uses the CACHED value with NO read), so the number of reads that fit into the
/// test's fixed idle gaps scales with the box's per-cycle speed. A FIXED, command-denominated budget could
/// therefore false-FAIL a CORRECT run on a faster-per-cycle box. So instead of one absolute budget, this
/// runs TWO windows over the SAME paced wall-duration `T` — WINDOW A is `PINGPONG_COMMANDS` (`N`) commands
/// one `PACING_GAP` apart, WINDOW B is `N/2` commands at DOUBLE the gap (so B spans the same `T`) — and
/// asserts `reads_A − reads_B < N/4`. The wall-time-driven cadence reads (`≈ T / (cycle_cost ·
/// CLOCK_REFRESH_CYCLES)`, the ONLY box-dependent quantity) are equal in both windows and CANCEL in the
/// subtraction; what survives is purely the per-command term the oracle is testing for.
///
/// ANTI-FAKE (why the round-1 code is RED here and the correct fix is GREEN): the injected `CountingClock`
/// counts every `now_nanos()` the node performs — a wire-external observable, not an internal field. Unlike
/// the saturated-`backoff` arm (which has ~0 inter-command gap and therefore cannot SEE a read that only
/// fires after an idle gap), this arm makes the node GENUINELY IDLE one open-loop period between commands (a
/// precise spin-wait `pace`, so no coarse-timer overshoot inflates a window's wall-time and breaks the
/// `T_A ≈ T_B` cancellation premise). The round-1 quiet-transition defect reads the clock FRESH on every
/// idle→command transition ⇒ ~1.0 reads/command ⇒ adds `N` reads to window A and `N/2` to window B ⇒
/// `reads_A − reads_B ≈ +N/2` (= 2000) ⇒ ABOVE the `N/4` (= 1000) ceiling ⇒ FAILS. The corrected
/// keepalive-only-fresh-read mechanism (a COMMAND refreshes the deadline from the CACHED clock, sampling the
/// real clock only on the cadence) makes cadence reads a function of `T`, so `reads_A − reads_B` is a SMALL
/// box-stable residual ≪ N/4 (near zero — window A's extra commands add a little total wall-time while
/// window B has a higher idle-spin read rate; ≈ +100–260 vs the 1000 ceiling on the dev box) ⇒ PASSES with a
/// wide, box-independent margin. Each window is bracketed between its first and last
/// response (excluding pre/post-window idle sampling), and every response is checked to be the
/// order-sensitive running register sum, so the low read count cannot be bought by dropping / duplicating /
/// reordering apply work. Co-equal with the behavioral tests; not weakenable.
///
/// THE RESIDUAL, AND WHAT BOUNDS IT (AC7 discipline, zero-flake): the cadence terms cancel only to the
/// extent the two windows span the same wall-time. They do NOT span it exactly — window A performs 2× the
/// round-trips, so it is SYSTEMATICALLY longer by `(N/2)·RTT` (measured: ~520ms vs ~460ms on the dev box, a
/// ~60ms skew — NOT "within microseconds"). That skew is the residual's sole driver: `residual ≈ (T_A − T_B)
/// / (cycle_cost · 1024)`. Under CPU oversubscription the CLIENT thread is descheduled UNEVENLY, the skew
/// grows past its systematic value, and the residual grows with it — toward a false FAIL. So the pair is
/// admitted to the strict differential only when it is BOTH:
///
///   (1) SUSTAINED  — each window ≤ `STARVATION_WINDOW_*` (1.8× the intended pacing time). Bounds each
///                    window's ABSOLUTE stretch, and with it `ρ = RTT/cycle_cost` (⇒ `RTT ≤ 80µs`).
///   (2) COMPARABLE — `0 ≤ T_A − T_B ≤ COMPARABILITY_* × [window B's own measured round-trip time + one
///                    gap]`. Bounds the skew ITSELF, i.e. the residual's actual driver (DEBT-6). The old
///                    guard applied (1) to each window INDEPENDENTLY and so never bounded their difference —
///                    its worst admitted skew was 320ms, whose residual lands AT the N/4 ceiling: a REACHABLE
///                    false FAIL. The new worst (over the JOINT region) is 228.8ms ⇒ a ≈1.4–1.8× margin.
///
/// Both conditions are computed from WALL-TIMES ONLY. This is deliberate and load-bearing: a per-command
/// clock read cannot measurably move a wall-time (~25ns vDSO against a ~27µs round-trip), so the guard is
/// DEFECT-BLIND — a defective node always lands in the admitted region and always faces the strict
/// assertion. **A skip can never hide a defect of this class.** (A guard derived from `reads` would NOT have
/// this property: the defect's own `N/2` extra reads inflate `reads_B/T_B` ~2.7×, so a defective run could
/// push its own pair out of bounds and be SKIPPED instead of FAILED.)
///
/// An excluded pair is retried up to `PINGPONG_ATTEMPTS` times; if a valid pair is obtained the strict
/// differential is asserted on THAT; if every attempt is excluded the box is genuinely oversubscribed and
/// cannot reproduce the measured-regime premise, so — exactly as the floor harness excludes an unsustainable
/// run as `RUN INVALID` rather than FAILing it — the arm emits a LOUD environmental disclosure and returns
/// WITHOUT the strict assertion. This is NOT suppression: the strict differential still runs (and can still
/// FAIL) on any healthy box, and the always-on deterministic sibling oracle
/// `liveness_stale_anchor::a_command_cycle_reads_no_clock_and_the_clock_cadence_stays_bounded` (single-thread
/// `Cell`-clock, zero sockets/threads, cannot flake) proves the per-command-read invariant on EVERY run
/// regardless.
#[test]
fn the_measured_ping_pong_regime_incurs_no_per_command_clock_read() {
    let (mut client, _stopper, clock) =
        start_split_counting(wire::NODE_TOKEN, LOG_CAPACITY, NO_TIMEOUT, IdleStrategy::BusySpin);
    client
        .set_read_timeout(Some(Duration::from_secs(20)))
        .expect("client read timeout");

    // Handshake synchronously so we hold the assigned session_id for the command stream.
    client
        .write_all(&frame(wire::TYP_SESSION_CONNECT, wire::NODE_TOKEN))
        .expect("send SESSION_CONNECT");
    let (version, typ, payload) = read_frame(&mut client).expect("node must answer the handshake with a SESSION_EVENT");
    assert_eq!(version, FRAME_VERSION, "event frame version");
    assert_eq!(typ, TYP_SESSION_EVENT, "handshake reply must be a SESSION_EVENT");
    assert_eq!(payload[8], REASON_OPEN, "the correct token must OPEN the session");
    let session_id = u64::from_le_bytes(payload[0..8].try_into().unwrap());
    assert_ne!(session_id, 0, "an OPEN session_id must be non-zero");

    // The clock is a real, live production source: the node seeds liveness from it at construction, so it
    // must already have been read at least once (a zero count means the clock/liveness duty is not wired at
    // all — phantom). This anti-phantom check runs on EVERY path, including the environmental skip below.
    assert!(
        clock.read_count() >= 1,
        "the node must actually READ the injected clock (seed at construction + duty-loop cadence) — a zero \
         count means the clock/liveness duty is not wired"
    );

    // ── FAST-BOX CANARY (DEBT-7): measure THIS box's idle duty-cycle cost from a COMMAND-FREE settle before
    //    any command window. The node idles on BusySpin with no ingress, so every read it accrues here is PURE
    //    cadence (no command in flight ⇒ a per-command clock-read defect cannot inflate it — the (B) form's
    //    defect-blindness). If the box is faster than the DEBT-7 validated envelope (< CANARY_THRESHOLD_NS,
    //    approaching the re-derived 223 ns false-FAIL line), SKIP rather than trust a FAIL: the deterministic
    //    sibling still binds the per-command-read invariant every run. A zero-reads box (too slow to log a
    //    cadence read in the settle) has an unbounded cost ⇒ `idle_cycle_cost_ns` returns `None` ⇒ NO skip
    //    (slow is safe — the starvation ceiling is its guard).
    let reads_before_settle = clock.read_count();
    pace(CANARY_CALIBRATION);
    let idle_reads = clock.read_count().saturating_sub(reads_before_settle);
    let idle_cost = idle_cycle_cost_ns(idle_reads, CANARY_CALIBRATION);
    // DISCLOSE the measured box speed EVERY run (proceed or skip) — the D3 ethos: the fast-box decision names
    // its source. `None` = a zero-reads (too-slow) box ⇒ unbounded cost ⇒ no skip.
    eprintln!(
        "session_liveness_clock_drift: FAST-BOX CANARY calibration — idle duty-cycle cost {idle_cost:?} \
         ({idle_reads} cadence reads over the {CANARY_CALIBRATION:?} command-free settle; threshold \
         {CANARY_THRESHOLD_NS} ns, DEBT-7 false-FAIL line 223 ns).",
    );
    // `.filter` keeps the zero-reads `None` (⇒ no skip) AND the above-threshold case out, so `Some` binds ONLY
    // a genuinely fast box — one `if`, no divide-by-zero, the cost still in hand for the skip disclosure.
    if let Some(idle_cost_ns) = idle_cost.filter(|&c| c < CANARY_THRESHOLD_NS) {
        eprintln!(
            "session_liveness_clock_drift: FAST-BOX CANARY skip — this box's idle duty-cycle cost \
             {idle_cost_ns} ns ({idle_reads} cadence reads over the {CANARY_CALIBRATION:?} command-free \
             settle) is below the DEBT-7 validated envelope (false-FAIL line 223 ns; fastest measured \
             legitimate box {MEASURED_FASTEST_LEGITIMATE_CYCLE_COST_NS} ns, ENVELOPE §1d) — re-derive the \
             ceilings before trusting a FAIL here. The per-command-read invariant is still proven this run by \
             the deterministic sibling \
             liveness_stale_anchor::a_command_cycle_reads_no_clock_and_the_clock_cadence_stays_bounded."
        );
        return;
    }

    // The intended PACED wall-duration BOTH windows share: window A is `PINGPONG_COMMANDS` commands one
    // `PACING_GAP` apart; window B is `PINGPONG_COMMANDS_B` (= N/2) commands at DOUBLE the gap — so both pace
    // out to `N · PACING_GAP`. On top of that pacing each window also spends its ROUND-TRIP time, and window A
    // performs 2× the round-trips, so A is SYSTEMATICALLY the longer of the two (~60ms on the dev box). That
    // systematic skew is expected; only EXCESS skew is disturbance, and `admit_pair` bounds it (DEBT-6).
    let gap_b = PACING_GAP * 2;
    let intended = PACING_GAP * (PINGPONG_COMMANDS as u32);
    let starvation_ceiling = intended * STARVATION_WINDOW_NUMER / STARVATION_WINDOW_DENOM;
    let paced_a = PACING_GAP * (PINGPONG_COMMANDS as u32 - 1);
    let paced_b = gap_b * (PINGPONG_COMMANDS_B as u32 - 1);

    // Thread the session's monotonic seq + running register sum across BOTH windows AND across retries: each
    // window EXTENDS the same command stream (the node fail-closes a non-monotonic seq), so nothing is ever
    // reset to seq=1 — window B continues where window A left off, and a retried pair continues from there.
    let mut seq: u64 = 0;
    let mut running: u64 = 0;

    for attempt in 1..=PINGPONG_ATTEMPTS {
        // WINDOW A: N commands at PACING_GAP. WINDOW B: N/2 commands at 2·PACING_GAP — both spanning the same
        // paced wall-duration T, so the node's wall-time-driven cadence reads are equal in both and cancel.
        let (reads_a, window_a) = run_pingpong_window(
            &mut client,
            &clock,
            session_id,
            &mut seq,
            &mut running,
            PINGPONG_COMMANDS,
            PACING_GAP,
        );
        let (reads_b, window_b) = run_pingpong_window(
            &mut client,
            &clock,
            session_id,
            &mut seq,
            &mut running,
            PINGPONG_COMMANDS_B,
            gap_b,
        );

        // ADMISSION: is this pair a VALID sample of the differential? Decided from WALL-TIMES ONLY — the
        // guard never sees `reads`, so it is DEFECT-BLIND and a skip can never hide a defect OF THIS CLASS
        // (see `admit_pair`, whose two conditions are pinned deterministically by
        // `the_admission_guard_rejects_the_debt6_asymmetric_pair`).
        let pair = admit_pair(window_a, window_b, paced_a, paced_b, starvation_ceiling);
        let PairAdmission {
            sustained,
            comparable,
            skew,
            expected_skew,
            comparability_ceiling,
        } = pair;

        if pair.valid() {
            // REPRESENTATIVE pair → apply the STRICT box-independent differential. Signed, because correct
            // code gives a SMALL residual ≪ N/4 (near zero, box-stable — window A's extra commands add a
            // little total wall-time, window B has a higher idle-spin read rate; the two nearly cancel). A
            // per-command clock read (the round-1 quiet-transition defect) adds N reads to window A and N/2
            // to window B ⇒ differential ≈ +N/2 = 2000 > the N/4 = 1000 ceiling ⇒ FAILS here,
            // box-independently — its per-COMMAND reads make representative-length windows and cannot dodge
            // this. The cadence(T) term, the ONLY box-dependent quantity, cancels in the subtraction.
            let differential = reads_a as i64 - reads_b as i64;
            let ceiling = DIFFERENTIAL_CLOCK_READ_CEILING as i64;
            eprintln!(
                "session_liveness_clock_drift: box-independent differential (strict path) — window A \
                 ({PINGPONG_COMMANDS} cmds @ {gap_a}µs, {window_a:?}) read the clock {reads_a} times; window \
                 B ({PINGPONG_COMMANDS_B} cmds @ {gap_b}µs, {window_b:?}) read it {reads_b} times; \
                 reads_A − reads_B = {differential} (ceiling N/4 = {ceiling}). COMPARABILITY (DEBT-6): skew \
                 T_A − T_B = {skew:?} vs expected {expected_skew:?} (window B's own round-trip time + one \
                 gap), ceiling {comparability_ceiling:?} = 2.5× expected.",
                gap_a = PACING_GAP.as_micros(),
                gap_b = gap_b.as_micros(),
            );
            assert!(
                differential < ceiling,
                "STRUCTURAL DRIFT (measured regime, box-independent differential): window A \
                 ({PINGPONG_COMMANDS} synchronous BusySpin ping-pong commands ~{gap_a}µs apart, {window_a:?}) \
                 read the real clock {reads_a} times; window B ({PINGPONG_COMMANDS_B} commands ~{gap_b}µs \
                 apart over the SAME wall-duration, {window_b:?}) read it {reads_b} times; the differential \
                 reads_A − reads_B = {differential} must stay below N/4 = {ceiling}. The wall-time-driven \
                 cadence reads cancel in this subtraction, so a positive differential is a PER-COMMAND clock \
                 read (the round-1 quiet-transition defect adds ~N to A and ~N/2 to B ⇒ ≈ +N/2 = \
                 {half_n}) — a per-command syscall on the measured command path that invalidates the reused \
                 session-tcp-rt baseline (design §11)",
                gap_a = PACING_GAP.as_micros(),
                gap_b = gap_b.as_micros(),
                half_n = PINGPONG_COMMANDS / 2,
            );
            return;
        }

        // NOT A VALID DIFFERENTIAL SAMPLE: the pair failed (1) SUSTAINED and/or (2) COMPARABLE, so the
        // cadence term would not cancel cleanly and the residual could approach the N/4 ceiling on a
        // CORRECT node. Retry for a representative pair (AC7: exclude, never FAIL).
        let why = match (sustained, comparable) {
            (false, false) => "STARVED *and* NOT COMPARABLE",
            (false, true) => "STARVED (a window exceeded its absolute ceiling)",
            (true, false) => "NOT COMPARABLE (the A/B wall-time skew is not the expected one — DEBT-6)",
            (true, true) => unreachable!("a sustained, comparable pair takes the strict path above"),
        };
        eprintln!(
            "session_liveness_clock_drift: ping-pong differential attempt {attempt}/{PINGPONG_ATTEMPTS} \
             EXCLUDED — {why}. Window A took {window_a:?} ({reads_a} reads); window B took {window_b:?} \
             ({reads_b} reads). SUSTAINED: both must be ≤ {starvation_ceiling:?} (1.8× the intended \
             {intended:?}). COMPARABLE: skew T_A − T_B = {skew:?} must be ≥ 0 and ≤ {comparability_ceiling:?} \
             (2.5× the expected {expected_skew:?} = window B's own round-trip time + one gap). Either way the \
             client was descheduled unevenly, so the two windows' cadence reads no longer cancel. Retrying \
             for a representative pair."
        );
    }

    // Every attempt was excluded: the box is genuinely oversubscribed and cannot reproduce the measured 10k
    // regime, so a sustained + comparable window PAIR cannot be obtained here. Mirror the floor harness's AC7
    // `RUN INVALID` disclosure — a LOUD environmental skip, NOT a FAIL (gating on oversubscription noise
    // would violate the D10 reproducibility bar). The per-command-read invariant is still proven this run by
    // the always-on box-independent deterministic sibling oracle in liveness_stale_anchor.rs.
    eprintln!(
        "session_liveness_clock_drift: RUN INVALID (environmental) — across all {PINGPONG_ATTEMPTS} attempts \
         no window pair was both SUSTAINED (each window ≤ the {starvation_ceiling:?} ceiling, 1.8× the \
         intended {intended:?}) and COMPARABLE (0 ≤ T_A − T_B ≤ 2.5× [window B's own round-trip time + one \
         PACING_GAP] — the DEBT-6 bound on the differential's driver); this box is too oversubscribed to \
         obtain a valid \
         differential sample, so the strict assertion cannot be applied meaningfully here (AC7-style \
         exclusion, never a FAIL). The per-command-read invariant is still proven this run by the \
         deterministic sibling oracle \
         liveness_stale_anchor::a_command_cycle_reads_no_clock_and_the_clock_cadence_stays_bounded."
    );
}
