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

/// D12 cumulative-envelope tail multiple: a gated tail percentile (p99 / p99.9) whose CUMULATIVE
/// factor vs the composed L0 floor exceeds this multiple is OUTSIDE the envelope (`<= 3x`). At L1
/// this is DISCLOSED, not gating (SPEC §8 D12: "disclosed at L1, gating from L2"). Integer-exact
/// like the D4 constants so the disclosure never wobbles on an f64 boundary.
pub const D12_CUMULATIVE_TAIL_MULTIPLE: u64 = 3;

/// D12 cumulative-envelope throughput floor, as an exact integer percentage: cumulative throughput
/// at or above this percent of the composed L0 floor is WITHIN the envelope (`>= 1/2`). DISCLOSED,
/// not gating, at L1.
pub const D12_CUMULATIVE_MIN_THROUGHPUT_PERCENT: u64 = 50;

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
    /// D4 throughput half: max sustainable offered rate, in ops/sec.
    pub max_throughput_ops_per_sec: u64,
    /// The tail-vs-offered-rate curve. Non-empty for a valid run.
    pub curve: Vec<CurvePoint>,
}

/// Provenance for a run artifact (D3): every recorded number names its harness,
/// environment, and run artifact id — and, from L3.C, the environment facts the
/// emitter READ FROM THE KERNEL ([`EnvFacts`]).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Provenance {
    /// The harness that produced the run.
    pub harness: String,
    /// The environment the run executed in.
    pub environment: String,
    /// The run artifact id.
    pub run: String,
    /// What the KERNEL said about the environment the run executed in (L3.C).
    ///
    /// `None` means NO CAPTURE RAN — which is every baseline committed before this field existed. It is
    /// distinct from `Some(EnvFacts)` whose fields are all `None` ("the capture ran and the kernel
    /// exposed nothing"), and the two must not be conflated. `skip_serializing_if` is what keeps a
    /// factless artifact BYTE-IDENTICAL through a load/re-serialize round-trip instead of quietly
    /// acquiring an `env_facts: {null, …}` object it never had — the D10 ruler IS those files, and
    /// `just ci` loads all of them on every commit. (The `default` is carried only because
    /// `skip_serializing_if` needs a partner for a field that may be omitted on the wire; it grants no
    /// fail-closed property whatsoever — **on an `Option`, `#[serde(default)]` is a NO-OP.**)
    ///
    /// The DIFFER NEVER READS THIS. Provenance is evidence for humans and for the `l3c-verify`
    /// authenticity gate; it must never reach the D4/D12 arithmetic.
    ///
    /// These are the facts of the cgroup THE SUBJECT ran in. When the pacer runs in a DIFFERENT container
    /// from the subject (the two-container session cell — the whole point of the M1 fix), the emitter
    /// cannot see the subject's cgroup at all, so this is `None` and the pacer's own facts go to
    /// [`instrument_env_facts`] instead. It must never quietly hold the INSTRUMENT's numbers: they belong
    /// to a different container, and cross-checking them against the subject's host facts would publish a
    /// systematic misattribution as if it were a finding about the sandbox.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub env_facts: Option<EnvFacts>,
    /// The facts of the cgroup the PACER ran in, when that is a DIFFERENT cgroup from the subject's.
    ///
    /// `floor --listen` is the driver of a two-container cell: it sits in its own generous cgroup (that is
    /// the M1 fix — a busy-spinning pacer must never share the quota it is measuring), so what it can read
    /// from `/sys/fs/cgroup` is ITS OWN quota, not the node's. Recording that under `env_facts` would mean
    /// every session cell's "in-pod cross-check" compared the driver's container against the node's host
    /// facts and reported a DIVERGENCE — which our own documentation calls a finding about gVisor's
    /// `/proc` virtualization. It is not. It is a different container. So it is labelled for what it is.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub instrument_env_facts: Option<EnvFacts>,
}

/// The environment facts the emitter read FROM THE KERNEL, stamped into the artifact so a number can
/// prove where it ran (L3.C; the S0.3 `/tmp`-on-tmpfs lesson generalized: *a number that cannot prove
/// it ran under a quota, and actually throttled, is not evidence — it is a label*).
///
/// Every field is OPTIONAL and `None` means NOT CAPTURED — never a fabricated plausible value. A run
/// outside a container (the dev box) legitimately captures nothing; the `l3c-verify` gate is where an
/// absent fact becomes a REFUSAL, so absence is honest here and fatal there.
///
/// # ★ These fields carry NO `#[serde(default)]`, and that changes NOTHING. ★
///
/// **`#[serde(default)]` on an `Option<T>` is a NO-OP**: a missing key deserializes to `Ok(None)` with or
/// without it. The attribute used to sit on every field here and it advertised a guarantee it never
/// provided — that removing it would make a missing key a parse error. **It does not.** The attributes are
/// gone so that nobody reads a fail-closed promise into them; the deserialization behaviour is byte-for-byte
/// what it was.
///
/// That is exactly why these are the DISCLOSED CROSS-CHECK and never the gate's evidence. The facts the
/// authenticity gate actually gates on are read OUTSIDE the sandbox and typed as non-`Option` tagged enums
/// that NAME their states ([`Fact`](crate::hostfacts::Fact)), where "the fact is absent by construction"
/// and "the collector's lookup failed" cannot collapse into one silent `None`.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct EnvFacts {
    /// The raw cgroup-v2 `cpu.max` line: `"<quota_us> <period_us>"` (e.g. `"50000 100000"` = 0.5 CPU),
    /// or the literal `"max"` when NO QUOTA IS ATTACHED (the M5 trap — a kubelet with
    /// `cpuManagerPolicy: static` REMOVES the quota from an integer-limit Guaranteed pod). `None` ⇒
    /// the kernel exposed no `cpu.max` at all.
    pub cpu_max: Option<String>,
    /// The cgroup-v2 `cpu.stat` throttling counters, as the POST-sweep MINUS PRE-sweep DIFFERENCE —
    /// never the raw lifetime counters. A container that throttled during start-up must not look like
    /// the quota bit it during the MEASUREMENT (that would turn `l3c-verify`'s naive-cell trap into a
    /// rubber stamp). `None` ⇒ `cpu.stat` was not readable both before and after the sweep.
    pub cpu_stat_delta: Option<CpuStatDelta>,
    /// The raw `/proc/version` string — a DISCLOSED cross-check only. The authoritative sandbox identity
    /// is the HOST KERNEL's `/proc/<pid>/exe` links, read outside the sandbox (`l3c-verify --host-facts`):
    /// gVisor virtualizes `/proc`, so an in-pod marker is the sandbox's own alibi. `None` ⇒ not readable.
    pub kernel_version: Option<String>,
    /// The cgroup's memory HIGH-WATER MARK during the run, in bytes (`memory.peak`) — **D17's memory
    /// observable.** "The runtime stays memory-bounded under overload" is a first-class claim (bend, never
    /// break), and without this it is an assertion; with it, it is a KERNEL-ATTESTED FACT, for the price of
    /// one file read. Disclosed, never gated.
    pub memory_peak_bytes: Option<u64>,
    /// The cgroup's memory LIMIT (`memory.max`; `"max"` ⇒ unlimited) — the ceiling the peak is read
    /// against. A peak is only meaningful next to the limit it did not reach.
    pub memory_max: Option<String>,
}

/// The `cpu.stat` counters accrued ACROSS THE SWEEP (post minus pre).
///
/// `nr_throttled` is the sole evidence behind `l3c-verify`'s naive-cell trap (a spin-under-quota cell
/// that recorded ZERO throttling proves nothing about D13), which is exactly why it is a delta.
///
/// `usage_usec` is the SECOND WITNESS: the kernel's own CPU accounting, which lets a measurement be
/// cross-checked against something the process did not compute for itself (the cadence probe derives a
/// kernel-attested `cpu_cycle_cost_ns` from it, and the `wall ≈ cpu + throttled` conservation identity).
/// It is a delta for exactly the same reason the throttle counters are: a container's start-up CPU alone
/// guarantees a large LIFETIME `usage_usec`, so stamping the raw counter would "validate" every cell
/// against a number that has nothing to do with the measured window.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct CpuStatDelta {
    /// CFS periods elapsed during the sweep.
    pub nr_periods: u64,
    /// CFS periods during the sweep in which the cgroup was THROTTLED (the quota bit).
    pub nr_throttled: u64,
    /// Total microseconds the cgroup spent throttled during the sweep.
    pub throttled_usec: u64,
    /// Total microseconds of CPU the kernel charged the cgroup during the sweep — the second witness's
    /// NUMERATOR.
    ///
    /// `Option`, and the distinction is load-bearing: **absent is not zero.** Defaulted to `0`, a
    /// `cpu.stat` that simply does not expose it — exactly what a virtualized cgroupfs may do — yields
    /// `cpu_cycle_cost_ns = 0` and an identity residual of 100% of the window, which our own disclosure
    /// tells the operator to read as "a sandbox burning CPU on our behalf". **A MISSING FIELD WOULD
    /// MANUFACTURE THE CAMPAIGN'S HEADLINE FINDING.** So absence is recorded as absence, the witness is
    /// `null`, and the identity is not computed at all.
    ///
    /// # ★ RETRACTED: *"a zeroed throttling counter can only ever make the gate STRICTER."* ★
    ///
    /// That rationale used to stand here, excusing the three sibling counters' silent `0` default. **It is
    /// FALSE**, and a false rationale is worse than no check — the team then trusts a guarantee it does not
    /// have. It is true ONLY of the `expect=yes` arm:
    ///  * `expect=no` (the unthrottled CONTROL) — absent ⇒ 0 ⇒ *"it did not throttle"* ⇒ **the control
    ///    PASSES on fabricated evidence**;
    ///  * `expect=open` (every backoff cell, D13's question) — absent ⇒ 0 ⇒ *"the outcome D13 predicts"* ⇒
    ///    **it PUBLISHES**.
    ///
    /// These three counters are NOT defaulted (they are plain `u64`, so a missing key IS a parse error).
    /// **But that is a property of the type, not of the attribute**: `#[serde(default)]` on an `Option` is
    /// a NO-OP — a missing key yields `Ok(None)` with or without it. The evidence schema the
    /// authenticity gate actually gates on therefore uses non-`Option` TAGGED ENUMS that name their
    /// states ([`conclave_bench::hostfacts::Fact`]), where "the fact is absent" and "the collector failed"
    /// cannot collapse into one silent `None`.
    ///
    /// [`conclave_bench::hostfacts::Fact`]: crate::hostfacts::Fact
    pub usage_usec: Option<u64>,
}

/// One point on the tail-vs-offered-rate curve. Percentiles are in the artifact's
/// [`unit`](RunArtifact::unit). D4 gates `p99_9`; the other percentiles are
/// recorded (D3) but not gated.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CurvePoint {
    /// The offered load, in ops/sec, at which this point was measured.
    pub offered_ops_per_sec: u64,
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
    /// Baseline and candidate are both valid and describe the SAME metric, but their
    /// curves share ZERO offered rates — nothing can be compared, so the tail half of
    /// D4 would be a silent pass over an empty set (F7 FIND-1-3). Fail closed.
    DisjointGrid {
        /// The shared metric whose two curves have no offered rate in common.
        metric: String,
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
        /// The baseline max throughput, in ops/sec.
        baseline_ops_per_sec: u64,
        /// The candidate max throughput, in ops/sec.
        candidate_ops_per_sec: u64,
    },
    /// The candidate's p99.9 exceeded the D4 multiple of the baseline's at a
    /// shared offered rate.
    TailP99_9 {
        /// The metric whose tail regressed.
        metric: String,
        /// The offered rate (ops/sec) at which the tail regressed.
        offered_ops_per_sec: u64,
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
                baseline_ops_per_sec,
                candidate_ops_per_sec,
            } => format!(
                "throughput metric={metric} baseline_ops_per_sec={baseline_ops_per_sec} candidate_ops_per_sec={candidate_ops_per_sec}"
            ),
            Regression::TailP99_9 {
                metric,
                offered_ops_per_sec,
                baseline_ns,
                candidate_ns,
            } => format!(
                "p99_9 metric={metric} offered_ops_per_sec={offered_ops_per_sec} \
                 baseline_ns={baseline_ns} candidate_ns={candidate_ns}"
            ),
        }
    }
}

/// The cross-layer gate's decision for a `(prior_layer, candidate)` pair (SPEC §12 L1, AC6):
/// the FIRST real cross-layer verdict, diffing ADJACENT layers (unlike [`diff`], which refuses
/// unlike metrics). D4 GATES the exit code; the D12 cumulative factors are DISCLOSED, not gating,
/// at L1. Only [`WithinBudget`](Self::WithinBudget) is a pass.
#[derive(Debug, Clone, PartialEq)]
pub enum CrossLayerVerdict {
    /// The candidate is within the D4 budget of the prior layer on both axes (pass). Carries the
    /// D12 cumulative disclosures (emitted regardless of the D4 verdict).
    WithinBudget {
        /// The D12 cumulative disclosures vs the composed L0 floor.
        disclosures: Vec<CumulativeDisclosure>,
    },
    /// The candidate breached the D4 budget of the prior layer on one or both axes (fail). Still
    /// carries the D12 disclosures.
    Regressed {
        /// The D4 breaches (throughput and/or per-shared-rate p99.9).
        regressions: Vec<Regression>,
        /// The D12 cumulative disclosures vs the composed L0 floor.
        disclosures: Vec<CumulativeDisclosure>,
    },
    /// The candidate is `valid: false` and can never certify a pass (fail).
    InvalidCandidate,
    /// The prior-layer artifact is `valid: false` (corrupt/unusable) — nothing to diff against (fail).
    InvalidPriorLayer,
    /// Prior layer and candidate share ZERO offered rates — nothing to compare, so a "within budget"
    /// would be a silent pass over an empty tail set (fail closed, same discipline as [`diff`]).
    DisjointGrid {
        /// The prior-layer metric id.
        prior: String,
        /// The candidate metric id.
        candidate: String,
    },
}

/// One D12 cumulative disclosure vs the composed L0 floor (at L1 the composed floor == the prior
/// layer == the ring, one artifact). DISCLOSED at L1 (SPEC §8 D12), so the exit code never depends
/// on `within_envelope`.
#[derive(Debug, Clone, PartialEq)]
pub enum CumulativeDisclosure {
    /// The cumulative tail factors at one shared offered rate (p99 and p99.9 vs the floor).
    Tail {
        /// The candidate (layer) metric id.
        metric: String,
        /// The shared offered rate this disclosure is at.
        offered_ops_per_sec: u64,
        /// The composed-floor p99 at this rate.
        prior_p99_ns: u64,
        /// The candidate p99 at this rate.
        candidate_p99_ns: u64,
        /// The composed-floor p99.9 at this rate.
        prior_p99_9_ns: u64,
        /// The candidate p99.9 at this rate.
        candidate_p99_9_ns: u64,
    },
    /// The cumulative throughput factor vs the composed floor.
    Throughput {
        /// The candidate (layer) metric id.
        metric: String,
        /// The composed-floor max throughput, in ops/sec.
        prior_ops_per_sec: u64,
        /// The candidate max throughput, in ops/sec.
        candidate_ops_per_sec: u64,
    },
}

impl CumulativeDisclosure {
    /// The machine-readable `DISCLOSE D12 cumulative …` line for this disclosure (the L1 disclosure
    /// the cross-layer gate prints; AC7). Factors are exact-integer percentages (`x100`: 155 ⟺
    /// 1.55×); `within_envelope` names whether the factor is inside the D12 envelope (`<= 3x` tail,
    /// `>= 50%` throughput) — informational only at L1.
    fn line(&self) -> String {
        match self {
            CumulativeDisclosure::Tail {
                metric,
                offered_ops_per_sec,
                prior_p99_ns,
                candidate_p99_ns,
                prior_p99_9_ns,
                candidate_p99_9_ns,
            } => {
                let p99_factor = ratio_percent(*candidate_p99_ns, *prior_p99_ns);
                let p99_9_factor = ratio_percent(*candidate_p99_9_ns, *prior_p99_9_ns);
                let within = within_tail_envelope(*candidate_p99_ns, *prior_p99_ns)
                    && within_tail_envelope(*candidate_p99_9_ns, *prior_p99_9_ns);
                format!(
                    "DISCLOSE D12 cumulative metric={metric} offered_ops_per_sec={offered_ops_per_sec} \
                     p99_factor_x100={p99_factor} p99_9_factor_x100={p99_9_factor} \
                     envelope=<={D12_CUMULATIVE_TAIL_MULTIPLE}x within_envelope={within}"
                )
            }
            CumulativeDisclosure::Throughput {
                metric,
                prior_ops_per_sec,
                candidate_ops_per_sec,
            } => {
                let percent = ratio_percent(*candidate_ops_per_sec, *prior_ops_per_sec);
                let within = within_throughput_envelope(*candidate_ops_per_sec, *prior_ops_per_sec);
                format!(
                    "DISCLOSE D12 cumulative metric={metric} throughput_percent_of_floor={percent} \
                     envelope=>={D12_CUMULATIVE_MIN_THROUGHPUT_PERCENT}% within_envelope={within}"
                )
            }
        }
    }
}

impl CrossLayerVerdict {
    /// `true` only for [`WithinBudget`](Self::WithinBudget) — the D4 axes both hold. The binary's
    /// exit code is `0` iff this is `true`. D12 is disclosed, not gating, so it never affects this.
    pub fn is_pass(&self) -> bool {
        matches!(self, CrossLayerVerdict::WithinBudget { .. })
    }

    /// A deterministic, machine-readable one-line D4 verdict report (the GATING half). Passes are
    /// prefixed `PASS`; fails `FAIL`, each naming its reason (a regression names the drifted metric,
    /// the offered rate, and both numbers via [`Regression::describe`]).
    pub fn report(&self) -> String {
        match self {
            CrossLayerVerdict::WithinBudget { .. } => {
                "PASS WithinBudget: candidate within the D4 cross-layer drift budget of the prior layer".to_string()
            }
            CrossLayerVerdict::InvalidCandidate => {
                "FAIL InvalidCandidate: candidate valid=false — cannot certify".to_string()
            }
            CrossLayerVerdict::InvalidPriorLayer => {
                "FAIL InvalidPriorLayer: prior-layer valid=false — unusable prior layer".to_string()
            }
            CrossLayerVerdict::DisjointGrid { prior, candidate } => format!(
                "FAIL DisjointGrid: prior metric={prior} candidate metric={candidate} share zero \
                 offered rates — nothing to compare"
            ),
            CrossLayerVerdict::Regressed { regressions, .. } => {
                let mut report = format!("FAIL Regressed: {} cross-layer regression(s)", regressions.len());
                for regression in regressions {
                    report.push_str(" | ");
                    report.push_str(&regression.describe());
                }
                report
            }
        }
    }

    /// The D12 cumulative disclosure lines (AC7) — one per shared rate plus one throughput line.
    /// Empty for the fail-closed cases (invalid/disjoint), where no cumulative factor can be
    /// computed. DISCLOSED regardless of the D4 verdict when a comparison was possible.
    pub fn disclosure_lines(&self) -> Vec<String> {
        match self {
            CrossLayerVerdict::WithinBudget { disclosures } | CrossLayerVerdict::Regressed { disclosures, .. } => {
                disclosures.iter().map(|d| d.line()).collect()
            }
            _ => Vec::new(),
        }
    }
}

/// A ratio as an exact-integer percentage: `candidate * 100 / prior` (u128 so no overflow; a zero
/// prior yields `u64::MAX`, a sentinel for an undefined ratio). `100` ⟺ parity, `200` ⟺ 2×.
fn ratio_percent(candidate: u64, prior: u64) -> u64 {
    if prior == 0 {
        return u64::MAX;
    }
    ((candidate as u128) * 100 / (prior as u128)).min(u64::MAX as u128) as u64
}

/// Whether a candidate tail percentile is within the D12 cumulative tail envelope
/// (`candidate <= D12_CUMULATIVE_TAIL_MULTIPLE * prior`), exact integer form.
fn within_tail_envelope(candidate: u64, prior: u64) -> bool {
    (candidate as u128) <= (prior as u128) * (D12_CUMULATIVE_TAIL_MULTIPLE as u128)
}

/// Whether a candidate throughput is within the D12 cumulative throughput envelope
/// (`100 * candidate >= D12_CUMULATIVE_MIN_THROUGHPUT_PERCENT * prior`), exact integer form.
fn within_throughput_envelope(candidate: u64, prior: u64) -> bool {
    (candidate as u128) * 100 >= (prior as u128) * (D12_CUMULATIVE_MIN_THROUGHPUT_PERCENT as u128)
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
            DriftVerdict::DisjointGrid { metric } => format!(
                "FAIL DisjointGrid: metric={metric} baseline and candidate share zero offered \
                 rates — nothing to compare"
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
/// `DisjointGrid` → the D4 throughput check → the D4 per-shared-rate p99.9 check →
/// `WithinBudget`. Tails are compared only at offered rates present in BOTH curves;
/// two same-metric valid curves that share ZERO offered rates are a `DisjointGrid`
/// fail (checked BEFORE D4, so a disjoint pair fails even within the throughput
/// budget) rather than a silent pass over an empty tail set.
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

    // The offered rates present in BOTH curves — the only rates at which the D4 tail
    // can be compared. Ascending order for a deterministic report.
    let mut shared: Vec<(&CurvePoint, &CurvePoint)> = base
        .curve
        .iter()
        .filter_map(|base_point| {
            candidate
                .curve
                .iter()
                .find(|cand_point| cand_point.offered_ops_per_sec == base_point.offered_ops_per_sec)
                .map(|cand_point| (base_point, cand_point))
        })
        .collect();
    shared.sort_by_key(|(base_point, _)| base_point.offered_ops_per_sec);

    // Fail closed on a disjoint grid (F7 FIND-1-3): two same-metric valid curves with
    // no shared offered rate cannot be compared, so a "within budget" pass would be
    // silent. Checked BEFORE D4 so it fires even when throughput is within budget.
    if shared.is_empty() {
        return DriftVerdict::DisjointGrid {
            metric: candidate.metric.clone(),
        };
    }

    let mut regressions = Vec::new();

    // D4 throughput half: max sustainable throughput must stay at or above
    // MIN_THROUGHPUT_PERCENT of the baseline's. Exact integer form (candidate <
    // p%·baseline ⟺ 100·candidate < p·baseline); u128 products can't overflow.
    if (candidate.max_throughput_ops_per_sec as u128) * 100
        < (base.max_throughput_ops_per_sec as u128) * (MIN_THROUGHPUT_PERCENT as u128)
    {
        regressions.push(Regression::Throughput {
            metric: candidate.metric.clone(),
            baseline_ops_per_sec: base.max_throughput_ops_per_sec,
            candidate_ops_per_sec: candidate.max_throughput_ops_per_sec,
        });
    }

    // D4 tail half: p99.9 must not exceed the P99_9_REGRESSION_MULTIPLE multiple of
    // the baseline's at any shared offered rate.
    for (base_point, cand_point) in shared {
        if (cand_point.p99_9 as u128) > (base_point.p99_9 as u128) * (P99_9_REGRESSION_MULTIPLE as u128) {
            regressions.push(Regression::TailP99_9 {
                metric: candidate.metric.clone(),
                offered_ops_per_sec: base_point.offered_ops_per_sec,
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

/// Diff a candidate LAYER against its PRIOR LAYER and return the cross-layer verdict (SPEC §12 L1,
/// AC6) — the first real cross-layer drift verdict. UNLIKE [`diff`], the two artifacts describe
/// DIFFERENT metrics (e.g. `framed-ring-rt` vs `inproc-ring-rt`), so this is a SEPARATE path with
/// NO metric-mismatch guard; the same-metric guard in [`diff`] is untouched (it is load-bearing for
/// peer floors).
///
/// D4 GATES (the exit code): the candidate p99.9 must stay within [`P99_9_REGRESSION_MULTIPLE`]× the
/// prior layer's at each shared offered rate, and the candidate max throughput must stay at or above
/// [`MIN_THROUGHPUT_PERCENT`]% of the prior layer's — reusing the EXACT D4 integer arithmetic from
/// [`diff`]. D12 is DISCLOSED, not gating, at L1 (SPEC §8 D12): the cumulative factors vs the
/// composed L0 floor (== the prior layer at L1) are carried in the verdict for the `DISCLOSE D12`
/// lines, but never affect [`CrossLayerVerdict::is_pass`].
///
/// Total (never panics, never errors). Precedence, exactly (the same fail-closed discipline as
/// [`diff`], minus metric-mismatch): `InvalidPriorLayer` → `InvalidCandidate` → `DisjointGrid` →
/// the D4 checks → `WithinBudget`. A disjoint grid fails closed (never a silent pass over an empty
/// tail set).
pub fn diff_cross_layer(prior_layer: &RunArtifact, candidate: &RunArtifact) -> CrossLayerVerdict {
    if !prior_layer.valid {
        return CrossLayerVerdict::InvalidPriorLayer;
    }
    if !candidate.valid {
        return CrossLayerVerdict::InvalidCandidate;
    }

    // The offered rates present in BOTH curves — the only rates the D4 tail and the D12 tail
    // disclosure can compare. Ascending order for a deterministic report.
    let mut shared: Vec<(&CurvePoint, &CurvePoint)> = prior_layer
        .curve
        .iter()
        .filter_map(|prior_point| {
            candidate
                .curve
                .iter()
                .find(|cand_point| cand_point.offered_ops_per_sec == prior_point.offered_ops_per_sec)
                .map(|cand_point| (prior_point, cand_point))
        })
        .collect();
    shared.sort_by_key(|(prior_point, _)| prior_point.offered_ops_per_sec);

    // Fail closed on a disjoint grid: two valid curves with no shared offered rate cannot be
    // compared, so a "within budget" pass would be silent (same discipline as `diff`).
    if shared.is_empty() {
        return CrossLayerVerdict::DisjointGrid {
            prior: prior_layer.metric.clone(),
            candidate: candidate.metric.clone(),
        };
    }

    // --- D4 (GATING): reuse the exact D4 integer constants/arithmetic from `diff`. ---
    let mut regressions = Vec::new();

    // Throughput half: candidate max throughput must stay >= MIN_THROUGHPUT_PERCENT of the prior
    // layer's (exact integer form; u128 products can't overflow).
    if (candidate.max_throughput_ops_per_sec as u128) * 100
        < (prior_layer.max_throughput_ops_per_sec as u128) * (MIN_THROUGHPUT_PERCENT as u128)
    {
        regressions.push(Regression::Throughput {
            metric: candidate.metric.clone(),
            baseline_ops_per_sec: prior_layer.max_throughput_ops_per_sec,
            candidate_ops_per_sec: candidate.max_throughput_ops_per_sec,
        });
    }

    // Tail half: candidate p99.9 must not exceed P99_9_REGRESSION_MULTIPLE× the prior layer's at any
    // shared offered rate.
    for (prior_point, cand_point) in &shared {
        if (cand_point.p99_9 as u128) > (prior_point.p99_9 as u128) * (P99_9_REGRESSION_MULTIPLE as u128) {
            regressions.push(Regression::TailP99_9 {
                metric: candidate.metric.clone(),
                offered_ops_per_sec: prior_point.offered_ops_per_sec,
                baseline_ns: prior_point.p99_9,
                candidate_ns: cand_point.p99_9,
            });
        }
    }

    // --- D12 (DISCLOSED at L1): the cumulative factor vs the composed L0 floor (== the prior layer
    // at L1: the ring, one artifact) per gated percentile (p99, p99.9) + throughput. ---
    let mut disclosures: Vec<CumulativeDisclosure> = shared
        .iter()
        .map(|(prior_point, cand_point)| CumulativeDisclosure::Tail {
            metric: candidate.metric.clone(),
            offered_ops_per_sec: prior_point.offered_ops_per_sec,
            prior_p99_ns: prior_point.p99,
            candidate_p99_ns: cand_point.p99,
            prior_p99_9_ns: prior_point.p99_9,
            candidate_p99_9_ns: cand_point.p99_9,
        })
        .collect();
    disclosures.push(CumulativeDisclosure::Throughput {
        metric: candidate.metric.clone(),
        prior_ops_per_sec: prior_layer.max_throughput_ops_per_sec,
        candidate_ops_per_sec: candidate.max_throughput_ops_per_sec,
    });

    if regressions.is_empty() {
        CrossLayerVerdict::WithinBudget { disclosures }
    } else {
        CrossLayerVerdict::Regressed {
            regressions,
            disclosures,
        }
    }
}

/// The D12 CUMULATIVE gate's decision for a `(composed_floor, candidate)` pair (SPEC §12 L2, AC8) —
/// the FIRST D12-GATING verdict. UNLIKE [`diff_cross_layer`] (which diffs a candidate against the
/// IMMEDIATELY prior layer under D4 and only DISCLOSES D12), this diffs the candidate against the
/// COMPOSED L0 floor (the ring, `inproc-ring-rt`) under the D12 cumulative envelope, GATING from L2:
/// per-layer D4 is compounding-blind, so the cumulative factor vs the base floor is its own gate.
/// Only [`WithinEnvelope`](Self::WithinEnvelope) is a pass. Fail-closed on invalid/disjoint (the same
/// discipline as [`diff`]).
#[derive(Debug, Clone, PartialEq)]
pub enum CumulativeVerdict {
    /// The candidate is within the D12 cumulative envelope on every axis (p99 AND p99.9 `<= 3x` the
    /// floor at each shared rate, throughput `>= 1/2` the floor). Pass. Carries the D12 disclosures.
    WithinEnvelope {
        /// The D12 cumulative disclosures vs the composed floor (the `DISCLOSE D12` lines).
        disclosures: Vec<CumulativeDisclosure>,
    },
    /// The candidate breached the D12 cumulative envelope on one or more axes. Fail. Still carries
    /// the D12 disclosures.
    OutsideEnvelope {
        /// The cumulative breaches (per-shared-rate p99/p99.9 and/or throughput).
        breaches: Vec<CumulativeBreach>,
        /// The D12 cumulative disclosures vs the composed floor.
        disclosures: Vec<CumulativeDisclosure>,
    },
    /// The candidate is `valid: false` and can never certify a pass. Fail.
    InvalidCandidate,
    /// The composed-floor artifact is `valid: false` (a corrupt/unusable baseline). Fail.
    InvalidFloor,
    /// Composed floor and candidate share ZERO offered rates — nothing to compare, so a "within
    /// envelope" would be a silent pass over an empty tail set (fail closed, same as [`diff`]).
    DisjointGrid {
        /// The composed-floor metric id.
        floor: String,
        /// The candidate metric id.
        candidate: String,
    },
}

/// A single D12 cumulative-envelope breach vs the composed L0 floor, carrying the named metric and
/// both numbers so the [`report`](CumulativeVerdict::report) can name exactly what exceeded the
/// envelope.
#[derive(Debug, Clone, PartialEq)]
pub enum CumulativeBreach {
    /// A gated tail percentile (`p99` or `p99_9`) exceeded [`D12_CUMULATIVE_TAIL_MULTIPLE`]× the
    /// composed floor's at a shared offered rate.
    Tail {
        /// The candidate (layer) metric id.
        metric: String,
        /// The offered rate (ops/sec) at which the tail exceeded the envelope.
        offered_ops_per_sec: u64,
        /// Which gated percentile breached (`"p99"` or `"p99_9"`).
        percentile: &'static str,
        /// The composed-floor value at that rate/percentile.
        floor_ns: u64,
        /// The candidate value (the breaching value).
        candidate_ns: u64,
    },
    /// The candidate's max sustainable throughput fell below the D12 cumulative throughput floor
    /// ([`D12_CUMULATIVE_MIN_THROUGHPUT_PERCENT`]% of the composed floor's).
    Throughput {
        /// The candidate (layer) metric id.
        metric: String,
        /// The composed-floor max throughput, in ops/sec.
        floor_ops_per_sec: u64,
        /// The candidate max throughput, in ops/sec.
        candidate_ops_per_sec: u64,
    },
}

impl CumulativeBreach {
    /// A machine-readable, deterministic description naming the metric and both numbers.
    fn describe(&self) -> String {
        match self {
            CumulativeBreach::Tail {
                metric,
                offered_ops_per_sec,
                percentile,
                floor_ns,
                candidate_ns,
            } => format!(
                "cumulative_{percentile} metric={metric} offered_ops_per_sec={offered_ops_per_sec} \
                 floor_ns={floor_ns} candidate_ns={candidate_ns} envelope=<={D12_CUMULATIVE_TAIL_MULTIPLE}x"
            ),
            CumulativeBreach::Throughput {
                metric,
                floor_ops_per_sec,
                candidate_ops_per_sec,
            } => format!(
                "cumulative_throughput metric={metric} floor_ops_per_sec={floor_ops_per_sec} \
                 candidate_ops_per_sec={candidate_ops_per_sec} envelope=>={D12_CUMULATIVE_MIN_THROUGHPUT_PERCENT}%"
            ),
        }
    }
}

impl CumulativeVerdict {
    /// `true` only for [`WithinEnvelope`](Self::WithinEnvelope) — the D12 envelope holds on every
    /// axis. The binary's composed-floor exit code is `0` iff BOTH this and the D4 cross-layer
    /// verdict pass.
    pub fn is_pass(&self) -> bool {
        matches!(self, CumulativeVerdict::WithinEnvelope { .. })
    }

    /// A deterministic, machine-readable one-line D12 gating report. Passes are prefixed `PASS`;
    /// fails `FAIL`, each naming its reason (a breach names the drifted metric, rate, and numbers).
    pub fn report(&self) -> String {
        match self {
            CumulativeVerdict::WithinEnvelope { .. } => {
                "PASS D12WithinEnvelope: candidate within the D12 cumulative envelope of the composed floor".to_string()
            }
            CumulativeVerdict::InvalidCandidate => {
                "FAIL InvalidCandidate: candidate valid=false — cannot certify".to_string()
            }
            CumulativeVerdict::InvalidFloor => {
                "FAIL InvalidFloor: composed-floor valid=false — unusable floor".to_string()
            }
            CumulativeVerdict::DisjointGrid { floor, candidate } => format!(
                "FAIL DisjointGrid: composed-floor metric={floor} candidate metric={candidate} share \
                 zero offered rates — nothing to compare"
            ),
            CumulativeVerdict::OutsideEnvelope { breaches, .. } => {
                let mut report = format!("FAIL D12OutsideEnvelope: {} cumulative breach(es)", breaches.len());
                for breach in breaches {
                    report.push_str(" | ");
                    report.push_str(&breach.describe());
                }
                report
            }
        }
    }

    /// The D12 cumulative disclosure lines (the `DISCLOSE D12 cumulative …` lines vs the composed
    /// floor) — one per shared rate plus one throughput line. Empty for the fail-closed cases
    /// (invalid/disjoint), where no cumulative factor can be computed.
    pub fn disclosure_lines(&self) -> Vec<String> {
        match self {
            CumulativeVerdict::WithinEnvelope { disclosures }
            | CumulativeVerdict::OutsideEnvelope { disclosures, .. } => disclosures.iter().map(|d| d.line()).collect(),
            _ => Vec::new(),
        }
    }
}

/// Diff a candidate LAYER against the COMPOSED L0 floor under the D12 cumulative envelope (SPEC §12
/// L2, AC8) — GATING from L2. The candidate's gated tail percentiles (p99 AND p99.9) must stay at or
/// below [`D12_CUMULATIVE_TAIL_MULTIPLE`]× the composed floor's at each shared offered rate, and its
/// max throughput at or above [`D12_CUMULATIVE_MIN_THROUGHPUT_PERCENT`]% of the composed floor's —
/// reusing the EXACT [`within_tail_envelope`] / [`within_throughput_envelope`] integer helpers the L1
/// disclosure used (D12 was DISCLOSED at L1; the thresholds are unchanged, only the gating flips).
///
/// Total (never panics, never errors). Precedence, exactly (the same fail-closed discipline as
/// [`diff`], minus metric-mismatch — the two artifacts describe DIFFERENT metrics by design):
/// `InvalidFloor` → `InvalidCandidate` → `DisjointGrid` → the D12 envelope checks → `WithinEnvelope`.
pub fn diff_cumulative(composed_floor: &RunArtifact, candidate: &RunArtifact) -> CumulativeVerdict {
    if !composed_floor.valid {
        return CumulativeVerdict::InvalidFloor;
    }
    if !candidate.valid {
        return CumulativeVerdict::InvalidCandidate;
    }

    // The offered rates present in BOTH curves — the only rates the cumulative tail can compare.
    // Ascending order for a deterministic report.
    let mut shared: Vec<(&CurvePoint, &CurvePoint)> = composed_floor
        .curve
        .iter()
        .filter_map(|floor_point| {
            candidate
                .curve
                .iter()
                .find(|cand_point| cand_point.offered_ops_per_sec == floor_point.offered_ops_per_sec)
                .map(|cand_point| (floor_point, cand_point))
        })
        .collect();
    shared.sort_by_key(|(floor_point, _)| floor_point.offered_ops_per_sec);

    // Fail closed on a disjoint grid: no shared rate ⇒ a "within envelope" would be a silent pass
    // over an empty tail set (same discipline as `diff`).
    if shared.is_empty() {
        return CumulativeVerdict::DisjointGrid {
            floor: composed_floor.metric.clone(),
            candidate: candidate.metric.clone(),
        };
    }

    let mut breaches = Vec::new();

    // Tail half (D12 gates BOTH p99 and p99.9, unlike D4 which gates only p99.9): each gated
    // percentile must stay within D12_CUMULATIVE_TAIL_MULTIPLE× the composed floor's at every shared rate.
    for (floor_point, cand_point) in &shared {
        if !within_tail_envelope(cand_point.p99, floor_point.p99) {
            breaches.push(CumulativeBreach::Tail {
                metric: candidate.metric.clone(),
                offered_ops_per_sec: floor_point.offered_ops_per_sec,
                percentile: "p99",
                floor_ns: floor_point.p99,
                candidate_ns: cand_point.p99,
            });
        }
        if !within_tail_envelope(cand_point.p99_9, floor_point.p99_9) {
            breaches.push(CumulativeBreach::Tail {
                metric: candidate.metric.clone(),
                offered_ops_per_sec: floor_point.offered_ops_per_sec,
                percentile: "p99_9",
                floor_ns: floor_point.p99_9,
                candidate_ns: cand_point.p99_9,
            });
        }
    }

    // Throughput half: candidate max throughput must stay >= 1/2 the composed floor's.
    if !within_throughput_envelope(
        candidate.max_throughput_ops_per_sec,
        composed_floor.max_throughput_ops_per_sec,
    ) {
        breaches.push(CumulativeBreach::Throughput {
            metric: candidate.metric.clone(),
            floor_ops_per_sec: composed_floor.max_throughput_ops_per_sec,
            candidate_ops_per_sec: candidate.max_throughput_ops_per_sec,
        });
    }

    // The DISCLOSE D12 cumulative lines (per shared rate + throughput), emitted regardless of verdict.
    let mut disclosures: Vec<CumulativeDisclosure> = shared
        .iter()
        .map(|(floor_point, cand_point)| CumulativeDisclosure::Tail {
            metric: candidate.metric.clone(),
            offered_ops_per_sec: floor_point.offered_ops_per_sec,
            prior_p99_ns: floor_point.p99,
            candidate_p99_ns: cand_point.p99,
            prior_p99_9_ns: floor_point.p99_9,
            candidate_p99_9_ns: cand_point.p99_9,
        })
        .collect();
    disclosures.push(CumulativeDisclosure::Throughput {
        metric: candidate.metric.clone(),
        prior_ops_per_sec: composed_floor.max_throughput_ops_per_sec,
        candidate_ops_per_sec: candidate.max_throughput_ops_per_sec,
    });

    if breaches.is_empty() {
        CumulativeVerdict::WithinEnvelope { disclosures }
    } else {
        CumulativeVerdict::OutsideEnvelope { breaches, disclosures }
    }
}

/// Recompose a transport tail curve with a rate-independent software floor into the RECOMPOSED PRIOR
/// a TCP-dominated layer is honestly diffed against (SPEC §12 L3.1a, §8 D5, ENVELOPE §2). A raw diff of
/// a ~14 µs TCP-dominated layer against the sub-µs `log-apply-rt` software floor would gate on the
/// socket's HARDWARE floor, not the layer's overhead (D5) — so the L3.1a candidate is diffed against
/// the SUM of the transport tail and the software floor.
///
/// `transport` (tcp 10k–50k) and `software` (log-apply / ring 500k–2M) share NO offered rates, and the
/// software term is ~rate-independent in its sustained band, so its committed FLOOR — its LOWEST-rate
/// point, the conservative, honest Σ term — is added to EVERY transport point. For each transport rate
/// R: `composed(R).percentile = transport(R).percentile + software.lowest.percentile` (per
/// min/p99/p99.9/p99.99/p99.999/max), and `composed.max_throughput = transport.max_throughput` (the
/// bottleneck governs — the recomposed prior can be no faster than the socket that dominates it, NOT the
/// software's higher throughput, NOT a sum). The composition is the honesty seam: DOCUMENTED (design §9,
/// ENVELOPE §2, the SPEC AC) and adversarially reviewed — an engineering ceiling, not a theorem, so it
/// is diffed with D4/D12's existing margins.
///
/// Total: `saturating_add` so no percentile sum overflows. If `software` has no curve the result is an
/// empty, `valid: false` artifact (the differ then rejects it) — never a silent zero-offset composition.
pub fn compose_prior(transport: &RunArtifact, software: &RunArtifact) -> RunArtifact {
    // The software's LOWEST-rate point is the conservative, rate-independent Σ term (design §9).
    let software_floor = software.curve.iter().min_by_key(|point| point.offered_ops_per_sec);
    let curve: Vec<CurvePoint> = match software_floor {
        Some(floor) => transport
            .curve
            .iter()
            .map(|t| CurvePoint {
                offered_ops_per_sec: t.offered_ops_per_sec,
                n: t.n,
                min: t.min.saturating_add(floor.min),
                p99: t.p99.saturating_add(floor.p99),
                p99_9: t.p99_9.saturating_add(floor.p99_9),
                p99_99: t.p99_99.saturating_add(floor.p99_99),
                p99_999: t.p99_999.saturating_add(floor.p99_999),
                max: t.max.saturating_add(floor.max),
            })
            .collect(),
        None => Vec::new(),
    };

    RunArtifact {
        schema_version: transport.schema_version,
        metric: format!("compose({}+{})", transport.metric, software.metric),
        unit: transport.unit.clone(),
        // A composition is usable only if BOTH terms are valid AND it produced a curve.
        valid: transport.valid && software.valid && !curve.is_empty(),
        provenance: Provenance {
            harness: format!("compose_prior({} + {})", transport.metric, software.metric),
            environment: format!(
                "{} + {}",
                transport.provenance.environment, software.provenance.environment
            ),
            run: format!("compose({} + {})", transport.provenance.run, software.provenance.run),
            // A COMPOSITION is not a measured run: it has no kernel environment of its own. Its terms'
            // facts stay with their own artifacts (and the differ never reads them anyway).
            env_facts: None,
            instrument_env_facts: None,
        },
        // The bottleneck governs: the composed layer can be no faster than the transport (design §9).
        max_throughput_ops_per_sec: transport.max_throughput_ops_per_sec,
        curve,
    }
}

/// Reduce N independent runs to one committed baseline (SPEC §8 D10, the median-of-N
/// reducer): for each offered rate SUSTAINED (present in the curve) by EVERY run, keep
/// the whole `CurvePoint` from the run whose p99.9 at that rate is the upper-median
/// across the N runs.
///
/// Choosing by the median p99.9 rejects a single lucky or unlucky box; using that
/// run's WHOLE point keeps each baseline point internally consistent (its
/// min/p99/…/max all come from one measurement, never a Frankenstein of different
/// runs). The curve is ascending; `max_throughput_ops_per_sec` is the highest all-sustained
/// rate; `valid = !curve.is_empty()`. The per-rate p99.9 spread (min..max across the
/// runs) is recorded in `provenance.environment` so the operator sees the box-to-box
/// flake margin. Deterministic: a stable sort on integer p99.9, then index N/2.
///
/// An empty `runs`, or runs that share no sustained rate, yields a `valid: false`
/// artifact with an empty curve — the caller must not certify it.
pub fn assemble_median(runs: &[RunArtifact]) -> RunArtifact {
    let Some(first) = runs.first() else {
        return RunArtifact {
            schema_version: 1,
            metric: String::new(),
            unit: String::new(),
            valid: false,
            provenance: Provenance {
                harness: "conclave-bench median-of-0 assembler".to_string(),
                environment: "no input runs".to_string(),
                run: "median-of-0".to_string(),
                env_facts: None,
                instrument_env_facts: None,
            },
            max_throughput_ops_per_sec: 0,
            curve: Vec::new(),
        };
    };

    // The offered rates sustained (present) by EVERY run, ascending and unique.
    let mut shared_rates: Vec<u64> = first.curve.iter().map(|p| p.offered_ops_per_sec).collect();
    shared_rates.retain(|&rate| {
        runs.iter()
            .all(|run| run.curve.iter().any(|p| p.offered_ops_per_sec == rate))
    });
    shared_rates.sort_unstable();
    shared_rates.dedup();

    let mut curve: Vec<CurvePoint> = Vec::with_capacity(shared_rates.len());
    let mut spreads: Vec<String> = Vec::with_capacity(shared_rates.len());

    for rate in shared_rates {
        // Every run's point at this rate (present in all runs by construction).
        let mut points: Vec<&CurvePoint> = runs
            .iter()
            .filter_map(|run| run.curve.iter().find(|p| p.offered_ops_per_sec == rate))
            .collect();
        // Upper-median by p99.9 (stable sort keeps ties in input order → deterministic).
        points.sort_by_key(|p| p.p99_9);
        let median = points[points.len() / 2];
        // Observed p99.9 spread (min..max) across the runs at this rate.
        spreads.push(format!("{rate}:{}-{}", points[0].p99_9, points[points.len() - 1].p99_9));
        curve.push(median.clone());
    }

    let max_throughput_ops_per_sec = curve.last().map(|p| p.offered_ops_per_sec).unwrap_or(0);
    let spread_note = if spreads.is_empty() {
        "p99_9-spread[none: no shared sustained rate]".to_string()
    } else {
        format!("p99_9-spread[{}]", spreads.join(" "))
    };

    RunArtifact {
        schema_version: first.schema_version,
        metric: first.metric.clone(),
        unit: first.unit.clone(),
        valid: !curve.is_empty(),
        provenance: Provenance {
            harness: first.provenance.harness.clone(),
            environment: format!("{} / {spread_note}", first.provenance.environment),
            run: format!("median-of-{} / {}", runs.len(), first.provenance.run),
            // A two-stage median spans N INDEPENDENT boxes (D10), so no single box's kernel facts
            // describe it — carrying one run's facts here would attribute them to a number they did
            // not produce. The per-run artifacts keep their own facts, and the median stays byte-stable.
            env_facts: None,
            instrument_env_facts: None,
        },
        max_throughput_ops_per_sec,
        curve,
    }
}
