//! The drift gate (SPEC §2, §3, D3, D4): diff two run artifacts and decide
//! whether the candidate stays within the D4 drift budget of the baseline.
//!
//! A run artifact is one metric's tail-vs-offered-rate curve plus provenance and
//! a validity verdict. The S0 harness (emitter) and this differ (consumer) share
//! the [`RunArtifact`] type so there is exactly ONE encoding of the contract.
//!
//! The gate itself is not a measured layer: it never runs on a hot path, so it
//! carries no drift budget of its own. These types and [`diff`] are correctness
//! machinery only.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

/// D4 tail threshold: a candidate p99.9 strictly greater than this multiple of the
/// baseline's (at a shared offered rate) is a regression. Integer-exact — the gate
/// is the oracle every layer is measured against, so it must not wobble on an f64
/// boundary (D4: p99.9 up >2×).
pub const P99_9_REGRESSION_MULTIPLE: u64 = 2;

/// D4 throughput threshold, as an exact integer percentage: a candidate max
/// sustainable throughput strictly below this percent of the baseline's is a
/// regression (D4: max throughput down >20% ⟺ below 80%). Kept as an integer
/// (not `0.8_f64`, which is inexact) so exactly-20%-down passes at the boundary.
pub const MIN_THROUGHPUT_PERCENT: u64 = 80;

/// One benchmark run: a single metric's tail curve, its provenance, and whether
/// the run is usable at all (AC7). Field names mirror the JSON schema exactly.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RunArtifact {
    /// Artifact schema version (the S0 emitter/differ contract version).
    pub schema_version: u32,
    /// Probe/layer id. The differ only compares artifacts with equal metrics.
    pub metric: String,
    /// Unit of the percentile fields (e.g. `"ns"`).
    pub unit: String,
    /// AC7 validity verdict: `false` ⇒ the run is unusable as a baseline or a
    /// candidate and can never certify a pass.
    pub valid: bool,
    /// Where/how/which run produced this artifact (D3: no anonymous numbers).
    pub provenance: Provenance,
    /// D4 throughput half: max sustainable offered rate, in Hz.
    pub max_throughput_hz: u64,
    /// The tail-vs-offered-rate curve. Non-empty for a valid run.
    pub curve: Vec<CurvePoint>,
}

/// Provenance for a run artifact (D3): every recorded number names its harness,
/// environment, and run artifact id.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Provenance {
    /// The harness that produced the run.
    pub harness: String,
    /// The environment the run executed in.
    pub environment: String,
    /// The run artifact id.
    pub run: String,
}

/// One point on the tail-vs-offered-rate curve. Percentiles are in the artifact's
/// [`unit`](RunArtifact::unit). D4 gates `p99_9`; the other percentiles are
/// recorded (D3) but not gated.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CurvePoint {
    /// The offered load, in Hz, at which this point was measured.
    pub offered_rate_hz: u64,
    /// Number of samples behind this point.
    pub n: u64,
    /// Minimum observed latency.
    pub min: u64,
    /// 99th-percentile latency.
    pub p99: u64,
    /// 99.9th-percentile latency (the D4-gated tail).
    pub p99_9: u64,
    /// 99.99th-percentile latency.
    pub p99_99: u64,
    /// 99.999th-percentile latency.
    pub p99_999: u64,
    /// Maximum observed latency.
    pub max: u64,
}

/// The gate's decision for a `(baseline, candidate)` pair. Only [`WithinBudget`]
/// and [`NoBaseline`] are passes; every other variant is a fail whose reason is
/// named by [`report`](DriftVerdict::report).
///
/// [`WithinBudget`]: DriftVerdict::WithinBudget
/// [`NoBaseline`]: DriftVerdict::NoBaseline
#[derive(Debug, Clone, PartialEq)]
pub enum DriftVerdict {
    /// The candidate is within the D4 budget on both axes. Pass.
    WithinBudget,
    /// No baseline was recorded (pre-S0): nothing to diff. Pass.
    NoBaseline,
    /// The candidate breached the D4 budget on one or both axes. Fail.
    Regressed(Vec<Regression>),
    /// The candidate is `valid: false` and can never be certified. Fail.
    InvalidCandidate,
    /// A baseline was supplied but is `valid: false` (corrupt/unusable). Fail.
    InvalidBaseline,
    /// Baseline and candidate describe different metrics — unlike layers cannot
    /// be compared. Fail.
    MetricMismatch {
        /// The baseline's metric id.
        baseline: String,
        /// The candidate's metric id.
        candidate: String,
    },
}

/// A single budget breach, carrying the named metric and the two numbers so the
/// [`report`](DriftVerdict::report) can name exactly what drifted.
#[derive(Debug, Clone, PartialEq)]
pub enum Regression {
    /// The candidate's max sustainable throughput fell below the D4 fraction of
    /// the baseline's.
    Throughput {
        /// The metric whose throughput regressed.
        metric: String,
        /// The baseline max throughput, in Hz.
        baseline_hz: u64,
        /// The candidate max throughput, in Hz.
        candidate_hz: u64,
    },
    /// The candidate's p99.9 exceeded the D4 multiple of the baseline's at a
    /// shared offered rate.
    TailP99_9 {
        /// The metric whose tail regressed.
        metric: String,
        /// The offered rate (Hz) at which the tail regressed.
        offered_rate_hz: u64,
        /// The baseline p99.9 at that rate.
        baseline_ns: u64,
        /// The candidate p99.9 at that rate (the breaching value).
        candidate_ns: u64,
    },
}

impl Regression {
    /// A machine-readable, deterministic description naming the metric and both
    /// numbers.
    fn describe(&self) -> String {
        match self {
            Regression::Throughput {
                metric,
                baseline_hz,
                candidate_hz,
            } => format!("throughput metric={metric} baseline_hz={baseline_hz} candidate_hz={candidate_hz}"),
            Regression::TailP99_9 {
                metric,
                offered_rate_hz,
                baseline_ns,
                candidate_ns,
            } => format!(
                "p99_9 metric={metric} offered_rate_hz={offered_rate_hz} \
                 baseline_ns={baseline_ns} candidate_ns={candidate_ns}"
            ),
        }
    }
}

impl DriftVerdict {
    /// `true` only for the two pass verdicts ([`WithinBudget`](Self::WithinBudget)
    /// and [`NoBaseline`](Self::NoBaseline)). The binary's exit code is `0` iff
    /// this is `true`.
    pub fn is_pass(&self) -> bool {
        matches!(self, DriftVerdict::WithinBudget | DriftVerdict::NoBaseline)
    }

    /// A deterministic, machine-readable one-line report. Passes are prefixed
    /// `PASS`; fails are prefixed `FAIL` and every fail names its reason (for a
    /// regression: the drifted metric, the offered rate, and both numbers).
    pub fn report(&self) -> String {
        match self {
            DriftVerdict::WithinBudget => "PASS WithinBudget: candidate within the D4 drift budget".to_string(),
            DriftVerdict::NoBaseline => "PASS NoBaseline: no baseline recorded — nothing to diff".to_string(),
            DriftVerdict::InvalidCandidate => {
                "FAIL InvalidCandidate: candidate valid=false — cannot certify".to_string()
            }
            DriftVerdict::InvalidBaseline => {
                "FAIL InvalidBaseline: baseline valid=false — unusable baseline".to_string()
            }
            DriftVerdict::MetricMismatch { baseline, candidate } => format!(
                "FAIL MetricMismatch: baseline metric={baseline} candidate metric={candidate} \
                 — cannot compare unlike layers"
            ),
            DriftVerdict::Regressed(regressions) => {
                let mut report = format!("FAIL Regressed: {} regression(s)", regressions.len());
                for regression in regressions {
                    report.push_str(" | ");
                    report.push_str(&regression.describe());
                }
                report
            }
        }
    }
}

/// An error loading a run artifact: IO or parse failures ONLY. `valid: false` is
/// NOT an error here — an invalid run must load so [`diff`] can reject it.
#[derive(Debug)]
pub enum DriftError {
    /// The artifact file could not be read.
    Io {
        /// The path that failed to read.
        path: PathBuf,
        /// The underlying IO error.
        source: std::io::Error,
    },
    /// The artifact file was not valid JSON for the schema.
    Parse {
        /// The path that failed to parse.
        path: PathBuf,
        /// The underlying deserialization error.
        source: serde_json::Error,
    },
}

impl std::fmt::Display for DriftError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            DriftError::Io { path, source } => {
                write!(f, "failed to read artifact {}: {source}", path.display())
            }
            DriftError::Parse { path, source } => {
                write!(f, "failed to parse artifact {}: {source}", path.display())
            }
        }
    }
}

impl std::error::Error for DriftError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            DriftError::Io { source, .. } => Some(source),
            DriftError::Parse { source, .. } => Some(source),
        }
    }
}

/// Load a run artifact from a JSON file. Surfaces IO and parse errors only; a
/// `valid: false` artifact loads successfully (the differ decides its fate).
pub fn load(path: &Path) -> Result<RunArtifact, DriftError> {
    let text = std::fs::read_to_string(path).map_err(|source| DriftError::Io {
        path: path.to_path_buf(),
        source,
    })?;
    serde_json::from_str(&text).map_err(|source| DriftError::Parse {
        path: path.to_path_buf(),
        source,
    })
}

/// Diff a candidate against an optional baseline and return the gate's verdict.
///
/// Total (never panics, never errors): the invalid-baseline and metric-mismatch
/// cases are explicit fail verdicts, not errors. Precedence, exactly:
/// `InvalidBaseline` → `MetricMismatch` → `InvalidCandidate` → `NoBaseline` →
/// the D4 throughput check → the D4 per-shared-rate p99.9 check → `WithinBudget`.
/// Tails are compared only at offered rates present in BOTH curves.
pub fn diff(baseline: Option<&RunArtifact>, candidate: &RunArtifact) -> DriftVerdict {
    if let Some(base) = baseline {
        if !base.valid {
            return DriftVerdict::InvalidBaseline;
        }
        if base.metric != candidate.metric {
            return DriftVerdict::MetricMismatch {
                baseline: base.metric.clone(),
                candidate: candidate.metric.clone(),
            };
        }
    }

    if !candidate.valid {
        return DriftVerdict::InvalidCandidate;
    }

    let Some(base) = baseline else {
        return DriftVerdict::NoBaseline;
    };

    let mut regressions = Vec::new();

    // D4 throughput half: max sustainable throughput must stay at or above
    // MIN_THROUGHPUT_PERCENT of the baseline's. Exact integer form (candidate <
    // p%·baseline ⟺ 100·candidate < p·baseline); u128 products can't overflow.
    if (candidate.max_throughput_hz as u128) * 100 < (base.max_throughput_hz as u128) * (MIN_THROUGHPUT_PERCENT as u128)
    {
        regressions.push(Regression::Throughput {
            metric: candidate.metric.clone(),
            baseline_hz: base.max_throughput_hz,
            candidate_hz: candidate.max_throughput_hz,
        });
    }

    // D4 tail half: p99.9 must not exceed the P99_9_REGRESSION_MULTIPLE multiple of
    // the baseline's at any offered rate present in BOTH curves. Ascending order for
    // a deterministic report.
    let mut shared: Vec<(&CurvePoint, &CurvePoint)> = base
        .curve
        .iter()
        .filter_map(|base_point| {
            candidate
                .curve
                .iter()
                .find(|cand_point| cand_point.offered_rate_hz == base_point.offered_rate_hz)
                .map(|cand_point| (base_point, cand_point))
        })
        .collect();
    shared.sort_by_key(|(base_point, _)| base_point.offered_rate_hz);

    for (base_point, cand_point) in shared {
        if (cand_point.p99_9 as u128) > (base_point.p99_9 as u128) * (P99_9_REGRESSION_MULTIPLE as u128) {
            regressions.push(Regression::TailP99_9 {
                metric: candidate.metric.clone(),
                offered_rate_hz: base_point.offered_rate_hz,
                baseline_ns: base_point.p99_9,
                candidate_ns: cand_point.p99_9,
            });
        }
    }

    if regressions.is_empty() {
        DriftVerdict::WithinBudget
    } else {
        DriftVerdict::Regressed(regressions)
    }
}
