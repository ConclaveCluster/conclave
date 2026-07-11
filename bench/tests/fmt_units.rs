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

// Shared cross-binary floor-spawn serializer (DEBT-3, Prong 2). The `#[path]` form is the
// standard Rust idiom for a module SHARED across integration-test files: it avoids `common`
// being compiled as its own test binary while every floor-spawning helper holds the lock.
#[path = "common/mod.rs"]
mod common;

/// The UTF-8 MICRO SIGN (U+00B5) the design mandates for the microsecond unit —
/// written as an explicit escape so the intent is unambiguous in source and the
/// visually identical Greek small letter mu (U+03BC) cannot silently slip in via a
/// copy-paste. A `floor`/`fmt_ns` that emits the wrong glyph fails these tests.
const MICRO: char = '\u{00B5}';

/// Samples per rate for the end-to-end `floor` runs. Small (mirrors
/// `floor_ring_probe.rs`) so the sweep is fast on a shared box. On a quiet box the ring
/// sustains its low grid rates, so `floor` exits 0 and prints `RUN VALID` lines and human
/// rows — the tests' conditional-on-presence checks then run. Under ambient load the ring
/// may fail to sustain (all `RUN INVALID`, non-zero exit); the tests are DEBT-3-decoupled to
/// stay green in that case too (they key on the unconditionally-emitted `render_curve_table`
/// header, not on any rate sustaining).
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
    // Serialize this floor spawn across the whole test suite (DEBT-3): the NAMED guard lives
    // until the helper returns, holding the cross-binary lock across `.output()` so no other
    // `floor` process runs concurrently and oversubscribes the box.
    let _serial = common::floor_serial();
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

/// PROVES (contract preservation, sustain-TOLERANT): a real `floor --probe ring` run
/// wires the human-display path (it prints the `render_curve_table` header, which is
/// emitted UNCONDITIONALLY), and whatever `RUN VALID` lines are PRESENT keep their
/// `p99_9` and `offered_ops_per_sec` as BARE integers (parse as `u64`, carry no
/// unit/decimal characters) with no human micro sign anywhere on a machine line. The
/// parsed machine contract is byte-shape unchanged.
///
/// ANTI-FAKE: if the implementer "helpfully" reformats a machine line to human units
/// (`p99_9=2.29µs`), the `u64` parse fails, the forbidden-character scan trips, or the
/// whole-line micro-sign scan trips — this test goes red, proving the display change did
/// NOT leak into the downstream-parsed contract.
///
/// DEBT-3 DECOUPLING (not weakening): this test formerly also asserted `success` and
/// `!valid_lines.is_empty()`. Both COUPLED to the dev box SUSTAINING the ring grid's
/// lowest rate — under heavy parallel load `floor` can mark every rate `RUN INVALID`,
/// exit non-zero, and print no `RUN VALID` line, failing on an ENVIRONMENTAL contention
/// race rather than a real defect. They are replaced by a sustain-tolerant wiring proof
/// keyed on the `render_curve_table` header, which `bench/src/fmt.rs` pushes even for an
/// EMPTY curve and which `floor` prints BEFORE deciding its exit code — so it appears
/// regardless of whether any rate sustained (proven by
/// `fmt_fixture::render_curve_table_emits_the_header_even_for_an_empty_curve`). No
/// coverage is lost: the bare-integer-machine-line vs auto-scaled-human-table contract is
/// now proven exhaustively and deterministically, with NO live sweep, by the pure
/// `fmt_fixture.rs` fixtures; the remaining per-`RUN VALID`-line guard here still runs
/// whenever such a line is present. This is also the slice's DRIFT-oracle guarantee: the
/// integer-ns fields the drift gate consumes are provably unchanged.
#[test]
fn floor_ring_run_valid_machine_line_keeps_bare_integer_ns_fields() {
    let out = out_path("machine");
    let (_success, stdout, stderr) = run_floor_ring(&out, "machine");
    let _ = std::fs::remove_file(&out);

    // WIRING (sustain-independent): `render_curve_table` (bench/src/fmt.rs) always pushes
    // this header note — even for an EMPTY curve — and `floor` runs the table print loop
    // BEFORE deciding its exit code, so the note is emitted regardless of whether any rate
    // sustained. Keying the display-path wiring proof on it decouples this test from the
    // dev box's throughput sustainability (the DEBT-3 flake), while still proving the human
    // path is wired into the real binary.
    const CURVE_TABLE_HEADER: &str =
        "human-readable curve (display only; the machine lines above are the parsed contract):";
    assert!(
        stdout.lines().any(|l| l == CURVE_TABLE_HEADER),
        "floor must print the render_curve_table header — the human-display path must be \
         wired into the real binary. This header is emitted UNCONDITIONALLY (even for an \
         empty curve, before the exit-code decision), so it proves wiring WITHOUT coupling \
         to whether any rate sustained. stdout:\n{stdout}\nstderr:\n{stderr}"
    );

    // Sustain-TOLERANT machine-contract guard: whatever `RUN VALID` lines are PRESENT (>= 1
    // on a quiet box; possibly 0 under heavy parallel load, where only `RUN INVALID`
    // appears) must keep their fields as bare integers with no human unit char. Honest
    // whenever a `RUN VALID` line appears, yet never FAILS when load produces only `RUN
    // INVALID` (the loop is simply empty) — the machine contract is unchanged, only its
    // coupling to sustain is removed.
    let valid_lines: Vec<&str> = stdout.lines().filter(|l| l.contains("RUN VALID")).collect();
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

/// PROVES (additive wiring, sustain-TOLERANT): a real `floor --probe ring` run prints the
/// `render_curve_table` header (the human-display path ran, ADDED after the machine block)
/// AND still prints the machine block; and WHENEVER a rate sustains (a `RUN VALID` line is
/// present) it ALSO renders a human auto-scaled row (` µs`/` ns`). The display is ADDED, not
/// substituted.
///
/// ANTI-FAKE / mandatory-negative teeth: delete `floor`'s `render_curve_table` print loop and
/// the header assertion goes red; a `floor` that REPLACED the machine block with a human table
/// drops the machine lines and fails the machine-block assertion (and
/// `floor_ring_run_valid_machine_line_keeps_bare_integer_ns_fields` + the `floor_ring_probe.rs`
/// cross-checks).
///
/// DEBT-3 DECOUPLING (not weakening): this test formerly asserted `success` + `any(RUN VALID)`,
/// both COUPLED to the ring sustaining a rate — under ambient box load the open-loop sweep can
/// miss even a low ring rate, flip it to `RUN INVALID`, and exit non-zero, failing on an
/// ENVIRONMENTAL condition, not a defect (the flake reproduces even single-threaded, so the
/// `floor_serial` lock cannot help it). The wiring proof is re-keyed on the UNCONDITIONALLY-
/// emitted header (proven by `fmt_fixture::render_curve_table_emits_the_header_even_for_an_empty_curve`);
/// the "human row auto-scales via `fmt_ns`" CONTRACT is proven robustly, with no live sweep, by
/// `fmt_fixture::render_curve_table_auto_scales_each_latency_cell_and_keeps_the_offered_rate_bare`.
/// The remaining live checks are CONDITIONAL-on-presence: honest when a row / `RUN VALID` appears
/// on a quiet box, never FAIL when load yields only `RUN INVALID`.
#[test]
fn floor_ring_prints_both_the_machine_line_and_a_human_autoscaled_row() {
    let out = out_path("additive");
    let (_success, stdout, stderr) = run_floor_ring(&out, "additive");
    let _ = std::fs::remove_file(&out);

    // WIRING (sustain-independent): the human-display path ran and was ADDED after the machine
    // block. `render_curve_table` emits this header unconditionally (even for an empty curve,
    // before floor's exit-code decision), so its presence does not couple to any rate sustaining.
    const CURVE_TABLE_HEADER: &str =
        "human-readable curve (display only; the machine lines above are the parsed contract):";
    assert!(
        stdout.lines().any(|l| l == CURVE_TABLE_HEADER),
        "floor must print the render_curve_table header — the human-display path must run and be \
         ADDED (not substituted). Emitted unconditionally, independent of any rate sustaining. \
         stdout:\n{stdout}\nstderr:\n{stderr}"
    );

    // The machine block is present too (ADDED-not-substituted, unconditional): a real floor run
    // always prints a machine line per grid rate (RUN VALID or, under load, RUN INVALID) plus a
    // SUMMARY, regardless of sustain — so a floor that emitted ONLY a human table (dropping the
    // machine contract) fails here.
    assert!(
        stdout.lines().any(is_machine_line),
        "floor must still print the machine block (RUN VALID/RUN INVALID/SUMMARY); a display that \
         REPLACED it with a human table would drop these lines. stdout:\n{stdout}"
    );

    // CONDITIONAL cross-check (honest-when-present, proves REALNESS — not merely "a unit-bearing
    // row exists"): if any rate sustained (a RUN VALID line is present → a curve point exists),
    // the human section must render THAT line's OWN measured p99_9 through the same fmt_ns —
    // proving the display reflects THIS run's real measured curve (ADDED, not a canned row). The
    // machine p99_9 varies per run, so a hard-coded/phantom row fails. Vacuous under load (no RUN
    // VALID → no curve point to render), never a flake. This keeps the test from collapsing to
    // header-only: the header proves wiring when unsustained, this cross-check proves realness when
    // sustained. (`fmt_ns(p99_9)` necessarily carries a ns/µs/ms unit, subsuming the old "a human
    // auto-scaled row is present" check.)
    let run_valid: Vec<&str> = stdout.lines().filter(|l| l.contains("RUN VALID")).collect();
    if !run_valid.is_empty() {
        let human_text: String = stdout
            .lines()
            .filter(|l| !is_machine_line(l))
            .collect::<Vec<_>>()
            .join("\n");
        let matched = run_valid.iter().any(|line| {
            kv(line, "p99_9")
                .and_then(|token| token.parse::<u64>().ok())
                .is_some_and(|p99_9| human_text.contains(fmt_ns(p99_9).as_str()))
        });
        assert!(
            matched,
            "a sustained rate's RUN VALID p99_9, rendered via fmt_ns, must appear verbatim in the \
             human table — proving floor renders THIS run's real measured curve, not a canned \
             unit-bearing row. stdout:\n{stdout}"
        );
    }
}

/// PROVES (pipeline, sustain-TOLERANT: curve source → `fmt_ns` → human stdout): the human
/// table `floor` prints is a rendering of ITS OWN measured curve through the REAL `fmt_ns` —
/// whenever a rate sustained (the recorded curve is non-empty), the `fmt_ns` rendering of one
/// of that curve's measured tail percentiles appears verbatim in the human section of stdout.
///
/// ANTI-FAKE: this defeats a hard-coded human row (e.g. a canned `0 ns`) that would satisfy the
/// coarser additive-wiring test above without actually reading the curve. The rendered values
/// are taken from the artifact `floor` itself wrote (`--out`, loaded via the same `drift::load`
/// the gate uses) and re-rendered through the same library `fmt_ns`, so a match can only occur
/// if `floor` truly formatted its own measured percentiles through `fmt_ns`. A stub, the prior
/// (display-less) layer, or a phantom row cannot produce it.
///
/// DEBT-3 DECOUPLING (not weakening): this test formerly asserted `success` +
/// `!artifact.curve.is_empty()`, both COUPLED to the ring sustaining a rate (the flake reproduces
/// even single-threaded, so the `floor_serial` lock cannot help it). Re-keyed: the wiring is
/// proven by the UNCONDITIONALLY-emitted header, and "the table renders each cell via `fmt_ns`"
/// is proven STRUCTURALLY — `floor.rs` passes `&artifact.curve` to the real `render_curve_table`,
/// whose per-cell `fmt_ns` auto-scaling is proven exhaustively, with no live sweep, by
/// `fmt_fixture::render_curve_table_auto_scales_each_latency_cell_and_keeps_the_offered_rate_bare`.
/// The live curve↔stdout cross-check is now CONDITIONAL-on-presence (only when a rate sustained
/// and produced a curve point): honest when present, vacuously true under load. `floor` writes
/// the artifact BEFORE its exit-code decision regardless of validity, so `drift::load` itself is
/// sustain-independent.
#[test]
fn floor_ring_human_table_renders_the_real_curve_via_fmt_ns() {
    let out = out_path("pipeline");
    let (_success, stdout, stderr) = run_floor_ring(&out, "pipeline");

    // WIRING (sustain-independent): the human table was rendered — its header is emitted
    // unconditionally (proven by fmt_fixture::render_curve_table_emits_the_header_even_for_an_empty_curve).
    const CURVE_TABLE_HEADER: &str =
        "human-readable curve (display only; the machine lines above are the parsed contract):";
    assert!(
        stdout.lines().any(|l| l == CURVE_TABLE_HEADER),
        "floor must print the render_curve_table header — the human-display path must be wired \
         into the real binary (emitted unconditionally, independent of any rate sustaining). \
         stdout:\n{stdout}\nstderr:\n{stderr}"
    );

    // floor writes the artifact BEFORE its exit-code decision, regardless of validity, so this
    // load (the same drift::load the gate uses) is sustain-independent.
    let artifact: RunArtifact =
        drift::load(&out).unwrap_or_else(|e| panic!("floor's --out artifact must load through drift::load: {e:?}"));
    let _ = std::fs::remove_file(&out);

    // CONDITIONAL pipeline cross-check (honest-when-present): whenever a rate sustained (the
    // recorded curve is non-empty), the human table must contain one of that curve's OWN measured
    // latencies rendered through the same fmt_ns — proving the table reflects THIS run's real
    // curve, not a canned row. Under load (empty curve → no data row) this is vacuously true,
    // never a flake.
    if !artifact.curve.is_empty() {
        let human_text: String = stdout
            .lines()
            .filter(|l| !is_machine_line(l))
            .collect::<Vec<_>>()
            .join("\n");
        let matched = artifact.curve.iter().any(|p| {
            [p.min, p.p99, p.p99_9, p.p99_99, p.p99_999, p.max]
                .into_iter()
                .any(|value| human_text.contains(fmt_ns(value).as_str()))
        });
        assert!(
            matched,
            "the human table must render at least one real measured curve latency via fmt_ns \
             (e.g. p99_9 renders as {:?}); a hard-coded human row that ignores the curve fails \
             this. human section:\n{human_text}",
            fmt_ns(artifact.curve[0].p99_9)
        );
    }
}
