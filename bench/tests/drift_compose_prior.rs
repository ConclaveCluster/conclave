//! L3.1a — the co-equal DRIFT ORACLE, composition half: `conclave_bench::drift::compose_prior`, the Σ
//! recomposition that builds the recomposed prior a ~14 µs TCP-dominated layer is honestly diffed
//! against (design §9). Tested in ISOLATION with inline fixtures where the composition arithmetic can
//! be pinned exactly (the binary `drift_gate_recomposed_prior.rs` proves the CLI wires it into the D4
//! and D12 diffs; here the additive Σ and the bottleneck-throughput rule are pinned per field).
//!
//! The composition (design §9): a transport curve and a software floor share NO offered rates (tcp
//! 10k–50k vs log-apply 500k–2M), and the software term is ~rate-independent in its band, so its
//! committed FLOOR (its LOWEST-rate point) is the honest, conservative Σ term. Thus for each rate R in
//! the TRANSPORT curve, `composed(R).percentile = transport(R).percentile + software.lowest.percentile`
//! (per min/p99/p99.9/p99.99/p99.999/max), and `composed.max_throughput = transport.max_throughput`
//! (the bottleneck governs — NOT the software's higher throughput).
//!
//! COMPILE-RED until Step 3 lands `conclave_bench::drift::compose_prior`. Split from the binary-spawn
//! `drift_gate_recomposed_prior.rs` (which compiles today) so the binary teeth keep their compile-today
//! property (the shm/tcp file-split lesson). `compose_prior` is a coordination point; its SEMANTICS
//! (the additive Σ over the transport rates using the software's lowest point, transport throughput)
//! are design-mandated (§9).

use conclave_bench::drift::{CurvePoint, Provenance, RunArtifact, compose_prior};

/// Build a tail-ordered curve point from its fields.
fn point(rate: u64, min: u64, p99: u64, p99_9: u64, p99_99: u64, p99_999: u64, max: u64) -> CurvePoint {
    CurvePoint {
        offered_ops_per_sec: rate,
        n: 1_000_000,
        min,
        p99,
        p99_9,
        p99_99,
        p99_999,
        max,
    }
}

/// Build a run artifact from a metric, max throughput, and curve (always valid here).
fn artifact(metric: &str, max_throughput: u64, curve: Vec<CurvePoint>) -> RunArtifact {
    RunArtifact {
        schema_version: 1,
        metric: metric.to_string(),
        unit: "ns".to_string(),
        valid: true,
        provenance: Provenance {
            harness: "L3.1a-compose-fixture".to_string(),
            environment: "L3.1a-fixture / c7g.xlarge / linux aarch64".to_string(),
            run: "L3.1a-compose-fixture".to_string(),
            env_facts: Default::default(),
            instrument_env_facts: Default::default(),
        },
        max_throughput_ops_per_sec: max_throughput,
        curve,
    }
}

/// The transport term (tcp-loopback-rt), grid [10k, 50k], max throughput 50k.
fn transport() -> RunArtifact {
    artifact(
        "tcp-loopback-rt",
        50_000,
        vec![
            point(10_000, 300, 1_000, 14_000, 26_000, 42_000, 148_000),
            point(50_000, 400, 1_200, 16_000, 21_000, 28_000, 36_000),
        ],
    )
}

/// The software term (log-apply-rt), grid [500k, 1M, 2M] — a DIFFERENT, DISJOINT grid; its LOWEST-rate
/// point (500k) is the Σ term the composition must use, and its (higher) 2M throughput must NOT govern.
fn software() -> RunArtifact {
    artifact(
        "log-apply-rt",
        2_000_000,
        vec![
            point(500_000, 200, 600, 700, 2_900, 8_300, 12_800), // the LOWEST point = the Σ term
            point(1_000_000, 240, 500, 1_400, 3_500, 10_000, 16_000),
            point(2_000_000, 235, 490, 2_500, 5_900, 8_800, 10_200),
        ],
    )
}

/// Find the composed point at `rate` (the composition produces one point per TRANSPORT rate).
fn at(artifact: &RunArtifact, rate: u64) -> &CurvePoint {
    artifact
        .curve
        .iter()
        .find(|p| p.offered_ops_per_sec == rate)
        .unwrap_or_else(|| panic!("the composed curve must carry a point at the transport rate {rate}"))
}

/// PROVES (design §9, the Σ recomposition): `compose_prior(transport, software)` produces one point per
/// TRANSPORT rate whose every percentile is the transport point PLUS the software's LOWEST-rate point,
/// and whose max throughput is the TRANSPORT's (the bottleneck), not the software's higher one.
///
/// ANTI-FAKE: the transport and software grids are DISJOINT (10k–50k vs 500k–2M), so a naive
/// "match by rate" composition would find no software point and produce a zero offset (or panic) —
/// caught by the exact additive assertions (e.g. composed 10k p99.9 = 14000 + 700 = 14700). Using the
/// software's HIGHEST point instead of its lowest gives 14000 + 2500 = 16500 ≠ 14700 — caught. Every
/// gated + extreme percentile (min/p99/p99.9/p99.99/p99.999/max) is checked so a partial add is caught.
/// The `max_throughput == 50_000` assertion is the key bottleneck teeth: an impl that took the software's
/// 2M throughput, or summed the two, fails (the composed layer can be no faster than its slowest term,
/// the transport). These exact numbers cannot be produced by a stubbed constant.
#[test]
fn compose_prior_sums_each_transport_point_with_the_software_floor_and_keeps_transport_throughput() {
    let composed = compose_prior(&transport(), &software());

    assert_eq!(
        composed.curve.len(),
        2,
        "the composition produces exactly one point per TRANSPORT rate (10k, 50k)"
    );

    // composed(10k) = transport(10k) + software.lowest(500k), per field.
    let c10 = at(&composed, 10_000);
    assert_eq!(c10.min, 300 + 200, "10k min = transport 300 + software floor 200");
    assert_eq!(c10.p99, 1_000 + 600, "10k p99 = 1000 + 600 = 1600");
    assert_eq!(
        c10.p99_9,
        14_000 + 700,
        "10k p99.9 = 14000 + 700 = 14700 (using the software's LOWEST point)"
    );
    assert_eq!(c10.p99_99, 26_000 + 2_900, "10k p99.99 = 26000 + 2900 = 28900");
    assert_eq!(c10.p99_999, 42_000 + 8_300, "10k p99.999 = 42000 + 8300 = 50300");
    assert_eq!(c10.max, 148_000 + 12_800, "10k max = 148000 + 12800 = 160800");

    // composed(50k) = transport(50k) + software.lowest(500k), per field.
    let c50 = at(&composed, 50_000);
    assert_eq!(c50.p99, 1_200 + 600, "50k p99 = 1200 + 600 = 1800");
    assert_eq!(c50.p99_9, 16_000 + 700, "50k p99.9 = 16000 + 700 = 16700");

    // The bottleneck governs: the composed layer can be no faster than its slowest term (the transport).
    assert_eq!(
        composed.max_throughput_ops_per_sec, 50_000,
        "composed max throughput must be the TRANSPORT's (50k, the bottleneck) — NOT the software's 2M, \
         and NOT a sum: the recomposed prior can be no faster than the socket that dominates it"
    );
}
