//! The ENVIRONMENT-AUTHENTICITY capture (L3.C, SPEC §8 D16): read the quota, the throttling counters
//! and the kernel string FROM THE KERNEL, so a recorded number can prove where it ran.
//!
//! The S0.3 lesson generalized (where `/tmp`-on-tmpfs nearly published a RAM number labelled "EBS"):
//!
//! > **A number that cannot prove it ran under a quota, and actually throttled, is not evidence — it
//! > is a label.**
//!
//! So `floor` does not take the operator's word for the environment: it OPENS the files the kernel
//! exposes it on, before and after the sweep, and stamps what it read into the artifact's
//! [`Provenance`](crate::drift::Provenance). The `l3c-verify` gate then refuses to publish a cell
//! whose measurement contradicts its label. **An ABSENT fact is a MISMATCH there, never a pass** — so
//! absence must be recorded HONESTLY here (`None`), never defaulted to something plausible.
//!
//! # The injectable root
//!
//! cgroup v2 (`cpu.max`, `cpu.stat`) and `/proc/version` do not exist on darwin. A capture that could
//! only be exercised on Linux would be a `#[cfg]`-skipped phantom on the dev box, so every read goes
//! through an injectable ROOT (`floor --env-root <dir>`, default `/`):
//!
//! ```text
//! <root>/sys/fs/cgroup/cpu.max     the quota  ("<quota_us> <period_us>", or "max" = NO QUOTA)
//! <root>/sys/fs/cgroup/cpu.stat    the throttling counters (sampled PRE and POST sweep)
//! <root>/proc/version              the kernel string (a DISCLOSED cross-check, never the gate's evidence)
//! ```
//!
//! Inside a container these are the container's OWN cgroup (cgroup-v2 namespaces the mount), which is
//! exactly the subject: the cell's quota.
//!
//! # Why the counters are a DELTA and not the raw values
//!
//! [`facts`] stamps `post - pre`. A container started under a 0.5-CPU quota is essentially guaranteed
//! to throttle during image start-up; if the artifact carried the LIFETIME counter, every cell would
//! look like the quota bit it during the MEASUREMENT, the naive-cell trap would never fire, and the
//! authenticity gate would become a rubber stamp while still looking green.
//!
//! # Off the measured path
//!
//! Both snapshots are taken ONCE — before the first offered rate and after the last. Nothing here runs
//! per sample, so the capture cannot inflate the floor it is certifying.

use std::path::Path;

use crate::drift::{CpuStatDelta, EnvFacts};

/// The cgroup-v2 quota file, relative to the capture root.
const CPU_MAX_PATH: &str = "sys/fs/cgroup/cpu.max";

/// The cgroup-v2 CPU statistics file (the throttling counters), relative to the capture root.
const CPU_STAT_PATH: &str = "sys/fs/cgroup/cpu.stat";

/// The kernel version string, relative to the capture root.
const PROC_VERSION_PATH: &str = "proc/version";

/// The cgroup-v2 memory HIGH-WATER MARK, relative to the capture root. A monotonic peak, so it is read
/// POST-sweep: it is the largest the cgroup's memory ever got while the measurement ran.
const MEMORY_PEAK_PATH: &str = "sys/fs/cgroup/memory.peak";

/// The cgroup-v2 memory LIMIT, relative to the capture root (`max` ⇒ unlimited).
const MEMORY_MAX_PATH: &str = "sys/fs/cgroup/memory.max";

/// The `cpu.stat` counters as the kernel reports them: LIFETIME totals for the cgroup.
///
/// Deliberately a DIFFERENT type from the artifact's [`CpuStatDelta`], which is what gets published:
/// only the difference between two of these ever leaves this module, and the type system says so.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
struct CpuStatCounters {
    /// CFS periods elapsed over the cgroup's lifetime.
    nr_periods: u64,
    /// CFS periods over the cgroup's lifetime in which it was throttled.
    nr_throttled: u64,
    /// Total microseconds throttled over the cgroup's lifetime.
    throttled_usec: u64,
    /// Total microseconds of CPU the kernel has charged the cgroup over its lifetime — the second
    /// witness's raw input (only its DELTA is ever published).
    ///
    /// `Option`, unlike its three siblings, and the asymmetry is NOT a claim that the siblings' `0` is
    /// safe (see [`parse_cpu_stat`] — that rationale is RETRACTED). It is that **absent is not zero**, and
    /// this one is a NUMERATOR: defaulting it to `0` would let a `cpu.stat` that does not expose it
    /// manufacture the campaign's headline finding. See [`CpuStatDelta::usage_usec`].
    usage_usec: Option<u64>,
}

/// One reading of the kernel's environment files, taken at a single instant (PRE- or POST-sweep).
///
/// Every field is `Option`: a kernel that does not expose a file (the dev box, an un-containerised
/// run, a mistyped `--env-root`) yields `None` — an honest "not captured", never a fabricated value.
/// The fields are module-private: nothing outside builds a snapshot by hand, and nothing outside reads
/// one except through [`facts`], which is the only honest way to consume a pair of them.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct EnvSnapshot {
    /// The raw `cpu.max` line, trimmed (`"50000 100000"`, or `"max"` when no quota is attached).
    cpu_max: Option<String>,
    /// The `cpu.stat` LIFETIME counters at this instant — only their DIFFERENCE across the sweep is
    /// ever published (see [`facts`]).
    cpu_stat: Option<CpuStatCounters>,
    /// The raw `/proc/version` string, trimmed.
    kernel_version: Option<String>,
    /// The cgroup's memory HIGH-WATER MARK at this instant, in bytes (`memory.peak`). Not a delta: it is
    /// already a monotonic peak, and the POST-sweep reading is the largest the cgroup ever got.
    memory_peak_bytes: Option<u64>,
    /// The cgroup's memory LIMIT (`memory.max`; `"max"` ⇒ unlimited).
    memory_max: Option<String>,
}

/// Read the kernel's environment files under `root`. Total: an unreadable or absent file is `None`,
/// never an error — a measurement harness that refused to run outside a container would be unusable
/// on the dev box, and the honest recording of an absent fact is what lets `l3c-verify` refuse it.
pub fn capture(root: &Path) -> EnvSnapshot {
    EnvSnapshot {
        cpu_max: read_trimmed(&root.join(CPU_MAX_PATH)),
        cpu_stat: read_trimmed(&root.join(CPU_STAT_PATH)).map(|text| parse_cpu_stat(&text)),
        kernel_version: read_trimmed(&root.join(PROC_VERSION_PATH)),
        memory_peak_bytes: read_trimmed(&root.join(MEMORY_PEAK_PATH)).and_then(|text| text.parse().ok()),
        memory_max: read_trimmed(&root.join(MEMORY_MAX_PATH)),
    }
}

/// Combine the PRE- and POST-sweep snapshots into the artifact's [`EnvFacts`].
///
/// `cpu_max` and `kernel_version` come from the PRE reading (the environment the sweep was launched
/// under). `cpu_stat_delta` is `post - pre` — the counters accrued ACROSS THE SWEEP, which is the only
/// honest evidence that the quota bit DURING the measurement. It is `None` unless `cpu.stat` was
/// readable at BOTH ends: half a delta is not a delta.
///
/// `saturating_sub` guards the (pathological) case of a counter that went backwards — a cgroup
/// recreated mid-sweep — by reporting 0 rather than wrapping to a huge fake throttle count.
pub fn facts(pre: &EnvSnapshot, post: &EnvSnapshot) -> EnvFacts {
    let cpu_stat_delta = match (pre.cpu_stat, post.cpu_stat) {
        (Some(before), Some(after)) => Some(CpuStatDelta {
            nr_periods: after.nr_periods.saturating_sub(before.nr_periods),
            nr_throttled: after.nr_throttled.saturating_sub(before.nr_throttled),
            throttled_usec: after.throttled_usec.saturating_sub(before.throttled_usec),
            // ABSENT AT EITHER END ⇒ ABSENT, never 0. A `cpu.stat` that does not expose `usage_usec` must
            // not come out as "this cgroup consumed no CPU": that reads as 100% of the window unaccounted
            // for, which the disclosure tells the operator to interpret as a sandbox burning CPU on our
            // behalf. A missing field would manufacture the finding.
            usage_usec: match (before.usage_usec, after.usage_usec) {
                (Some(before), Some(after)) => Some(after.saturating_sub(before)),
                _ => None,
            },
        }),
        _ => None,
    };
    EnvFacts {
        cpu_max: pre.cpu_max.clone(),
        cpu_stat_delta,
        kernel_version: pre.kernel_version.clone(),
        // The memory HIGH-WATER MARK is taken from the POST reading — it is a monotonic peak, so the
        // post-sweep value is the largest the cgroup ever got WHILE THE MEASUREMENT RAN. Never a delta:
        // subtracting two high-water marks would report 0 for a cgroup that peaked before the sweep and
        // never grew again, which is not what "how close did we come to the limit" means. This is D17's
        // memory observable: "no unbounded memory under overload" becomes a KERNEL-ATTESTED fact instead
        // of an assertion.
        memory_peak_bytes: post.memory_peak_bytes,
        memory_max: post.memory_max.clone(),
    }
}

/// Read a kernel file and trim it, or `None` if it does not exist / cannot be read.
fn read_trimmed(path: &Path) -> Option<String> {
    std::fs::read_to_string(path).ok().map(|text| text.trim().to_string())
}

/// Parse the `key value` lines of `cpu.stat`, keeping the FOUR counters we consume: the three throttling
/// counters and `usage_usec`.
///
/// # ★ RETRACTED: *"a zeroed throttling counter can only ever make the gate STRICTER."* ★
///
/// That claim used to justify letting the three throttling counters fall back to `0` when `cpu.stat` does
/// not expose them. **It is FALSE**, and a false rationale is worse than no check: the team then trusts a
/// guarantee it does not have. It holds ONLY for the `expect=yes` arm of the authenticity gate:
///  * `expect=no` (the unthrottled CONTROL) — a zeroed counter reads as *"it did not throttle"*, and the
///    control **PASSES on fabricated evidence**;
///  * `expect=open` (every backoff cell — D13's question) — it reads as *"the outcome D13 predicts"*, and
///    the cell **PUBLISHES**.
///
/// **These counters are no longer the gate's evidence at all**, which is the only reason a `0` here is
/// tolerable. `floor` reads `/sys/fs/cgroup` from INSIDE the container — under gVisor, the sandbox's own
/// virtualized cgroupfs — so what this function produces is the DISCLOSED CROSS-CHECK: the sandbox's account
/// of itself. The facts the gate gates on are read OUTSIDE the sandbox by `l3c-hostfacts`, where a `cpu.stat`
/// missing ANY of the four counters is a `LookupFailed` and the gate REFUSES the cell
/// ([`crate::hostfacts`]). A missing counter is not a zero counter, and only the type system can hold that
/// line.
///
/// `usage_usec` stays an `Option` even here, because it is the second witness's NUMERATOR: a zero there does
/// not merely fail to tighten anything, it FABRICATES — `cpu_cycle_cost_ns = 0` and an identity residual of
/// 100 % of the window, which the disclosure instructs the operator to read as a sandbox burning CPU on our
/// behalf.
fn parse_cpu_stat(text: &str) -> CpuStatCounters {
    let mut counters = CpuStatCounters::default();
    for line in text.lines() {
        let mut fields = line.split_whitespace();
        let (Some(key), Some(value)) = (fields.next(), fields.next()) else {
            continue;
        };
        let Ok(value) = value.parse::<u64>() else {
            continue;
        };
        match key {
            "nr_periods" => counters.nr_periods = value,
            "nr_throttled" => counters.nr_throttled = value,
            "throttled_usec" => counters.throttled_usec = value,
            "usage_usec" => counters.usage_usec = Some(value),
            _ => {}
        }
    }
    counters
}

/// The quota, in MILLI-CPU, that a raw `cpu.max` line encodes: `"50000 100000"` ⇒ `Some(500)` (0.5
/// CPU). `"max"` ⇒ `None` — **NO QUOTA ATTACHED** (the M5 trap: a kubelet with `cpuManagerPolicy:
/// static` REMOVES the CFS quota from an integer-limit Guaranteed pod and hands it exclusive cores, so
/// spin never throttles and D13 is "refuted" by a cell that was never under quota at all).
///
/// `None` is also returned for a malformed line or a zero period — an unparseable quota is not a
/// quota, and the gate that consumes this refuses a cell whose label claims one.
///
/// Milli-CPU keeps the comparison INTEGER-EXACT (the D4/D12 constants' discipline): a labelled `0.5`
/// and a measured `50000/100000` must compare equal without an f64 boundary deciding a REFUSAL.
pub fn quota_millicpu(cpu_max: &str) -> Option<u64> {
    let mut fields = cpu_max.split_whitespace();
    let quota = fields.next()?;
    if quota == "max" {
        return None;
    }
    let quota_us = quota.parse::<u128>().ok()?;
    let period_us = fields.next()?.parse::<u128>().ok()?;
    if period_us == 0 {
        return None;
    }
    u64::try_from(quota_us * 1000 / period_us).ok()
}

/// The MILLI-CPU a cell LABEL encodes: `"0.5"` ⇒ `Some(500)`, `"2"` / `"2.0"` ⇒ `Some(2000)`, `"max"`
/// ⇒ `None` (the label claims NO quota). `Err` on anything else — a label that cannot be parsed cannot
/// be contradicted, and a gate that silently accepted it would be no gate.
///
/// Parsed as fixed-point milli-CPU (never `f64::parse`), so the label and the kernel's `cpu.max` meet
/// as integers.
pub fn label_millicpu(label: &str) -> Result<Option<u64>, String> {
    if label == "max" {
        return Ok(None);
    }
    let (whole, fraction) = match label.split_once('.') {
        Some((whole, fraction)) => (whole, fraction),
        None => (label, ""),
    };
    if whole.is_empty() || !whole.bytes().all(|b| b.is_ascii_digit()) {
        return Err(format!(
            "--label-cpu-limit must be `max` or a decimal CPU count; got {label:?}"
        ));
    }
    if fraction.len() > 3 || !fraction.bytes().all(|b| b.is_ascii_digit()) {
        return Err(format!(
            "--label-cpu-limit accepts at most 3 decimal places (milli-CPU); got {label:?}"
        ));
    }
    let whole: u64 = whole
        .parse()
        .map_err(|e| format!("--label-cpu-limit whole part is not an integer: {e}"))?;
    // Right-pad the fraction to exactly three digits: "5" ⇒ 500 milli, "05" ⇒ 50, "005" ⇒ 5.
    let mut milli: u64 = 0;
    for index in 0..3 {
        let digit = fraction.as_bytes().get(index).map_or(0, |b| u64::from(b - b'0'));
        milli = milli * 10 + digit;
    }
    whole
        .checked_mul(1000)
        .and_then(|whole| whole.checked_add(milli))
        .map(Some)
        .ok_or_else(|| format!("--label-cpu-limit is out of range: {label:?}"))
}
