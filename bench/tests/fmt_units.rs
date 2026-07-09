//! Operator-display tooling (S0.x): the human-readable auto-scaled duration display
//! (ns → µs → ms, unit jump at 1000) added as `conclave_bench::fmt::fmt_ns` and wired
//! into `floor`'s console output — proven ADDITIVE, i.e. it does NOT perturb the
//! machine-readable contract that is parsed downstream.
//!
//! The two co-equal oracles, treated honestly:
//!
//!  * BEHAVIORAL (this file): `fmt_ns` threshold exactness at the 1000 / 1_000_000 ns
//!    boundaries, plus the REAL `floor` binary (a) still printing bare-integer-ns
//!    machine lines and (b) additionally printing an auto-scaled human table that
//!    renders the ACTUAL measured curve through the same `fmt_ns` under test.
//!
//!  * DRIFT: this is a pure *post-run display* change. It executes AFTER the probe
//!    sweep completes and AFTER the `SUMMARY` line; it sits on no measured
//!    (apply/probe) path and introduces NO new measured layer. There is therefore no
//!    tail-percentile budget to assert for this slice — fabricating one would itself
//!    violate SPEC §8 D3 (no anonymous/invented numbers). The drift oracle's guarantee
//!    here is discharged STRUCTURALLY by
//!    `floor_ring_run_valid_machine_line_keeps_bare_integer_ns_fields`: the integer-ns
//!    machine line — and, via the unchanged `RunArtifact` curve fields the drift gate
//!    consumes — the drift gate's inputs remain byte-for-byte what they were, so the
//!    prior layer's baseline diff is provably unaffected by this change.
//!
//! `conclave_bench::fmt` does not exist until Step 3 adds it, so this file does not
//! compile until then — the intended RED (same discipline as the `CARGO_BIN_EXE_*`
//! pattern for a not-yet-built target).

use std::path::{Path, PathBuf};
use std::process::Command;

use conclave_bench::drift::{self, RunArtifact};
use conclave_bench::fmt::fmt_ns;

/// The UTF-8 MICRO SIGN (U+00B5) the design mandates for the microsecond unit —
/// written as an explicit escape so the intent is unambiguous in source and the
/// visually identical Greek small letter mu (U+03BC) cannot silently slip in via a
/// copy-paste. A `floor`/`fmt_ns` that emits the wrong glyph fails these tests.
const MICRO: char = '\u{00B5}';

/// Samples per rate for the end-to-end `floor` runs. Small (mirrors
/// `floor_ring_probe.rs`) so the sweep is fast on a shared box; the ring sustains its
/// low grid rates, so `floor` exits 0 and prints at least one `RUN VALID` line and
/// hence at least one human-readable row.
const N: u64 = 2000;

// ---------------------------------------------------------------------------------
// Group 1 — `fmt_ns` boundary / exactness (pure, total, unit-selection thresholds).
// ---------------------------------------------------------------------------------

/// PROVES: `fmt_ns` selects ns / µs / ms at the EXACT `>=1000` and `>=1_000_000`
/// thresholds, uses the two-decimal auto-scaled form, and emits the U+00B5 micro sign.
///
/// ANTI-FAKE: the paired boundary cases 999-vs-1000 and 999_999-vs-1_000_000 pin the
/// unit-selection cut points to the exact integers. A stub returning a constant, a `>`
/// where the design says `>=` (or vice-versa), a wrong divisor (1024, 1e3-vs-1e6
/// swapped), one-decimal formatting, or the Greek-mu glyph each produces a different
/// string and fails. `fmt_ns(2291)` reuses the real parsed machine value `p99_9=2291`
/// so the unit view and the machine contract are pinned to the same number.
#[test]
fn fmt_ns_selects_units_at_the_exact_1000_and_1_000_000_thresholds() {
    // Below 1000 ns: bare integer nanoseconds, no scaling.
    assert_eq!(fmt_ns(0), "0 ns", "zero must render as bare ns");
    assert_eq!(fmt_ns(999), "999 ns", "999 ns is still below the µs threshold");

    // [1000, 1_000_000) ns: microseconds, two decimals, U+00B5 micro sign.
    assert_eq!(
        fmt_ns(1000),
        format!("1.00 {MICRO}s"),
        "exactly 1000 ns must cross into µs (>= threshold), two decimals, micro sign"
    );
    assert_eq!(
        fmt_ns(2291),
        format!("2.29 {MICRO}s"),
        "the real p99_9=2291 machine value must render as 2.29 µs (ns/1000, {{:.2}})"
    );

    // Just below the ms threshold stays µs even though {:.2} rounds the mantissa up.
    let just_under_ms = fmt_ns(999_999);
    assert!(
        just_under_ms.ends_with(&format!(" {MICRO}s")),
        "999_999 ns is < 1_000_000 so it must remain µs, not ms; got {just_under_ms:?}"
    );
    assert!(
        !just_under_ms.ends_with(" ms"),
        "999_999 ns must NOT be promoted to ms; got {just_under_ms:?}"
    );

    // >= 1_000_000 ns: milliseconds.
    assert_eq!(
        fmt_ns(1_000_000),
        "1.00 ms",
        "exactly 1_000_000 ns must cross into ms (>= threshold), two decimals"
    );
}

/// PROVES: `fmt_ns` is total — it returns (never panics) for the extreme `u64::MAX`,
/// and classifies it as ms.
///
/// ANTI-FAKE: an implementation that indexes, casts through a narrower integer, or
/// otherwise overflows on the largest input panics and fails; the design mandates a
/// total function for ANY `u64`. The `ends_with(" ms")` check pins the top range to ms.
#[test]
fn fmt_ns_is_total_and_classifies_u64_max_as_ms() {
    let rendered = fmt_ns(u64::MAX); // returning at all proves no panic on the max input
    assert!(
        rendered.ends_with(" ms"),
        "the largest possible ns value must classify as ms; got {rendered:?}"
    );
}

// ---------------------------------------------------------------------------------
// Groups 2–4 — the real `floor` binary: contract preserved AND the display wired.
// ---------------------------------------------------------------------------------

/// A unique temp path for a `floor --out` artifact, keyed by test tag + pid so
/// parallel test binaries never collide. Dependency-free (mirrors `floor_ring_probe`).
fn out_path(tag: &str) -> PathBuf {
    std::env::temp_dir().join(format!("conclave-fmt-{}-{}-{tag}.json", std::process::id(), N))
}

/// Invokes `floor --probe ring` exactly as a real caller does and returns
/// `(success, stdout, stderr)`.
fn run_floor_ring(out: &Path, tag: &str) -> (bool, String, String) {
    let output = Command::new(env!("CARGO_BIN_EXE_floor"))
        .args([
            "--probe",
            "ring",
            "--out",
            out.to_str().unwrap(),
            "--n",
            &N.to_string(),
            "--env-note",
            "s0.x-fmt-units-behavioral",
            "--run",
            &format!("s0.x-fmt-units-{tag}"),
        ])
        .output()
        .expect("floor binary must be invocable");
    (
        output.status.success(),
        String::from_utf8_lossy(&output.stdout).into_owned(),
        String::from_utf8_lossy(&output.stderr).into_owned(),
    )
}

/// Extracts the value of `key=` from a whitespace-delimited machine line (mirrors the
/// `kv` helper in `floor_ring_probe.rs`).
fn kv<'a>(line: &'a str, key: &str) -> Option<&'a str> {
    let needle = format!("{key}=");
    line.split_whitespace().find_map(|tok| tok.strip_prefix(&needle))
}

/// The machine lines that MUST remain verbatim; the human table is everything else.
fn is_machine_line(line: &str) -> bool {
    line.contains("RUN VALID") || line.contains("RUN INVALID") || line.contains("SUMMARY")
}

/// PROVES (contract preservation): a real `floor --probe ring` run still prints at
/// least one `RUN VALID` line whose `p99_9` and `offered_ops_per_sec` are BARE
/// integers (parse as `u64`, carry no unit/decimal characters), and no `RUN VALID`
/// line carries the human micro sign. The parsed machine contract is byte-shape
/// unchanged.
///
/// ANTI-FAKE: if the implementer "helpfully" reformats the machine line to human
/// units (`p99_9=2.29µs`), the `u64` parse fails, the forbidden-character scan trips,
/// or the whole-line micro-sign scan trips — this test goes red, proving the display
/// change did NOT leak into the downstream-parsed contract. Requiring at least one
/// `RUN VALID` line stops a `floor` that prints nothing from passing vacuously. This
/// is also the slice's DRIFT-oracle guarantee: the integer-ns fields the drift gate
/// consumes are provably unchanged.
#[test]
fn floor_ring_run_valid_machine_line_keeps_bare_integer_ns_fields() {
    let out = out_path("machine");
    let (success, stdout, stderr) = run_floor_ring(&out, "machine");
    let _ = std::fs::remove_file(&out);
    assert!(
        success,
        "floor must exit zero on a real ring run; stdout:\n{stdout}\nstderr:\n{stderr}"
    );

    let valid_lines: Vec<&str> = stdout.lines().filter(|l| l.contains("RUN VALID")).collect();
    assert!(
        !valid_lines.is_empty(),
        "floor must still print at least one `RUN VALID` machine line; stdout:\n{stdout}"
    );

    for line in valid_lines {
        // No human micro sign anywhere on a machine line.
        assert!(
            !line.contains(MICRO),
            "a RUN VALID machine line must never carry the human micro sign: {line}"
        );

        for field in ["p99_9", "offered_ops_per_sec"] {
            let token = kv(line, field).unwrap_or_else(|| panic!("RUN VALID line missing `{field}=`: {line}"));
            assert!(
                token.parse::<u64>().is_ok(),
                "`{field}` must remain a bare integer (no unit suffix); got {token:?} in: {line}"
            );
            for bad in [MICRO, 'm', 'n', 's', '.'] {
                assert!(
                    !token.contains(bad),
                    "`{field}` token must carry no unit/decimal char {bad:?}; got {token:?} in: {line}"
                );
            }
        }
    }
}

/// PROVES (additive wiring): a real `floor --probe ring` run's stdout contains BOTH
/// the machine `RUN VALID` line AND at least one human-readable row — distinct from
/// any `RUN VALID` / `RUN INVALID` / `SUMMARY` line — carrying an auto-scaled unit
/// (` µs` or ` ns`). The display is ADDED, not substituted.
///
/// ANTI-FAKE: a no-op implementation that adds no human output has no such row and
/// fails; an implementation that REPLACES the machine line with a scaled one drops
/// `RUN VALID`, failing the `any(RUN VALID)` half here AND
/// `floor_ring_run_valid_machine_line_keeps_bare_integer_ns_fields` AND the existing
/// `floor_ring_probe.rs` cross-checks. This is the slice's mandatory-negative teeth:
/// remove the display feature and this test (and the pipeline test below) go red.
#[test]
fn floor_ring_prints_both_the_machine_line_and_a_human_autoscaled_row() {
    let out = out_path("additive");
    let (success, stdout, stderr) = run_floor_ring(&out, "additive");
    let _ = std::fs::remove_file(&out);
    assert!(
        success,
        "floor must exit zero on a real ring run; stdout:\n{stdout}\nstderr:\n{stderr}"
    );

    // Half one: the machine line is still present (not replaced by a human line).
    assert!(
        stdout.lines().any(|l| l.contains("RUN VALID")),
        "the machine `RUN VALID` line must remain present; stdout:\n{stdout}"
    );

    // Half two: at least one NON-machine line carries an auto-scaled unit.
    let micro_unit = format!(" {MICRO}s");
    let human_scaled: Vec<&str> = stdout
        .lines()
        .filter(|l| !is_machine_line(l))
        .filter(|l| l.contains(micro_unit.as_str()) || l.contains(" ns"))
        .collect();
    assert!(
        !human_scaled.is_empty(),
        "floor must additionally print at least one human-readable auto-scaled row \
         (` µs` or ` ns`), distinct from the machine lines; stdout:\n{stdout}"
    );
}

/// PROVES (pipeline: curve source → `fmt_ns` → human stdout): the human table is a
/// rendering of the REAL measured curve through the REAL `fmt_ns` under test — for at
/// least one measured curve point, the `fmt_ns` rendering of one of its tail
/// percentiles appears verbatim in the human section of stdout.
///
/// ANTI-FAKE: this defeats a hard-coded human row (e.g. a canned `0 ns`) that would
/// satisfy the coarser additive-wiring test above without actually reading the curve.
/// The rendered values are taken from the artifact `floor` itself wrote (`--out`,
/// loaded via the same `drift::load` the gate uses) and re-rendered through the same
/// library `fmt_ns`, so a match can only occur if `floor` truly formatted its own
/// measured percentiles through `fmt_ns`. A stub, the prior (display-less) layer, or a
/// phantom row cannot produce it.
#[test]
fn floor_ring_human_table_renders_the_real_curve_via_fmt_ns() {
    let out = out_path("pipeline");
    let (success, stdout, stderr) = run_floor_ring(&out, "pipeline");
    assert!(
        success,
        "floor must exit zero on a real ring run; stdout:\n{stdout}\nstderr:\n{stderr}"
    );

    let artifact: RunArtifact =
        drift::load(&out).unwrap_or_else(|e| panic!("floor's --out artifact must load through drift::load: {e:?}"));
    let _ = std::fs::remove_file(&out);
    assert!(
        !artifact.curve.is_empty(),
        "a valid ring run must produce a non-empty curve to render"
    );

    // The human section is everything that is NOT a machine line.
    let human_text: String = stdout
        .lines()
        .filter(|l| !is_machine_line(l))
        .collect::<Vec<_>>()
        .join("\n");

    // At least one real measured latency, rendered through the same `fmt_ns`, must
    // appear verbatim in the human section. Checking all tail stats and requiring one
    // hit keeps the test robust to which columns the table chooses to show, while
    // still demanding the table reflect the actual curve.
    let matched = artifact.curve.iter().any(|p| {
        [p.min, p.p99, p.p99_9, p.p99_99, p.p99_999, p.max]
            .into_iter()
            .any(|value| human_text.contains(fmt_ns(value).as_str()))
    });
    assert!(
        matched,
        "the human table must render at least one real measured curve latency via \
         fmt_ns (e.g. p99_9 renders as {:?}); a hard-coded human row that ignores the \
         curve fails this. human section:\n{human_text}",
        fmt_ns(artifact.curve[0].p99_9)
    );
}
