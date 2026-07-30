//! L5.1 **AC5, the INPUT half — the recorded terms are authenticated before anything is derived from them**
//! (SPEC §10 L5.1 constants table; `deploy/l5/L5.1-LAYER-DESIGN.md` §2 claim register rows 1/2/3/5/6).
//!
//! Its job is the one rule 8 keeps insisting on: **a derivation is only as good as the facts under it, and
//! a fact that nothing re-checks decays into a digit somebody once typed.** The `I`/`T` bounds themselves
//! live in `l51_derivation.rs`.
//!
//! ★ **THIS FILE NAMED NO NEW SYMBOL AND NOW NAMES ONE — deliberately, and the trade is stated.** ★ Through
//! Step 2 it compiled and passed at HEAD, so the implementer could run it before writing a line. **FIND-C-1
//! spent that property**: the file measured the refresh window while `l51_derivation.rs` gated `T`, the two
//! never met in an assertion, and the gap admitted a window 2.5× LARGER than the timeout judging it. It now
//! imports [`LINK_PROGRESS_TIMEOUT`]. Closing a majority-loss gap outranks preserving a Step-2 convenience,
//! and the RED-transcript record in `l51_arrival_observation.rs`'s header stands as the historical fact it
//! always was.
//!
//! Inputs with DIFFERENT epistemic statuses, treated differently on purpose:
//!
//! | input | status | how it is checked here |
//! |---|---|---|
//! | the **RTO** floor (retransmit timeout), 210–215 ms | **MEASURED** | its ladder's ×2 structure is re-derived — the INTERNAL DIFFERENTIAL that authenticates the base |
//! | the **TLP** floor (earliest recovery attempt), 208–213 ms | **MEASURED** — a DIFFERENT MECHANISM | the kernel's own counter conservation identity is re-derived |
//! | the detector's own idle cadence, ≈985 ms | **DERIVED** from shipped constants | re-derived from `CLOCK_REFRESH_CYCLES` AND re-MEASURED against the real `IdleStrategy::backoff()` |
//! | *"TLP and RTO coincide off loopback"* | **UNVERIFIED** | DISCLOSED only — never gated on (rule 6) |
//!
//! # ★ THE FIRST INTERVAL IS A TAIL LOSS PROBE, NOT THE FIRST RTO — RESOLVED, BY THE KERNEL'S COUNTERS ★
//!
//! The claim register carried this OPEN, and the resolution came from a better discriminator than the
//! timing: `TcpExtTCPLossProbes 0 → 1` and `TcpExtTCPTimeouts 0 → 4` against **5** retransmits observed —
//! `1 + 4 = 5` exactly, no residual. So the first interval is a TLP and the SECOND is the first true RTO;
//! the ×2 ladder follows the RTO. **They are two mechanisms with different triggers that happen to COINCIDE
//! on this venue** (~208 vs ~210 ms) only because loopback SRTT is microseconds, so each lands on its own
//! floor. *"First retransmit"* is therefore NOT *"RTO elapsed"*, here or anywhere, and neither this file nor
//! `l51_derivation.rs` writes it that way — every constant names WHICH EVENT it rests on.
//!
//! ★ **AND THE COINCIDENCE ITSELF IS NOW THE UNVERIFIED ROW.** ★ That the two agree on a larger-SRTT venue
//! is a PREDICTION nobody has measured, so nothing may be gated on it (rule 6) — which is exactly why the
//! derivation carries the two floors as separate rows rather than one "retransmit floor".
//!
//! ★ The MEASURED mutation matrix for the whole L5.1 suite lives in ONE place: the header of
//! `l51_arrival_observation.rs`. It is deliberately not restated here so the two cannot drift.

use std::time::{Duration, Instant};

use conclave_core::idle::IdleStrategy;
use conclave_core::liveness::{CLOCK_REFRESH_CYCLES, LINK_PROGRESS_TIMEOUT};

/// ★ MEASURED — CAPTURE A (SPEC v1.22, TIMING ONLY). ★ The inter-retransmit deltas, in milliseconds, of a
/// real Linux TCP connection whose peer's returning packets were dropped, timed with `tcpdump -ttt`
/// (design claim-register row 1). Positive control on the capture: 7 segments, 0 dropped by the kernel.
///
/// Index 0 is the **TLP**; index 1 onward is the **RTO** ladder — an attribution capture A could not make
/// on its own (it has timing and nothing else), and which capture B below settled with the kernel's
/// counters. It is retained because the ×2 structure it carries is the internal differential that
/// authenticates the base, and because two independent captures agreeing is worth more than one.
///
/// It is recorded as the DERIVATION's input rather than as prose because the alternative — carrying
/// `RTO_MIN ≈ 200 ms` because it is the documented constant — is exactly the import the claim register
/// refuses, and the measurement disagrees with the documented value by ~10–15 ms.
///
/// NOT taken from `ss -ti`'s `rto:` field, which is REFUTED as an instrument (row 4): it returned `201`
/// unchanged after `ip route change … rto_min lock 600ms` was applied AND the route was verified to carry
/// it. A reported field that does not respond to the knob it reports is unauthenticated, which is why the
/// floor was timed from the EVENT (retransmits) and not read from the REPORT.
const CAPTURE_A_MS: [u64; 6] = [213, 215, 418, 821, 1666, 3256];

/// ★ MEASURED — CAPTURE B (the counter-authenticated one that RESOLVED the TLP-versus-RTO question). ★ The
/// same probe with `tcp_early_retrans = 3` and TLP enabled, read out through the kernel's OWN event
/// counters rather than inferred from the deltas. Index 0 is the TLP; index 1 onward is the RTO ladder.
const CAPTURE_B_MS: [u64; 5] = [208, 210, 407, 866, 1665];

/// The `TcpExtTCPLossProbes` delta across capture B — exactly ONE Tail Loss Probe.
const CAPTURE_B_LOSS_PROBES: u64 = 1;
/// The `TcpExtTCPTimeouts` delta across capture B — four RTO timeouts.
const CAPTURE_B_TIMEOUTS: u64 = 4;
/// Retransmitted segments OBSERVED on the wire in capture B — the third, independent quantity the two
/// counters must add up to.
const CAPTURE_B_RETRANSMITS: u64 = 5;

/// ★ The **RTO** floor (the retransmit timeout), in nanoseconds, at the WORST (largest) end of the two
/// captures' first RTO interval: `max(215, 210) = 215 ms`. ★
///
/// **Why the worst end across BOTH captures, stated because it is an inference (rule 1).** Every clause
/// that consumes this is of the form *"`T` must EXCEED the floor"*, so a LARGER floor is a STRICTER bound:
/// taking the maximum can only over-constrain, never under-constrain, and it stays correct whichever
/// capture SPEC ultimately keeps (`T > 215` implies `T > 210`; the reverse does not hold). Taking the
/// optimistic end would shave the margin by the measurement's own width.
const RTO_FLOOR_NS: u64 = 215_000_000;

/// ★ The **TLP** floor (the earliest recovery attempt), at the worst end of the two captures:
/// `max(213, 208) = 213 ms`. ★ A DIFFERENT MECHANISM from [`RTO_FLOOR_NS`] with a different trigger — it
/// is the earliest a lost segment can be probed for, not the timeout that governs a repair. Nothing in the
/// derivation gates on it; it exists so the two can never be conflated into one "retransmit floor".
const TLP_FLOOR_NS: u64 = 213_000_000;

/// ★ THE MECHANISM ORDERING, ENFORCED AT COMPILE TIME. ★ The RTO (the timeout that GOVERNS a repair) is at
/// or above the TLP (the EARLIEST recovery attempt). A derivation that took the TLP as its `T` bound would
/// shave the margin by deriving against the FASTER of two different mechanisms — by ~2 ms on this venue and
/// by an unmeasured amount on any venue where the two do not coincide.
///
/// It is a **pure-constant ordering, so it fails to BUILD rather than at test time** (the DEBT-7 precedent
/// in `session_liveness_clock_drift.rs`): a tree with the two rows swapped cannot be compiled at all, which
/// is strictly stronger than a test that must be RUN to notice. Everything downstream — including the
/// single-conjunct dominance assertion in
/// `the_derived_idle_cadence_is_the_dominant_term_and_re_derives_from_the_public_cadence_constant` — relies
/// on this ordering, so it is stated ONCE, here, next to the two constants it orders.
const _: () = assert!(
    RTO_FLOOR_NS >= TLP_FLOOR_NS,
    "the RTO floor must be at or above the TLP floor — the two mechanism rows have been swapped or \
     mis-attributed, and every bound derived against the RTO would silently rest on the faster mechanism"
);

/// The `IdleStrategy::backoff()` ladder's shipped parameters, mirrored here as LITERALS because they are
/// private to `conclave_core::idle` (`DEFAULT_MAX_SPINS` / `DEFAULT_MAX_YIELDS` / `DEFAULT_PARK_MIN_NS` /
/// `DEFAULT_PARK_MAX_NS`). A mirrored literal is a claim that can drift, so it is NOT trusted on its own:
/// `the_shipped_backoff_ladder_really_takes_the_derived_idle_cadence_to_complete_one_refresh_window`
/// measures the REAL ladder and would red if any of the four moved. `CLOCK_REFRESH_CYCLES` by contrast is
/// PUBLIC and is IMPORTED, never mirrored.
const LADDER_MAX_SPINS: u64 = 10;
const LADDER_MAX_YIELDS: u64 = 20;
const LADDER_PARK_MIN_NS: u64 = 1_000;
const LADDER_PARK_MAX_NS: u64 = 1_000_000;

/// PROVES (design claim-register row 3, made executable): in BOTH recorded captures the RTO ladder is
/// genuine exponential BACKOFF and not a coincidence — its intervals DOUBLE from the FIRST RTO on — while
/// the leading TLP interval does NOT, which is the timing signature the counters later confirmed.
///
/// ANTI-FAKE: *"~210 ms is the retransmit timeout"* is a single number, and a single number cannot be
/// distinguished from a typo, a mis-parse, or an unrelated timer. What authenticates it is its OWN internal
/// structure — `210 → 407 → 866 → 1665` is a clean ×2 ladder, and a coincidental base does not double three
/// consecutive times — reproduced INDEPENDENTLY in two captures taken with different kernel settings. That
/// is the differential control INSIDE the measurement, which is why the number may be used as a design
/// input at all. Edit any digit of either recorded ladder and the ratio check reds.
///
/// ★ THE LEADING INTERVAL IS ASSERTED **NOT** TO DOUBLE, IN BOTH CAPTURES. ★ `213 → 215` and `208 → 210`
/// are ~1% steps, not ×2 ones. Once the counters attributed them (`the_kernel_counters_separate_the_tail_loss_probe_from_the_retransmit_timeouts`)
/// that ~1% step stopped being an anomaly and became the SIGNATURE of a Tail Loss Probe preceding the first
/// true RTO — so this assertion now guards the SEPARATION rather than an open question. If the leading
/// interval ever starts doubling, the capture no longer contains a distinguishable TLP and every constant
/// derived per-mechanism below must be re-attributed rather than the range widened.
#[test]
fn both_recorded_captures_show_a_doubling_rto_ladder_behind_a_non_doubling_leading_probe() {
    for (label, ladder) in [("capture A", &CAPTURE_A_MS[..]), ("capture B", &CAPTURE_B_MS[..])] {
        // Index 0 is the TLP, index 1 is the first RTO: the step between them must NOT be a doubling.
        let (probe, first_rto) = (ladder[0], ladder[1]);
        assert!(
            first_rto * 10 < probe * 18,
            "{label}: the leading interval {probe} ms -> {first_rto} ms now looks like a DOUBLING. The \
             recorded captures show a ~1% step there, which is the Tail Loss Probe preceding the first \
             true RTO — the separation the kernel counters CONFIRMED. If the data really changed, the two \
             mechanisms are no longer distinguishable in this capture and every per-mechanism constant \
             must be re-attributed, deliberately"
        );

        // From the FIRST RTO on, the ladder must double (+/- 10%).
        for pair in ladder[1..].windows(2) {
            let (prev, next) = (pair[0], pair[1]);
            assert!(
                next * 10 >= prev * 18 && next * 10 <= prev * 22,
                "{label}: RTO BACKOFF AUTHENTICATION FAILED — {prev} ms -> {next} ms is not a doubling \
                 (+/-10%). The ×2 ladder is the internal differential that makes the RTO base a \
                 MEASUREMENT rather than a number someone typed; without it the floor every L5.1 constant \
                 is derived from is unauthenticated (rule 8), and the derivation must be re-opened rather \
                 than the range widened"
            );
        }
    }

    // The two floors are taken at the WORST (largest) end ACROSS both captures — see each constant's own
    // derivation. Asserted against the data rather than restated, so a capture edited without its floor
    // (or a floor edited without its capture) reds here.
    assert_eq!(
        RTO_FLOOR_NS,
        CAPTURE_A_MS[1].max(CAPTURE_B_MS[1]) * 1_000_000,
        "the RTO floor must be the largest FIRST-RTO interval across both captures ({} / {} ms): a larger \
         floor is a stricter bound on `T`, so the maximum can only over-constrain, and it stays correct \
         whichever capture is kept",
        CAPTURE_A_MS[1],
        CAPTURE_B_MS[1]
    );
    assert_eq!(
        TLP_FLOOR_NS,
        CAPTURE_A_MS[0].max(CAPTURE_B_MS[0]) * 1_000_000,
        "and the TLP floor must be the largest LEADING interval across both captures ({} / {} ms) — a \
         different mechanism, kept as its own number so the two can never be conflated",
        CAPTURE_A_MS[0],
        CAPTURE_B_MS[0]
    );
}

/// PROVES (design claim-register row 6, **RESOLVED** — and the resolution made executable): the leading
/// interval is a **Tail Loss Probe** and the second is the **first RTO**, because the kernel's own event
/// counters account for every retransmit on the wire with no residual.
///
/// THE IDENTITY: `TcpExtTCPLossProbes(+1) + TcpExtTCPTimeouts(+4) == retransmits observed(5)`.
///
/// ANTI-FAKE — ★ THIS IS THE DIFFERENTIAL CONTROL THAT SETTLED A QUESTION TIMING COULD NOT (rule 8). ★
/// Deltas alone cannot attribute a mechanism: `208 → 210` is consistent with a TLP followed by an RTO, with
/// two RTOs on a jittery timer, and with an unrelated timer firing twice. THREE independently sourced
/// quantities that close exactly is a different kind of evidence — two kernel counters, incremented by
/// different code paths, summing to a count taken off the wire. A single mis-attributed retransmit breaks
/// the identity, and so does an edited counter, which is why the numbers live here as an assertion instead
/// of in prose.
///
/// ★ AND WHAT THIS TEST DELIBERATELY DOES NOT CLAIM. ★ That the two mechanisms COINCIDE (~208 vs ~210 ms)
/// is a property of THIS venue: loopback SRTT is microseconds, so each lands on its own floor. On a venue
/// with a larger SRTT they would be expected to diverge — an expectation nobody has measured, carried as
/// the UNVERIFIED row in `l51_derivation.rs` and gated on nowhere (rule 6). The separation is proven; the
/// coincidence is disclosed.
///
/// *(The transcript is owed into `deploy/l5/evidence/`. No `[E:…]` citation is written here yet: design
/// §5.5 records that `evidence_transcripts.rs`'s `evidence_dir()` is hardcoded to `deploy/l3c/evidence`, so
/// a citation from an L5.1 file to an L5.1 transcript is unresolvable BY CONSTRUCTION and would red `just
/// guardrails`. Widening it is a MECHANISM change owed its own review and mutation proof; the citation is a
/// one-line add afterwards.)*
#[test]
fn the_kernel_counters_separate_the_tail_loss_probe_from_the_retransmit_timeouts() {
    assert_eq!(
        CAPTURE_B_LOSS_PROBES + CAPTURE_B_TIMEOUTS,
        CAPTURE_B_RETRANSMITS,
        "COUNTER CONSERVATION FAILED: {CAPTURE_B_LOSS_PROBES} TLP + {CAPTURE_B_TIMEOUTS} RTO does not \
         account for the {CAPTURE_B_RETRANSMITS} retransmits observed on the wire. The identity closing \
         with NO residual is the whole reason the mechanisms are separable at all — with a residual, some \
         retransmit is unattributed and `first retransmit` is once again not known to be either event"
    );
    assert_eq!(
        CAPTURE_B_LOSS_PROBES, 1,
        "exactly ONE Tail Loss Probe: more than one and the LEADING interval is no longer uniquely the TLP, \
         so the per-mechanism attribution of the ladder below it does not follow"
    );
    assert_eq!(
        CAPTURE_B_MS.len() as u64,
        CAPTURE_B_RETRANSMITS,
        "and the recorded deltas must be exactly the retransmits the counters account for — a capture with \
         more or fewer intervals than the identity covers is a different capture"
    );
    // The mechanism ORDERING (`RTO >= TLP`) that this separation exists to protect is enforced at COMPILE
    // TIME, next to the two constants — see the `const _: () = assert!(…)` there. It was a runtime clause
    // here until clippy's `assertions_on_constants` pointed out that both operands are `const`: a tree with
    // the rows swapped now fails to BUILD instead of failing when someone runs this test.
}

/// PROVES (design claim-register row 5, the arithmetic half): the detector's own idle cadence re-derives
/// to ≈985 ms from `CLOCK_REFRESH_CYCLES` and the shipped backoff ladder.
///
/// ANTI-FAKE: `CLOCK_REFRESH_CYCLES` is IMPORTED from `conclave_core::liveness`, never mirrored, so
/// changing the cadence from 1024 immediately moves this derivation and reds it — the constant can never
/// drift out from under the analysis that priced it (the DEBT-5/DEBT-6 failure mode, one level up).
/// `black_box` keeps the chain a RUNTIME re-derivation rather than something the compiler folds into a
/// constant assertion.
///
/// THE DERIVATION, spelled out because a number with no derivation is what this rule exists to forbid:
/// one refresh window is `CLOCK_REFRESH_CYCLES` consecutive zero-work `idle` calls. Calls `0..10` spin and
/// `10..30` yield (both ≈0), calls `30..40` park `1, 2, 4, … 512 µs` (a geometric sum of `1023 µs`), and
/// calls `40..1024` park at the `1 ms` cap (`984 ms`). Total `≈ 985.0 ms`.
#[test]
fn the_derived_idle_cadence_is_the_dominant_term_and_re_derives_from_the_public_cadence_constant() {
    let park_calls = CLOCK_REFRESH_CYCLES.saturating_sub(LADDER_MAX_SPINS + LADDER_MAX_YIELDS);
    // The doubling phase runs until the park reaches the cap: `park_min << shift >= park_max`.
    let mut ramp_ns = 0u64;
    let mut ramp_calls = 0u64;
    let mut park = LADDER_PARK_MIN_NS;
    while park < LADDER_PARK_MAX_NS && ramp_calls < park_calls {
        ramp_ns += park;
        ramp_calls += 1;
        park *= 2;
    }
    let capped_calls = park_calls - ramp_calls;
    let cadence_ns = std::hint::black_box(ramp_ns + capped_calls * LADDER_PARK_MAX_NS);

    assert_eq!(
        ramp_calls, 10,
        "the doubling phase must be the 10 parks 1,2,4,…,512 µs before the 1 ms cap binds"
    );
    assert!(
        (980_000_000..=990_000_000).contains(&cadence_ns),
        "IDLE-CADENCE DERIVATION DRIFT: one clock-refresh window re-derives to {cadence_ns} ns, not the \
         ≈985 ms SPEC §10 records. Inputs: CLOCK_REFRESH_CYCLES={CLOCK_REFRESH_CYCLES} (imported), ladder \
         = {LADDER_MAX_SPINS} spins -> {LADDER_MAX_YIELDS} yields -> park {LADDER_PARK_MIN_NS} ns doubling \
         to {LADDER_PARK_MAX_NS} ns. A constant moved and every L5.1 bound derived from this term must be \
         redone — do NOT widen this range"
    );

    // ★ THE ORDERING IS THE FINDING (SPEC §10): OURS DOMINATES THE NETWORK FLOOR. ★ Taken against the
    // RTO — the timeout that governs a repair — because that is the slower of the two mechanisms and
    // therefore the one that could most plausibly rival our cadence. Against the TLP the ratio is only
    // wider, so this is the conservative direction for a "ours dominates" claim.
    let ratio_tenths = cadence_ns * 10 / RTO_FLOOR_NS;
    assert!(
        (40..=55).contains(&ratio_tenths),
        "THE TERM ORDERING MOVED: the detector's own idle cadence ({cadence_ns} ns) is {}.{}x the MEASURED \
         TCP RTO floor ({RTO_FLOOR_NS} ns), not the ≈4.6x SPEC §10 records. That ratio is the rung's \
         finding and it binds the design: because OUR term dominates, a disappointing detection latency is \
         fixed by our IDLE STRATEGY (a D13 question the drift gate arbitrates) and NOT by the network. If \
         the ordering ever inverts, that conclusion is void and must be re-argued",
        ratio_tenths / 10,
        ratio_tenths % 10
    );
    // ★ ONE CONJUNCT, NOT TWO — AND THE SECOND ONE'S ABSENCE IS THE POINT (rule 1). ★ This asserted
    // `cadence > RTO && cadence > TLP` until clippy's `redundant_comparisons` showed the right-hand side
    // could never fail independently: the compile-time `RTO >= TLP` ordering by the constants makes the
    // LEFT conjunct IMPLY the right one. It read as two checks and was one check plus a tautology — a
    // check blind to exactly the thing it appeared to add.
    //
    // The composed claim ("our cadence dominates BOTH network mechanisms") is still FULLY proven, as a
    // CHAIN across two guards rather than as one conjunction:
    //     cadence > RTO          — here, at runtime, against the re-derived cadence
    //     RTO     >= TLP         — at COMPILE TIME, by the const assertion at the constants
    //     ⇒ cadence > TLP
    // The chain's second link cannot be silently dropped: removing it makes nothing red, it makes the tree
    // fail to build. That is why the redundant conjunct is deleted rather than kept behind an `#[allow]`.
    assert!(
        cadence_ns > RTO_FLOOR_NS,
        "and the direction itself: a detector cannot resolve anything faster than its own observation \
         cadence, so our cadence ({cadence_ns} ns) dominating the RTO floor ({RTO_FLOOR_NS} ns) is what \
         makes the network NOT the binding term. Dominance over the EARLIEST recovery attempt \
         ({TLP_FLOOR_NS} ns) follows by the compile-time `RTO >= TLP` ordering and is not re-asserted here"
    );
}

/// PROVES (design claim-register row 5, the MEASURED half — the literals above are a claim, and this is
/// what makes it checkable): the SHIPPED `IdleStrategy::backoff()` really does take ≈985 ms of wall time to
/// complete one `CLOCK_REFRESH_CYCLES` window of zero-work idles.
///
/// ANTI-FAKE: the four ladder parameters are PRIVATE to `conclave_core::idle`, so the arithmetic
/// re-derivation above cannot see them change — it would stay green against a park cap raised 10x, and the
/// design's dominant term would be silently wrong by an order of magnitude. This arm feeds the REAL
/// producer (the shipped enum, through its public `idle`) and times it, which is the only way that literal
/// mirror is authenticated at all.
///
/// ★ THE LOWER BOUND IS THE TOOTH AGAINST A SHRUNKEN LADDER. ★ `thread::sleep` may overshoot arbitrarily
/// under load — a loaded box makes the window LONGER, never shorter — so the lower bound cannot flake and
/// cannot be reached by a slow box. It is set at 900 ms, ~8.6% below the derived 985 ms, tolerating only
/// timer granularity: a park cap cut to 500 µs would halve the window and red here.
///
/// # ★ FIND-C-1 — THE UPPER BOUND USED TO BE A 10 s LIVENESS GUARD, AND THAT WAS A RULE-7 GAP ★
///
/// The old ceiling permitted a window **2.5× LARGER than `LINK_PROGRESS_TIMEOUT` itself**, and this file
/// referenced that constant nowhere. **A window at or above `T` excludes a healthy idle follower BEFORE ITS
/// OWN FIRST BEAT IS DUE** — on every link, at every `n`, forever; at n ≥ 3 that is the self-inflicted
/// majority loss this rung exists to prevent, arriving through the DETECTOR's own resolution rather than
/// through any peer.
///
/// **Its root is the same as FIND-1-3's, one axis over: the MEASURED window and `T` never appeared in the
/// same assertion.** This file measured the window, `l51_derivation.rs` gated `T`, and the two never met —
/// so the derivation connecting them was prose, however carefully written. Rule 7 is exactly that split.
///
///  * **GATED (physics):** `measured < LINK_PROGRESS_TIMEOUT`. A follower must be able to complete one
///    refresh window — and therefore emit one beat — inside the timeout that judges it. ~3× margin on this
///    box and ~3.6× on the container venues, so it cannot flake.
///  * **DISCLOSED, NOT GATED (rule 6):** the design's own `2 × measured + 3 × RTO_FLOOR ≤ T`, i.e. a window
///    ceiling of `(T − 3·RTO)/2`. That is the same sum `l51_derivation.rs` binds `T` with, read backwards
///    as a bound on the window — and on this dev box it leaves only ~21% headroom, so gating it would make
///    a loaded laptop fail a correct tree. Both figures are computed and carried in the failure message, so
///    the day the tight one inverts, the reader sees it.
///
/// **The cost, stated: this file no longer "names no new symbol".** That property let the implementer run
/// it before writing a line, and it is now spent — the surface exists, and closing a majority-loss gap
/// outranks preserving a Step-2 convenience. The RED-transcript record in `l51_arrival_observation.rs`'s
/// header stands as the historical fact it always was.
#[test]
fn the_shipped_backoff_ladder_really_takes_the_derived_idle_cadence_to_complete_one_refresh_window() {
    let mut idle = IdleStrategy::backoff();
    let start = Instant::now();
    for _ in 0..CLOCK_REFRESH_CYCLES {
        idle.idle(0);
    }
    let measured = start.elapsed();

    assert!(
        measured >= Duration::from_millis(900),
        "IDLE-CADENCE MEASUREMENT BELOW ITS DERIVATION: one {CLOCK_REFRESH_CYCLES}-cycle refresh window of \
         the SHIPPED `IdleStrategy::backoff()` took {measured:?}, well under the ≈985 ms SPEC §10 derives \
         from the ladder. Only a change to the private ladder constants can do this, and it invalidates the \
         rung's dominant term: the whole L5.1 derivation rests on OUR cadence dominating the measured \
         213–215 ms network floor by ≈4.6x. A slow box can only make this LONGER, so this bound cannot \
         flake — re-derive the constants, do not lower it"
    );
    // ★ FIND-C-1. ★ The GATED bound is physics: a follower must be able to complete one refresh window —
    // and so emit one beat — inside the timeout that judges it. The DISCLOSED bound is the design's own
    // sum read backwards as a ceiling on the window; it is computed and reported, never gated, because on
    // this dev box it leaves ~21% headroom and gating it would fail a correct tree under load (rule 6).
    let disclosed_ceiling = Duration::from_nanos((LINK_PROGRESS_TIMEOUT.as_nanos() as u64 - 3 * RTO_FLOOR_NS) / 2);
    assert!(
        measured < LINK_PROGRESS_TIMEOUT,
        "★ A REFRESH WINDOW AT OR ABOVE THE PROGRESS TIMEOUT EXCLUDES EVERY HEALTHY IDLE FOLLOWER (FIND-C-1). ★\n  \
         measured window          {measured:?}\n  \
         LINK_PROGRESS_TIMEOUT    {LINK_PROGRESS_TIMEOUT:?}   <- GATED: the follower cannot emit its first \
         beat before the timeout that judges it, so every link is excluded before it can prove it is alive. \
         At n >= 3 the survivors fall below `k` and a healthy cluster stalls commit permanently.\n  \
         design ceiling (2*w + 3*RTO <= T)  {disclosed_ceiling:?}   <- DISCLOSED, NOT GATED: the same sum \
         `l51_derivation.rs` binds `T` with, read backwards. If the measured window has passed THIS, the \
         shipped `T` no longer covers its own derivation even though the physics gate above still holds — \
         re-derive `T`, or fix the idle strategy, before the physics bound is what stops you"
    );
}
