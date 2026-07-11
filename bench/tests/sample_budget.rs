//! DEBT-4 — the per-rate sample budget `samples_for_rate`, the RULER's new contract.
//! This is a benchmark-ENGINE change (how many samples a rate is measured with), NOT
//! a product/apply path, so a low-rate grid anchor no longer costs `n/rate` seconds.
//!
//! The two co-equal oracles, treated honestly (mirrors `fmt_units.rs`):
//!
//!  * BEHAVIORAL (this file): the EXACT input→output contract of the pure function
//!    `conclave_bench::harness::samples_for_rate`, pinned with LITERAL expected values
//!    across all three regimes (cap / clamp-to-ceiling / clamp-to-floor) plus every
//!    boundary. This is the ONLY place the CAP behaviour is observable and proven —
//!    see the e2e note in `sample_budget_e2e.rs` for why no fast probe can show it.
//!
//!  * DRIFT: this slice changes the measurement instrument, not any measured
//!    (apply/probe) path, and introduces NO new measured layer. There is therefore no
//!    tail-percentile budget to assert for it — fabricating one would itself violate
//!    SPEC §8 D3 (no invented numbers). The drift-oracle's guarantee is discharged
//!    STRUCTURALLY by the byte-identity e2e in `sample_budget_e2e.rs`: for every
//!    existing small-`--n` caller (the ring e2e's `--n 2000`, fdatasync's `--n 5000`)
//!    the per-rate budget equals the ceiling, so the artifact the drift gate consumes
//!    is byte-for-byte what it was — the prior layers' baselines diff unchanged.
//!
//! The design (authoritative):
//!   samples_for_rate(rate, n_ceiling)
//!       = min(n_ceiling, max(SAMPLE_FLOOR, rate * MAX_MEASURE_SECONDS))
//!   with MAX_MEASURE_SECONDS = 30 and SAMPLE_FLOOR = 50_000; `--n` is now the CEILING.
//!
//! `samples_for_rate` does not exist until Step 3 adds it to `harness`, so this file
//! does not compile until then — the intended RED (same discipline as the
//! `CARGO_BIN_EXE_*` pattern for a not-yet-built target).

use conclave_bench::harness::samples_for_rate;

/// PROVES (regime 1 — the cap, and the WHOLE point of DEBT-4): at a recording-scale
/// ceiling, a low offered rate is measured for at most `MAX_MEASURE_SECONDS` (30) worth
/// of samples instead of `ceiling/rate` seconds.
///
/// ANTI-FAKE (this is the mandatory-negative teeth of the slice): the expected values
/// are LITERALS, not `rate * 30`, so a stub cannot re-derive them from the impl's own
/// constants. Deleting `samples_for_rate` or reverting `run_probe` to flat-n makes
/// these assertions fail — a flat-n implementation returns the ceiling `1_000_000`,
/// which is `!= 60_000` and `!= 300_000`. An off-by-a-constant in `MAX_MEASURE_SECONDS`
/// (e.g. 20 or 60) also moves both values.
#[test]
fn samples_for_rate_caps_a_low_rate_to_thirty_measure_seconds() {
    // rate*30 sits below the ceiling, so `min(ceiling, max(FLOOR, rate*30)) == rate*30`.
    // rate 2_000  -> 2_000*30  = 60_000   (was 1e6/2_000  = 500 s of samples at flat-n 1e6)
    // rate 10_000 -> 10_000*30 = 300_000  (was 1e6/10_000 = 100 s of samples at flat-n 1e6)
    assert_eq!(samples_for_rate(2_000, 1_000_000), 60_000, "rate 2000 caps to 2000*30");
    assert_eq!(
        samples_for_rate(10_000, 1_000_000),
        300_000,
        "rate 10000 caps to 10000*30"
    );
}

/// PROVES (regime 2 — clamp to the ceiling): a mid/high rate whose `rate*30` exceeds
/// the ceiling is measured with exactly the ceiling of samples — the outer `min`
/// dominates, so these callers are UNCHANGED from flat-n.
///
/// ANTI-FAKE: the expected value is the ceiling `1_000_000` as a LITERAL. An
/// implementation that dropped the outer `min` would return `15_000_000` /
/// `60_000_000` (the raw `rate*30`), failing both. A swapped `min`/`max` would also
/// diverge. Paired with the cap test above, these two pin the `min(ceiling, …)`
/// crossover from both sides.
#[test]
fn samples_for_rate_leaves_a_mid_or_high_rate_at_the_ceiling() {
    // rate 500_000   -> 500_000*30   = 15_000_000 -> min(1e6, 15e6) = 1_000_000
    // rate 2_000_000 -> 2_000_000*30 = 60_000_000 -> min(1e6, 60e6) = 1_000_000
    assert_eq!(
        samples_for_rate(500_000, 1_000_000),
        1_000_000,
        "500k clamps down to the ceiling"
    );
    assert_eq!(
        samples_for_rate(2_000_000, 1_000_000),
        1_000_000,
        "2M clamps down to the ceiling"
    );
}

/// PROVES (regime 3 — clamp UP to `SAMPLE_FLOOR`): a rate so slow that `rate*30` is
/// below the floor is still measured with `SAMPLE_FLOOR` samples, and the exact
/// floor crossover is pinned to the integer.
///
/// ANTI-FAKE: `50_000` is a LITERAL, so a missing inner `max` (which would return the
/// tiny `rate*30`) fails. The 1666/1667 straddle pins the `>=`-vs-`>` comparison to
/// the exact integer: `rate*30 == 50_000` has NO integer solution (50_000/30 = 1666.67),
/// so the tightest observable crossover is 1666 (49_980, below → clamped to 50_000) vs
/// 1667 (50_010, above → passes through). An off-by-one or a flipped comparison moves
/// one of the two.
#[test]
fn samples_for_rate_clamps_up_to_the_sample_floor_below_it() {
    // rate 1_000 -> 1_000*30 = 30_000 < 50_000 -> 50_000 (ceiling 1e6 does not bite).
    assert_eq!(
        samples_for_rate(1_000, 1_000_000),
        50_000,
        "a very slow rate still gets the floor"
    );

    // The exact floor crossover, straddled (no integer rate makes rate*30 == 50_000):
    assert_eq!(
        samples_for_rate(1_666, 1_000_000),
        50_000,
        "1666*30=49_980 < floor -> floor"
    );
    assert_eq!(
        samples_for_rate(1_667, 1_000_000),
        50_010,
        "1667*30=50_010 > floor -> 50_010"
    );
}

/// PROVES (byte-identity for small-ceiling callers): when `--n` (the ceiling) is BELOW
/// the `SAMPLE_FLOOR`, the outer `min` returns the ceiling for EVERY rate — low or
/// high — so the artifact is byte-identical to the old flat-n behaviour. This is the
/// contract the ring e2e (`--n 2000`) and fdatasync (`--n 5000`) recordings depend on.
///
/// ANTI-FAKE: every expected value is the exact ceiling passed in. A `max`-only
/// implementation (dropping the outer `min`) would return `max(50_000, rate*30)` —
/// `50_000` at ceiling 2000 or a huge `rate*30` — never the ceiling, failing here.
/// This is the assertion that certifies "no observable change for existing callers".
#[test]
fn samples_for_rate_ceiling_dominates_below_the_floor_byte_identical_to_flat_n() {
    // ceiling 2000 (the ring e2e caller): both a low and a high rate collapse to 2000.
    assert_eq!(samples_for_rate(2_000, 2_000), 2_000, "e2e: low rate at ceiling 2000");
    assert_eq!(
        samples_for_rate(2_000_000, 2_000),
        2_000,
        "e2e: high rate at ceiling 2000"
    );
    // ceiling 5000 (the fdatasync caller): its whole grid [25, 100, 5000] -> 5000.
    assert_eq!(
        samples_for_rate(25, 5_000),
        5_000,
        "fdatasync: lowest grid rate at ceiling 5000"
    );
    assert_eq!(
        samples_for_rate(5_000, 5_000),
        5_000,
        "fdatasync: highest grid rate at ceiling 5000"
    );
}

/// PROVES (the exact `min` crossover, at `n_ceiling == rate * MAX_MEASURE_SECONDS`):
/// the outer clamp is pinned to the integer where the ceiling and `rate*30` are equal.
///
/// ANTI-FAKE: at `rate == 500_000`, `rate*30 == 15_000_000`. The three ceilings
/// 15_000_000 / 15_000_001 / 14_999_999 pin which operand the `min` selects at, just
/// above, and just below equality. A swapped `min`/`max`, a `<`-vs-`<=`, or an
/// off-by-one at the clamp moves one of the three. Literal expected values, no ranges.
#[test]
fn samples_for_rate_pins_the_exact_min_crossover_at_ceiling_equals_rate_seconds() {
    assert_eq!(
        samples_for_rate(500_000, 15_000_000),
        15_000_000,
        "equal: min picks either, = 15e6"
    );
    assert_eq!(
        samples_for_rate(500_000, 15_000_001),
        15_000_000,
        "ceiling just above: rate*30 wins"
    );
    assert_eq!(
        samples_for_rate(500_000, 14_999_999),
        14_999_999,
        "ceiling just below: ceiling wins"
    );
}
