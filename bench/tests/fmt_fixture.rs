//! Pure, deterministic display-contract fixtures for `conclave_bench::fmt` (DEBT-3, Prong 1).
//!
//! These fixtures relocate the "the machine line stays a BARE integer while the human table
//! AUTO-SCALES through `fmt_ns`" contract off the load-fragile live-`floor` sweep in
//! `fmt_units.rs` and onto pure functions of a hand-built curve. Nothing here spawns a
//! binary, sweeps a probe, or depends on any offered rate SUSTAINING — so nothing here can
//! flake under the concurrent-`floor` oversubscription DEBT-3 is about. The contract is
//! proven exhaustively and robustly, which is what lets the `fmt_units.rs` retarget key its
//! live wiring proof on the unconditionally-emitted header instead of on a sustained rate.
//!
//! Anti-fake: every expected string is a LITERAL, independently written from `fmt_ns`'s
//! documented spec — a broken auto-scaler (wrong 1000 / 1_000_000 cut point, wrong divisor,
//! one-decimal formatting, the Greek-mu glyph U+03BC instead of the U+00B5 MICRO SIGN, or —
//! caught by keeping the offered RATE a bare integer — auto-scaling a value that must not be
//! scaled) renders a different string and fails.

use conclave_bench::drift::CurvePoint;
use conclave_bench::fmt::{fmt_ns, render_curve_table};

/// The µs UNIT token. A rendered latency cell separates value and unit by a space
/// ("1.00 µs"), so whitespace-tokenising a cell yields the value then this unit token.
/// Written with the explicit U+00B5 MICRO SIGN escape so the visually identical Greek small
/// letter mu (U+03BC) glyph trap cannot silently slip in via a copy-paste.
const MU: &str = "\u{00B5}s";

/// The exact, data-independent header note `render_curve_table` emits as its FIRST line —
/// the load-bearing contract sentence telling downstream readers that the MACHINE lines, not
/// this human table, are the parsed contract. `floor` prints it verbatim.
const HEADER_NOTE: &str = "human-readable curve (display only; the machine lines above are the parsed contract):";

/// The exact column-header labels, in order. Asserted as a whitespace-token sequence so the
/// pin is on the LABELS and their order, independent of the (cosmetic) column padding width.
const COLUMN_LABELS: [&str; 7] = ["offered/s", "min", "p99", "p99.9", "p99.99", "p99.999", "max"];

/// PROVES: `fmt_ns` selects ns / µs / ms at the EXACT `>= 1000` and `>= 1_000_000` cut
/// points, renders the auto-scaled bands to two decimals with the U+00B5 micro sign, and is
/// total (never panics) on the extreme `u64::MAX`.
///
/// ANTI-FAKE: the paired boundary values 999-vs-1000 and 999_999-vs-1_000_000 pin the unit
/// cut points to the exact integers; the literal strings pin the divisor, decimal count, and
/// glyph. `fmt_ns(999_999)` == "1000.00 µs" pins that a value which ROUNDS to 1000.00 at
/// {:.2} still stays in the µs band (it is `< 1_000_000`), not promoted to ms. A stub, a `>`
/// where the spec says `>=`, a 1024 divisor, one-decimal formatting, or the Greek-mu glyph
/// each produces a different string and fails. This is the robust, sweep-free home of the
/// `fmt_ns` contract (SPEC §8 D3: a display-only, off-hot-path layer carries no tail budget).
#[test]
fn fmt_ns_selects_the_exact_ns_us_ms_bands_with_the_micro_sign() {
    // ns band: bare integer nanoseconds, no scaling, strictly below the 1000 cut.
    assert_eq!(fmt_ns(0), "0 ns");
    assert_eq!(fmt_ns(999), "999 ns");

    // µs band: [1000, 1_000_000), two decimals, U+00B5 micro sign.
    assert_eq!(
        fmt_ns(1000),
        format!("1.00 {MU}"),
        "exactly 1000 ns crosses into µs (>= cut)"
    );
    assert_eq!(fmt_ns(2291), format!("2.29 {MU}"));
    assert_eq!(
        fmt_ns(999_999),
        format!("1000.00 {MU}"),
        "999_999 ns is < 1_000_000 so it stays µs even though {{:.2}} rounds the mantissa to 1000.00"
    );

    // ms band: >= 1_000_000, two decimals.
    assert_eq!(
        fmt_ns(1_000_000),
        "1.00 ms",
        "exactly 1_000_000 ns crosses into ms (>= cut)"
    );
    assert_eq!(fmt_ns(9_990_000), "9.99 ms");

    // Total on the extreme input — returning at all proves no overflow/panic — classified ms.
    assert!(
        fmt_ns(u64::MAX).ends_with(" ms"),
        "the largest possible ns value must classify as ms without panicking; got {:?}",
        fmt_ns(u64::MAX)
    );
}

/// PROVES (the DEBT-3 decoupling hinge): `render_curve_table` emits its header note AND
/// column header even for an EMPTY curve — exactly two lines, no data rows.
///
/// ANTI-FAKE + WHY IT MATTERS: this is the property the `fmt_units.rs` retarget relies on.
/// Because the header is emitted UNCONDITIONALLY (independent of any curve point, hence
/// independent of whether any offered rate sustained), a live `floor` wiring proof can key
/// on it without coupling to dev-box throughput sustainability. A renderer that only printed
/// the header when the curve is non-empty (making the retarget's decoupling false) fails here.
#[test]
fn render_curve_table_emits_the_header_even_for_an_empty_curve() {
    let lines = render_curve_table(&[]);
    assert_eq!(
        lines.len(),
        2,
        "an empty curve renders exactly the note + column header, no data rows; got {lines:?}"
    );
    assert_eq!(lines[0], HEADER_NOTE);
    assert_eq!(lines[1].split_whitespace().collect::<Vec<_>>(), COLUMN_LABELS);
}

/// PROVES: `render_curve_table` renders each LATENCY cell through `fmt_ns`'s auto-scaling
/// (per-cell ns / µs / ms with the micro sign) while keeping the OFFERED RATE a bare integer,
/// preserves column order, and emits one row per curve point after the note + column header.
///
/// ANTI-FAKE: the two points straddle both cut points (999 vs 1000 ns; 999_999 vs 1_000_000
/// ns) and span mid-µs and mid-ms, so the expected token vectors encode the exact band
/// selection. A renderer that printed raw integers (no ` ns`/` µs`/` ms` unit token), used
/// the wrong band or divisor or glyph, dropped or reordered a column, or — the distinct teeth
/// here — auto-scaled the offered RATE (token[0] would become "1.00"/"µs" instead of "500")
/// produces different tokens and fails. Whitespace-tokenising the rows pins CONTENT and
/// column ORDER exactly while staying robust to the cosmetic column-padding width.
#[test]
fn render_curve_table_auto_scales_each_latency_cell_and_keeps_the_offered_rate_bare() {
    let curve = vec![
        // Point A straddles the ns→µs cut (999 vs 1000) and the µs→ms cut (999_999 vs 1_000_000).
        CurvePoint {
            offered_ops_per_sec: 500,
            n: 100,
            min: 1,
            p99: 999,
            p99_9: 1000,
            p99_99: 2291,
            p99_999: 999_999,
            max: 1_000_000,
        },
        // Point B sits mid-µs and mid-ms and carries a LARGE offered rate — the bare-integer teeth.
        CurvePoint {
            offered_ops_per_sec: 200_000,
            n: 100,
            min: 1500,
            p99: 3000,
            p99_9: 5000,
            p99_99: 250_000,
            p99_999: 1_500_000,
            max: 9_990_000,
        },
    ];

    let lines = render_curve_table(&curve);

    assert_eq!(
        lines.len(),
        curve.len() + 2,
        "note + column header + one row per point; got {lines:?}"
    );
    assert_eq!(lines[0], HEADER_NOTE);
    assert_eq!(lines[1].split_whitespace().collect::<Vec<_>>(), COLUMN_LABELS);

    // Row A: offered is a BARE integer ("500", never "500.00 µs"); each latency auto-scales to
    // its exact band — bare ns below 1000, µs (micro sign) in [1000, 1e6), ms at/above 1e6.
    assert_eq!(
        lines[2].split_whitespace().collect::<Vec<_>>(),
        [
            "500", "1", "ns", "999", "ns", "1.00", MU, "2.29", MU, "1000.00", MU, "1.00", "ms"
        ]
    );
    // Row B: a large bare-integer offered rate with mid-band µs and ms cells.
    assert_eq!(
        lines[3].split_whitespace().collect::<Vec<_>>(),
        [
            "200000", "1.50", MU, "3.00", MU, "5.00", MU, "250.00", MU, "1.50", "ms", "9.99", "ms"
        ]
    );
}
