//! DEBT-4 e2e — the per-rate sample budget proven WIRED into the production entry
//! point (`floor`), byte-identity-preserving for existing callers, through the REAL
//! `floor` binary over the ring grid. The RULER-change analog of a drift budget: these
//! FAIL only if the Step-3 wiring changes an existing caller's observable artifact.
//!
//! What this file proves, and — deliberately — what it does NOT:
//!
//!  * (a) SMALL-`--n` BYTE-IDENTITY: a `--n 2000` ring run records `n=2000` on every
//!    admitted point (every `RUN VALID` line AND every curve point). This is the
//!    guarantee the small-`--n` callers (this ring e2e, the fdatasync `--n 5000`
//!    recording) rely on — `--n` as a ceiling below the SAMPLE_FLOOR yields the same
//!    flat-n artifact as before, so the drift gate's inputs are unchanged.
//!
//!  * (b) NO SPURIOUS MID-BAND CAP: at a ceiling ABOVE the SAMPLE_FLOOR, every
//!    SUSTAINED ring rate is still measured with the full ceiling of samples — the
//!    per-rate budget did not silently shrink a mid-band rate.
//!
//! Why there is NO end-to-end CAP assertion here, and why "strengthening" one of these
//! into a cap assertion would be VACUOUS (read before editing): the cap fires ONLY for
//! a rate whose `rate * MAX_MEASURE_SECONDS (30)` is below the ceiling, i.e.
//! `rate < ceiling / 30`. The ring grid's LOWEST rate is 500_000 and
//! `500_000 * 30 = 15_000_000`, so for ANY ceiling <= 15_000_000 NO ring rate is ever
//! capped — new-behaviour and old flat-n are BYTE-IDENTICAL on the ring grid. The ring
//! is the only fast, network-free probe (udp/fdatasync would take a real cap but need
//! loopback / block storage and are far too slow for a unit test), so the CAP itself is
//! proven ONLY by the pure unit tests in `sample_budget.rs` (rate 2000 at ceiling 1e6
//! -> 60_000, which is `!= 1_000_000`). Do NOT turn (a) or (b) into an e2e cap
//! assertion on the ring grid — it cannot observe a cap and any such assertion is
//! vacuous.
//!
//! Consequently these two tests are STABLE regression guards: green against both old
//! flat-n and the new wired budget, RED only if the wiring regresses a caller. They
//! reference no not-yet-added symbol, so this file compiles today against the binary
//! (unlike `sample_budget.rs`, which is the intended-RED contract half of the slice).

use std::process::Command;

use conclave_bench::drift::{self, RunArtifact};

// Shared cross-binary floor-spawn serializer (DEBT-3, Prong 2). This DEBT-4 e2e file is the
// SIXTH floor-spawning binary; without this it would run `floor` concurrently with the four
// probe binaries + fmt_units, breaking the "at most one floor at a time" invariant. These two
// tests' `success` assertions are IRREDUCIBLE measurement-validity proofs (they must record a
// valid run to check per-point `n`), so they are NOT decoupled — the lock removes only their
// self-inflicted floor-vs-floor contention. The `#[path]` form is the standard shared-module idiom.
#[path = "common/mod.rs"]
mod common;

/// A small `--n` (ceiling below the SAMPLE_FLOOR): every rate collapses to this exact
/// value, so it is the byte-identity anchor. Mirrors `floor_ring_probe.rs`'s `N`.
const SMALL_N: u64 = 2_000;

/// A recording-scale ceiling ABOVE the SAMPLE_FLOOR (50_000) yet far below
/// `ring_lowest_rate * 30 = 15_000_000`, so the correct budget for EVERY ring rate is
/// exactly this ceiling. Chosen instead of the design's illustrative 1_000_000 purely
/// to keep the sweep fast and flake-free (its 0.4 s window at 500k vs a 2 s window at
/// 1e6) — the teeth are identical: it is > the floor (so `n == ceiling` is distinct
/// from `n == floor`) and no ring rate is capped, so any spurious mid-band cap records
/// `n < RECORDING_N`.
const RECORDING_N: u64 = 200_000;

/// A unique temp path for a `floor --out` artifact, keyed by tag + pid so parallel test
/// binaries never collide. Dependency-free (mirrors `floor_ring_probe.rs`).
fn out_path(tag: &str) -> std::path::PathBuf {
    std::env::temp_dir().join(format!("conclave-samplebudget-{}-{tag}.json", std::process::id()))
}

/// Extracts the value of `key=` from a whitespace-delimited machine line (mirrors the
/// `kv` helper in `floor_ring_probe.rs`).
fn kv<'a>(line: &'a str, key: &str) -> Option<&'a str> {
    let needle = format!("{key}=");
    line.split_whitespace().find_map(|tok| tok.strip_prefix(&needle))
}

/// Invokes `floor --probe ring --n <n>` exactly as a real caller does; returns
/// `(success, stdout, stderr, artifact)`.
fn run_floor_ring(tag: &str, n: u64) -> (bool, String, String, RunArtifact) {
    // Serialize this floor spawn across the whole test suite (DEBT-3): the NAMED guard lives
    // until the helper returns, holding the cross-binary lock across `.output()` so no other
    // `floor` process runs concurrently and oversubscribes the box.
    let _serial = common::floor_serial();
    let out = out_path(tag);
    let output = Command::new(env!("CARGO_BIN_EXE_floor"))
        .args([
            "--probe",
            "ring",
            "--out",
            out.to_str().unwrap(),
            "--n",
            &n.to_string(),
            "--env-note",
            "debt-4-sample-budget-e2e",
            "--run",
            &format!("debt-4-{tag}"),
        ])
        .output()
        .expect("floor binary must be invocable");
    let success = output.status.success();
    let stdout = String::from_utf8_lossy(&output.stdout).into_owned();
    let stderr = String::from_utf8_lossy(&output.stderr).into_owned();
    // Load through the SAME `drift::load` the gate uses, then remove the temp file.
    let artifact = drift::load(&out)
        .unwrap_or_else(|e| panic!("floor's --out artifact must load through drift::load: {e:?}\nstderr:\n{stderr}"));
    let _ = std::fs::remove_file(&out);
    (success, stdout, stderr, artifact)
}

/// PROVES (a): a real `--n 2000` ring run records `n=2000` on EVERY admitted point —
/// every `RUN VALID` machine line's `n=` field and every curve point's `n` — which is
/// byte-identical to the old flat-n artifact. The small-`--n` callers are unperturbed.
///
/// ANTI-FAKE: the values come from the real pipeline (`RingProbe` → `run_probe` →
/// artifact + stdout), and the RUN VALID `n=` and the curve `n` are two independently
/// emitted views of the same run — a wiring that fed `run_probe` a per-rate count
/// differing from `--n` for the small ceiling (e.g. clamping up to the 50_000 floor, or
/// leaking a per-rate cap into a below-floor ceiling) would record `n != 2000` and fail.
/// Requiring at least one RUN VALID line and a non-empty curve stops a `floor` that
/// prints/writes nothing from passing vacuously. (`RUN INVALID` lines carry no `n=`
/// field by the harness contract, so only VALID lines are checked.)
#[test]
fn floor_ring_small_n_ceiling_is_byte_identical_flat_n_on_every_point() {
    let (success, stdout, stderr, artifact) = run_floor_ring("small", SMALL_N);
    assert!(
        success,
        "floor must exit zero on a real ring run (the ring sustains its low rates); a red \
         here means the pipeline is stubbed/incomplete OR the box cannot sustain 500k.\n\
         stdout:\n{stdout}\nstderr:\n{stderr}"
    );

    let valid_lines: Vec<&str> = stdout.lines().filter(|l| l.contains("RUN VALID")).collect();
    assert!(
        !valid_lines.is_empty(),
        "floor must print at least one `RUN VALID` line; stdout:\n{stdout}"
    );
    for line in valid_lines {
        let n: u64 = kv(line, "n")
            .unwrap_or_else(|| panic!("RUN VALID line missing n=: {line}"))
            .parse()
            .unwrap_or_else(|_| panic!("n= not an integer: {line}"));
        assert_eq!(
            n, SMALL_N,
            "with --n {SMALL_N} (a ceiling below the SAMPLE_FLOOR) every rate must record \
             exactly {SMALL_N} samples (byte-identical to flat-n); RUN VALID line: {line}"
        );
    }

    assert!(
        !artifact.curve.is_empty(),
        "a valid ring run must have a non-empty curve"
    );
    for point in &artifact.curve {
        assert_eq!(
            point.n, SMALL_N,
            "each curve point at --n {SMALL_N} must carry exactly {SMALL_N} samples; \
             rate {} recorded n={}",
            point.offered_ops_per_sec, point.n
        );
    }
}

/// PROVES (b): at a ceiling above the SAMPLE_FLOOR, every SUSTAINED ring rate is still
/// measured with the full ceiling of samples — the per-rate budget did not spuriously
/// shrink any mid-band ring rate below the ceiling.
///
/// ANTI-FAKE: the ceiling `RECORDING_N` is strictly above the 50_000 floor and every
/// ring rate's `rate*30 >= 15_000_000` exceeds it, so the CORRECT budget is exactly the
/// ceiling for all of them. A wiring that leaked a cap onto a mid-band rate, or clamped
/// to the floor, would record `n < RECORDING_N` and fail. Asserting on EVERY VALID curve
/// point (rather than a fixed rate) keeps the test robust to which high rates the box
/// happens to sustain, while still demanding no sustained rate was capped; requiring a
/// non-empty curve stops a vacuous pass.
///
/// NOTE (do not "fix" into a cap assertion): this can NEVER observe a real cap — no ring
/// rate is capped at any ceiling <= 15_000_000 (see the module header). The cap is proven
/// only by `sample_budget.rs`. This test's job is the OTHER half: proving the budget did
/// not spuriously cap a rate it must leave alone.
#[test]
fn floor_ring_recording_ceiling_never_caps_a_sustained_ring_rate() {
    let (success, stdout, stderr, artifact) = run_floor_ring("recording", RECORDING_N);
    assert!(
        success,
        "floor must exit zero on a real ring run; a red here means the pipeline is \
         stubbed/incomplete OR the box cannot sustain 500k for the sweep window.\n\
         stdout:\n{stdout}\nstderr:\n{stderr}"
    );

    assert!(
        !artifact.curve.is_empty(),
        "a valid recording-scale ring run must have a non-empty curve; stdout:\n{stdout}"
    );
    for point in &artifact.curve {
        assert_eq!(
            point.n, RECORDING_N,
            "with --n {RECORDING_N} (above the SAMPLE_FLOOR, below every ring rate's rate*30) \
             every SUSTAINED ring rate must be measured with the full ceiling; rate {} was \
             spuriously capped to n={}",
            point.offered_ops_per_sec, point.n
        );
    }
}
