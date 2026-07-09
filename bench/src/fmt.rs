//! Operator-display formatting for the bench console output.
//!
//! This module is a PURE, display-only rendering layer. It runs only AFTER a probe
//! sweep or a baseline assembly has finished: it sits on no measured (apply/probe)
//! path, introduces no new measured layer, and never touches the machine-readable
//! contract — the `RUN VALID` / `RUN INVALID` / `SUMMARY` / `ASSEMBLED` lines and the
//! [`RunArtifact`](crate::drift::RunArtifact) JSON that downstream tooling parses. Its
//! sole job is to make a recorded latency curve legible to a human operator.

use crate::drift::CurvePoint;

/// Render a raw nanosecond latency as a human-readable, auto-scaled string, with the
/// unit jumping at each factor of 1000:
///
/// * `ns < 1_000` → bare nanoseconds, e.g. `"999 ns"`.
/// * `1_000 <= ns < 1_000_000` → microseconds, two decimals, the U+00B5 MICRO SIGN,
///   e.g. `"2.29 µs"`.
/// * `ns >= 1_000_000` → milliseconds, two decimals, e.g. `"1.00 ms"`.
///
/// Pure and total: it never panics for any `u64` (including `u64::MAX`) — the scaling
/// division is done in `f64`, which cannot overflow, and no value is indexed or
/// narrowed. The microsecond unit deliberately uses the MICRO SIGN (U+00B5), NOT the
/// visually identical Greek small letter mu (U+03BC).
pub fn fmt_ns(ns: u64) -> String {
    if ns < 1_000 {
        format!("{ns} ns")
    } else if ns < 1_000_000 {
        format!("{:.2} \u{00B5}s", ns as f64 / 1_000.0)
    } else {
        format!("{:.2} ms", ns as f64 / 1_000_000.0)
    }
}

/// Render a recorded tail curve as a human-readable, auto-scaled table (display only).
///
/// Every latency cell is formatted through [`fmt_ns`], so `floor` and `assemble-baseline`
/// render identically. The returned lines are ADDITIVE console output: the header note
/// tells the operator the machine lines above remain the parsed contract, and no line
/// carries any machine token (`RUN VALID` / `RUN INVALID` / `SUMMARY` / `ASSEMBLED`) or
/// alters the [`RunArtifact`](crate::drift::RunArtifact) the caller wrote. Returned as a
/// `Vec<String>` (mirroring the harness engine's line seam) so the caller prints each
/// line verbatim.
pub fn render_curve_table(curve: &[CurvePoint]) -> Vec<String> {
    let mut lines = Vec::with_capacity(curve.len() + 2);
    lines.push("human-readable curve (display only; the machine lines above are the parsed contract):".to_string());
    lines.push(format!(
        "  {:>12}  {:>12}  {:>12}  {:>12}  {:>12}  {:>12}  {:>12}",
        "offered/s", "min", "p99", "p99.9", "p99.99", "p99.999", "max"
    ));
    for point in curve {
        lines.push(format!(
            "  {:>12}  {:>12}  {:>12}  {:>12}  {:>12}  {:>12}  {:>12}",
            point.offered_ops_per_sec,
            fmt_ns(point.min),
            fmt_ns(point.p99),
            fmt_ns(point.p99_9),
            fmt_ns(point.p99_99),
            fmt_ns(point.p99_999),
            fmt_ns(point.max),
        ));
    }
    lines
}
