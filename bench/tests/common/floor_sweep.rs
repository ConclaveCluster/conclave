//! `assert_sweep_pipeline` — the ONE contract every `floor` SWEEP invocation is checked against (the floor-
//! probe family's `assert_rendezvous_proceeded` sibling; the sharper form the architect ratified).
//!
//! # Why this exists (the flake it kills, structurally)
//!
//! Every `floor_*_probe.rs` used to `assert!(output.status.success())` on a sweep. That couples the test to
//! whether the scaffolding SWEEP sustained its offered rate under cargo's own parallelism — a DEV-BOX
//! THROUGHPUT fact, not a contract. Under load a marginal rate clips (`RUN INVALID reason=Unsustainable`),
//! `floor` exits non-zero (correctly — its code is derived from `artifact.valid`), and the test flakes.
//!
//! **What is a real CONTRACT** (kept): `floor` MUST exit non-zero iff the artifact is invalid —
//! `run-matrix.sh`'s pod phase depends on it. **What was a venue dependency** (dropped): asserting the exit
//! code's VALUE. So this asserts `status.success() == artifact.valid` (the IFF), the stdout↔artifact
//! BIJECTION, and the curve INVARIANTS — all of which hold identically for a 0-point, 1-point, or full curve
//! (D10's whole point: a sweep where every paced rate clipped still PASSES — the pipeline worked, the box was
//! slow). It NEVER asserts which side a rate landed on, that any low rate is valid, or that the run is valid.
//!
//! The AC7 "physics" tooth (one intentionally-unsustainable rate must be `RUN INVALID reason=Unsustainable`)
//! is DIRECTIONAL, so it stays a per-probe assertion LAYERED on this direction-agnostic helper — see
//! [`assert_ac7_unsustainable`].
//!
//! `dead_code` is allowed: this is `#[path]`-included into several probe binaries, each using a subset.
#![allow(dead_code)]

use std::path::Path;
use std::process::Output;

use conclave_bench::drift::{self, CurvePoint, RunArtifact};
use conclave_bench::harness::samples_for_rate;

/// Extract the value of `key=` from a whitespace-delimited machine line.
fn kv<'a>(line: &'a str, key: &str) -> Option<&'a str> {
    let needle = format!("{key}=");
    line.split_whitespace().find_map(|tok| tok.strip_prefix(&needle))
}

/// The `u64` value of `key=` on a machine line, or a panic naming the missing/garbled field.
fn u64_field(line: &str, key: &str) -> u64 {
    kv(line, key)
        .unwrap_or_else(|| panic!("RUN line missing `{key}=`: {line}"))
        .parse::<u64>()
        .unwrap_or_else(|e| panic!("RUN line `{key}=` is not a u64 ({e}): {line}"))
}

/// ★ THE SWEEP PIPELINE CONTRACT ★ — the IFF + bijection + curve invariants that every `floor` sweep must
/// satisfy, decoupled from whether the scaffolding sweep sustained its rate. Loads the artifact through the
/// SAME `drift::load` the gate uses and returns it, so the caller can add probe-specific checks (metric id,
/// provenance, the AC7 tooth). `expected_rates` is the offered-rate grid the sweep was invoked with; `n` is
/// the `--n` sample ceiling (for the DEBT-4 per-rate budget).
pub fn assert_sweep_pipeline(output: &Output, artifact_path: &Path, expected_rates: &[u64], n: u64) -> RunArtifact {
    let stdout = String::from_utf8_lossy(&output.stdout).into_owned();
    let stderr = String::from_utf8_lossy(&output.stderr).into_owned();
    let artifact: RunArtifact = drift::load(artifact_path).unwrap_or_else(|e| {
        panic!("floor's --out artifact must load through the same drift::load the gate uses: {e:?}\nstdout:\n{stdout}\nstderr:\n{stderr}")
    });
    let metric = artifact.metric.clone();

    // ── CLAUSE 1: EXIT IFF. floor exits non-zero IFF the artifact is invalid (run-matrix's pod phase depends
    //    on it, and floor derives the code from `artifact.valid`). We assert the code's TRUTH (matches valid),
    //    never its VALUE (a dev-box throughput fact). A floor that exits 0-on-invalid or non-zero-on-valid
    //    fails loudly here.
    assert_eq!(
        output.status.success(),
        artifact.valid,
        "EXIT-IFF (clause 1): floor's exit-success ({}) must EQUAL artifact.valid ({}) — run-matrix.sh's pod \
         phase reads the exit code as the validity verdict. stdout:\n{stdout}\nstderr:\n{stderr}",
        output.status.success(),
        artifact.valid
    );

    // ── CLAUSE 4: `valid == !curve.is_empty()`, asserted as an IDENTITY (never "must be true").
    assert_eq!(
        artifact.valid,
        !artifact.curve.is_empty(),
        "IDENTITY (clause 4): artifact.valid ({}) must equal !curve.is_empty() (curve has {} points)",
        artifact.valid,
        artifact.curve.len()
    );

    // ── CLAUSE 2: STDOUT ↔ ARTIFACT BIJECTION (direction-agnostic — NO assertion about which side a rate
    //    landed on). Every expected rate appears EXACTLY once as RUN VALID or RUN INVALID for THIS metric,
    //    well-formed; the VALID stdout set == the curve's offered rates; each VALID line agrees field-for-field
    //    with its curve point; each INVALID line names a recognized reason.
    let mut valid_rates: Vec<u64> = Vec::new();
    let mut invalid_rates: Vec<u64> = Vec::new();
    for line in stdout.lines() {
        let is_valid = line.contains("RUN VALID");
        let is_invalid = line.contains("RUN INVALID");
        if !is_valid && !is_invalid {
            continue;
        }
        assert_eq!(
            kv(line, "metric"),
            Some(metric.as_str()),
            "BIJECTION (clause 2): every RUN line must name the artifact's metric `{metric}`: {line}"
        );
        let rate = u64_field(line, "offered_ops_per_sec");
        if is_valid {
            // Well-formed + agrees with the curve point (stdout and artifact are two views of one run).
            let point = artifact
                .curve
                .iter()
                .find(|p| p.offered_ops_per_sec == rate)
                .unwrap_or_else(|| panic!("BIJECTION: RUN VALID rate {rate} has no matching curve point:\n{stdout}"));
            for (key, got) in [
                ("n", point.n),
                ("min", point.min),
                ("p99", point.p99),
                ("p99_9", point.p99_9),
                ("p99_99", point.p99_99),
                ("p99_999", point.p99_999),
                ("max", point.max),
            ] {
                assert_eq!(
                    u64_field(line, key),
                    got,
                    "BIJECTION: RUN VALID `{key}` disagrees with the curve point at rate {rate}: {line}"
                );
            }
            valid_rates.push(rate);
        } else {
            // A recognized reason, and (for Unsustainable) a parseable achieved rate.
            let reason =
                kv(line, "reason").unwrap_or_else(|| panic!("BIJECTION: RUN INVALID line names no reason: {line}"));
            match reason {
                "LostSample" => {}
                "Unsustainable" => {
                    let _ = u64_field(line, "achieved_ops_per_sec");
                }
                other => panic!("BIJECTION: RUN INVALID names an unrecognized reason {other:?}: {line}"),
            }
            invalid_rates.push(rate);
        }
    }

    // Exactly-once over the two sets, and no stdout rate outside `expected_rates`.
    for &rate in expected_rates {
        let in_valid = valid_rates.contains(&rate);
        let in_invalid = invalid_rates.contains(&rate);
        assert!(
            in_valid ^ in_invalid,
            "BIJECTION: expected rate {rate} must appear EXACTLY once (RUN VALID xor RUN INVALID) for `{metric}` \
             — valid={in_valid}, invalid={in_invalid}; stdout:\n{stdout}"
        );
    }
    for &rate in valid_rates.iter().chain(invalid_rates.iter()) {
        assert!(
            expected_rates.contains(&rate),
            "BIJECTION: stdout has a RUN line for rate {rate}, which is not in the expected grid {expected_rates:?}"
        );
    }

    // The VALID stdout set == the curve's offered rates (the INVALID set is then `expected − valid` by the
    // exactly-once property above — asserted explicitly for a legible failure).
    let mut valid_sorted = valid_rates.clone();
    valid_sorted.sort_unstable();
    let mut curve_rates: Vec<u64> = artifact.curve.iter().map(|p| p.offered_ops_per_sec).collect();
    curve_rates.sort_unstable();
    assert_eq!(
        valid_sorted, curve_rates,
        "BIJECTION: the RUN VALID stdout rates must EQUAL the artifact curve's offered rates"
    );
    let expected_invalid: Vec<u64> = expected_rates
        .iter()
        .copied()
        .filter(|r| !valid_rates.contains(r))
        .collect();
    let mut invalid_sorted = invalid_rates.clone();
    invalid_sorted.sort_unstable();
    let mut expected_invalid_sorted = expected_invalid;
    expected_invalid_sorted.sort_unstable();
    assert_eq!(
        invalid_sorted, expected_invalid_sorted,
        "BIJECTION: the RUN INVALID stdout rates must EQUAL (expected − valid)"
    );

    // ── CLAUSE 3: CURVE INVARIANTS on whatever points exist (hold identically for 0/1/full points).
    let mut prev = 0u64;
    for p in &artifact.curve {
        assert!(
            p.offered_ops_per_sec > prev,
            "CURVE (clause 3): strictly ascending offered order — saw {} after {}",
            p.offered_ops_per_sec,
            prev
        );
        prev = p.offered_ops_per_sec;
        assert_histogram_sane(p);
        assert_eq!(
            p.n,
            samples_for_rate(p.offered_ops_per_sec, n),
            "CURVE (clause 3): point n must match the DEBT-4 budget samples_for_rate({}, {n}) = {}",
            p.offered_ops_per_sec,
            samples_for_rate(p.offered_ops_per_sec, n)
        );
    }
    // max_throughput == the last valid point's achieved (== its offered rate, the highest sustained). Empty
    // curve (invalid run) ⇒ no sustained rate ⇒ 0.
    let expected_max = artifact.curve.last().map_or(0, |p| p.offered_ops_per_sec);
    assert_eq!(
        artifact.max_throughput_ops_per_sec, expected_max,
        "CURVE (clause 3): max_throughput_ops_per_sec must equal the last valid point's offered rate (0 for an \
         empty curve)"
    );

    artifact
}

/// D3 tail fields present + histogram sanity: `min <= p99 <= p99.9 <= p99.99 <= p99.999 <= max`. The fields
/// are non-`Option` in [`CurvePoint`], so "present" is a type guarantee here (the STDOUT line's presence of
/// each is checked by the bijection); this asserts the ORDERING hdrhistogram guarantees by construction, so a
/// point assembled from a garbage histogram is caught.
fn assert_histogram_sane(p: &CurvePoint) {
    let ordered =
        p.min <= p.p99 && p.p99 <= p.p99_9 && p.p99_9 <= p.p99_99 && p.p99_99 <= p.p99_999 && p.p99_999 <= p.max;
    assert!(
        ordered,
        "CURVE (clause 3): tail must be ordered min <= p99 <= p99.9 <= p99.99 <= p99.999 <= max at rate {}: \
         min={} p99={} p99_9={} p99_99={} p99_999={} max={}",
        p.offered_ops_per_sec, p.min, p.p99, p.p99_9, p.p99_99, p.p99_999, p.max
    );
}

/// ★ THE AC7 PHYSICS TOOTH (clause 5, DIRECTIONAL — layered on the direction-agnostic pipeline) ★ Assert the
/// intentionally-unsustainable anchor rate is `RUN INVALID reason=Unsustainable` for `metric`. The anchor must
/// be unsustainable by PHYSICS on ANY box (≥1e9 in-process ring/framed/log; 1e8 wire tcp/udp/session/shm;
/// fdatasync 5e7 — above even the tmpfs-noop ~1M/s ceiling, the S0.3 `/tmp`-tmpfs worst case) — never dev-box
/// luck — so this cannot flake on a fast box. `justification` names the physics (recorded at the call site).
///
/// ★ KEEP `--n` SMALL for the AC7 sweep. ★ The anchor's WALL TIME is `n / achieved`, NOT `n / offered` — the
/// box does what it does regardless of the (astronomical) offered figure, so a 1e9 anchor at `n=5` still
/// finishes in `5 / (real µs-scale throughput)` ≈ ms, and the huge magnitude does NOT lengthen the sweep. Do
/// NOT "scale up" `n` for the anchor to match a production grid — a production-sized `n` would grind for no
/// benefit (the tail is defined at any `n`, and the D10 recording owns the authoritative percentiles).
pub fn assert_ac7_unsustainable(stdout: &str, metric: &str, anchor_rate: u64, justification: &str) {
    let hit = stdout.lines().any(|l| {
        l.contains("RUN INVALID")
            && kv(l, "metric") == Some(metric)
            && kv(l, "offered_ops_per_sec") == Some(anchor_rate.to_string().as_str())
            && l.contains("reason=Unsustainable")
    });
    assert!(
        hit,
        "AC7 (clause 5): the intentionally-unsustainable anchor {anchor_rate} for `{metric}` must be \
         `RUN INVALID … reason=Unsustainable` — a floor with a broken/absent sustain gate marks it valid and \
         fails here. Physics: {justification}. stdout:\n{stdout}"
    );
}
