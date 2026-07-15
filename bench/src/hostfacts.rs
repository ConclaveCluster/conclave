//! The HOST-SIDE environment facts (L3.C, SPEC §8 D16) — **the producer and the consumer share these
//! types, so the compiler owns the seam.**
//!
//! # Why this module exists (review board R1 + R2, the structural fix)
//!
//! > **PRODUCER AND CONSUMER WERE NEVER TESTED ACROSS THE SEAM.** The gate's tests hand-built its input;
//! > the collector's output was hand-built to match. Both halves were validated against each other's
//! > MIRROR — and three independent wiring breaks (flag names, label vocabulary, JSON schema) survived
//! > 47 green tests.
//!
//! The collector used to be bash+jq inside a DaemonSet manifest, hand-assembling JSON into a Rust serde
//! struct. **In bash, `absent`, `null`, `""` and `0` are the same thing — the rule `absent ≠ null ≠ 0` is
//! not expressible in the language the producer was written in.** So the producer became
//! `l3c-hostfacts`, a Rust binary in the gate's own crate: it emits [`HostFacts`] and `l3c-verify`
//! deserializes **the same type**. Schema drift is now a COMPILE ERROR, and the producer is executable in
//! `just test` for the first time (`--host-root <dir>`, the `env::capture(root)` pattern).
//!
//! # ★ AN EVIDENCE FIELD IS NOT AN `Option`. IT IS A TAGGED ENUM. ★ (design D2)
//!
//! **Verified against serde:** `Option<T>` with a MISSING key deserializes to `Ok(None)` **silently —
//! with or without `#[serde(default)]`. The attribute is a NO-OP on an `Option`.** An evidence field that
//! can quietly become `None` is a hole in the gate, not a convenience: a producer/consumer schema
//! mismatch becomes "that fact is absent", and the most important refusal in the slice becomes
//! structurally unable to fire on real data while every test stays green.
//!
//! So every fact here is a NON-`Option` [`Fact<T>`] that NAMES ITS STATE — `Present`,
//! `AbsentByConstruction` (a FACT: M9 measured that under runsc the app container has no cgroup of its
//! own) or `LookupFailed` (the COLLECTOR failed; nothing was measured). A missing key is a serde error;
//! an unrecognised key is one too — on the top-level structs via `#[serde(deny_unknown_fields)]`, and
//! INSIDE a `Fact<T>` wrapper via a hand-written [`Deserialize`] (`deny_unknown_fields` is a serde NO-OP
//! on an adjacently tagged enum, so without the hand-written impl a junk sibling key would be silently
//! dropped — FIND-R2-2). The gate REFUSES `LookupFailed` always, and `AbsentByConstruction` anywhere
//! physics does not permit it.
//!
//! # The three mechanisms this reads (all MEASURED on real infrastructure — `M9-EVIDENCE.md`)
//!
//! 1. **Cell enumeration** — containerd's ON-DISK OCI spec at
//!    `<root>/run/containerd/io.containerd.runtime.v2.task/k8s.io/<id>/config.json`, whose
//!    `io.kubernetes.cri.*` annotations carry the pod name, UID and namespace. No `crictl`, no CRI socket.
//! 2. **The measurement** — the **POD-level** cgroup (`kubepods-pod<UID with - → _>.slice`). Under runsc
//!    the app container has **ZERO cgroups of its own**; every process lives in one *unlimited* sandbox
//!    scope, and enforcement happens solely because that scope is a child of the pod slice. The pod slice
//!    is therefore the only enforcement point, and it exists under both runtimes.
//! 3. **Sandbox identity** — the HOST kernel's `/proc/<pid>/exe`, a kernel-maintained dentry link the
//!    target cannot set. **`comm` IS NOT IDENTITY**: it is a 15-char, process-controlled string, and
//!    gVisor's sentry re-execs itself and sets its own to literally `exe`, so a `comm` grep labels a real
//!    gVisor cell `runc`.
//!
//! Everything is read under an injectable `--host-root`, **including the absolute targets of the
//! `/proc/<pid>/exe` symlinks** — which is what makes the producer testable against a synthetic host tree.

use std::collections::BTreeMap;
use std::fs;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

/// The schema version of a [`HostFacts`] sample. The gate REFUSES a version it does not know: a
/// producer and a consumer that disagree about the shape of the evidence must fail loudly, and this is
/// the one field that can say so before any field is interpreted.
pub const HOST_FACTS_SCHEMA_VERSION: u32 = 1;

/// containerd's on-disk task directory (relative to the host root): one directory per sandbox and per
/// container, each holding the OCI `config.json` whose annotations name the pod (M9, mechanism 1).
const CONTAINERD_TASKS: &str = "run/containerd/io.containerd.runtime.v2.task/k8s.io";

/// The cgroup-v2 mount (relative to the host root) the pod slice is searched under.
const CGROUP_ROOT: &str = "sys/fs/cgroup";

/// The top-level cgroup slice EVERY Kubernetes pod lives under (relative to [`CGROUP_ROOT`]). The pod-slice
/// search is ROOTED HERE, not at the cgroup root: every QoS leaf (`kubepods-pod…`,
/// `kubepods-burstable-pod…`, `kubepods-besteffort-pod…`) sits beneath it, so descending `system.slice` /
/// `user.slice` (which hold no pod leaves) only walks ~200-500 unrelated dirs per FAILURE tick — the P1-3
/// self-inflicted throttle on the very node whose p99.9 we measure — AND can match a same-named pod-slice
/// leaf placed OUTSIDE `kubepods.slice`, an ambiguity that refuses a good cell (DEBT-10b).
const KUBEPODS_SLICE: &str = "kubepods.slice";

/// How long a pod-slice lookup FAILURE is negatively cached before the cgroup tree is re-walked (DEBT-10b).
///
/// The collector polls at ≥10 Hz; re-searching a MISSING slice on every tick is P1-3's self-inflicted
/// throttle (a full cgroup-tree walk at 20 Hz ≈ 2.4× the 100 mCPU budget). A steady-state miss therefore
/// costs at most ONE walk per second, not twenty. The TTL is bounded — NOT a permanent mask — so a slice
/// that later APPEARS (a pod enumerated before its cgroup is created) is still found within one second.
const NEG_CACHE_TTL: Duration = Duration::from_secs(1);

/// The kubelet's per-container log directory (relative to the host root):
/// `<ns>_<pod>_<uid>/<container>/<attempt>.log`. The ATTEMPT INDEX is `restart_count` — host-sourced,
/// because a restarted container's dead attempt burned CPU inside the pod slice that survives it.
const POD_LOGS: &str = "var/log/pods";

/// The node's `runsc` binary (relative to the host root), as the `gvisor-installer` DaemonSet places it
/// (`deploy/l3c/gvisor-installer.yaml`: `cp runsc … /host/usr/local/bin/`). EXECUTED (`--version`), never
/// assumed: `runtime_version` is a fact, and a fact must be READ.
const RUNSC_BIN: &str = "usr/local/bin/runsc";

/// Only pods named `l3c-*` are cells. The pod's name is the cell name with this prefix.
const CELL_POD_PREFIX: &str = "l3c-";

/// How deep the pod-slice search descends under the cgroup root. `kubepods.slice/kubepods-burstable.slice/
/// kubepods-pod<uid>.slice` is three levels; the bound is generous and keeps a symlink cycle or a strange
/// mount from turning the search into an unbounded walk on the node whose p99.9 we are measuring.
const CGROUP_SEARCH_DEPTH: usize = 6;

/// The OCI annotation naming what a containerd task IS: `sandbox` (the pause/sandbox) or `container`.
const ANNOTATION_CONTAINER_TYPE: &str = "io.kubernetes.cri.container-type";
/// The OCI annotation naming the POD a task belongs to.
const ANNOTATION_SANDBOX_NAME: &str = "io.kubernetes.cri.sandbox-name";
/// The OCI annotation carrying the POD UID — the only thing that binds facts to a RUN (design D6).
const ANNOTATION_SANDBOX_UID: &str = "io.kubernetes.cri.sandbox-uid";
/// The OCI annotation carrying the pod's namespace (the kubelet's log path is keyed on it).
const ANNOTATION_SANDBOX_NAMESPACE: &str = "io.kubernetes.cri.sandbox-namespace";
/// The OCI annotation carrying an application container's name (the kubelet's log path is keyed on it).
const ANNOTATION_CONTAINER_NAME: &str = "io.kubernetes.cri.container-name";

/// The `container-type` value of a pod sandbox task.
const CONTAINER_TYPE_SANDBOX: &str = "sandbox";
/// The `container-type` value of an application container task.
const CONTAINER_TYPE_CONTAINER: &str = "container";

/// The OCI name of the SUBJECT container — the quota'd node whose cgroup the gate authenticates. Every
/// pod template names it this (`deploy/l3c/pod-single.yaml`: *"the container name is `conclave-node` in
/// EVERY template, whatever binary it runs"*), so the host `container_cgroup` is selected by THIS NAME,
/// never by `containers.first()` — which is hex-sorted and, on a two-container session pod, a coin flip
/// between the driver and the node (P2-7).
const SUBJECT_CONTAINER_NAME: &str = "conclave-node";

/// The basename of the gVisor sandbox binary. **POSITIVE PROOF of sandboxing**: the host kernel executes
/// THIS — never the app — for every process of a runsc pod (M9: `exe=/usr/local/bin/runsc` ×10, and the
/// app is invisible to the host kernel).
const RUNSC_EXE_BASENAME: &str = "runsc";

/// Basenames whose presence in the pod's cgroup is positive proof the pod is **NOT** sandboxed: the host
/// kernel is executing the pod's own processes directly.
///
/// The app binaries the L3.C image ships (`deploy/l3c/Dockerfile`), plus `pause` — the infrastructure
/// container, which under runsc is *itself* a runsc process and therefore never appears as `pause` on the
/// host. Including `pause` is what makes the identity STABLE across a runc pod's whole lifetime: the very
/// first polls (image start, before `floor` execs) see only the pause process, and without it those
/// samples would be `unknown` — and a `unknown` sample that lands on the window's LEFT BRACKET would
/// refuse a perfectly good cell.
///
/// Matched on the BASENAME, never a directory prefix — M9's second retraction: `/app/floor` was never
/// measured and does not exist, and `floor` and `runsc` BOTH live under `/usr/local/bin/`.
const UNSANDBOXED_EXE_BASENAMES: &[&str] = &["floor", "conclave-node", "tcp-echo", "shm-echo", "pause"];

/// The producer's spelling of a gVisor sandbox (what the host kernel's exe links prove).
pub const SANDBOX_RUNSC: &str = "runsc";
/// The producer's spelling of a stock OCI sandbox.
pub const SANDBOX_RUNC: &str = "runc";
/// The producer's spelling of "the evidence names no sandbox we recognise". The gate REFUSES it: *a null
/// result from a probe that has never produced a positive is not a fact — it is the probe's silence.*
pub const SANDBOX_UNKNOWN: &str = "unknown";
/// The producer's spelling of "two polls of the SAME pod produced two DIFFERENT identities". Impossible
/// for an honest pod; the gate REFUSES it rather than picking one.
pub const SANDBOX_CONFLICT: &str = "conflict";

/// The gate's (and the matrix's) LABEL for a gVisor cell. The producer says `runsc`; the label says
/// `gvisor`. **The mapping is EXPLICIT** ([`SandboxIdentity::label`]) — a naive `host.sandbox !=
/// label.sandbox` refuses all 27 gVisor cells, and the pressure is then to LOOSEN the check.
pub const LABEL_GVISOR: &str = "gvisor";
/// The gate's LABEL for a runc cell (the same token the producer uses).
pub const LABEL_RUNC: &str = "runc";

/// The suffix of the file the SUBJECT touches before its first offered rate (design D3).
pub const SWEEP_BEGIN_SUFFIX: &str = ".sweep-begin";
/// The suffix of the file the SUBJECT touches after its last offered rate (design D3).
pub const SWEEP_END_SUFFIX: &str = ".sweep-end";

// ─── The evidence type system (design D2) ────────────────────────────────────────────────────────────

/// One fact, in one of the THREE states a fact can be in — **and they are not interchangeable.**
///
/// * [`Present`](Fact::Present) — the collector read it.
/// * [`AbsentByConstruction`](Fact::AbsentByConstruction) — **the thing is not there, and that IS the
///   fact.** M9 measured it: under runsc the app container has ZERO cgroups of its own. Admissible ONLY
///   where physics permits it; the gate refuses it anywhere else.
/// * [`LookupFailed`](Fact::LookupFailed) — **the COLLECTOR failed.** Nothing was measured, so there is
///   no fact. The gate refuses it, always.
///
/// A `null` collapses the last two, and the gate would then print *"NOT-APPLICABLE (no container cgroup
/// under runsc)"* for a **runc** cell whose lookup merely failed — deleting the runc half's only
/// container-level cross-check WITH A MESSAGE THAT BLAMES gVISOR.
///
/// ADJACENTLY tagged (`{"state": …, "value": …}`) rather than internally tagged, because an internally
/// tagged newtype variant cannot serialize a primitive `T` (serde refuses `Fact<u32>` at runtime), and a
/// schema that cannot carry a `u32` fact is not a schema.
///
/// `Serialize` is DERIVED (adjacent tag), but `Deserialize` is HAND-WRITTEN below: `#[serde(...)]`'s
/// `deny_unknown_fields` is a documented NO-OP on a tagged enum, so a THIRD sibling key inside a wrapper
/// (`{"state":"present","value":0,"junk":1}`) would be silently dropped — the R1 `Option`→`Ok(None)` P0
/// reproduced one level down (FIND-R2-2). The hand-written impl parses the wrapper as a struct with EXACTLY
/// `state` + `value` (`deny_unknown_fields` DOES bind on a struct), so an unrecognised sibling REFUSES.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "state", content = "value", rename_all = "kebab-case")]
pub enum Fact<T> {
    /// The collector read the fact.
    Present(T),
    /// The fact is not there, and its absence is itself the measured fact (M9).
    AbsentByConstruction {
        /// WHY physics permits the absence — the operator reads this, and the gate checks the claim
        /// against the sandbox that was actually measured.
        why: String,
    },
    /// The collector could not take the reading. **Not the same thing as the fact being absent.**
    LookupFailed {
        /// What failed, in the OS's own words.
        detail: String,
    },
}

impl<T> Fact<T> {
    /// The value, if the fact is `Present`.
    pub fn present(&self) -> Option<&T> {
        match self {
            Fact::Present(value) => Some(value),
            _ => None,
        }
    }

    /// The state's name, for a refusal that must NAME what it refused.
    pub fn state(&self) -> &'static str {
        match self {
            Fact::Present(_) => "present",
            Fact::AbsentByConstruction { .. } => "absent-by-construction",
            Fact::LookupFailed { .. } => "lookup-failed",
        }
    }
}

impl<'de, T> Deserialize<'de> for Fact<T>
where
    T: serde::de::DeserializeOwned,
{
    /// Parse the adjacently tagged wire form `{"state": …, "value": …}`, REFUSING any third sibling key.
    ///
    /// `#[serde(deny_unknown_fields)]` is a no-op on the tagged enum itself (FIND-R2-2), so the wrapper is
    /// parsed as a two-field struct that DOES honour `deny_unknown_fields`, and the tagged `value` is then
    /// re-interpreted by `state`. A junk sibling key (`{"state":"present","value":0,"junk":1}`) is a parse
    /// error here, exactly as it is on the top-level structs — an unparseable fact fails CLOSED like an
    /// absent one, and the "unknown key ⇒ REFUSE" claim the schema rests on is finally TRUE at this level.
    fn deserialize<D>(deserializer: D) -> Result<Fact<T>, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        use serde::de::Error;

        /// The wrapper's EXACT wire shape — two keys, no more. `deny_unknown_fields` binds on a struct.
        #[derive(Deserialize)]
        #[serde(deny_unknown_fields)]
        struct FactWire {
            state: String,
            value: serde_json::Value,
        }

        /// The `AbsentByConstruction` content object — one key, and no others.
        #[derive(Deserialize)]
        #[serde(deny_unknown_fields)]
        struct AbsentContent {
            why: String,
        }

        /// The `LookupFailed` content object — one key, and no others.
        #[derive(Deserialize)]
        #[serde(deny_unknown_fields)]
        struct FailedContent {
            detail: String,
        }

        let wire = FactWire::deserialize(deserializer)?;
        match wire.state.as_str() {
            "present" => Ok(Fact::Present(
                serde_json::from_value(wire.value).map_err(D::Error::custom)?,
            )),
            "absent-by-construction" => {
                let content: AbsentContent = serde_json::from_value(wire.value).map_err(D::Error::custom)?;
                Ok(Fact::AbsentByConstruction { why: content.why })
            }
            "lookup-failed" => {
                let content: FailedContent = serde_json::from_value(wire.value).map_err(D::Error::custom)?;
                Ok(Fact::LookupFailed { detail: content.detail })
            }
            other => Err(D::Error::custom(format!(
                "unknown Fact state {other:?} (expected `present`, `absent-by-construction` or `lookup-failed`)"
            ))),
        }
    }
}

/// One host process in the pod's cgroup, as the HOST KERNEL sees it — the sandbox identity's raw
/// evidence.
///
/// `exe` is the `/proc/<pid>/exe` symlink target: a kernel-maintained dentry link the target process
/// CANNOT set (unlike `comm`, which is settable via `prctl` and which gVisor's sentry sets to literally
/// `exe`). The gate DERIVES the sandbox from this list and refuses a producer whose conclusion disagrees
/// with its own evidence — so the classification rule lives in tested Rust, not in a shell nobody runs.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ProcEvidence {
    /// The host PID (hostPID is required, or the host's PIDs do not exist in the reader's namespace and
    /// every lookup returns empty — fail-open, which defaulted to `runc`).
    pub pid: u32,
    /// The `/proc/<pid>/exe` symlink target, verbatim as the kernel maintains it (an ABSOLUTE path).
    pub exe: String,
    /// The process's FULL `/proc/<pid>/cmdline`, NUL-split — host-sourced, and unspoofable from inside
    /// the sandbox exactly like `exe`.
    ///
    /// It exists because **the gVisor PLATFORM (`systrap` / `kvm` / `ptrace`) was being ASSERTED from
    /// documentation and stamped into provenance without ever being read** — the same class of defect as
    /// the retracted `exe=/app/floor`. [`derive_platform`] reads `--platform=<X>` off the runsc-sandbox's
    /// own command line, or records that no flag was there. **The only transcript of a live runsc sandbox
    /// we have (`[E:m9-04]`) truncated this column at 58 characters**, which is precisely why nobody
    /// noticed: a human eyeballing a truncated column cannot tell an absent flag from an unread one.
    ///
    /// EMPTY when the kernel gave us nothing (a proc that exited mid-poll, or a `/proc` that carries no
    /// `cmdline` for it). Empty is DISCLOSED, never gated — see [`HostFacts::sandbox_platform`].
    pub cmdline: Vec<String>,
}

/// The four cgroup-v2 `cpu.stat` counters this slice consumes, as LIFETIME totals for one cgroup.
///
/// **Every counter is NON-`Option` and NON-DEFAULTING.** A `cpu.stat` that does not expose one of them is
/// a [`Fact::LookupFailed`] on the whole sample — never a zero. A zeroed counter block is what ANY read
/// failure produces, and it publishes as *"the quota never bit — the outcome D13 predicts"* on the
/// `open` arm and passes every `no` control. (The old rationale — *"a zeroed counter can only ever make
/// the gate STRICTER"* — is TRUE only of the `yes` arm, and **a false rationale is worse than no check.**)
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CgroupCounters {
    /// Total microseconds of CPU the kernel charged this cgroup — the second witness's NUMERATOR.
    pub usage_usec: u64,
    /// CFS periods elapsed.
    pub nr_periods: u64,
    /// CFS periods in which the cgroup was THROTTLED (the quota bit).
    pub nr_throttled: u64,
    /// Total microseconds spent throttled.
    pub throttled_usec: u64,
}

impl CgroupCounters {
    /// `self - before`, counter by counter — the WINDOWED delta (design D3).
    ///
    /// `saturating_sub` guards the pathological case of a counter that went backwards (a cgroup recreated
    /// mid-window): 0, never a wrap to a huge fake throttle count. The gate's `nr_periods == 0` tooth then
    /// refuses the window it produced, which is the correct reading of "these two samples are not two
    /// samples of the same cgroup".
    pub fn delta(&self, before: &CgroupCounters) -> CgroupCounters {
        CgroupCounters {
            usage_usec: self.usage_usec.saturating_sub(before.usage_usec),
            nr_periods: self.nr_periods.saturating_sub(before.nr_periods),
            nr_throttled: self.nr_throttled.saturating_sub(before.nr_throttled),
            throttled_usec: self.throttled_usec.saturating_sub(before.throttled_usec),
        }
    }
}

/// One reading of one cgroup: WHERE it was read, the quota attached to it, and its lifetime counters.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CgroupSample {
    /// The cgroup directory this was read from, relative to the host root. Disclosed: a number whose
    /// source cannot be named is a number nobody can re-derive.
    pub path: String,
    /// The raw `cpu.max` line (`"50000 100000"`, or `"max"` — NO QUOTA ATTACHED, the M5 trap).
    pub cpu_max: String,
    /// The cgroup's LIFETIME `cpu.stat` counters at [`HostFacts::sampled_at_unix_ns`]. Only the
    /// DIFFERENCE between two samples that BRACKET the measurement window is ever gated (design D3).
    pub cpu_stat: CgroupCounters,
}

/// ONE POLL of ONE `l3c-*` pod, as the HOST kernel sees it — the unit the collector appends to
/// `<facts-dir>/<cell>.jsonl` and the gate brackets the measurement window with.
///
/// **`#[serde(deny_unknown_fields)]` + no `Option` anywhere**: at THIS level a missing key, an
/// unrecognised key, or a `null` is a PARSE ERROR. The same holds ONE LEVEL DOWN, inside each
/// [`Fact<T>`] wrapper, via its hand-written [`Deserialize`] — `deny_unknown_fields` is a serde no-op on
/// an adjacently tagged enum (FIND-R2-2), so the wrapper rejects a junk sibling key itself. The gate
/// refuses a document it cannot fully understand exactly as it refuses an absent one.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct HostFacts {
    /// The schema version ([`HOST_FACTS_SCHEMA_VERSION`]). The gate refuses a version it does not know.
    pub schema_version: u32,
    /// When the collector read this pod's counters, in nanoseconds since the UNIX epoch, **on the HOST's
    /// clock** — the collector runs on the host, OUTSIDE the sandbox. The gate brackets the window by
    /// comparing this against the MTIME of the subject's window marks, which the HOST kernel sets (through
    /// the gofer, under gVisor). A timestamp the SANDBOX wrote would be the sandbox's own account of when
    /// it started — the M6 alibi problem, in the TIME dimension.
    pub sampled_at_unix_ns: u64,
    /// The cell name (the pod name minus the `l3c-` prefix).
    pub cell: String,
    /// The pod name, from containerd's OCI annotations.
    pub pod_name: String,
    /// **The pod UID — the only thing that binds these facts to a RUN** (design D6). The cell NAME is
    /// invariant across re-runs, and a cell is re-run precisely when it was refused.
    pub pod_uid: String,
    /// The pod's namespace (the kubelet's log path is keyed on it).
    pub pod_namespace: String,
    /// The producer's CONCLUSION about which sandbox ran this pod (`runc` | `runsc` | `unknown` |
    /// `conflict`) — a CLAIM, deliberately typed as a plain string.
    ///
    /// It is not an enum on purpose: the gate RE-DERIVES the verdict from [`sandbox_evidence`] with
    /// [`derive_sandbox`] and REFUSES when this conclusion disagrees with its own evidence, so a tampered
    /// or unrecognised value must reach the gate as a value it can NAME in the refusal — not die in the
    /// parser with a message that never mentions the field.
    ///
    /// [`sandbox_evidence`]: HostFacts::sandbox_evidence
    pub sandbox: String,
    /// The host processes the conclusion was drawn from — the kernel's exe links.
    ///
    /// `Present([])` is an identity concluded from NOTHING (the gate refuses it); `LookupFailed` is
    /// `/proc` unreadable (EACCES — the gate refuses that too). They are different facts.
    ///
    /// **On a poll that finds no CLASSIFIABLE process** (the app has exited; the pod is tearing down) this
    /// carries the LATCHED evidence — the procs on which this pod's identity was first established.
    /// Identity is a property of the POD, not of the instant, and a sample that downgraded to `unknown`
    /// at teardown could land on the window's bracket and refuse a perfectly good cell.
    pub sandbox_evidence: Fact<Vec<ProcEvidence>>,
    /// The node's `runsc --version`, EXECUTED (never assumed). The runsc build is the single most
    /// important covariate of a gVisor tail number: two cells measured under different sentries are
    /// silently incomparable.
    pub runtime_version: Fact<String>,
    /// The gVisor PLATFORM this sandbox actually ran — **read off the runsc process's own command line,
    /// never asserted from documentation.**
    ///
    /// `deploy/l3c/gvisor-installer.yaml` calls the platform *"a FACT TO RECORD … stamped into every
    /// gVisor cell's provenance"* — and nothing ever read it. An asserted `systrap` is a FABRICATED
    /// PROVENANCE FIELD (D3: no fabricated numbers), the same class as the retracted `exe=/app/floor`. So:
    ///  * an explicit `--platform=<X>` on the runsc cmdline ⇒ `Present(X)` — read, not claimed;
    ///  * a readable cmdline with NO such flag ⇒ `Present("unspecified …")` — **an honest "unspecified" is
    ///    a fact; "the default is systrap" is a claim about a binary we did not interrogate**;
    ///  * no readable cmdline for any runsc process ⇒ `LookupFailed`;
    ///  * a runc pod ⇒ `AbsentByConstruction` (there is no sandbox, so there is no sandbox platform).
    ///
    /// **DISCLOSED, NEVER GATED**, and deliberately so: this is D3 PROVENANCE, not D16 gate evidence. A
    /// refusal on it would refuse every cell in a venue where the sandbox does not spell its platform on
    /// the command line — which is the DEFAULT case, and would be a gate keyed on a fact we cannot compel.
    pub sandbox_platform: Fact<String>,
    /// How many times the app container has RESTARTED, from the kubelet's per-attempt log files.
    ///
    /// The pod slice SURVIVES a container restart, so a restarted cell carries the dead attempt's
    /// throttling and CPU inside its counters — a positive, plausible, WRONG number that no other check in
    /// the gate can see (the cell name still matches, and it is still the same pod).
    pub restart_count: Fact<u32>,
    /// **The POD-level cgroup — the SOLE enforcement point under runsc** (M9), and the subject of every
    /// gated number.
    pub pod_cgroup: Fact<CgroupSample>,
    /// The APP CONTAINER's own cgroup — `Present` under runc, `AbsentByConstruction` under runsc (M9
    /// measured 0 matches for the container id), `LookupFailed` when it is there and cannot be read.
    ///
    /// It is the ONLY like-for-like comparand for the cell's own in-pod capture (`floor --env-root`, which
    /// reads the CONTAINER's cgroupfs). The pod slice is a DIFFERENT SUBJECT — it contains the pause
    /// container, and under gVisor the sentry and gofer as well.
    pub container_cgroup: Fact<CgroupSample>,
}

// ─── The sandbox identity rule — ONE implementation, shared by the producer and the gate (design D5) ──

/// What the host kernel's exe links say ran this pod.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SandboxIdentity {
    /// A gVisor sandbox: at least one process in the pod's cgroup is the node's `runsc` binary.
    Runsc,
    /// A stock OCI container: no runsc process, and at least one process is the pod's own binary.
    Runc,
    /// The evidence names no sandbox we recognise. **REFUSE** — an unauthenticated instrument's silence
    /// is not a fact, and it fails DIRECTIONALLY (toward "it's the default"), which is exactly the shape
    /// of a design conclusion.
    Unknown,
}

impl SandboxIdentity {
    /// The PRODUCER's spelling.
    pub fn as_str(self) -> &'static str {
        match self {
            SandboxIdentity::Runsc => SANDBOX_RUNSC,
            SandboxIdentity::Runc => SANDBOX_RUNC,
            SandboxIdentity::Unknown => SANDBOX_UNKNOWN,
        }
    }

    /// The GATE's (and the matrix's) label vocabulary: `runsc → gvisor`. `None` for [`Unknown`], which
    /// has no label because it has no identity.
    ///
    /// [`Unknown`]: SandboxIdentity::Unknown
    pub fn label(self) -> Option<&'static str> {
        match self {
            SandboxIdentity::Runsc => Some(LABEL_GVISOR),
            SandboxIdentity::Runc => Some(LABEL_RUNC),
            SandboxIdentity::Unknown => None,
        }
    }
}

/// The `--platform` flag on the runsc command line — the one place the gVisor platform can be READ.
const PLATFORM_FLAG: &str = "--platform";

/// The gVisor PLATFORM, **derived from the sandbox's own command line and from nothing else** (D3).
///
/// The claim *"Graviton has no nested virtualization, so runsc uses systrap (the modern default)"* is an
/// inference from documentation about a binary nobody interrogated. It was going to be stamped into every
/// gVisor cell's provenance as a measured fact. This function is what makes it one — or says, honestly,
/// that it is not:
///
/// * `--platform=systrap` / `--platform systrap` on a runsc cmdline ⇒ **Present("systrap")**, READ.
/// * a readable cmdline with no such flag ⇒ **Present("unspecified …")**. That is a FACT: the flag was not
///   there. What runsc then defaults to is a property of the BUILD, and naming it here would be the same
///   fabrication one level down.
/// * nothing readable ⇒ **LookupFailed**. `absent ≠ null ≠ 0` applies to strings too.
/// * not a sandbox at all ⇒ **AbsentByConstruction**.
///
/// `runtime_version` is threaded in so the "unspecified" string names WHICH build's default is the open
/// question — the reader of an ENVELOPE row a year from now cannot go and ask the cluster.
pub fn derive_platform(
    identity: SandboxIdentity,
    evidence: &[ProcEvidence],
    runtime_version: &Fact<String>,
) -> Fact<String> {
    match identity {
        SandboxIdentity::Runc => {
            return Fact::AbsentByConstruction {
                why: "this pod is not sandboxed (the host kernel executes its own processes), so there is no \
                      sandbox platform to record"
                    .to_string(),
            };
        }
        SandboxIdentity::Unknown => {
            return Fact::LookupFailed {
                detail: "the sandbox identity is unknown, so no platform can be attributed to it".to_string(),
            };
        }
        SandboxIdentity::Runsc => {}
    }

    let runsc: Vec<&ProcEvidence> = evidence
        .iter()
        .filter(|proc| exe_basename(&proc.exe) == RUNSC_EXE_BASENAME)
        .collect();
    if runsc.iter().all(|proc| proc.cmdline.is_empty()) {
        return Fact::LookupFailed {
            detail: "no runsc process in this pod's cgroup has a readable /proc/<pid>/cmdline, so the \
                     platform cannot be READ. It is NOT recorded as `systrap`: that is a claim about a \
                     binary we did not interrogate, and a fabricated provenance field is worse than an \
                     absent one"
                .to_string(),
        };
    }

    for proc in &runsc {
        let mut args = proc.cmdline.iter();
        while let Some(arg) = args.next() {
            if let Some(value) = arg.strip_prefix(&format!("{PLATFORM_FLAG}=")) {
                return Fact::Present(value.to_string());
            }
            if arg == PLATFORM_FLAG
                && let Some(value) = args.next()
            {
                return Fact::Present(value.clone());
            }
        }
    }

    let build = match runtime_version {
        Fact::Present(version) => version.clone(),
        other => format!("an unread runsc build ({})", other.state()),
    };
    Fact::Present(format!(
        "unspecified (no {PLATFORM_FLAG} flag on the runsc-sandbox command line; whatever {build} defaults \
         to was NOT interrogated, and naming it here would be a fabricated provenance field)"
    ))
}

/// The basename of an exe link, with the kernel's `" (deleted)"` suffix stripped.
///
/// The kernel appends that suffix when the running binary's dentry has been unlinked (a container image
/// GC'd under a live process), and a naive basename match would then miss `runsc (deleted)` and classify a
/// REAL gVisor cell as `unknown`.
fn exe_basename(exe: &str) -> &str {
    let exe = exe.strip_suffix(" (deleted)").unwrap_or(exe);
    exe.rsplit('/').next().unwrap_or(exe)
}

/// **CHECK `runsc` FIRST.** The one classification rule, used by the COLLECTOR to reach its conclusion and
/// by the GATE to re-derive it (a producer whose conclusion disagrees with its own evidence is REFUSED).
///
/// > A runsc exe is **POSITIVE PROOF** of sandboxing; an app exe proves "not sandboxed" **ONLY** if no
/// > runsc exe is present.
///
/// The shipped bash collector had this INVERTED (*"any exe matches the app ⇒ runc"*, checked first), so a
/// cgroup holding both a runsc proc and an app proc classified as **runc** — the fail-open inverse of its
/// own written rule, and the exact defect `comm` already caused once.
pub fn derive_sandbox(evidence: &[ProcEvidence]) -> SandboxIdentity {
    if evidence
        .iter()
        .any(|proc| exe_basename(&proc.exe) == RUNSC_EXE_BASENAME)
    {
        return SandboxIdentity::Runsc;
    }
    if evidence
        .iter()
        .any(|proc| UNSANDBOXED_EXE_BASENAMES.contains(&exe_basename(&proc.exe)))
    {
        return SandboxIdentity::Runc;
    }
    SandboxIdentity::Unknown
}

// ─── The per-sample PRE-BRACKET status — the SINGLE SOURCE the gate and the rendezvous waiter share ────

/// The per-fact PRE-BRACKET decision `l3c-verify` makes about ONE bracket sample before it will authenticate
/// a cell — extracted so the gate's per-sample acceptance and [`is_bracket_eligible`] are ONE source and
/// CANNOT DRIFT (design L3C-4 BUCKET 4, folding in BUCKET 1's deferred single-source).
///
/// The gate consults this for BOTH its accept/reject decision AND (via the variant) WHICH detailed `REFUSE`
/// message to print; [`is_bracket_eligible`] is the conjunction *"every field is admissible"*. A new
/// pre-bracket condition therefore cannot be added to the gate without also moving `is_bracket_eligible` —
/// the structural guarantee behind claim 7's biconditional (which `bench/tests/l3c_await_observed.rs` still
/// proves against the REAL gate binary, now STRUCTURALLY, not merely test-caught).
///
/// LABEL-INDEPENDENT by construction: the operator's `runc`/`gvisor` label is NOT consulted (that is the
/// gate's SEPARATE label-vs-evidence check). The identity used for the container decision is the sample's OWN
/// evidence-derived identity ([`derive_sandbox`]), so a waiter with no label reaches the same verdict — the
/// container's scope cgroup becomes host-observable a few ms AFTER the pod slice, so a naive `floor` that
/// stamped `.sweep-begin` early would leave the pre-window bracket a `container_cgroup: lookup-failed` sample
/// the gate FAIL-CLOSES (rule 5: `lookup-failed ≠ absent ≠ 0`) — which is the race this whole seam removes.
pub struct PreBracketStatus {
    /// The pod slice — the SOLE enforcement point (M9); a bracket without it has measured nothing.
    pub pod_cgroup: PodCgroupBracket,
    /// The sandbox identity, DERIVED from the host kernel's exe links, held against the producer's claim.
    pub sandbox: SandboxBracket,
    /// `restart_count` — the pod slice survives a restart, so a dead attempt's CPU is in the counters.
    pub restart: RestartBracket,
    /// The app container's own cgroup — absent ONLY under runsc (M9).
    pub container: ContainerBracket,
}

/// The pod-slice bracket decision (the gate's `window` pre-bracket refusal).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PodCgroupBracket {
    /// The pod slice was read.
    Present,
    /// No pod-cgroup reading — a bracket without it has measured nothing.
    Missing,
}

/// The sandbox bracket decision (the gate's `sandbox` pre-bracket refusals), derived from the exe links and
/// held against the producer's own claim.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SandboxBracket {
    /// Non-empty evidence deriving a RECOGNISED identity whose spelling the producer's claim agrees with.
    Ok(SandboxIdentity),
    /// `sandbox_evidence` is `Present([])` — an identity concluded from NOTHING.
    EvidenceEmpty,
    /// `sandbox_evidence` is not `Present` (a `LookupFailed`) — `/proc` unreadable.
    EvidenceUnreadable,
    /// The exe links name no sandbox we recognise ([`derive_sandbox`] returns `Unknown`).
    Unrecognized,
    /// The producer's `sandbox` claim contradicts the identity its OWN evidence derives (carried here, so the
    /// gate names it in the refusal without re-deriving).
    ClaimContradictsEvidence(SandboxIdentity),
}

/// The restart-count bracket decision (the gate's `restart` pre-bracket refusal).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RestartBracket {
    /// `Present(0)` — the only admissible value.
    ZeroPresent,
    /// `Present(n)`, `n > 0` — a dead attempt's CPU is inside the counters.
    NonZero(u32),
    /// Not `Present` — `we could not tell` is not `it did not restart`.
    NotPresent,
}

/// The container-cgroup bracket decision (the gate's `container-cgroup` pre-bracket refusal), computed
/// against the sample's OWN derived identity.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ContainerBracket {
    /// The container's own cgroup was read (runc).
    Present,
    /// `AbsentByConstruction` AND the derived identity is `Runsc` — the M9 fact.
    AbsentUnderRunsc,
    /// `AbsentByConstruction` but NOT under runsc — physics does not permit that absence.
    AbsentOffRunsc,
    /// A `LookupFailed` — the collector's silence, never a fact.
    LookupFailed,
}

/// Compute the per-sample PRE-BRACKET status — the ONE place the gate's acceptance logic and the rendezvous
/// waiter's eligibility both live.
pub fn pre_bracket_status(sample: &HostFacts) -> PreBracketStatus {
    let pod_cgroup = if sample.pod_cgroup.present().is_some() {
        PodCgroupBracket::Present
    } else {
        PodCgroupBracket::Missing
    };

    // `derive_sandbox` is the ONE classification rule the producer and the gate both use, so this cannot
    // disagree with the gate about what the exe links mean.
    let sandbox = match &sample.sandbox_evidence {
        Fact::Present(evidence) if !evidence.is_empty() => {
            let derived = derive_sandbox(evidence);
            if derived == SandboxIdentity::Unknown {
                SandboxBracket::Unrecognized
            } else if sample.sandbox != derived.as_str() {
                SandboxBracket::ClaimContradictsEvidence(derived)
            } else {
                SandboxBracket::Ok(derived)
            }
        }
        Fact::Present(_) => SandboxBracket::EvidenceEmpty,
        _ => SandboxBracket::EvidenceUnreadable,
    };

    let restart = match sample.restart_count {
        Fact::Present(0) => RestartBracket::ZeroPresent,
        Fact::Present(count) => RestartBracket::NonZero(count),
        _ => RestartBracket::NotPresent,
    };

    // The container decision uses the sample's OWN evidence-derived identity (label-independent): an
    // `AbsentByConstruction` container is the M9 fact ONLY under runsc, and a hole under anything else.
    let identity = match sandbox {
        SandboxBracket::Ok(identity) => Some(identity),
        _ => None,
    };
    let container = match &sample.container_cgroup {
        Fact::Present(_) => ContainerBracket::Present,
        Fact::AbsentByConstruction { .. } if identity == Some(SandboxIdentity::Runsc) => {
            ContainerBracket::AbsentUnderRunsc
        }
        Fact::AbsentByConstruction { .. } => ContainerBracket::AbsentOffRunsc,
        Fact::LookupFailed { .. } => ContainerBracket::LookupFailed,
    };

    PreBracketStatus {
        pod_cgroup,
        sandbox,
        restart,
        container,
    }
}

/// Whether ONE [`HostFacts`] sample is BRACKET-ELIGIBLE — the conjunction of [`pre_bracket_status`]'s four
/// per-fact decisions, and the EXACT predicate `l3c-verify` applies to a SUBJECT bracket sample (claim 7).
/// `floor --await-observed` blocks until the collector's own output carries such a sample, so the measured
/// window never opens on the container-cgroup PRE-WINDOW race (design L3C-4 BUCKET 1).
///
/// It is DEFINED ON [`pre_bracket_status`] — the same function the gate consults — so the two cannot drift:
/// `bench/tests/l3c_await_observed.rs` still proves the biconditional against the REAL `l3c-verify` binary,
/// and that agreement is now STRUCTURAL rather than two copies a test happens to keep in step.
pub fn is_bracket_eligible(sample: &HostFacts) -> bool {
    let status = pre_bracket_status(sample);
    // ★ WHITELIST OF ACCEPT VARIANTS ★ — this enumerates the ADMISSIBLE state of each fact, not the
    // rejects. The gate auto-rejects a new REJECT variant through its exhaustive `match` in `check_identity`
    // / `check_restart_count`, but a new ACCEPT variant added to `SandboxBracket` / `RestartBracket` /
    // `PodCgroupBracket` / `ContainerBracket` (or a newly-admissible container state) MUST be added HERE too,
    // or `is_bracket_eligible` becomes silently TOO STRICT — a false rendezvous timeout on a good cell. A2
    // (`l3c_await_observed`) would catch it, but list it here so a maintainer sees the obligation at the site.
    matches!(status.pod_cgroup, PodCgroupBracket::Present)
        && matches!(status.sandbox, SandboxBracket::Ok(_))
        && matches!(status.restart, RestartBracket::ZeroPresent)
        && matches!(
            status.container,
            ContainerBracket::Present | ContainerBracket::AbsentUnderRunsc
        )
}

/// Whether ONE [`HostFacts`] sample is eligible as an INSTRUMENT (pacer) bracket — the gate's requirement
/// for the `--instrument-facts` series, which is DIFFERENT from (and weaker than) the SUBJECT's.
///
/// ★ THE BICONDITIONAL IS PER-ROLE ★ (security FIND-1-1). `l3c-verify` applies the full per-sample checks
/// ([`is_bracket_eligible`]'s five conditions) ONLY to the SUBJECT series (`--host-facts`). The
/// INSTRUMENT/peer series (`--instrument-facts`) is checked ONLY by `check_instrument_facts`, which calls
/// `bracket()` and reads the WINDOWED throttle delta — so the per-sample PRE-BRACKET observability
/// requirement is exactly what `bracket()` demands of a bracket sample: **`pod_cgroup` is `Present`.**
///
/// Everything else the subject needs is deliberately ABSENT here, and each omission is the gate's, not a
/// shortcut:
///  * sandbox identity / restart / container cgroup — `check_instrument_facts` never reads them, so a peer
///    predicate that required them would be STRICTER than the gate, making the biconditional FALSE for the
///    peer and timing out a valid two-pod cell whose pacer is (correctly) not held to the subject's bar.
///  * the pacer's non-throttling — a property of the two-sample WINDOWED delta (`brackets.delta.nr_throttled`),
///    NOT a per-sample observability fact, so it cannot and must not gate the rendezvous.
///
/// The instrument is not even subject to the container-cgroup PRE-WINDOW race the rendezvous exists for (its
/// pod slice is host-observable early, and it has no `conclave-node` container scope the gate authenticates).
/// The rendezvous still awaits it so the gate's instrument bracket (`bracket()` over the peer series) is
/// guaranteed to exist — a peer with no pod-cgroup reading at the bracket is the `instrument-facts` refusal.
pub fn is_instrument_bracket_eligible(facts: &HostFacts) -> bool {
    facts.pod_cgroup.present().is_some()
}

// ─── The bracket SELECTION — the ONE tie-break the gate and floor's rendezvous both bracket a window with ──
//
// Three callers select the same two window brackets; two of them stream a HUGE input and MUST NOT materialize:
//  * the GATE (`l3c-verify`'s `stream_series`) and FLOOR's rendezvous verify (`fold_series`) both read the same
//    ~297 MiB POST-hoc `${key}.jsonl` (L3C-4 BUCKET 4) — floor re-reads it every poll — so both fold it
//    line-by-line via the STREAM adapter [`fold_before_bracket`]/[`fold_after_bracket`], retaining ≤1 owned
//    sample. Materializing it into a slice reintroduces the exact O(series) OOM the 128Mi RLIMIT test guards.
//  * the regression TESTS hold small in-memory fixtures and select by BORROW ([`select_before`]/[`select_after`]).
// Stream-own vs slice-borrow is a memory-model adapter — the LOAD-BEARING comparison (the ≤begin/≥end filter and
// the equal-key tie-break) lives ONCE, in `before_bracket_wins` / `after_bracket_wins`, so the adapters
// cannot drift (rule 3: no mirror).

/// Whether `cand_ns` should REPLACE the current BEFORE-bracket best (`best_ns`, `None` if none seen): the
/// candidate must be ≤ `begin_ns`, and among equal timestamps the LATER one wins (`≥` replace) — byte-matching
/// [`Iterator::max_by_key`], which returns the LAST of several equal-key elements. The gate's pre-window
/// bracket is `filter(≤begin).max_by_key(sampled_at)`; this is that comparison, order-independent.
#[inline]
fn before_bracket_wins(cand_ns: u64, best_ns: Option<u64>, begin_ns: u64) -> bool {
    cand_ns <= begin_ns && best_ns.is_none_or(|best| cand_ns >= best)
}

/// The AFTER mirror: the candidate must be ≥ `end_ns`, and among equal timestamps the FIRST one wins (strict
/// `<` replace) — byte-matching [`Iterator::min_by_key`], which returns the FIRST of several equal-key elements.
#[inline]
fn after_bracket_wins(cand_ns: u64, best_ns: Option<u64>, end_ns: u64) -> bool {
    cand_ns >= end_ns && best_ns.is_none_or(|best| cand_ns < best)
}

/// Fold one sample into the running BEFORE-bracket (the STREAM adapter, for the gate's `stream_series`): the
/// MAXIMUM `sampled_at_unix_ns` still ≤ `begin_ns`. Retains ≤1 owned sample, so a 63 MB series folds in O(1)
/// space. The tie-break is `before_bracket_wins` — the same comparison [`select_before`] uses on a slice.
pub fn fold_before_bracket(sample: &HostFacts, begin_ns: u64, before: &mut Option<HostFacts>) {
    if before_bracket_wins(
        sample.sampled_at_unix_ns,
        before.as_ref().map(|b| b.sampled_at_unix_ns),
        begin_ns,
    ) {
        *before = Some(sample.clone());
    }
}

/// The AFTER stream adapter: the MINIMUM `sampled_at_unix_ns` still ≥ `end_ns`. Tie-break `after_bracket_wins`.
pub fn fold_after_bracket(sample: &HostFacts, end_ns: u64, after: &mut Option<HostFacts>) {
    if after_bracket_wins(
        sample.sampled_at_unix_ns,
        after.as_ref().map(|a| a.sampled_at_unix_ns),
        end_ns,
    ) {
        *after = Some(sample.clone());
    }
}

/// The gate's PRE-window bracket over an in-memory series: the sample with the MAXIMUM `sampled_at_unix_ns`
/// that is still ≤ `begin_ns`, or `None` if none is. The SLICE/borrow adapter (`floor`'s rendezvous
/// verification and the regression tests) of `before_bracket_wins` — byte-identical selection to the gate's
/// streaming [`fold_before_bracket`], order-independent, allocation-free (returns a borrow, never a clone).
pub fn select_before(samples: &[HostFacts], begin_ns: u64) -> Option<&HostFacts> {
    let mut best: Option<&HostFacts> = None;
    for sample in samples {
        if before_bracket_wins(sample.sampled_at_unix_ns, best.map(|b| b.sampled_at_unix_ns), begin_ns) {
            best = Some(sample);
        }
    }
    best
}

/// The gate's POST-window bracket over an in-memory series: the MINIMUM `sampled_at_unix_ns` still ≥ `end_ns`,
/// or `None`. The slice adapter of `after_bracket_wins`; the mirror of [`select_before`].
pub fn select_after(samples: &[HostFacts], end_ns: u64) -> Option<&HostFacts> {
    let mut best: Option<&HostFacts> = None;
    for sample in samples {
        if after_bracket_wins(sample.sampled_at_unix_ns, best.map(|b| b.sampled_at_unix_ns), end_ns) {
            best = Some(sample);
        }
    }
    best
}

// ─── The window marks (design D3) — written by the SUBJECT, mtimed by the HOST ───────────────────────

/// Which end of the measurement window a mark stamps.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WindowMark {
    /// Touched BEFORE the first offered rate.
    Begin,
    /// Touched AFTER the last offered rate.
    End,
}

impl WindowMark {
    /// The file suffix this mark writes.
    fn suffix(self) -> &'static str {
        match self {
            WindowMark::Begin => SWEEP_BEGIN_SUFFIX,
            WindowMark::End => SWEEP_END_SUFFIX,
        }
    }
}

/// The path of a run's window mark inside `dir`.
pub fn window_mark_path(dir: &Path, run: &str, mark: WindowMark) -> PathBuf {
    dir.join(format!("{run}{}", mark.suffix()))
}

/// Stamp one end of the measured window: create/truncate `<dir>/<run>.sweep-{begin,end}`.
///
/// **The FILE's MTIME is the timestamp, and the HOST kernel sets it** — through the gofer, under gVisor.
/// Nothing the subject writes INTO the file is trusted: a sandbox-written timestamp is the sandbox's own
/// account of when it started, which is the M6 alibi problem in the TIME dimension.
///
/// Off the measured path by construction: called ONCE before the first offered rate and ONCE after the
/// last, never per sample. A failure is a HARD error for the caller — a cell whose window was never
/// stamped cannot be authenticated, and running it anyway would burn cluster time on a number the gate
/// must refuse.
pub fn mark_window(dir: &Path, run: &str, mark: WindowMark) -> std::io::Result<()> {
    fs::create_dir_all(dir)?;
    fs::write(window_mark_path(dir, run, mark), b"")
}

/// The HOST-SET mtime of a window mark, in nanoseconds since the UNIX epoch — the same clock domain as
/// [`HostFacts::sampled_at_unix_ns`] (both are read on the host, by the kernel).
pub fn window_mark_unix_ns(dir: &Path, run: &str, mark: WindowMark) -> Result<u64, String> {
    let path = window_mark_path(dir, run, mark);
    let modified = fs::metadata(&path)
        .and_then(|meta| meta.modified())
        .map_err(|e| format!("{}: {e}", path.display()))?;
    let since_epoch = modified
        .duration_since(UNIX_EPOCH)
        .map_err(|e| format!("{}: the mark's mtime precedes the UNIX epoch: {e}", path.display()))?;
    u64::try_from(since_epoch.as_nanos())
        .map_err(|_| format!("{}: the mark's mtime does not fit a u64 of nanoseconds", path.display()))
}

// ─── The COLLECTOR: read the host, once per poll ─────────────────────────────────────────────────────

/// A pod as containerd's on-disk OCI spec describes it (M9, mechanism 1).
#[derive(Debug, Clone, PartialEq, Eq)]
struct PodTask {
    /// The pod name (`l3c-<cell>`).
    pod_name: String,
    /// The pod UID (with `-`, as Kubernetes writes it).
    pod_uid: String,
    /// The pod's namespace.
    namespace: String,
    /// The APP containers' `(container_id, container_name)`, in id order.
    containers: Vec<(String, String)>,
}

/// What one pod's identity was LATCHED to, and on what evidence.
#[derive(Debug, Clone)]
struct IdentityLatch {
    /// The identity established on the FIRST poll that could classify one — write-once.
    sandbox: String,
    /// The evidence it was established from. Emitted verbatim on a later poll that can classify nothing,
    /// so the sample's conclusion is always supported by the evidence printed beside it.
    evidence: Vec<ProcEvidence>,
}

/// The host-facts collector: enumerates every `l3c-*` pod and samples it, once per [`poll`](Collector::poll).
///
/// It is a LONG-LIVED object on purpose, and the poll loop is **IN-PROCESS**. Four things are established
/// once and reused, and every one of them exists because **the instrument must not manufacture the result**
/// (CLAUDE.md rule 4 — this runs on the node whose p99.9 we are measuring, inside a 100 milli-CPU limit):
///  * `runtime_version` is EXECUTED once per process. Re-execing `runsc --version` for 54 pods at 20 Hz
///    would put ~1080 process spawns per second on the measured node.
///  * the parsed OCI ANNOTATIONS are cached per task directory. A containerd task's `config.json` is
///    immutable, and re-parsing ~60 of them 20 times a second is ~1200 JSON parses per second of pure
///    self-inflicted load.
///  * the resolved cgroup PATHS are cached per pod — and so is a LOOKUP FAILURE, negatively, with a
///    timestamp — so a steady-state poll is a handful of `read` calls rather than a filesystem walk WHETHER
///    the pod slice is present OR absent. A miss is re-searched at most once per [`NEG_CACHE_TTL`]; without
///    the negative cache a FAILURE tick re-walked `/sys/fs/cgroup` to depth 6 every poll (P1-3: ~200-250 mc
///    at 20 Hz ⇒ the instrument throttles and misses samples), and P0-1 put every `cpu: max` cell on that
///    path permanently. Rooting the search at [`KUBEPODS_SLICE`] shrinks even a live search off the
///    unrelated `system.slice` / `user.slice` subtrees (DEBT-10b).
///  * the identity LATCH is write-once, so the answer cannot silently downgrade at teardown.
///
/// **A collector that throttles MISSES SAMPLES, and a missed sample is a missing bracket** — the gate then
/// (correctly) refuses the cell, and the cluster run authenticates nothing. The instrument would have been
/// defeated by the budget we gave it to stop it defeating the subject.
///
/// The per-tick hot path is deliberately NOT cached: `cpu.max` + `cpu.stat` + `cgroup.procs` + one
/// `readlink`/`cmdline` per process. Those ~20-40 small reads are what a SAMPLE IS, and caching a process's
/// exe to save a `readlink` would trade the correctness of the gate's most load-bearing evidence (which
/// sandbox ran this cell) for ~2 ms of CPU per second. That is not a trade this instrument may make.
pub struct Collector {
    /// The host root every path is resolved under (`/` in the DaemonSet; a fixture tree in `just test`).
    root: PathBuf,
    /// `runsc --version`, read ONCE (see the struct docs).
    runtime_version: Fact<String>,
    /// Parsed OCI annotations by containerd task-dir id — the spec is immutable, so it is parsed once.
    tasks: BTreeMap<String, BTreeMap<String, String>>,
    /// Resolved pod-slice paths, by pod UID.
    pod_slices: BTreeMap<String, PathBuf>,
    /// Resolved container-scope paths, by container id.
    container_scopes: BTreeMap<String, PathBuf>,
    /// Write-once sandbox identities, by pod UID.
    latches: BTreeMap<String, IdentityLatch>,
    /// The pod's app containers `(id, name)`, latched by pod UID (P0-2). `floor` stamps `.sweep-end` then
    /// exits, and containerd reaps the app task dir O(10–500 ms) later; a poll after the reap sees an
    /// EMPTY container set, which would fall `restart_count` (read from the SURVIVING kubelet log dir, keyed
    /// on the container NAME) to a hard-refusal `LookupFailed`. So the last non-empty set is remembered and
    /// restored on a teardown poll — exactly like the identity latch.
    container_latches: BTreeMap<String, Vec<(String, String)>>,
    /// The last PRESENT `container_cgroup` reading, by pod UID (P0-2). The container's cgroup SCOPE is
    /// reaped at teardown too, so a bracket landing on a post-teardown poll would refuse a good runc cell
    /// (`AbsentByConstruction` is refused off runsc; `LookupFailed` always). A pod whose container cgroup
    /// was ever `Present` emits the LATCHED value once the live read fails — the location is stable, and a
    /// slightly stale reading feeds only the DISCLOSED cross-check, never a gated verdict. A runsc pod
    /// (absent by construction, never Present) has no latch and keeps its honest fact.
    container_cgroup_latches: BTreeMap<String, CgroupSample>,
    /// Negatively-cached pod-slice lookup FAILURES, by pod UID: WHEN the search last missed and the detail
    /// it missed with (DEBT-10b). A pod enumerated before its cgroup slice is created (or, under P0-1's old
    /// bug, permanently) would otherwise re-walk the whole cgroup tree on EVERY failure tick — P1-3's
    /// self-inflicted throttle. A cached miss is re-served WITHOUT a walk until [`NEG_CACHE_TTL`] elapses,
    /// then re-searched — a bounded TTL, so a slice that later appears is still found, never permanently
    /// masked. Cleared the moment the slice is found (`pod_slices` takes over the steady-state fast path).
    pod_slice_misses: BTreeMap<String, (Instant, String)>,
}

impl Collector {
    /// Build a collector rooted at `root`, EXECUTING the node's `runsc --version` once.
    pub fn new(root: &Path) -> Collector {
        Collector {
            runtime_version: read_runtime_version(root),
            root: root.to_path_buf(),
            tasks: BTreeMap::new(),
            pod_slices: BTreeMap::new(),
            container_scopes: BTreeMap::new(),
            latches: BTreeMap::new(),
            container_latches: BTreeMap::new(),
            container_cgroup_latches: BTreeMap::new(),
            pod_slice_misses: BTreeMap::new(),
        }
    }

    /// Sample every `l3c-*` pod on the host, once. One [`HostFacts`] per pod, in cell order.
    ///
    /// FAIL-CLOSED, and the distinction is the whole of RC8: an unreadable containerd task tree is an
    /// `Err` (the instrument cannot see the node it is measuring — its silence must never read as "there
    /// are no cells"), while a per-pod read failure is recorded IN the sample as [`Fact::LookupFailed`],
    /// which the gate refuses. A collector that exits on a single pod's transient would take the whole
    /// campaign down with it; a collector that hides one is worse.
    pub fn poll(&mut self) -> Result<Vec<HostFacts>, String> {
        let pods = self.scan_pods()?;
        let sampled_at_unix_ns = unix_now_ns()?;
        let mut samples: Vec<HostFacts> = pods.iter().map(|pod| self.sample(pod, sampled_at_unix_ns)).collect();
        samples.sort_by(|a, b| a.cell.cmp(&b.cell));
        Ok(samples)
    }

    /// The `l3c-*` pods containerd is running RIGHT NOW, from its on-disk OCI specs.
    ///
    /// The directory is re-listed every tick (cells come and go — that is the campaign), but a task's
    /// `config.json` is parsed ONCE and cached: it is immutable for the life of the task. A pod whose task
    /// directory has gone is simply absent from the listing, so it stops being sampled without any
    /// teardown bookkeeping.
    fn scan_pods(&mut self) -> Result<Vec<PodTask>, String> {
        let tasks = self.root.join(CONTAINERD_TASKS);
        let entries = fs::read_dir(&tasks).map_err(|e| {
            format!(
                "the containerd task directory {} is unreadable: {e} — the collector cannot see the node it \
                 is measuring, and its SILENCE must never be read as `there are no cells`",
                tasks.display()
            )
        })?;

        // `(task-dir id, annotations)` for every task PRESENT NOW, so sandboxes and containers can be
        // joined by pod UID. The task-dir id IS the container id — it is what containerd names the cgroup
        // scope after.
        let mut sandboxes: Vec<(String, BTreeMap<String, String>)> = Vec::new();
        let mut containers: Vec<(String, BTreeMap<String, String>)> = Vec::new();
        for entry in entries {
            let entry = entry.map_err(|e| format!("{}: {e}", tasks.display()))?;
            let id = entry.file_name().to_string_lossy().into_owned();
            let annotations = match self.tasks.get(&id) {
                Some(cached) => cached.clone(),
                None => {
                    let config = entry.path().join("config.json");
                    let Some(annotations) = read_oci_annotations(&config)? else {
                        continue;
                    };
                    self.tasks.insert(id.clone(), annotations.clone());
                    annotations
                }
            };
            match annotations.get(ANNOTATION_CONTAINER_TYPE).map(String::as_str) {
                Some(CONTAINER_TYPE_SANDBOX) => sandboxes.push((id, annotations)),
                Some(CONTAINER_TYPE_CONTAINER) => containers.push((id, annotations)),
                _ => {}
            }
        }

        let mut pods: Vec<PodTask> = Vec::new();
        for (_sandbox_id, annotations) in sandboxes {
            let (Some(pod_name), Some(pod_uid), Some(namespace)) = (
                annotations.get(ANNOTATION_SANDBOX_NAME),
                annotations.get(ANNOTATION_SANDBOX_UID),
                annotations.get(ANNOTATION_SANDBOX_NAMESPACE),
            ) else {
                continue;
            };
            if !pod_name.starts_with(CELL_POD_PREFIX) {
                continue;
            }
            // The app containers of THIS pod, keyed by the same UID the sandbox carries.
            let mut pod_containers: Vec<(String, String)> = containers
                .iter()
                .filter(|(_id, annotations)| annotations.get(ANNOTATION_SANDBOX_UID) == Some(pod_uid))
                .filter_map(|(id, annotations)| {
                    let name = annotations.get(ANNOTATION_CONTAINER_NAME)?;
                    Some((id.clone(), name.clone()))
                })
                .collect();
            pod_containers.sort();
            pod_containers.dedup();
            // TEARDOWN LATCH (P0-2): remember the container set and restore it on a poll that finds the app
            // task dir already reaped (empty) — otherwise `restart_count` (read from the SURVIVING kubelet
            // log dir, keyed on the container name) and `container_cgroup` fall to a hard refusal, and a
            // bracket landing on that post-teardown poll refuses a perfectly good cell.
            //
            // ★ DEBT-10c ★ UNION the latch, never REPLACE it. A one-at-a-time reap `[driver, node] ->
            // [node] -> []` would otherwise OVERWRITE the latch to the surviving `{node}` on the `[node]`
            // poll, so when the set empties and is restored the driver is FORGOTTEN and its restart
            // undercounted to 0. The latch is the HIGH-WATER-MARK set of every container ever seen — the
            // right subject for `restart_count`, whose contract is the MAXIMUM attempt index over ALL of the
            // pod's containers (the pod slice is POD-scoped, so every container's dead attempt burned CPU
            // inside its counters). The reported set is that union, so a partial-teardown poll counts the
            // reaped driver's restart too — never only the transient live subset.
            if pod_containers.is_empty() {
                if let Some(latched) = self.container_latches.get(pod_uid) {
                    pod_containers = latched.clone();
                }
            } else {
                let latch = self.container_latches.entry(pod_uid.clone()).or_default();
                for container in &pod_containers {
                    if !latch.contains(container) {
                        latch.push(container.clone());
                    }
                }
                latch.sort();
                pod_containers = latch.clone();
            }
            pods.push(PodTask {
                pod_name: pod_name.clone(),
                pod_uid: pod_uid.clone(),
                namespace: namespace.clone(),
                containers: pod_containers,
            });
        }
        Ok(pods)
    }

    /// One pod, one poll.
    fn sample(&mut self, pod: &PodTask, sampled_at_unix_ns: u64) -> HostFacts {
        let pod_cgroup = self.read_pod_cgroup(pod);
        let (sandbox, sandbox_evidence) = self.identify(pod);
        let container_cgroup = self.read_container_cgroup(pod, &sandbox);
        // The PLATFORM, derived from the SAME evidence the identity was derived from — read off the
        // sandbox's own command line, never asserted from documentation (D3).
        let sandbox_platform = match sandbox_evidence.present() {
            Some(evidence) => derive_platform(derive_sandbox(evidence), evidence, &self.runtime_version),
            None => Fact::LookupFailed {
                detail: "the pod's processes could not be enumerated, so the sandbox platform cannot be read \
                         off any command line"
                    .to_string(),
            },
        };
        HostFacts {
            schema_version: HOST_FACTS_SCHEMA_VERSION,
            sampled_at_unix_ns,
            cell: pod
                .pod_name
                .strip_prefix(CELL_POD_PREFIX)
                .unwrap_or(&pod.pod_name)
                .to_string(),
            pod_name: pod.pod_name.clone(),
            pod_uid: pod.pod_uid.clone(),
            pod_namespace: pod.namespace.clone(),
            sandbox,
            sandbox_evidence,
            runtime_version: self.runtime_version.clone(),
            sandbox_platform,
            restart_count: self.read_restart_count(pod),
            pod_cgroup,
            container_cgroup,
        }
    }

    /// The POD-level cgroup, found by SEARCH across QoS classes — NOT by a hard-coded leaf name.
    ///
    /// The systemd cgroup driver RENAMES THE LEAF, not just the parent: a Guaranteed pod's leaf is
    /// `kubepods-pod<uid_>.slice` (directly under `kubepods.slice/`), a Burstable's is
    /// `kubepods-burstable-pod<uid_>.slice` (under `kubepods-burstable.slice/`) and a BestEffort's is
    /// `kubepods-besteffort-pod<uid_>.slice`. **Every `cpu: max` cell is Burstable by construction**
    /// (there is no way to express "no CFS quota" in a Guaranteed pod), so a finder hard-coded to the
    /// Guaranteed name refuses DEBT-7's own coefficient cell (P0-1). All three leaves begin with
    /// `kubepods` and end in `pod<uid_>.slice`, so the search matches THAT glob. Zero matches (the pod is
    /// gone) or more than one (ambiguous) is a [`Fact::LookupFailed`] — the gate refuses it, and the
    /// collector stays alive for every other cell.
    fn read_pod_cgroup(&mut self, pod: &PodTask) -> Fact<CgroupSample> {
        let leaf_suffix = format!("pod{}.slice", pod.pod_uid.replace('-', "_"));
        let cached = self.pod_slices.get(&pod.pod_uid).filter(|path| path.is_dir()).cloned();
        let path = match cached {
            Some(path) => path,
            None => {
                // NEGATIVE CACHE (DEBT-10b): a recent MISS is re-served without re-walking the cgroup tree —
                // re-walking on every failure tick is P1-3's self-inflicted throttle. Re-search only once the
                // TTL has elapsed, so a slice that later APPEARS is still found (a bounded mask, never a
                // permanent one). A steady-state failure tick therefore performs NO directory walk.
                if let Some((missed_at, detail)) = self.pod_slice_misses.get(&pod.pod_uid)
                    && missed_at.elapsed() < NEG_CACHE_TTL
                {
                    return Fact::LookupFailed { detail: detail.clone() };
                }
                // ROOTED at `.../kubepods.slice` (DEBT-10b), never the cgroup root: `system.slice` /
                // `user.slice` hold no pod leaves, so descending them only walks unrelated dirs (P1-3) and
                // can match a same-named decoy leaf outside kubepods.slice (an ambiguity that refuses a good
                // cell). Every QoS leaf lives beneath this root.
                let root = self.root.join(CGROUP_ROOT).join(KUBEPODS_SLICE);
                match find_unique_pod_slice(&root, &leaf_suffix) {
                    Ok(path) => {
                        self.pod_slice_misses.remove(&pod.pod_uid);
                        self.pod_slices.insert(pod.pod_uid.clone(), path.clone());
                        path
                    }
                    Err(detail) => {
                        self.pod_slice_misses
                            .insert(pod.pod_uid.clone(), (Instant::now(), detail.clone()));
                        return Fact::LookupFailed { detail };
                    }
                }
            }
        };
        read_cgroup(&self.root, &path)
    }

    /// The APP CONTAINER's own cgroup — the ONE fact whose ABSENCE is itself a measurement (M9).
    ///
    /// Under runsc there is no container cgroup at all (0 matches for the container id): every process
    /// lives in one unlimited sandbox scope, and that IS the fact. Under runc it exists and is the only
    /// like-for-like comparand for the cell's own in-pod capture. The two are NOT the same absence, and a
    /// schema that says `null` for both cannot tell them apart.
    fn read_container_cgroup(&mut self, pod: &PodTask, sandbox: &str) -> Fact<CgroupSample> {
        match self.read_container_cgroup_inner(pod, sandbox) {
            Fact::Present(sample) => {
                // Latch the last GOOD reading so a post-teardown poll (the scope reaped) can emit it (P0-2).
                self.container_cgroup_latches
                    .insert(pod.pod_uid.clone(), sample.clone());
                Fact::Present(sample)
            }
            // TEARDOWN ONLY (DEBT-10c): the scope was REAPED after the window — `find_unique_scope` returned
            // `Ok(None)` ⇒ `AbsentByConstruction`. If this pod's container cgroup was ever Present, emit the
            // LATCHED value: the location is stable, and a bracket on a post-teardown poll must not refuse a
            // good runc cell. A pod whose container cgroup was NEVER Present (runsc — absent by construction)
            // has no latch and keeps its honest fact.
            Fact::AbsentByConstruction { why } => match self.container_cgroup_latches.get(&pod.pod_uid) {
                Some(latched) => Fact::Present(latched.clone()),
                None => Fact::AbsentByConstruction { why },
            },
            // A READ FAILURE (EACCES/EIO — the scope is PRESENT but its `cpu.stat` is unreadable) is NOT a
            // teardown, and must NEVER be masked by a stale latched `Present`: it fails CLOSED and reaches the
            // gate, which refuses a container cgroup the collector could not read. The old latch emitted on
            // ANY `!Present`, so a mid-run read failure read as a stale `Present` — weakening that guard
            // (DEBT-10c). `LookupFailed` now passes straight through.
            failed @ Fact::LookupFailed { .. } => failed,
        }
    }

    /// The live container-cgroup reading, before the teardown latch is applied.
    fn read_container_cgroup_inner(&mut self, pod: &PodTask, sandbox: &str) -> Fact<CgroupSample> {
        let Some(slice) = self.pod_slices.get(&pod.pod_uid).cloned() else {
            return Fact::LookupFailed {
                detail: "the pod slice was not found, so the container scope cannot be searched under it".to_string(),
            };
        };
        // SELECT BY NAME (P2-7): the SUBJECT is `conclave-node`. `containers.first()` is hex-sorted, so on a
        // two-container session pod (driver + node) it is a coin flip, and the cross-check then prints a
        // fabricated AGREES/DIVERGES against whichever it happened to pick.
        let Some((container_id, _name)) = pod
            .containers
            .iter()
            .find(|(_id, name)| name == SUBJECT_CONTAINER_NAME)
            .cloned()
        else {
            return Fact::LookupFailed {
                detail: format!(
                    "no `{SUBJECT_CONTAINER_NAME}` container in this pod (containers: {:?}) — the host \
                     container cgroup must be the SUBJECT's own, never an arbitrary `containers.first()`",
                    pod.containers
                        .iter()
                        .map(|(_id, name)| name.clone())
                        .collect::<Vec<_>>()
                ),
            };
        };
        let cached = self
            .container_scopes
            .get(&container_id)
            .filter(|path| path.is_dir())
            .cloned();
        let path = match cached {
            Some(path) => path,
            None => match find_unique_scope(&slice, &container_id) {
                Ok(Some(path)) => {
                    self.container_scopes.insert(container_id.clone(), path.clone());
                    path
                }
                // ZERO matches. Under runsc that is the MEASURED FACT (M9); under any other runtime it is
                // a hole, and the gate refuses `absent-by-construction` wherever physics does not permit it.
                Ok(None) => {
                    return Fact::AbsentByConstruction {
                        why: format!(
                            "no cgroup directory for container id {container_id} exists under the pod slice \
                             (0 matches). Under runsc the app container has ZERO cgroups of its own — every \
                             process lives in ONE unlimited sandbox scope and the pod slice is the sole \
                             enforcement point (M9, measured). The producer's sandbox conclusion is \
                             {sandbox:?}."
                        ),
                    };
                }
                Err(detail) => return Fact::LookupFailed { detail },
            },
        };
        read_cgroup(&self.root, &path)
    }

    /// The sandbox identity, from the HOST kernel's `/proc/<pid>/exe` links — and the LATCH that keeps it
    /// from downgrading.
    ///
    /// Returns `(the conclusion, the evidence it rests on)`. The two always agree: the gate re-derives the
    /// conclusion from the evidence and refuses a disagreement, so a sample must never carry a claim its
    /// own evidence does not support.
    fn identify(&mut self, pod: &PodTask) -> (String, Fact<Vec<ProcEvidence>>) {
        let Some(slice) = self.pod_slices.get(&pod.pod_uid).cloned() else {
            return (
                self.latched_sandbox(&pod.pod_uid),
                Fact::LookupFailed {
                    detail: "the pod slice was not found, so its processes cannot be enumerated".to_string(),
                },
            );
        };
        let evidence = match self.enumerate_procs(&slice) {
            Ok(evidence) => evidence,
            Err(detail) => return (self.latched_sandbox(&pod.pod_uid), Fact::LookupFailed { detail }),
        };

        let derived = derive_sandbox(&evidence);
        if derived == SandboxIdentity::Unknown {
            // Nothing classifiable in the cgroup RIGHT NOW (the app exited; the pod is tearing down).
            // NEVER downgrade a latched identity to `unknown`: identity is a property of the POD, not of
            // the instant. Emit the latched conclusion WITH the evidence it was established from, so the
            // gate's re-derivation still supports it.
            if let Some(latch) = self.latches.get(&pod.pod_uid) {
                return (latch.sandbox.clone(), Fact::Present(latch.evidence.clone()));
            }
            return (SANDBOX_UNKNOWN.to_string(), Fact::Present(evidence));
        }

        let sandbox = match self.latches.get(&pod.pod_uid) {
            // A DIFFERENT non-unknown identity on a later poll is impossible for an honest pod. Never pick
            // one: latch the CONFLICT, which the gate refuses (it recognises neither `conflict` nor any
            // conclusion its evidence contradicts).
            Some(latch) if latch.sandbox != derived.as_str() && latch.sandbox != SANDBOX_CONFLICT => {
                let conflict = IdentityLatch {
                    sandbox: SANDBOX_CONFLICT.to_string(),
                    evidence: evidence.clone(),
                };
                self.latches.insert(pod.pod_uid.clone(), conflict);
                SANDBOX_CONFLICT.to_string()
            }
            Some(latch) => latch.sandbox.clone(),
            None => {
                self.latches.insert(
                    pod.pod_uid.clone(),
                    IdentityLatch {
                        sandbox: derived.as_str().to_string(),
                        evidence: evidence.clone(),
                    },
                );
                derived.as_str().to_string()
            }
        };
        (sandbox, Fact::Present(evidence))
    }

    /// The latched identity, or `unknown` when nothing has ever been established.
    fn latched_sandbox(&self, pod_uid: &str) -> String {
        self.latches
            .get(pod_uid)
            .map_or_else(|| SANDBOX_UNKNOWN.to_string(), |latch| latch.sandbox.clone())
    }

    /// Every process in the pod's cgroup TREE, with the host kernel's exe link for each.
    ///
    /// **RECURSIVELY**, and that is not an optimisation: cgroup v2's no-internal-process rule means the pod
    /// slice's OWN `cgroup.procs` is **EMPTY BY CONSTRUCTION** — the processes live in child scopes. A
    /// non-recursive enumerator finds nothing, concludes `unknown`, and refuses all 54 cells.
    ///
    /// `ESRCH` (the proc exited between reading `cgroup.procs` and following its exe link — a race the
    /// 10 Hz poll will hit) is SKIPPED; `EACCES` (`/proc` is there and unreadable — the collector is not
    /// privileged, or `hostPID` is missing) is an ERROR. Collapsing the two is how a VISIBILITY ABSENCE
    /// became "it's runc".
    fn enumerate_procs(&self, slice: &Path) -> Result<Vec<ProcEvidence>, String> {
        let mut pids: Vec<u32> = Vec::new();
        collect_cgroup_pids(slice, &mut pids)?;
        pids.sort_unstable();
        pids.dedup();

        let mut evidence = Vec::with_capacity(pids.len());
        for pid in pids {
            let link = self.root.join(format!("proc/{pid}/exe"));
            match fs::read_link(&link) {
                Ok(target) => evidence.push(ProcEvidence {
                    pid,
                    exe: target.to_string_lossy().into_owned(),
                    cmdline: self.read_cmdline(pid),
                }),
                // The process exited mid-poll. Not evidence of anything; skip it.
                Err(error) if error.kind() == ErrorKind::NotFound => {}
                Err(error) => {
                    return Err(format!(
                        "{}: {error} — the host kernel's exe link is UNREADABLE (not absent). A collector \
                         that cannot read /proc has produced no identity evidence, and its silence must \
                         never be read as `runc`: hostPID and a privileged security context are what make \
                         this readable",
                        link.display()
                    ));
                }
            }
        }
        Ok(evidence)
    }

    /// The FULL `/proc/<pid>/cmdline`, NUL-split — the only place the gVisor platform can be READ
    /// ([`derive_platform`]).
    ///
    /// EMPTY when the kernel gives us nothing (a proc that exited mid-poll; a `/proc` with no `cmdline`).
    /// That is NOT an error and must never refuse a cell: the cmdline is DISCLOSED provenance, and the
    /// identity — which IS gate evidence — comes from the exe link, which we have already read.
    fn read_cmdline(&self, pid: u32) -> Vec<String> {
        let path = self.root.join(format!("proc/{pid}/cmdline"));
        let Ok(raw) = fs::read(&path) else {
            return Vec::new();
        };
        raw.split(|byte| *byte == 0)
            .filter(|arg| !arg.is_empty())
            .map(|arg| String::from_utf8_lossy(arg).into_owned())
            .collect()
    }

    /// `restart_count`, from the kubelet's per-attempt log files
    /// (`<root>/var/log/pods/<ns>_<pod>_<uid>/<container>/<N>.log`).
    ///
    /// The MAXIMUM attempt index over ALL of the pod's containers: the pod slice is POD-scoped, so ANY
    /// container's dead attempt burned CPU and throttled periods inside the counters this cell publishes.
    fn read_restart_count(&self, pod: &PodTask) -> Fact<u32> {
        if pod.containers.is_empty() {
            return Fact::LookupFailed {
                detail: "containerd reports no application container for this pod yet, so no attempt log \
                         directory exists to count restarts from"
                    .to_string(),
            };
        }
        let pod_dir = self
            .root
            .join(POD_LOGS)
            .join(format!("{}_{}_{}", pod.namespace, pod.pod_name, pod.pod_uid));
        let mut restarts: u32 = 0;
        for (_id, name) in &pod.containers {
            let dir = pod_dir.join(name);
            let entries = match fs::read_dir(&dir) {
                Ok(entries) => entries,
                Err(error) => {
                    return Fact::LookupFailed {
                        detail: format!(
                            "{}: {error} — the kubelet's per-attempt log directory is where a container \
                             RESTART becomes visible, and `we could not tell` is not `it did not restart`",
                            dir.display()
                        ),
                    };
                }
            };
            for entry in entries {
                let entry = match entry {
                    Ok(entry) => entry,
                    Err(error) => {
                        return Fact::LookupFailed {
                            detail: format!("{}: {error}", dir.display()),
                        };
                    }
                };
                let name = entry.file_name().to_string_lossy().into_owned();
                let Some(attempt) = name.strip_suffix(".log").and_then(|stem| stem.parse::<u32>().ok()) else {
                    continue;
                };
                restarts = restarts.max(attempt);
            }
        }
        Fact::Present(restarts)
    }
}

/// `runsc --version`, EXECUTED under the host root. A fact must be READ.
///
/// The first line of its output (`runsc version release-2025…`) — the sentry build, the single most
/// important covariate of a gVisor tail number.
fn read_runtime_version(root: &Path) -> Fact<String> {
    let binary = root.join(RUNSC_BIN);
    match Command::new(&binary).arg("--version").output() {
        Ok(output) if output.status.success() => {
            let text = String::from_utf8_lossy(&output.stdout);
            match text.lines().next().map(str::trim).filter(|line| !line.is_empty()) {
                Some(version) => Fact::Present(version.to_string()),
                None => Fact::LookupFailed {
                    detail: format!("{} --version printed nothing on stdout", binary.display()),
                },
            }
        }
        Ok(output) => Fact::LookupFailed {
            detail: format!(
                "{} --version exited {}: {}",
                binary.display(),
                output.status,
                String::from_utf8_lossy(&output.stderr).trim()
            ),
        },
        Err(error) => Fact::LookupFailed {
            detail: format!("{} --version could not be executed: {error}", binary.display()),
        },
    }
}

/// Read one cgroup directory: its `cpu.max` and its `cpu.stat`.
///
/// A file that exists and cannot be read (EISDIR, EACCES, EIO) is a [`Fact::LookupFailed`] — the collector
/// took no reading, which is NOT the same fact as the cgroup not being there.
fn read_cgroup(root: &Path, path: &Path) -> Fact<CgroupSample> {
    let relative = path.strip_prefix(root).unwrap_or(path).to_string_lossy().into_owned();
    let cpu_max = match fs::read_to_string(path.join("cpu.max")) {
        Ok(text) => text.trim().to_string(),
        Err(error) => {
            return Fact::LookupFailed {
                detail: format!("{}/cpu.max: {error}", relative),
            };
        }
    };
    let cpu_stat = match fs::read_to_string(path.join("cpu.stat")) {
        Ok(text) => text,
        Err(error) => {
            return Fact::LookupFailed {
                detail: format!("{}/cpu.stat: {error}", relative),
            };
        }
    };
    match parse_cpu_stat(&cpu_stat) {
        Some(counters) => Fact::Present(CgroupSample {
            path: relative,
            cpu_max,
            cpu_stat: counters,
        }),
        // A `cpu.stat` that does not expose one of the four counters is a FAILED LOOKUP, never a zero: a
        // zeroed counter block is what any read failure produces, and it publishes as "the quota never bit".
        None => Fact::LookupFailed {
            detail: format!(
                "{}/cpu.stat does not expose all four counters (usage_usec, nr_periods, nr_throttled, \
                 throttled_usec) — a MISSING counter is not a ZERO counter, and defaulting it would \
                 manufacture the finding",
                relative
            ),
        },
    }
}

/// Parse cgroup-v2 `cpu.stat`, requiring ALL FOUR counters. `None` if any is missing.
///
/// The kernel writes more lines than these (`user_usec`, `system_usec`, the burst counters); unknown keys
/// are skipped, which is what lets this survive contact with a kernel that grows a counter.
fn parse_cpu_stat(text: &str) -> Option<CgroupCounters> {
    let mut usage_usec = None;
    let mut nr_periods = None;
    let mut nr_throttled = None;
    let mut throttled_usec = None;
    for line in text.lines() {
        let mut fields = line.split_whitespace();
        let (Some(key), Some(value)) = (fields.next(), fields.next()) else {
            continue;
        };
        let Ok(value) = value.parse::<u64>() else {
            continue;
        };
        match key {
            "usage_usec" => usage_usec = Some(value),
            "nr_periods" => nr_periods = Some(value),
            "nr_throttled" => nr_throttled = Some(value),
            "throttled_usec" => throttled_usec = Some(value),
            _ => {}
        }
    }
    Some(CgroupCounters {
        usage_usec: usage_usec?,
        nr_periods: nr_periods?,
        nr_throttled: nr_throttled?,
        throttled_usec: throttled_usec?,
    })
}

/// Every PID in a cgroup TREE (the directory's own `cgroup.procs`, then every child cgroup's).
///
/// Recursive by necessity — see [`Collector::enumerate_procs`]. An unreadable `cgroup.procs` is an ERROR
/// (the collector's silence must not read as "no processes"); a `cgroup.procs` that vanished with its
/// cgroup between the `read_dir` and the `read` is skipped (`NotFound`).
fn collect_cgroup_pids(dir: &Path, pids: &mut Vec<u32>) -> Result<(), String> {
    match fs::read_to_string(dir.join("cgroup.procs")) {
        Ok(text) => {
            for line in text.lines() {
                if let Ok(pid) = line.trim().parse::<u32>() {
                    pids.push(pid);
                }
            }
        }
        Err(error) if error.kind() == ErrorKind::NotFound => {}
        Err(error) => {
            return Err(format!("{}/cgroup.procs: {error}", dir.display()));
        }
    }
    let entries = match fs::read_dir(dir) {
        Ok(entries) => entries,
        Err(error) if error.kind() == ErrorKind::NotFound => return Ok(()),
        Err(error) => return Err(format!("{}: {error}", dir.display())),
    };
    for entry in entries {
        let entry = entry.map_err(|e| format!("{}: {e}", dir.display()))?;
        let path = entry.path();
        if path.is_dir() {
            collect_cgroup_pids(&path, pids)?;
        }
    }
    Ok(())
}

/// Find the ONE pod-slice directory for this UID under `root` (bounded depth), across QoS classes: the
/// directory whose name BEGINS `kubepods` and ENDS with `leaf_suffix` (`pod<uid_>.slice`). Zero or more
/// than one is an error — a measurement whose subject is ambiguous is not a measurement.
///
/// The glob is the whole of P0-1: the systemd driver renames the LEAF by QoS (`kubepods-pod…`,
/// `kubepods-burstable-pod…`, `kubepods-besteffort-pod…`), so a match on the exact Guaranteed name refuses
/// every Burstable (`cpu: max`) cell, DEBT-7's coefficient included.
fn find_unique_pod_slice(root: &Path, leaf_suffix: &str) -> Result<PathBuf, String> {
    let mut matches: Vec<PathBuf> = Vec::new();
    search_dirs(
        root,
        &|name| name.starts_with("kubepods") && name.ends_with(leaf_suffix),
        CGROUP_SEARCH_DEPTH,
        &mut matches,
    )?;
    match matches.len() {
        1 => Ok(matches.remove(0)),
        0 => Err(format!(
            "no pod-slice directory ending in {leaf_suffix:?} exists under {} (0 matches) — the pod's slice \
             is not there under any QoS class, so nothing can be read from it",
            root.display()
        )),
        n => Err(format!(
            "{n} pod-slice directories ending in {leaf_suffix:?} exist under {} — the subject is ambiguous \
             and no number read from either of them is attributable",
            root.display()
        )),
    }
}

/// Recursive bounded search for directories whose name satisfies `matches_name`. A matched directory is not
/// descended into (a pod slice never contains another pod slice).
fn search_dirs(
    dir: &Path,
    matches_name: &dyn Fn(&str) -> bool,
    depth: usize,
    matches: &mut Vec<PathBuf>,
) -> Result<(), String> {
    if depth == 0 {
        return Ok(());
    }
    let entries = match fs::read_dir(dir) {
        Ok(entries) => entries,
        Err(error) if error.kind() == ErrorKind::NotFound => return Ok(()),
        Err(error) => return Err(format!("{}: {error}", dir.display())),
    };
    for entry in entries {
        let entry = entry.map_err(|e| format!("{}: {e}", dir.display()))?;
        let path = entry.path();
        if !path.is_dir() {
            continue;
        }
        if matches_name(&entry.file_name().to_string_lossy()) {
            matches.push(path);
            continue;
        }
        search_dirs(&path, matches_name, depth - 1, matches)?;
    }
    Ok(())
}

/// Find the app container's scope under the pod slice: the ONE child directory whose name CONTAINS the
/// container id (containerd names it `cri-containerd-<id>.scope`).
///
/// `Ok(None)` is ZERO matches — the runsc fact (M9). `Err` is more than one, which is ambiguous.
fn find_unique_scope(slice: &Path, container_id: &str) -> Result<Option<PathBuf>, String> {
    let entries = match fs::read_dir(slice) {
        Ok(entries) => entries,
        Err(error) if error.kind() == ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(format!("{}: {error}", slice.display())),
    };
    let mut matches: Vec<PathBuf> = Vec::new();
    for entry in entries {
        let entry = entry.map_err(|e| format!("{}: {e}", slice.display()))?;
        let path = entry.path();
        if path.is_dir() && entry.file_name().to_string_lossy().contains(container_id) {
            matches.push(path);
        }
    }
    match matches.len() {
        0 => Ok(None),
        1 => Ok(Some(matches.remove(0))),
        n => Err(format!(
            "{n} cgroup directories under {} match container id {container_id} — the subject is ambiguous",
            slice.display()
        )),
    }
}

/// The `io.kubernetes.cri.*` annotations of one containerd task's OCI spec, or `None` when the directory
/// holds no `config.json` (a task being created or torn down).
fn read_oci_annotations(config: &Path) -> Result<Option<BTreeMap<String, String>>, String> {
    let text = match fs::read_to_string(config) {
        Ok(text) => text,
        Err(error) if error.kind() == ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(format!("{}: {error}", config.display())),
    };
    let spec: serde_json::Value =
        serde_json::from_str(&text).map_err(|e| format!("{}: not a valid OCI spec: {e}", config.display()))?;
    let Some(annotations) = spec.get("annotations").and_then(serde_json::Value::as_object) else {
        return Ok(Some(BTreeMap::new()));
    };
    Ok(Some(
        annotations
            .iter()
            .filter_map(|(key, value)| Some((key.clone(), value.as_str()?.to_string())))
            .collect(),
    ))
}

/// The host clock, in nanoseconds since the UNIX epoch — the same clock the window marks' mtimes are set
/// from (both are the HOST kernel's; the collector runs outside the sandbox).
fn unix_now_ns() -> Result<u64, String> {
    let since_epoch = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_err(|e| format!("the host clock precedes the UNIX epoch: {e}"))?;
    u64::try_from(since_epoch.as_nanos()).map_err(|_| "the host clock does not fit a u64 of nanoseconds".to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn proc(pid: u32, exe: &str) -> ProcEvidence {
        ProcEvidence {
            pid,
            exe: exe.to_string(),
            cmdline: Vec::new(),
        }
    }

    fn proc_with_cmdline(pid: u32, exe: &str, cmdline: &[&str]) -> ProcEvidence {
        ProcEvidence {
            pid,
            exe: exe.to_string(),
            cmdline: cmdline.iter().map(|arg| (*arg).to_string()).collect(),
        }
    }

    /// ★ CHECK `runsc` FIRST ★ — a cgroup holding BOTH a runsc process and an app process is a gVisor
    /// cell. The shipped collector checked "any exe matches the app ⇒ runc" first and mis-labelled it.
    #[test]
    fn runsc_is_checked_first_so_a_stray_app_proc_cannot_unmask_a_sandbox() {
        let mixed = vec![
            proc(1000, "/usr/local/bin/runsc"),
            proc(1001, "/usr/local/bin/runsc"),
            proc(1020, "/usr/local/bin/floor"),
        ];
        assert_eq!(derive_sandbox(&mixed), SandboxIdentity::Runsc);
        assert_eq!(derive_sandbox(&mixed).label(), Some(LABEL_GVISOR));
    }

    /// The runc arm, and the vocabulary map that is NOT identity: `runsc` is INSTALLED on every node
    /// (including the runc ones), so only a runsc PROCESS IN THIS POD's cgroup can prove sandboxing.
    #[test]
    fn an_app_proc_with_no_runsc_proc_is_runc() {
        let runc = vec![proc(1000, "/usr/local/bin/pause"), proc(1001, "/usr/local/bin/floor")];
        assert_eq!(derive_sandbox(&runc), SandboxIdentity::Runc);
        assert_eq!(derive_sandbox(&runc).label(), Some(LABEL_RUNC));
    }

    /// The pause container ALONE is still runc: under runsc the pause process IS a runsc process, so a
    /// host-visible `pause` is positive proof the pod is not sandboxed. Without this, every poll taken
    /// before the app container execs would be `unknown` — and one of them lands on the window's LEFT
    /// BRACKET.
    #[test]
    fn a_pause_only_cgroup_is_runc_not_unknown() {
        assert_eq!(
            derive_sandbox(&[proc(1000, "/usr/local/bin/pause")]),
            SandboxIdentity::Runc
        );
    }

    /// Nothing classifiable ⇒ `unknown` ⇒ the gate REFUSES. A probe's silence is not a fact.
    #[test]
    fn an_unclassifiable_cgroup_is_unknown_and_has_no_label() {
        let strange = vec![proc(1000, "/usr/bin/sleep")];
        assert_eq!(derive_sandbox(&strange), SandboxIdentity::Unknown);
        assert_eq!(derive_sandbox(&strange).label(), None);
        assert_eq!(derive_sandbox(&[]), SandboxIdentity::Unknown);
    }

    /// The kernel appends `" (deleted)"` when the running binary's dentry is unlinked. A basename match
    /// that does not strip it classifies a REAL gVisor cell as `unknown`.
    #[test]
    fn a_deleted_exe_link_still_names_its_binary() {
        assert_eq!(exe_basename("/usr/local/bin/runsc (deleted)"), "runsc");
        assert_eq!(
            derive_sandbox(&[proc(1, "/usr/local/bin/runsc (deleted)")]),
            SandboxIdentity::Runsc
        );
    }

    /// ★ THE PLATFORM IS READ, NEVER ASSUMED (D3). ★ `deploy/l3c/gvisor-installer.yaml` calls the gVisor
    /// platform *"a FACT TO RECORD … stamped into every gVisor cell's provenance"* and asserts `systrap`
    /// from documentation. A fabricated provenance field is the same class of defect as the retracted
    /// `exe=/app/floor`.
    #[test]
    fn the_gvisor_platform_is_read_off_the_sandboxs_own_cmdline_or_recorded_as_unspecified() {
        let version = Fact::Present("runsc version release-20250107.0".to_string());

        // (a) The flag is THERE ⇒ the platform is READ. Both spellings the Go flag package accepts.
        for cmdline in [
            vec!["runsc-sandbox", "--platform=systrap", "--log-format=json"],
            vec!["runsc-sandbox", "--platform", "systrap"],
        ] {
            let evidence = vec![proc_with_cmdline(1000, "/usr/local/bin/runsc", &cmdline)];
            assert_eq!(
                derive_platform(SandboxIdentity::Runsc, &evidence, &version),
                Fact::Present("systrap".to_string())
            );
        }

        // (b) A READABLE cmdline with NO flag. "Unspecified" is a FACT — the flag was not there. Naming
        //     the build's default would be the same fabrication one level down, so the string says so.
        let evidence = vec![proc_with_cmdline(
            1000,
            "/usr/local/bin/runsc",
            &["runsc-sandbox", "--log-format=json"],
        )];
        let platform = derive_platform(SandboxIdentity::Runsc, &evidence, &version);
        let Fact::Present(recorded) = &platform else {
            panic!("a readable cmdline with no --platform flag is a FACT (`unspecified`), not a failure: {platform:?}");
        };
        assert!(
            recorded.starts_with("unspecified") && !recorded.contains("systrap"),
            "the platform must NEVER be recorded as `systrap` unless it was READ: {recorded:?}"
        );
        assert!(
            recorded.contains("release-20250107.0"),
            "the `unspecified` record must NAME the build whose default is the open question — an ENVELOPE \
             reader a year from now cannot go and ask the cluster: {recorded:?}"
        );

        // (c) NOTHING readable ⇒ LookupFailed. `absent != null != 0` applies to strings too.
        let blind = vec![proc(1000, "/usr/local/bin/runsc")];
        assert!(matches!(
            derive_platform(SandboxIdentity::Runsc, &blind, &version),
            Fact::LookupFailed { .. }
        ));

        // (d) A runc pod has no sandbox, so it has no sandbox platform. That is physics.
        assert!(matches!(
            derive_platform(SandboxIdentity::Runc, &[proc(1, "/usr/local/bin/floor")], &version),
            Fact::AbsentByConstruction { .. }
        ));
    }

    /// ★ THE `#[serde(default)]` DOCTRINE, PROVEN FALSE — and the fix, proven to hold. ★
    ///
    /// An `Option<T>` field with a MISSING key deserializes to `Ok(None)` silently (that is what the
    /// evidence schema must never rely on); a NON-`Option` tagged enum does not. This is the rule the
    /// whole schema rests on, so it is asserted, not asserted-in-a-comment.
    #[test]
    fn a_missing_evidence_field_is_a_parse_error_not_a_silent_none() {
        #[derive(Deserialize)]
        #[allow(dead_code)]
        struct OptionShaped {
            // The repo-wide doctrine says removing `#[serde(default)]` makes a missing key an error.
            // It does not. This field is the proof.
            evidence: Option<u64>,
        }
        assert!(
            serde_json::from_str::<OptionShaped>("{}").is_ok(),
            "an Option field with a MISSING key deserializes to Ok(None) SILENTLY — with or without \
             #[serde(default)]. That is why an evidence field must not BE an Option."
        );

        let honest = HostFacts {
            schema_version: HOST_FACTS_SCHEMA_VERSION,
            sampled_at_unix_ns: 1,
            cell: "runc-cpu0.5-ring".to_string(),
            pod_name: "l3c-runc-cpu0.5-ring".to_string(),
            pod_uid: "11111111-2222-3333-4444-555555555555".to_string(),
            pod_namespace: "default".to_string(),
            sandbox: SANDBOX_RUNC.to_string(),
            sandbox_evidence: Fact::Present(vec![proc(1, "/usr/local/bin/floor")]),
            runtime_version: Fact::Present("runsc version release-20250107.0".to_string()),
            sandbox_platform: Fact::AbsentByConstruction {
                why: "not sandboxed".to_string(),
            },
            restart_count: Fact::Present(0),
            pod_cgroup: Fact::Present(CgroupSample {
                path: "sys/fs/cgroup/kubepods.slice/kubepods-pod1.slice".to_string(),
                cpu_max: "50000 100000".to_string(),
                cpu_stat: CgroupCounters {
                    usage_usec: 5_000_000,
                    nr_periods: 100,
                    nr_throttled: 95,
                    throttled_usec: 4_500_000,
                },
            }),
            container_cgroup: Fact::AbsentByConstruction {
                why: "measured".to_string(),
            },
        };
        let json = serde_json::to_string(&honest).expect("HostFacts must serialize");
        assert_eq!(
            serde_json::from_str::<HostFacts>(&json).expect("its own bytes must round-trip"),
            honest
        );

        // Every top-level key, DELETED in turn: each must be a PARSE ERROR.
        let value: serde_json::Value = serde_json::from_str(&json).expect("json");
        let keys: Vec<String> = value.as_object().expect("object").keys().cloned().collect();
        assert!(
            keys.len() >= 8,
            "a HostFacts sample carries at least eight facts: {keys:?}"
        );
        for key in keys {
            let mut broken = value.clone();
            broken.as_object_mut().expect("object").remove(&key);
            assert!(
                serde_json::from_str::<HostFacts>(&broken.to_string()).is_err(),
                "host facts with `{key}` MISSING must be a PARSE ERROR — an evidence field that can \
                 silently become `None` is a hole in the gate, not a convenience"
            );
            let mut nulled = value.clone();
            nulled
                .as_object_mut()
                .expect("object")
                .insert(key.clone(), serde_json::Value::Null);
            assert!(
                serde_json::from_str::<HostFacts>(&nulled.to_string()).is_err(),
                "host facts with `{key}: null` must be a PARSE ERROR — `absent` != `null` != `0`"
            );
        }

        // And an UNKNOWN key is a parse error too (`deny_unknown_fields`): a producer that emits a field
        // the consumer does not know about has drifted from the schema, and drift must be LOUD.
        let mut extra: serde_json::Value = serde_json::from_str(&json).expect("json");
        extra
            .as_object_mut()
            .expect("object")
            .insert("nr_throttled".to_string(), serde_json::json!(0));
        assert!(serde_json::from_str::<HostFacts>(&extra.to_string()).is_err());
    }

    /// The windowed delta is `post - pre`, and a counter that went BACKWARDS saturates to 0 rather than
    /// wrapping to a huge fake throttle count.
    #[test]
    fn the_delta_is_windowed_and_a_backwards_counter_saturates() {
        let before = CgroupCounters {
            usage_usec: 5_000_000,
            nr_periods: 100,
            nr_throttled: 95,
            throttled_usec: 4_500_000,
        };
        let after = CgroupCounters {
            usage_usec: 15_000_000,
            nr_periods: 300,
            nr_throttled: 95,
            throttled_usec: 4_500_000,
        };
        let delta = after.delta(&before);
        assert_eq!(delta.nr_periods, 200);
        assert_eq!(delta.nr_throttled, 0, "the WINDOW did not throttle — the boot did");
        assert_eq!(delta.usage_usec, 10_000_000);
        assert_eq!(
            before.delta(&after).nr_periods,
            0,
            "a backwards counter saturates, never wraps"
        );
    }
}
