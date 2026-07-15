//! DEBT-4 e2e — the per-rate sample budget proven WIRED into the production entry
//! point (`floor`), byte-identity-preserving for existing callers, through the REAL
//! `floor` binary over the ring grid. The RULER-change analog of a drift budget: these
//! FAIL only if the Step-3 wiring changes an existing caller's observable artifact.
//!
//! What this file proves, and — deliberately — what it does NOT:
//!
//!  * (a) SMALL-`--n` BYTE-IDENTITY: a small-`--n` ring run (this test pins `--n 5`)
//!    records that exact `n` on every admitted point (every `RUN VALID` line AND every
//!    curve point). This is the guarantee the small-`--n` callers (this ring e2e, the
//!    fdatasync `--n 5000` recording) rely on — `--n` as a ceiling below the SAMPLE_FLOOR
//!    yields the same flat-n artifact as before, so the drift gate's inputs are unchanged.
//!
//!  * (b) NO SPURIOUS MID-BAND CAP: at a ceiling ABOVE the SAMPLE_FLOOR, every
//!    SUSTAINED ring rate is still measured with the full ceiling of samples — the
//!    per-rate budget did not silently shrink a mid-band rate.
//!
//! Why there is NO end-to-end CAP assertion here, and why "strengthening" one of these
//! into a cap assertion would be VACUOUS (read before editing): the cap fires ONLY for
//! a rate whose `rate * MAX_MEASURE_SECONDS (30)` is below the ceiling, i.e.
//! `rate < ceiling / 30`. Neither sweep in this file is anywhere near that:
//! (a) sweeps 10/25 at ceiling 5 (`30 * 10 = 300 >= 5`), and (b) sweeps 20k at ceiling
//! 80_000 (`30 * 20_000 = 600_000 >= 80_000`). So NO swept rate is ever capped here —
//! new-behaviour and old flat-n are BYTE-IDENTICAL on both. The ring is the only fast,
//! network-free probe (udp/fdatasync would take a real cap but need loopback / block
//! storage and are far too slow for a unit test), so the CAP itself is proven ONLY by the
//! pure unit tests in `sample_budget.rs` (rate 2000 at ceiling 1e6 -> 60_000, which is
//! `!= 1_000_000`). Do NOT turn (a) or (b) into an e2e cap assertion — neither can observe
//! a cap and any such assertion is vacuous.
//!
//! Both sweeps pass an explicit `--rates` (they did not always): absent it, `floor` swept
//! the COMMITTED grid, whose lowest rate is 500k — a 4 ms window at `--n 2000` with **83 us**
//! of sustain slack. Under load that is a coin flip (measured: (b) failed 8 of 8 runs under
//! 12 CPU spinners), and it made these tests assert something about the dev box's throughput
//! that they never meant to assert — on a box D10 explicitly rules out as an authoritative
//! venue. Each sweep now pins its own const, derived from the sustain algebra: (a) uses the
//! small-`n` anchor (`SMALL_N_RATES`, rate-INVARIANT, safe to re-point — it exists to prove
//! `--n` below SAMPLE_FLOOR yields flat `n`, and `n = 5 < 50_000` proves exactly that); (b)
//! MUST keep a large `n` (its subject is a ceiling ABOVE SAMPLE_FLOOR), so it is the one
//! rate-DEPENDENT pin with an unavoidably multi-second window (`RECORDING_RATE` — read the
//! derivation there BEFORE touching it).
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
//
// DEBT-3's third prong ruled those `success` assertions irreducible AND left them sweeping the
// committed grid — which quietly made them assert that this laptop holds 500 kHz. It does not:
// under load they failed 8 of 8 runs. Both facts are now honoured at once. The assertions STAND
// (they are still irreducible: a `valid:false` run records no per-point `n` to check), and the
// sweep is pinned to a rate the box can actually hold — the DEBT-3 lock removed floor-vs-floor
// contention, and this removes the box-vs-the-rest-of-the-world contention it could never reach.
#[path = "common/mod.rs"]
mod common;

/// A small `--n` (ceiling below the SAMPLE_FLOOR): every rate collapses to this exact
/// value, so it is the byte-identity anchor. Mirrors `floor_ring_probe.rs`'s `N` (which is now 5, for the
/// small-`n` window/slack tradeoff — see there).
const SMALL_N: u64 = 5;

/// A recording-scale ceiling ABOVE the SAMPLE_FLOOR (50_000) yet far below `pinned_rate * 30 = 600_000`, so
/// the correct budget for EVERY swept rate is exactly this ceiling. The teeth: it is > the floor (so
/// `n == ceiling` is distinct from `n == floor`) and no swept rate is capped, so any spurious mid-band cap
/// records `n < RECORDING_N`. **This test CANNOT use a small `n`** — its whole subject is a ceiling ABOVE the
/// 50_000 floor, so its window is unavoidably seconds and its slack is ~2% of that window (the `1/R`
/// small-`n` trick is unavailable here). See [`RECORDING_RATE`].
const RECORDING_N: u64 = 80_000;

/// The offered rates the SMALL-`--n` test sweeps — the same small-`n` anchors `floor_ring_probe.rs` pins
/// (full derivation there; `--n 5 --rates 10,25` carries 44-110 ms of sustain slack in a 0.7 s sweep and
/// measured 0 failures in 12 runs under 12 CPU spinners).
///
/// SAFE TO RE-POINT, unlike [`RECORDING_RATE`]: the quantity this test asserts is
/// `samples_for_rate(R, 5) = min(5, max(50_000, 30R))` = **5 for every `R >= 1`** (the ceiling 5 is below
/// the 50_000 sample floor, so the outer `min` returns it) — provably rate-INVARIANT, so the pin cannot
/// change what the test proves. (DEBT-4's rate-dependence argument is what protects the OTHER test in this
/// file; it does not apply to this one.)
const SMALL_N_RATES: &str = "10,25";

/// The offered rate the RECORDING-ceiling test sweeps — and the one place in this file where a low pin
/// would be a SHAM FIX, so the constraint is written out.
///
/// ★ THE ASSERTED QUANTITY IS RATE-DEPENDENT HERE. ★ The test asserts `point.n == RECORDING_N` on every
/// admitted point, and `samples_for_rate(R, C) = min(C, max(SAMPLE_FLOOR, 30R))`. That equals `C` only while
/// `30R >= C`, i.e. only while **`R >= C/30`** (here `80_000/30 = 2_667`). Pin this sweep too LOW and `n`
/// stops being the ceiling: at `--rates 1000`, `30R = 30_000 < 50_000`, so the outer `max` returns
/// SAMPLE_FLOOR and `n` comes back **50_000** (NOT `30_000` — the SAMPLE_FLOOR is the floor this whole file
/// exists to test, and it wins here), which `!= RECORDING_N` and reds the test for a reason unrelated to the
/// defect. "Fixing" that by lowering the expectation would delete the very property the test proves (that
/// the budget does not spuriously cap a mid-band rate). DEBT-4's rate-dependence argument protects this
/// test; it does NOT protect [`SMALL_N_RATES`], which is invariant.
///
/// ★ AND THE WINDOW RUNS THE OTHER WAY HERE. ★ At a FIXED ceiling the sweep lasts `C/R`, so a LOWER rate is
/// SLOWER, not safer — the exact inverse of every small-`n` pin in the suite (where the window is `n/R` at a
/// fixed small `n`). And at a large `n` the `1/R` slack term is negligible, so slack is ~2% of the window
/// (`(0.0204*80_000 + 1)/R ≈ 0.0204 * window`): a robust slack forces a multi-second window regardless. This
/// rate is squeezed from both sides, and **20_000 is the measured sweet spot**:
///
///  * `30 * 20_000 = 600_000 >= 80_000` ⇒ `n` is the full ceiling, so the assertion's premise holds, and
///    `80_000 != 50_000` keeps it distinct from the SAMPLE_FLOOR;
///  * the sweep is `80_000/20_000` = **4 s** — well under (7.5x) the 30 s at which `common::floor_serial()`
///    reclaims its lock as STALE (a sweep near that would let a waiting test run a second `floor`
///    concurrently — the DEBT-3 hazard);
///  * its slack is `(0.0204 * 80_000 + 1)/20_000` = **82 ms**, and at a 50 us inter-arrival gap the echo peer
///    stays HOT. MEASURED under 12 CPU spinners on 10 cores: **0 failures in 12 runs**, where the committed
///    grid failed 8/12 and a 100k pin (2 s window, 41 ms slack) failed 3/12.
const RECORDING_RATE: &str = "20000";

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

/// Invokes `floor --probe ring --n <n> --rates <rates>` exactly as a real caller does; returns
/// `(success, stdout, stderr, artifact)`.
///
/// The COMMITTED ring grid is NOT swept here, and does not need to be: this file's subject is the per-rate
/// sample BUDGET, not the grid, and the grid is pinned load-independently by
/// `l3c_floor_flags::floor_sweeps_the_committed_grid_unchanged_when_rates_is_absent`.
fn run_floor_ring(tag: &str, n: u64, rates: &str) -> (bool, String, String, RunArtifact) {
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
            "--rates",
            rates,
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

/// PROVES (a): a real `--n SMALL_N` ring run records `n == SMALL_N` on EVERY admitted point —
/// every `RUN VALID` machine line's `n=` field and every curve point's `n` — which is
/// byte-identical to the old flat-n artifact. The small-`--n` callers are unperturbed.
///
/// ANTI-FAKE: the values come from the real pipeline (`RingProbe` → `run_probe` →
/// artifact + stdout), and the RUN VALID `n=` and the curve `n` are two independently
/// emitted views of the same run — a wiring that fed `run_probe` a per-rate count
/// differing from `--n` for the small ceiling (e.g. clamping up to the 50_000 floor, or
/// leaking a per-rate cap into a below-floor ceiling) would record `n != SMALL_N` and fail.
/// Requiring at least one RUN VALID line and a non-empty curve stops a `floor` that
/// prints/writes nothing from passing vacuously. (`RUN INVALID` lines carry no `n=`
/// field by the harness contract, so only VALID lines are checked.)
#[test]
fn floor_ring_small_n_ceiling_is_byte_identical_flat_n_on_every_point() {
    let (success, stdout, stderr, artifact) = run_floor_ring("small", SMALL_N, SMALL_N_RATES);
    assert!(
        success,
        "floor must exit zero on a real ring run. The sweep is anchored at the small-`n` rates carrying \
         44-110 ms of sustain slack (see SMALL_N_RATES), so a red here means the pipeline is \
         stubbed/incomplete — no longer merely that the box could not hold 500k.\n\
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
/// ANTI-FAKE: the ceiling `RECORDING_N` (80_000) is strictly above the 50_000 floor, and the swept
/// rate's `30 * 20_000 = 600_000` exceeds it, so the CORRECT budget is exactly the
/// ceiling. A wiring that leaked a cap onto a mid-band rate, or clamped to the floor,
/// would record `n < RECORDING_N` and fail. Asserting on EVERY VALID curve point (rather
/// than a fixed rate) keeps the test robust to which rates the box happens to sustain,
/// while still demanding no sustained rate was capped; requiring a non-empty curve stops
/// a vacuous pass.
///
/// ★ THE PIN HERE IS RATE-DEPENDENT — read [`RECORDING_RATE`] before changing it. ★ A naive
/// re-point too low would make `n` come back `50_000` (the SAMPLE_FLOOR) instead of `80_000`
/// and turn this test red for a reason that has nothing to do with the defect; the legal
/// range is `R >= ceiling/30 = 2_667`, and the multi-second window (slack is ~2% of it at
/// this large `n`) caps it from the other side.
///
/// NOTE (do not "fix" into a cap assertion): this can NEVER observe a real cap — the swept
/// rate is not capped at this ceiling (see the module header). The cap is proven only by
/// `sample_budget.rs`. This test's job is the OTHER half: proving the budget did not
/// spuriously cap a rate it must leave alone.
#[test]
fn floor_ring_recording_ceiling_never_caps_a_sustained_ring_rate() {
    let (success, stdout, stderr, artifact) = run_floor_ring("recording", RECORDING_N, RECORDING_RATE);
    assert!(
        success,
        "floor must exit zero on a real ring run. The sweep is anchored at 20k, whose 4 s window carries \
         82 ms of sustain slack AND keeps the echo peer hot (see RECORDING_RATE) — measured 0 failures in \
         12 runs under 12 CPU spinners — so a red here means the pipeline is stubbed/incomplete, no longer \
         merely that the box could not hold the committed grid.\n\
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
