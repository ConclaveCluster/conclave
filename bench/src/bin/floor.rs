//! `floor` — the S0.1 production entry point: record a hardware-floor curve.
//!
//! Usage:
//!
//! ```text
//! floor --probe ring --out <path> --n <N> [--warmup <N>] [--scratch-dir <path>] --env-note <s> --run <id>
//! ```
//!
//! It instantiates the requested floor probe, sweeps it over the probe's fixed
//! offered-rate grid through the open-loop CO-corrected [`run_probe`] engine, prints
//! every `RUN VALID` / `RUN INVALID` machine line verbatim plus a one-line summary (the pipelined
//! `--probe repl` path prints the same vocabulary; its INVALID lines can carry additive
//! `drain=`/`pending=` tokens the blocking engine never emits),
//! writes the [`RunArtifact`](conclave_bench::drift::RunArtifact) JSON to `--out`, and exits `0` iff the recorded run is
//! valid (derived from `artifact.valid`, never hard-coded).
//!
//! Four peer floors are wired: the in-process SPSC ring (`--probe ring`, SPEC §10 AC2),
//! the UDP-loopback round-trip (`--probe udp`, SPEC §10 AC3), the durable page-cache write
//! (`--probe fdatasync`, SPEC §10 AC4), and the same-host shared-memory IPC round-trip
//! (`--probe shm`, SPEC §10 AC5). L1 adds the first PRODUCT-code probe: the framed round-trip
//! through the commit-latch ring (`--probe framed`, SPEC §12 L1), diffed cross-layer against the
//! ring floor. L2 adds the log/apply/respond round-trip through the node composition root
//! (`--probe log [--idle spin|backoff]`, SPEC §12 L2), diffed cross-layer against the framed prior
//! layer AND (D12 GATING) the composed ring floor. L3.0 adds the client↔node TCP-loopback transport
//! floor (`--probe tcp`, SPEC §12 L3.0, §8 D5 = TCP) — a cross-PROCESS peer floor diffed on the
//! honest `NoBaseline` path (the real drift verdict belongs to the L3.1 layer above it). L3.1a adds the
//! thin-client command layer (`--probe session`, SPEC §12 L3.1a) — a cross-PROCESS framed-session
//! round-trip through the real `SessionNode`, diffed against the recomposed prior. **L4.1b adds TWO
//! geometries** (SPEC §12 rung L4): `--probe repl --peer <ip:port>` drives the DEBT-16 DECOUPLED
//! `offer`/`poll_completions` rig (`conclave_bench::pipelined`, not `run_probe`) over a `Log` +
//! `FollowerLink` against a `conclave-follower` peer — the replication leg, diffed against
//! `tcp-crossnode-rt`; and `--probe session --follower-peer <ip:port>` forwards that address to the
//! spawned `conclave-node`, which composes a `LeaderNode` and JOINs before serving, so the CLIENT EDGE is
//! re-gated with replication actively streaming. Both are production entry points (the workflow's
//! Production Entry Points block names them), and `--probe repl` requires `--peer` and `--rates`. Each
//! dispatches to its concrete probe type and grid — the generic [`run_probe`] is monomorphized per probe, no trait object.

use std::fs::File;
use std::io::{BufWriter, Write};
use std::net::{IpAddr, SocketAddr};
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::time::{Duration, Instant};

use conclave_bench::drift::Provenance;
use conclave_bench::env;
use conclave_bench::fmt::render_curve_table;
use conclave_bench::harness::run_probe;
use conclave_bench::hostfacts::{
    HostFacts, WindowMark, fold_after_bracket, fold_before_bracket, is_bracket_eligible,
    is_instrument_bracket_eligible, mark_window, window_mark_unix_ns,
};
use conclave_bench::pipelined::run_pipelined_probe;
use conclave_bench::probes::cadence::{CADENCE_METRIC, kernel_witness, measure_idle_cadence};
use conclave_bench::probes::fdatasync::{FDATASYNC_OFFERED_RATES_OPS_PER_SEC, FdatasyncProbe};
use conclave_bench::probes::framed::{FRAMED_OFFERED_RATES_OPS_PER_SEC, FramedRingProbe};
use conclave_bench::probes::log_apply::{LOG_OFFERED_RATES_OPS_PER_SEC, LogApplyProbe, log_capacity_for_sweep};
use conclave_bench::probes::repl::{ReplAckProbe, repl_log_capacity_for_sweep};
use conclave_bench::probes::ring::{RING_OFFERED_RATES_OPS_PER_SEC, RingProbe};
use conclave_bench::probes::session_tcp::{
    DEFAULT_LISTEN_ADDR, DEFAULT_READ_TIMEOUT as SESSION_DEFAULT_READ_TIMEOUT, SESSION_TCP_OFFERED_RATES_OPS_PER_SEC,
    SessionTcpListener, SessionTcpProbe, session_log_capacity_for_sweep,
};
use conclave_bench::probes::shm::{SHM_OFFERED_RATES_OPS_PER_SEC, ShmProbe};
use conclave_bench::probes::tcp::{
    DEFAULT_READ_TIMEOUT as TCP_DEFAULT_READ_TIMEOUT, TCP_OFFERED_RATES_OPS_PER_SEC, TcpProbe, is_wildcard,
};
use conclave_bench::probes::udp::{UDP_OFFERED_RATES_OPS_PER_SEC, UdpProbe};
use conclave_core::idle::IdleStrategy;
use conclave_core::liveness::CLOCK_REFRESH_CYCLES;

/// DEFAULT unrecorded round-trips fired before each rate is measured — warms caches and
/// the echo peer so the recorded curve reflects steady state, not thread-startup cost.
/// Overridable via the optional `--warmup <N>` flag; absent it, this default holds, so
/// ring/udp and the D10 baseline recording (which never pass `--warmup`) are byte-identical
/// to before the flag existed. The flag exists for a MEASURED need (D9/measure-first, not
/// speculative): on the dev box each fdatasync op is a ~5 ms `F_FULLFSYNC`, so an un-tuned
/// 512-warmup × 4-rate sweep costs ≈10 s — the fdatasync e2e tests pass a small `--warmup`
/// to keep their 4-way-parallel sweep to a few seconds.
const WARMUP: u64 = 512;

/// The harness identity stamped into every artifact's provenance (D3: no anonymous
/// numbers).
const HARNESS_NAME: &str = "conclave-bench floor open-loop CO-corrected probe";

/// The probe name of the idle-cadence capture — the one probe that is NOT a rate sweep, so it needs no
/// `--n` and writes no latency curve.
const CADENCE_PROBE: &str = "cadence";

/// The `--idle` value naming the Backoff ladder. Two of the cadence probe's numbers (`max_read_gap_ns` and
/// the conservation identity) are SPIN-cell instruments, so a backoff run discloses the regime beside them.
const IDLE_BACKOFF: &str = "backoff";

/// DEFAULT time `--listen` waits for the EXTERNAL node to connect before failing CLOSED. Generous
/// enough for a second container's image pull, short enough that a stuck pod fails visibly.
const LISTEN_TIMEOUT: Duration = Duration::from_secs(30);

/// DEFAULT root the kernel's environment facts are read under: the real kernel. `--env-root` overrides
/// it (which is what makes the capture natively testable on a box that has no cgroup at all).
const DEFAULT_ENV_ROOT: &str = "/";

/// Stamp one end of the MEASURED WINDOW on the shared hostPath, when `--mark-window <dir>` asked for it
/// (design D3). The mark's MTIME is set by the HOST kernel — through the gofer, under gVisor — so the
/// host-side collector can bracket its counter samples against a timestamp the sandbox did not write.
///
/// OFF THE MEASURED PATH: called ONCE before the first offered rate and ONCE after the last, never per
/// sample. FAIL-CLOSED: a window that could not be stamped is a cell the gate must refuse anyway, so
/// `floor` fails NOW rather than burning the sweep and the cluster time to produce an unauthenticatable
/// number.
fn stamp_window(cli: &Cli, mark: WindowMark) -> Result<(), String> {
    let Some(dir) = &cli.mark_window else {
        return Ok(());
    };
    mark_window(dir, &cli.run, mark).map_err(|error| {
        format!(
            "failed to stamp the measurement window ({mark:?}) in {}: {error} — a cell whose window is not \
             host-observed cannot be authenticated (the collector would have nothing to bracket its \
             samples against, and every delta would silently become a pod-LIFETIME absolute)",
            dir.display()
        )
    })
}

/// The default `--await-observed` timeout (design L3C-4 BUCKET 1). Generous: the container-cgroup race
/// resolves in ~tens of milliseconds, so this bounds only a run whose collector NEVER observes an eligible
/// sample — a cell that will be refused anyway. `floor` fails CLOSED after this rather than hanging.
const AWAIT_OBSERVED_DEFAULT: Duration = Duration::from_secs(60);

/// How often each `--await-observed` file is re-read while polling for a bracket-eligible sample. The file
/// GROWS under the collector (≥10 Hz), so the eligible sample arrives a few polls in — the wait must
/// RE-READ, never scan once at startup.
const AWAIT_POLL_INTERVAL: Duration = Duration::from_millis(50);

/// The STDOUT prefix printed the moment `floor` begins polling the rendezvous file(s), before the first
/// poll returns. Two jobs (design L3C-4 BUCKET 1): the smoke's "floor entered the wait" observable, and the
/// synchronization point the live-append test blocks on to append race-free. `println!` so Rust's stdout
/// LineWriter flushes the newline to a piped reader immediately — a block-buffered write would strand it.
const AWAITING_RENDEZVOUS_PREFIX: &str = "awaiting-rendezvous";

/// The STDOUT prefix printed once every rendezvous file has yielded an eligible sample — an RC8 positive
/// control (a silent no-op wait is the probe's silence) and the line the smoke's gated verdict greps.
const RENDEZVOUS_SATISFIED_PREFIX: &str = "observed-rendezvous satisfied after";

/// PHASE 1 of the begin rendezvous — the CHEAP EXISTENCE pre-gate (design L3C-4 BUCKET 1): don't stamp
/// `.sweep-begin` until the collector has observed ≥1 bracket-eligible sample of this cell in EVERY rendezvous
/// file. The SUBJECT file(s) (`--await-observed`) are held to the full [`is_bracket_eligible`] predicate; the
/// PEER/instrument file(s) (`--await-observed-instrument`) to the gate's weaker [`is_instrument_bracket_eligible`]
/// (pod-cgroup present only) — the roles are checked differently by the gate, so one predicate on both would
/// over-constrain the peer (security FIND-1-1). No-op when neither flag was passed, so every existing
/// invocation is byte-identical.
///
/// This proves an eligible sample EXISTS; it does NOT prove the sample the gate will BRACKET is eligible —
/// [`verify_rendezvous_begin`] (phase 2, after the stamp) does that. The satisfied line is printed there, not
/// here. `started` is the shared deadline origin so phases 1+2 together are bounded by ONE `--await-observed-timeout`.
fn await_rendezvous_begin(cli: &Cli, started: Instant) -> Result<(), String> {
    if cli.await_observed.is_empty() && cli.await_observed_instrument.is_empty() {
        return Ok(());
    }
    let total = cli.await_observed.len() + cli.await_observed_instrument.len();
    println!(
        "{AWAITING_RENDEZVOUS_PREFIX}: polling {total} rendezvous file(s) for a bracket-eligible sample of \
         {:?} before the measured window opens (timeout {:?})",
        cli.run, cli.await_observed_timeout
    );
    let deadline = started + cli.await_observed_timeout;
    for facts in &cli.await_observed {
        await_eligible_sample(facts, deadline, is_bracket_eligible, "opened")?;
    }
    for facts in &cli.await_observed_instrument {
        await_eligible_sample(facts, deadline, is_instrument_bracket_eligible, "opened")?;
    }
    Ok(())
}

/// PHASE 2 of the begin rendezvous — VERIFY-AND-RE-STAMP (design L3C-4 the BEGIN-RENDEZVOUS BRACKET RACE fix).
///
/// Phase 1 only proved an eligible sample EXISTS. But the gate's pre-window bracket is the LAST sample at or
/// before the `.sweep-begin` MTIME, and the eligible sample's collector `sampled_at` (CLOCK_REALTIME) can land
/// a few µs AFTER that mtime — the kernel's coarse filesystem clock lags real time by up to a jiffy — so the
/// gate would bracket the PREVIOUS, ineligible sample and REFUSE (proven live: 4 of 6 re-smoke cells). This
/// closes the cross-clock race by making floor's exit condition the GATE'S OWN precondition on the GATE'S OWN
/// reads: re-read the real begin mtime ([`window_mark_unix_ns`], the gate's helper), SELECT the exact sample
/// the gate will bracket (last `sampled_at ≤ begin_ns`, via the shared [`fold_before_bracket`]), and proceed
/// ONLY when THAT sample is eligible — otherwise RE-STAMP `.sweep-begin` (a later mtime) and retry. The
/// re-stamp is essential: a fixed mtime lets an eligible sample at mtime+36µs stay ahead forever; both the
/// samples and the re-touched mtime advance in real time, so it converges in ~1–2 collector intervals, and the
/// shared deadline bounds pathology. Each re-touch precedes `run_probe`, so the begin mtime is the LAST
/// pre-sweep touch (window semantics conservative). Floor can never proceed EARLY — the predicate is the
/// gate's own; it only waits longer or fails closed.
///
/// No-op unless a rendezvous flag AND `--mark-window` were passed (it reads the begin mtime; mirrors the end
/// verify's NOTE-3). The satisfied line is printed HERE, carrying `begin_ns`, each file's bracket `sampled_at`
/// + slack `(begin_ns − sampled_at)`, and `restamps=N` (RC8: `restamps>0` is the race caught + absorbed).
fn verify_rendezvous_begin(cli: &Cli, started: Instant) -> Result<(), String> {
    if cli.await_observed.is_empty() && cli.await_observed_instrument.is_empty() {
        return Ok(());
    }
    let Some(dir) = &cli.mark_window else {
        return Ok(());
    };
    let deadline = started + cli.await_observed_timeout;
    let mut restamps: u64 = 0;
    loop {
        let begin_ns = window_mark_unix_ns(dir, &cli.run, WindowMark::Begin)?;
        let mut slack: Vec<String> = Vec::new();
        if select_all_before_eligible(cli, begin_ns, &mut slack) {
            println!(
                "{RENDEZVOUS_SATISFIED_PREFIX} {} ms (begin_ns={begin_ns} restamps={restamps}; {})",
                started.elapsed().as_millis(),
                slack.join(", ")
            );
            return Ok(());
        }
        if Instant::now() >= deadline {
            return Err(format!(
                "the gate's pre-window bracket — the LAST host-facts sample at or before .sweep-begin (mtime \
                 {begin_ns} ns) — was not bracket-eligible within the --await-observed timeout, after \
                 {restamps} re-stamp(s): the collector never wrote a sample the gate would SELECT as the \
                 before-bracket that clears every per-sample check. Refusing to proceed — a window whose \
                 pre-bracket is ineligible is exactly the cross-clock BEGIN-RENDEZVOUS race this removes (an \
                 eligible sample can sit a few µs after the mark's coarse filesystem mtime)"
            ));
        }
        std::thread::sleep(AWAIT_POLL_INTERVAL);
        stamp_window(cli, WindowMark::Begin)?;
        restamps += 1;
    }
}

/// The SYMMETRIC END rendezvous (design L3C-4 BUCKET 1, aligned with the gate by the BEGIN-RACE fix): after
/// `.sweep-end` is stamped, block until the gate's POST-window bracket — the FIRST sample at or after the
/// window closed ([`fold_after_bracket`], `min_by_key`) — EXISTS and is eligible in every rendezvous file. It
/// checks THAT specific sample, not merely "any eligible sample ≥ end", closing the one asymmetry with the
/// gate (which brackets the first ≥ end). No re-stamp: the end mtime is fixed, and new post-end samples
/// arrive, so it converges as the first post-window poll lands.
///
/// No-op without a rendezvous flag; skipped without `--mark-window` (NOTE-3: the post-window instant IS the
/// `.sweep-end` mtime). `run-matrix.sh` always pairs them.
fn verify_rendezvous_end(cli: &Cli) -> Result<(), String> {
    if cli.await_observed.is_empty() && cli.await_observed_instrument.is_empty() {
        return Ok(());
    }
    let Some(dir) = &cli.mark_window else {
        return Ok(());
    };
    let end_ns = window_mark_unix_ns(dir, &cli.run, WindowMark::End)?;
    let total = cli.await_observed.len() + cli.await_observed_instrument.len();
    println!(
        "{AWAITING_RENDEZVOUS_PREFIX}-end: polling {total} rendezvous file(s) for the gate's after-bracket \
         (the FIRST sample at or after the window closed at {end_ns} ns) to be eligible"
    );
    let started = Instant::now();
    let deadline = started + cli.await_observed_timeout;
    loop {
        let mut slack: Vec<String> = Vec::new();
        if select_all_after_eligible(cli, end_ns, &mut slack) {
            println!(
                "{RENDEZVOUS_SATISFIED_PREFIX}-end {} ms (end_ns={end_ns}; {})",
                started.elapsed().as_millis(),
                slack.join(", ")
            );
            return Ok(());
        }
        if Instant::now() >= deadline {
            return Err(format!(
                "the gate's post-window bracket — the FIRST host-facts sample at or after .sweep-end (mtime \
                 {end_ns} ns) — was not bracket-eligible within the --await-observed timeout: half a delta is \
                 not a delta, and a window whose after-bracket is ineligible the gate refuses. Refusing to \
                 exit before the post-window bracket the gate needs is observable and eligible"
            ));
        }
        std::thread::sleep(AWAIT_POLL_INTERVAL);
    }
}

/// Whether the gate's PRE-window before-bracket is eligible in EVERY rendezvous file at `begin_ns`, appending
/// each file's selected `sampled_at` + slack to `slack` (for the satisfied transcript). Subject files use
/// [`is_bracket_eligible`]; instrument files [`is_instrument_bracket_eligible`]. Short-circuits `false` on the
/// first file whose selected before-bracket is missing or ineligible.
fn select_all_before_eligible(cli: &Cli, begin_ns: u64, slack: &mut Vec<String>) -> bool {
    for facts in &cli.await_observed {
        match select_before_eligible(facts, begin_ns, is_bracket_eligible) {
            Some(sampled_at) => slack.push(format!(
                "{}: sampled_at={sampled_at} slack_ns={}",
                facts.display(),
                begin_ns - sampled_at
            )),
            None => return false,
        }
    }
    for facts in &cli.await_observed_instrument {
        match select_before_eligible(facts, begin_ns, is_instrument_bracket_eligible) {
            Some(sampled_at) => slack.push(format!(
                "{}: sampled_at={sampled_at} slack_ns={}",
                facts.display(),
                begin_ns - sampled_at
            )),
            None => return false,
        }
    }
    true
}

/// The END mirror of [`select_all_before_eligible`]: the gate's POST-window after-bracket eligible in every
/// file at `end_ns`. Slack here is `sampled_at − end_ns` (the after-bracket sits at or after the mark).
fn select_all_after_eligible(cli: &Cli, end_ns: u64, slack: &mut Vec<String>) -> bool {
    for facts in &cli.await_observed {
        match select_after_eligible(facts, end_ns, is_bracket_eligible) {
            Some(sampled_at) => slack.push(format!(
                "{}: sampled_at={sampled_at} slack_ns={}",
                facts.display(),
                sampled_at - end_ns
            )),
            None => return false,
        }
    }
    for facts in &cli.await_observed_instrument {
        match select_after_eligible(facts, end_ns, is_instrument_bracket_eligible) {
            Some(sampled_at) => slack.push(format!(
                "{}: sampled_at={sampled_at} slack_ns={}",
                facts.display(),
                sampled_at - end_ns
            )),
            None => return false,
        }
    }
    true
}

/// Select the gate's PRE-window bracket (last `sampled_at ≤ begin_ns`, via the shared [`fold_before_bracket`])
/// from `facts_path`, and return its `sampled_at` iff it EXISTS and `accept` admits it. `None` when no sample
/// is ≤ `begin_ns` yet, or the selected one is INELIGIBLE — the two cases the re-stamp loop keeps waiting on.
fn select_before_eligible(facts_path: &Path, begin_ns: u64, accept: impl Fn(&HostFacts) -> bool) -> Option<u64> {
    let selected = fold_series(facts_path, |sample, best| fold_before_bracket(sample, begin_ns, best))?;
    accept(&selected).then_some(selected.sampled_at_unix_ns)
}

/// The END mirror: the gate's POST-window after-bracket (first `sampled_at ≥ end_ns`, via [`fold_after_bracket`]).
fn select_after_eligible(facts_path: &Path, end_ns: u64, accept: impl Fn(&HostFacts) -> bool) -> Option<u64> {
    let selected = fold_series(facts_path, |sample, best| fold_after_bracket(sample, end_ns, best))?;
    accept(&selected).then_some(selected.sampled_at_unix_ns)
}

/// STREAM a facts file line by line (O(1) memory), folding each parseable sample into a running best via
/// `fold`. `--await-observed` is the collector's OWN host-facts series — the SAME `${key}.jsonl` the gate
/// streams (up to ~297 MiB — L3C-4 BUCKET 4), and this is re-read on every poll, so materializing it into a
/// `Vec<HostFacts>` would reintroduce the exact O(series) OOM the streaming gate removed. A missing/unreadable
/// file, or a partial/garbled line (a sample mid-append), is skipped; the caller's poll/deadline turns a
/// persistent absence into a decision. (Deliberately more tolerant than the gate's fail-closed-on-any-bad-line:
/// floor polls a file being APPENDED to, where a partial trailing line is normal, not a hole in a defect.)
fn fold_series(facts_path: &Path, fold: impl Fn(&HostFacts, &mut Option<HostFacts>)) -> Option<HostFacts> {
    use std::io::BufRead;
    let file = std::fs::File::open(facts_path).ok()?;
    let mut best: Option<HostFacts> = None;
    for line in std::io::BufReader::new(file).lines().map_while(Result::ok) {
        if let Ok(sample) = serde_json::from_str::<HostFacts>(line.trim()) {
            fold(&sample, &mut best);
        }
    }
    best
}

/// Poll one rendezvous file until it carries ≥1 sample the `accept` predicate admits, RE-READING the
/// (growing) file each poll. Returns `Ok(())` on the first admitted sample; a named, fail-closed `Err` at
/// the `deadline`. A partial trailing line (the collector appending concurrently) or a not-yet-created file
/// is not a failure — it is skipped and re-polled; only the deadline decides.
fn await_eligible_sample(
    facts_path: &Path,
    deadline: Instant,
    accept: impl Fn(&HostFacts) -> bool,
    when: &str,
) -> Result<(), String> {
    loop {
        if scan_for_eligible(facts_path, &accept) {
            return Ok(());
        }
        if Instant::now() >= deadline {
            return Err(format!(
                "no bracket-eligible sample appeared in the rendezvous file {} before the window {when} \
                 within the --await-observed timeout: the host-facts collector never observed this cell as \
                 bracket-eligible (pod slice, and for the subject its sandbox identity, zero restarts and \
                 container cgroup, all present at once). Refusing to proceed — a measured window that opens \
                 before an eligible sample is exactly the container-cgroup pre-window race this removes",
                facts_path.display()
            ));
        }
        std::thread::sleep(AWAIT_POLL_INTERVAL);
    }
}

/// Whether the current contents of `facts_path` hold any sample `accept` admits, STREAMING the file line by
/// line (design L3C-4 BUCKET 1, F3 — O(1) memory, matching bucket 4's direction). `read_to_string` would
/// allocate the WHOLE file, and a long gVisor backoff sweep's series is measured in tens of MB; the END
/// await re-polls, so a whole-file allocation per poll is the exact O(file) anti-pattern bucket 4 removes.
///
/// A missing/unreadable file reads as "not yet" (`false`) — the collector may not have created it — and an
/// unparseable line (a sample mid-append, or a read error mid-stream) is skipped; the caller's deadline
/// turns a persistent absence into the fail-closed refusal. `.any()` short-circuits on the first admitted
/// sample, so a satisfied poll stops reading at that line.
fn scan_for_eligible(facts_path: &Path, accept: &impl Fn(&HostFacts) -> bool) -> bool {
    use std::io::BufRead;
    let Ok(file) = std::fs::File::open(facts_path) else {
        return false;
    };
    std::io::BufReader::new(file)
        .lines()
        .map_while(Result::ok)
        .filter_map(|line| serde_json::from_str::<HostFacts>(line.trim()).ok())
        .any(|sample| accept(&sample))
}

/// Sweep the grid with the window STAMPED around it: `.sweep-begin` immediately before the first offered
/// rate and `.sweep-end` immediately after the last.
///
/// The brackets are TIGHT around [`run_probe`] and nothing else — probe construction (spawning the echo /
/// node child, the accept handshake, the session handshake) happens BEFORE the begin mark, so its CPU and
/// its throttled periods fall OUTSIDE the window the gate authenticates. That is the whole point of D3:
/// **pod creation is not measurement start**, and neither is probe construction.
///
/// The OBSERVED RENDEZVOUS (design L3C-4 BUCKET 1, with the BEGIN-RENDEZVOUS BRACKET RACE fix) brackets the
/// marks. `await_rendezvous_begin` (phase 1) blocks before `.sweep-begin` until the collector has observed an
/// eligible sample EXISTS; `stamp_window(Begin)` opens the window; `verify_rendezvous_begin` (phase 2) then
/// re-reads the real mark mtime and RE-STAMPS until the sample the gate will actually BRACKET (last ≤ mtime)
/// is eligible — closing the cross-clock race where an eligible sample lands just after the coarse filesystem
/// mtime. After the sweep, `stamp_window(End)` closes the window and `verify_rendezvous_end` blocks until the
/// gate's after-bracket (first ≥ mtime) is eligible too. All no-ops unless `--await-observed` was passed, so
/// every non-L3.C invocation is byte-identical. Phases 1+2 share ONE `--await-observed-timeout` via `started`.
fn swept_run(
    cli: &Cli,
    probe: &mut impl conclave_bench::harness::Probe,
    rates: &[u64],
    n: u64,
    provenance: Provenance,
) -> Result<(conclave_bench::drift::RunArtifact, Vec<String>), String> {
    bracketed(cli, || run_probe(probe, rates, n, cli.warmup, provenance))
}

/// [`swept_run`] for a PIPELINED probe (L4.1b / DEBT-16): the same window brackets and the same
/// rendezvous, around [`run_pipelined_probe`] instead of [`run_probe`]. The two engines emit the same
/// artifact + machine lines, so everything downstream of the sweep is unchanged.
fn swept_run_pipelined(
    cli: &Cli,
    probe: &mut impl conclave_bench::pipelined::PipelinedProbe,
    rates: &[u64],
    n: u64,
    provenance: Provenance,
) -> Result<(conclave_bench::drift::RunArtifact, Vec<String>), String> {
    bracketed(cli, || run_pipelined_probe(probe, rates, n, cli.warmup, provenance))
}

/// Run `sweep` inside the MEASURED WINDOW's marks + the observed rendezvous. Factored out so both
/// engines share ONE bracketing implementation — the marks and the rendezvous are properties of the
/// CELL, not of which engine measured it.
fn bracketed<T>(cli: &Cli, sweep: impl FnOnce() -> T) -> Result<T, String> {
    let started = Instant::now();
    await_rendezvous_begin(cli, started)?;
    stamp_window(cli, WindowMark::Begin)?;
    verify_rendezvous_begin(cli, started)?;
    let swept = sweep();
    stamp_window(cli, WindowMark::End)?;
    verify_rendezvous_end(cli)?;
    Ok(swept)
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();

    let cli = match Cli::parse(&args) {
        Ok(cli) => cli,
        Err(message) => {
            eprintln!("floor: {message}");
            eprintln!(
                "usage: floor --probe <ring|framed|log|tcp|session|repl|udp|fdatasync|shm|cadence> --out <path> \
                 --n <N> [--warmup <N>] [--rates <r1,r2,…>] [--read-timeout <secs>] [--idle <spin|backoff>] \
                 [--listen <port>] [--listen-addr <ip>] [--peer <ip:port>] [--follower-peer <ip:port>] \
                 [--listen-timeout <secs>] \
                 [--mark-window <dir>] [--await-observed <facts-file>]... \
                 [--await-observed-instrument <facts-file>]... [--await-observed-timeout <secs>] \
                 [--duration <secs>] [--scratch-dir <path>] [--env-root <dir>] \
                 --env-note <s> --run <id>"
            );
            return ExitCode::FAILURE;
        }
    };

    // The PRE-sweep kernel reading. Taken BEFORE any probe is constructed, so the `cpu.stat` delta
    // spans everything the measurement did — and taken from the KERNEL, never from a flag the operator
    // typed (the whole point: a number that cannot prove where it ran is a label, not evidence).
    let pre = env::capture(&cli.env_root);

    let provenance = Provenance {
        harness: HARNESS_NAME.to_string(),
        environment: format!("{} / {} {}", cli.env_note, std::env::consts::OS, std::env::consts::ARCH),
        run: cli.run.clone(),
        // Stamped after the run, when the POST reading exists (see `env::facts`). `floor` ALWAYS stamps
        // a facts object — even one whose every field is null (the dev box, where the kernel exposes no
        // cgroup at all). "The capture ran and found nothing" is a different fact from "no capture ran",
        // which is what an artifact predating this slice records, and `l3c-verify` refuses both.
        env_facts: None,
        instrument_env_facts: None,
    };

    if cli.probe == CADENCE_PROBE {
        return run_cadence(&cli, &pre, provenance);
    }

    // Every SWEEP probe needs the per-rate sample ceiling; `Cli::parse` already required it, so this
    // cannot fail — but it is checked, never `unwrap`ed.
    let Some(n) = cli.n else {
        eprintln!("floor: --n <N> is required");
        return ExitCode::FAILURE;
    };

    // Dispatch to the requested floor probe with its concrete type and offered-rate grid.
    // Each arm monomorphizes the generic `run_probe` for its probe — no trait object.
    // An unknown probe is a hard error, not a silent no-op.
    //
    // `grid(cli, committed)` is the probe's COMMITTED grid unless `--rates` replaced it. Absent the
    // flag every sweep is byte-identical to before it existed — which is what keeps the committed D10
    // baselines, and every `just ci` diff against them, meaning what they meant.
    let swept = match cli.probe.as_str() {
        "ring" => {
            let rates = grid(&cli, RING_OFFERED_RATES_OPS_PER_SEC);
            let mut probe = RingProbe::new();
            swept_run(&cli, &mut probe, rates, n, provenance)
        }
        "framed" => {
            // The L1 product-code probe: a framed round-trip through the commit-latch ring
            // (SPEC §12 L1). Thread-based like `ring` (no separate binary, no scratch dir);
            // construction is infallible.
            let rates = grid(&cli, FRAMED_OFFERED_RATES_OPS_PER_SEC);
            let mut probe = FramedRingProbe::new();
            swept_run(&cli, &mut probe, rates, n, provenance)
        }
        "log" => {
            // The L2 product-code probe: a log/apply/respond round-trip through the node composition
            // root (SPEC §12 L2). The `--idle` flag injects the node's idle strategy — `spin`
            // (BusySpin) records the committed gated baseline (regime-matched to framed's spinning
            // echo), `backoff` records the disclosed non-gating Backoff sweep for ENVELOPE.md.
            let idle = match idle_strategy(&cli.idle) {
                Ok(idle) => idle,
                Err(message) => {
                    eprintln!("floor: {message}");
                    return ExitCode::FAILURE;
                }
            };
            let rates = grid(&cli, LOG_OFFERED_RATES_OPS_PER_SEC);
            // Size the retained (never-wrapping) log to the WHOLE workload (Step-1.5): the sweep
            // fires millions of round-trips, each a 24-byte append, so the log must hold every one.
            let log_capacity = log_capacity_for_sweep(rates, n, cli.warmup);
            let mut probe = LogApplyProbe::with_log_capacity_and_idle(log_capacity, idle);
            swept_run(&cli, &mut probe, rates, n, provenance)
        }
        "udp" => {
            let rates = grid(&cli, UDP_OFFERED_RATES_OPS_PER_SEC);
            let mut probe = match UdpProbe::new() {
                Ok(probe) => probe,
                Err(error) => {
                    eprintln!("floor: failed to create the udp-loopback probe: {error}");
                    return ExitCode::FAILURE;
                }
            };
            swept_run(&cli, &mut probe, rates, n, provenance)
        }
        "fdatasync" => {
            // `--scratch-dir` overrides the probe's durable default (`/var/tmp`); absent it,
            // `new()` uses that default (single source of truth in the probe, not duplicated
            // here). The dir MUST be block-backed storage — a tmpfs makes fdatasync a no-op.
            let rates = grid(&cli, FDATASYNC_OFFERED_RATES_OPS_PER_SEC);
            let created = match &cli.scratch_dir {
                Some(dir) => FdatasyncProbe::new_in(dir),
                None => FdatasyncProbe::new(),
            };
            let mut probe = match created {
                Ok(probe) => probe,
                Err(error) => {
                    eprintln!("floor: failed to create the fdatasync durable-write probe: {error}");
                    return ExitCode::FAILURE;
                }
            };
            swept_run(&cli, &mut probe, rates, n, provenance)
        }
        "shm" => {
            // The shm arm does NOT read `--scratch-dir` (the region lives in the system temp
            // dir; tmpfs backing is correct for a shared-memory floor — no durability is
            // measured). Constructing it spawns the real `shm-echo` child and completes the
            // ready handshake; a missing binary or a failed map is a hard error (no stub).
            let rates = grid(&cli, SHM_OFFERED_RATES_OPS_PER_SEC);
            let mut probe = match ShmProbe::new() {
                Ok(probe) => probe,
                Err(error) => {
                    eprintln!("floor: failed to create the shm-ipc probe: {error}");
                    return ExitCode::FAILURE;
                }
            };
            swept_run(&cli, &mut probe, rates, n, provenance)
        }
        "tcp" => {
            // The L3.0 client↔node transport floor (SPEC §12 L3.0, §8 D5 = TCP), in one of TWO
            // geometries:
            //
            //  * DEFAULT (no `--peer`) — resolve and spawn the real `tcp-echo` child PROCESS, bind the
            //    driver's loopback listener, complete the bounded accept handshake. The topology the
            //    committed `tcp-loopback-rt` baseline was recorded through; byte-identical.
            //  * `--peer <addr>` — connect OUT to a `tcp-echo --listen` peer in ANOTHER POD: the
            //    `tcp-pod2pod-rt` FLOOR the two-pod session LAYER stands on (D7/D8). *Renaming a layer
            //    cell is not running a floor cell.*
            //
            // A missing binary, a peer that never arrives, or a refused connect is a hard error in both
            // (no stub). It reads no `--scratch-dir`/`--idle` (TCP has no backing file and no injected
            // idle strategy).
            let rates = grid(&cli, TCP_OFFERED_RATES_OPS_PER_SEC);
            let deadline = read_timeout(&cli, TCP_DEFAULT_READ_TIMEOUT);
            let created = match cli.peer {
                Some(peer) => TcpProbe::connect_to_peer(peer, deadline, cli.listen_timeout),
                None => TcpProbe::with_read_timeout(deadline),
            };
            let mut probe = match created {
                Ok(probe) => probe,
                Err(error) => {
                    eprintln!("floor: failed to create the tcp transport-floor probe: {error}");
                    return ExitCode::FAILURE;
                }
            };
            swept_run(&cli, &mut probe, rates, n, provenance)
        }
        "session" => {
            // The L3.1a thin-client command layer (SPEC §12 L3.1a), in one of THREE topologies:
            //
            //  * DEFAULT (no `--listen`) — spawn the real `conclave-node` child PROCESS on an ephemeral
            //    loopback port, exactly as today. This is the topology the committed `session-tcp-rt`
            //    baseline was recorded through, so it must stay byte-identical.
            //  * `--listen <port>` — bind a KNOWN port on the DEFAULT loopback address, ANNOUNCE it, and
            //    await a node somebody ELSE started. Same measured (loopback) path, so the same metric.
            //  * `--listen <port> --listen-addr <pod IP>` — the same, on a ROUTABLE address, so the node
            //    can reach it FROM ANOTHER POD (D7: M9 killed the two-container geometry under gVisor —
            //    driver and node in one runsc pod share ONE unlimited sandbox scope under ONE quota). The
            //    round-trip then crosses a CNI/veth hop, so it is recorded under `session-pod2pod-rt` —
            //    DERIVED from the bind address, never from a flag the operator could forget.
            //
            // A missing binary, a node that never connects, or a rejected handshake is a hard error in
            // all three (no stub, and never an unmeasured cell reported as a run).
            let rates = grid(&cli, SESSION_TCP_OFFERED_RATES_OPS_PER_SEC);
            let deadline = read_timeout(&cli, SESSION_DEFAULT_READ_TIMEOUT);
            let created = match cli.listen {
                Some(port) => match SessionTcpListener::bind(cli.listen_addr, port) {
                    Ok(listener) => {
                        // The rendezvous line, printed BEFORE the wait: an ephemeral port the node pod
                        // cannot otherwise discover. Stdout is this binary's DATA channel.
                        println!("LISTEN addr={}", listener.local_addr());
                        listener.await_external_node(cli.listen_timeout, deadline)
                    }
                    Err(error) => Err(error),
                },
                None => {
                    // The child's non-wrapping log is sized to the WHOLE sweep workload (L2 lineage) so
                    // it never wedges. In listen mode there is no child to size — the node pod passes its
                    // own `--log-capacity`.
                    let log_capacity = session_log_capacity_for_sweep(rates, n, cli.warmup);
                    match cli.follower_peer {
                        // L4.1b CELL 2: the same DEFAULT spawn path, with the child composing a
                        // `LeaderNode` that replicates to box B while it serves this client. The metric
                        // is DERIVED from the peer identity the child authenticated, so a cell that
                        // never replicated cannot wear the replication label.
                        Some(peer) => {
                            SessionTcpProbe::spawning_leader(log_capacity, deadline, peer, cli.listen_timeout)
                        }
                        None => SessionTcpProbe::spawning_node(log_capacity, deadline),
                    }
                }
            };
            let mut probe = match created {
                Ok(probe) => probe,
                Err(error) => {
                    eprintln!("floor: failed to create the session-tcp probe: {error}");
                    return ExitCode::FAILURE;
                }
            };
            let swept = swept_run(&cli, &mut probe, rates, n, provenance);
            // CELL 2 ONLY: reap the leader child and RELAY its exit report. A child whose follower link
            // died mid-sweep, or whose follower never acked, exits non-zero — the product behaved
            // correctly (D17: a dead follower never closes the client connection; from L5.0 a 2-member
            // cluster that lost it also stops ANSWERING until a majority returns) but the cell's
            // replication LABEL would be false, so the run is refused here rather than published. A no-op
            // for every other geometry.
            match probe.finish_leader_child() {
                Ok(()) => swept,
                Err(message) => Err(message),
            }
        }
        "repl" => {
            // The L4.1 REPLICATION-LEG rig (SPEC §12 L4, design §F1) — the first PIPELINED probe: a
            // `Log` + a `FollowerLink` driven through the decoupled `offer`/`poll_completions` engine,
            // measuring `append -> D18 stream -> follower splice/apply -> ack -> leader consume`.
            //
            // `--peer <ip:port>` is REQUIRED: the replication leg needs a real `conclave-follower` peer
            // to stream to, and there is no local spawn path (unlike `tcp`/`session`, whose loopback
            // floors the committed baselines were recorded through). The $0 chain proof points `--peer`
            // at a loopback follower and records the LOOPBACK metric.
            //
            // `--rates` is REQUIRED too, and that is measure-first, not a nicety: this layer has NO
            // committed grid (Commit B measures it), so any default here would be a guessed sweep
            // parameter dressed as a recorded one. The launcher passes the smoke's measured band.
            let Some(peer) = cli.peer else {
                eprintln!(
                    "floor: --probe repl requires --peer <ip:port> (the `conclave-follower` box-B peer to \
                     replicate to); there is no local spawn path for the replication leg"
                );
                return ExitCode::FAILURE;
            };
            let Some(rates) = cli.rates.as_deref() else {
                eprintln!(
                    "floor: --probe repl requires --rates <r1,r2,…>: the replication leg has NO committed \
                     offered-rate grid yet (Commit B measures it), and a default grid would be a guess \
                     published as a measurement parameter"
                );
                return ExitCode::FAILURE;
            };
            // Both ends must hold the WHOLE sweep: the log never wraps and `LogFull` is terminal. This
            // number is also what the cross-process oracle holds box B's ANNOUNCED capacity against,
            // BEFORE any measurement (design §3 — a shell agreement between two `--log-capacity` flags
            // is rule 7's exact gap).
            let required = repl_log_capacity_for_sweep(rates, n, cli.warmup);
            let mut probe = match ReplAckProbe::connect_to_peer(peer, required, cli.listen_timeout) {
                Ok(probe) => probe,
                Err(error) => {
                    eprintln!("floor: failed to create the repl replication-leg probe: {error}");
                    return ExitCode::FAILURE;
                }
            };
            swept_run_pipelined(&cli, &mut probe, rates, n, provenance)
        }
        other => {
            eprintln!(
                "floor: unknown probe {other:?} (floor provides `ring`, `framed`, `log`, `tcp`, `session`, `repl`, `udp`, `fdatasync`, `shm`, and `cadence`)"
            );
            return ExitCode::FAILURE;
        }
    };

    // A window that could not be stamped is a cell nothing can authenticate — fail NOW, before the
    // artifact is written, rather than publishing a number the gate must refuse.
    let (mut artifact, lines) = match swept {
        Ok(swept) => swept,
        Err(message) => {
            eprintln!("floor: {message}");
            return ExitCode::FAILURE;
        }
    };

    // The POST-sweep kernel reading, and the DELTA it closes: what the kernel says the measurement
    // actually ran under. Stamped into the artifact, never into the arithmetic — the differ must never
    // read provenance.
    // WHOSE CGROUP IS THIS? In `--listen` mode `floor` is the PACER of a two-container cell: the quota
    // under test is on the `conclave-node` container and this process sits in its own generous cgroup (that
    // separation IS the M1 fix). So what it just read from `/sys/fs/cgroup` is the INSTRUMENT's quota and
    // the INSTRUMENT's throttle counters — NOT the subject's, whatever the cell is labelled. Recording it
    // as the subject's would make every session cell's cross-check compare the driver's container against
    // the node's host facts and report a DIVERGENCE that our own docs read as a gVisor finding. It is not a
    // finding. It is a different container. The SUBJECT captures its own facts (`conclave-node --env-out`).
    let facts = Some(env::facts(&pre, &env::capture(&cli.env_root)));
    if cli.listen.is_some() {
        artifact.provenance.instrument_env_facts = facts;
    } else {
        artifact.provenance.env_facts = facts;
    }

    for line in &lines {
        println!("{line}");
    }
    println!(
        "SUMMARY metric={} valid={} points={} max_throughput_ops_per_sec={}",
        artifact.metric,
        artifact.valid,
        artifact.curve.len(),
        artifact.max_throughput_ops_per_sec
    );
    // D17's memory observable. Captured, serialized — and, until now, INVISIBLE: nothing printed it, so
    // "the runtime stays memory-bounded under overload" was a claim nobody could read off a run. A new
    // machine line (strictly after SUMMARY, which stays the parsed contract).
    println!("{}", memory_line(whose_facts(&artifact.provenance)));

    // Additive operator display: the same recorded curve, auto-scaled through the tested
    // `fmt_ns`. Strictly after the machine lines above — which stay the parsed contract.
    for line in render_curve_table(&artifact.curve) {
        println!("{line}");
    }

    // ★ THE ARTIFACT IS WRITTEN EVEN WHEN THE RUN IS INVALID — and that ORDERING is load-bearing. ★ The
    // write happens BEFORE the validity branch below, exactly as in `run_cadence`, and for the same two
    // reasons: an invalid run's artifact is written so it can be ARCHIVED as a record that the cell ran
    // (`valid:false` + an empty curve — WHICH offered rates could not be held, and the rate actually
    // achieved, are on floor's STDOUT `RUN INVALID …` lines, which the campaign runner archives as the pod
    // log, NOT in the artifact itself), and `l3c-verify` refuses such a cell by its `valid` FIELD rather than
    // by the file's ABSENCE — a refusal it could not make if there were nothing to read. It also means the
    // `--mark-window` marks (stamped in `swept_run`, unconditionally) and this artifact are always both
    // present, so a cell that failed to sustain still produces a bracketed, auditable record.
    //
    // The consequence for CALLERS: a test that needs a `valid:true` cell CANNOT get one merely by ignoring
    // the exit code — it must offer a rate the box can actually sustain. That is why every gate-fed `floor`
    // spawn in `bench/tests/` pins `--rates` (see `floor_ring_probe.rs::PIPELINE_RATES`).
    if let Err(message) = write_json(&cli.out, &artifact) {
        eprintln!("floor: failed to write artifact to {}: {message}", cli.out.display());
        return ExitCode::FAILURE;
    }

    // Exit code is DERIVED from whether the run recorded a usable floor.
    if artifact.valid {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}

/// The facts of whichever cgroup this process actually ran in — the subject's on a single-container cell,
/// the instrument's when `--listen` made it the pacer of a two-container one.
fn whose_facts(provenance: &Provenance) -> Option<&conclave_bench::drift::EnvFacts> {
    provenance
        .env_facts
        .as_ref()
        .or(provenance.instrument_env_facts.as_ref())
}

/// The `MEMORY …` machine line — **D17's memory observable**, and the reason `memory.peak` is captured.
///
/// "The runtime bends but never breaks under load" includes *no unbounded memory*, and that was an
/// assertion until the kernel's own high-water mark was read back. A peak means nothing without the limit
/// it did not reach, so both are printed.
///
/// `null` is an honest answer, not a hole: no cgroup at all (the dev box), or **a gVisor cell — gVisor's
/// cgroupfs is v1-only even on a v2 host, so `memory.peak` does not exist there.** The gate says so
/// explicitly; see `l3c-verify`.
fn memory_line(facts: Option<&conclave_bench::drift::EnvFacts>) -> String {
    let (peak, max) = match facts {
        Some(facts) => (facts.memory_peak_bytes, facts.memory_max.clone()),
        None => (None, None),
    };
    format!(
        "MEMORY peak_bytes={} max={}",
        peak.map_or_else(|| "null".to_string(), |bytes| bytes.to_string()),
        max.unwrap_or_else(|| "null".to_string())
    )
}

/// The offered-rate grid this run sweeps: the probe's COMMITTED grid, or the `--rates` override.
///
/// The default is the co-equal oracle of the L3.C instrument work: absent `--rates`, every probe sweeps
/// exactly what it swept before the flag existed, so every committed D10 baseline still means what it
/// meant. The override exists because under a 0.5-CPU quota every point of a committed high-rate grid is
/// unsustainable — the cell would mark every rate `RUN INVALID`, publish an EMPTY curve, and measure
/// nothing at all (M2).
fn grid<'a>(cli: &'a Cli, committed: &'a [u64]) -> &'a [u64] {
    cli.rates.as_deref().unwrap_or(committed)
}

/// The client read deadline this run uses: the probe's committed default (the value ITS baseline was
/// recorded under), or the `--read-timeout` override (M3 — a >1 s CFS-throttle stall must not become a
/// lost sample that voids the whole rate).
fn read_timeout(cli: &Cli, committed_default: Duration) -> Duration {
    cli.read_timeout.unwrap_or(committed_default)
}

/// The idle strategy `--idle` names, fail-closed on anything else: a cell that asked for `backoff`,
/// silently got BusySpin, and published a plausible curve is a result manufactured by the instrument.
fn idle_strategy(idle: &str) -> Result<IdleStrategy, String> {
    match idle {
        "spin" => Ok(IdleStrategy::BusySpin),
        IDLE_BACKOFF => Ok(IdleStrategy::backoff()),
        other => Err(format!("unknown --idle {other:?} (accepts `spin` or `backoff`)")),
    }
}

/// The `cadence` arm (DEBT-7): time the node's IDLE duty loop under this cell's quota and write the
/// `cycle_cost` artifact. It sweeps no offered rates and records no latency curve — inventing
/// percentiles for a loop that answered no request would be a fabricated figure (D3) — so it writes its
/// OWN artifact schema, carrying the same kernel-read [`Provenance`] every cell must prove itself with.
fn run_cadence(cli: &Cli, pre: &env::EnvSnapshot, mut provenance: Provenance) -> ExitCode {
    let Some(duration) = cli.duration else {
        eprintln!("floor: --duration <secs> is required by --probe cadence");
        return ExitCode::FAILURE;
    };
    if duration == 0 {
        eprintln!("floor: --duration must be at least 1 second");
        return ExitCode::FAILURE;
    }
    let idle = match idle_strategy(&cli.idle) {
        Ok(idle) => idle,
        Err(message) => {
            eprintln!("floor: {message}");
            return ExitCode::FAILURE;
        }
    };

    // The OBSERVED RENDEZVOUS (design L3C-4 BUCKET 1, with the BEGIN-RENDEZVOUS BRACKET RACE fix). Phase 1
    // waits BEFORE the window opens until an eligible sample of this cell EXISTS; no-op without
    // `--await-observed`. Phases 1+2 share one `--await-observed-timeout` via `started`.
    let started = Instant::now();
    if let Err(message) = await_rendezvous_begin(cli, started) {
        eprintln!("floor: {message}");
        return ExitCode::FAILURE;
    }
    // The MEASURED WINDOW, stamped host-side (D3) — tight around the duty-loop observation and nothing
    // else. A cadence cell's window is the one DEBT-7's coefficient is divided by, so it is exactly the
    // window the host's counter delta must bracket.
    if let Err(message) = stamp_window(cli, WindowMark::Begin) {
        eprintln!("floor: {message}");
        return ExitCode::FAILURE;
    }
    // Phase 2 — re-read the real `.sweep-begin` mtime and RE-STAMP until the sample the gate will BRACKET
    // (last ≤ mtime) is eligible, closing the cross-clock race an existence check alone cannot. Each
    // re-touch precedes the duty loop, so the begin mtime stays the last pre-sweep touch.
    if let Err(message) = verify_rendezvous_begin(cli, started) {
        eprintln!("floor: {message}");
        return ExitCode::FAILURE;
    }
    let report = match measure_idle_cadence(idle, Duration::from_secs(duration)) {
        Ok(report) => report,
        Err(error) => {
            eprintln!("floor: the idle-cadence probe failed: {error}");
            return ExitCode::FAILURE;
        }
    };
    if let Err(message) = stamp_window(cli, WindowMark::End) {
        eprintln!("floor: {message}");
        return ExitCode::FAILURE;
    }
    // The SYMMETRIC END rendezvous — blocks until the gate's after-bracket (FIRST sample ≥ the `.sweep-end`
    // mtime) is eligible, so the gate's POST bracket is observable by construction. No-op without
    // `--await-observed`.
    if let Err(message) = verify_rendezvous_end(cli) {
        eprintln!("floor: {message}");
        return ExitCode::FAILURE;
    }
    let facts = env::facts(pre, &env::capture(&cli.env_root));
    // The SECOND WITNESS: the kernel's own account of the same window (`cpu.stat`'s `usage_usec`), so the
    // self-witnessed `cycle_cost_ns` is not the only thing standing behind DEBT-7's number.
    let witness = kernel_witness(&report, facts.cpu_stat_delta);
    provenance.env_facts = Some(facts);

    let artifact = CadenceArtifact {
        schema_version: 1,
        metric: CADENCE_METRIC.to_string(),
        valid: report.valid,
        invalid_reason: report.invalid_reason.clone(),
        idle: cli.idle.clone(),
        requested_duration_secs: duration,
        wall_ns: report.wall_ns,
        clock_reads: report.clock_reads,
        clock_refresh_cycles: CLOCK_REFRESH_CYCLES,
        iterations: report.iterations,
        iterations_per_sec: report.iterations_per_sec,
        cycle_cost_ns: report.cycle_cost_ns,
        max_read_gap_ns: report.max_read_gap_ns,
        cpu_cycle_cost_ns: witness.cpu_cycle_cost_ns,
        identity_residual_ns: witness.identity_residual_ns,
        identity_closes: witness.identity_closes,
        provenance,
    };
    println!("{}", cadence_line(&artifact));
    // D17's memory observable (see `memory_line`). The cadence probe runs in the SUBJECT's container, so
    // its facts are the subject's.
    println!("{}", memory_line(artifact.provenance.env_facts.as_ref()));

    // WHICH REGIME PRODUCED THESE NUMBERS. Two of them are SPIN-cell instruments, and read off a backoff
    // cell they manufacture findings out of the intended idle strategy — so the probe says so beside them
    // rather than leaving it to a docstring nobody reads next to the artifact:
    //  * `max_read_gap_ns` — under spin a cadence window is ~372 µs, so a ~50 ms throttle stall dominates
    //    it and it measures the worst-case detection slack hypothesis (c) asks about. Under BACKOFF the
    //    park ladder makes one window ~1.02 SECONDS, so it measures THE LADDER; a reader taking it at face
    //    value would record a catastrophic detection slack that is entirely by design.
    //  * the conservation identity — `wall ≈ cpu + throttled` can only close where voluntary park is zero.
    if artifact.idle == IDLE_BACKOFF {
        println!(
            "REGIME backoff: max_read_gap_ns={} is THE PARK LADDER, not a stall — the Backoff ladder parks \
             up to 1 ms per idle call, so ONE {}-cycle cadence window is ~1 SECOND. It is NOT the \
             hypothesis-(c) detection slack (that is the SPIN cell's number), and the identity residual \
             below is the INTENDED park, large and correct. Both are spin-cell instruments.",
            artifact.max_read_gap_ns, artifact.clock_refresh_cycles
        );
    }

    // The conservation law, DISCLOSED — and LOUD when it does not close. A residual is a FINDING, never an
    // authenticity failure: under gVisor the Sentry burns CPU on our behalf, so the identity is EXPECTED
    // not to close, and that non-closure is itself hypothesis-(b) evidence. Refusing on it would discard
    // the anomaly the pod run exists to find. (A BACKOFF cell's residual is the INTENDED park — large,
    // correct, expected. Interpreting the residual is the operator's job.)
    if let (Some(residual), Some(closes)) = (artifact.identity_residual_ns, artifact.identity_closes) {
        println!(
            "IDENTITY-RESIDUAL metric={} idle={} wall_ns={} residual_ns={residual} closes={closes}",
            artifact.metric, artifact.idle, artifact.wall_ns
        );
        if !closes {
            println!(
                "IDENTITY-RESIDUAL DOES NOT CLOSE: {residual} ns of the {} ns window is UNACCOUNTED \
                 (wall - cpu - throttled). For a spin cell that is time the box took and did not account \
                 for — vCPU steal, preemption, or a sandbox burning CPU on our behalf. Disclosed, never \
                 gated: `we don't know where the time went` is a finding, not a failure.",
                artifact.wall_ns
            );
        }
    }

    // The artifact is written EVEN when invalid — it is the evidence of what went wrong, and
    // `l3c-verify` refuses it by its own `valid` field rather than by its absence.
    if let Err(message) = write_json(&cli.out, &artifact) {
        eprintln!("floor: failed to write artifact to {}: {message}", cli.out.display());
        return ExitCode::FAILURE;
    }

    // Exit code is DERIVED from whether the run measured what it was asked to (the sweep arm's rule,
    // applied to the cadence artifact's own validity).
    if artifact.valid {
        ExitCode::SUCCESS
    } else {
        eprintln!(
            "floor: the cadence run is INVALID: {}",
            artifact.invalid_reason.as_deref().unwrap_or("(no reason recorded)")
        );
        ExitCode::FAILURE
    }
}

/// The `CADENCE …` machine line (this probe's parsed contract, the `RUN VALID …` analogue). The
/// kernel-derived cost is printed as `null` when the kernel exposed no `cpu.stat` — never as `0`, which
/// would read as "this loop consumed no CPU per iteration".
fn cadence_line(artifact: &CadenceArtifact) -> String {
    let cpu_cycle_cost = match artifact.cpu_cycle_cost_ns {
        Some(cost) => cost.to_string(),
        None => "null".to_string(),
    };
    let cycle_cost = match artifact.cycle_cost_ns {
        Some(cost) => cost.to_string(),
        None => "null".to_string(),
    };
    format!(
        "CADENCE metric={} valid={} idle={} wall_ns={} clock_reads={} clock_refresh_cycles={} iterations={} \
         iterations_per_sec={} cycle_cost_ns={cycle_cost} max_read_gap_ns={} cpu_cycle_cost_ns={cpu_cycle_cost}",
        artifact.metric,
        artifact.valid,
        artifact.idle,
        artifact.wall_ns,
        artifact.clock_reads,
        artifact.clock_refresh_cycles,
        artifact.iterations,
        artifact.iterations_per_sec,
        artifact.max_read_gap_ns
    )
}

/// The `cadence` probe's artifact (DEBT-7's evidence). A DIFFERENT schema from
/// [`RunArtifact`](conclave_bench::drift::RunArtifact) on
/// purpose: this run has no offered-rate curve and no tail percentiles, and dressing it up as one — with
/// invented percentiles — would be exactly the fabricated figure D3 forbids. It carries the same
/// kernel-read provenance, so `l3c-verify`'s discipline (an absent fact is a mismatch) applies to it too.
#[derive(serde::Serialize)]
struct CadenceArtifact {
    /// Artifact schema version.
    schema_version: u32,
    /// The metric id (`node-cadence-idle`).
    metric: String,
    /// Whether this run may be published: it completed at least one cadence window AND really ran the
    /// window it was asked for. The second clause is what makes the M7 self-truncation trap fail-closed:
    /// a truncated run's `cycle_cost_ns` is IDENTICAL to a healthy cell's (the rate divides by real
    /// elapsed time), so this field is the only thing between us and publishing half a window as a whole
    /// one. `l3c-verify` refuses a cell whose `valid` is false.
    valid: bool,
    /// Names WHICH validity condition failed. A bare `false` read a year from now is a mystery.
    invalid_reason: Option<String>,
    /// The idle strategy the duty loop ran under (`spin` | `backoff`) — the variable under test.
    idle: String,
    /// The idle window the operator asked for, in seconds.
    requested_duration_secs: u64,
    /// The wall-clock nanoseconds the loop ACTUALLY ran (the divisor of every rate below).
    wall_ns: u64,
    /// Real clock reads the duty loop performed — the raw observable.
    clock_reads: u64,
    /// The liveness cadence: duty cycles per clock read. The factor that turns reads into iterations,
    /// recorded so the number is self-describing even if the constant later moves.
    clock_refresh_cycles: u64,
    /// Duty-loop iterations (`clock_reads × clock_refresh_cycles`).
    iterations: u64,
    /// Duty-loop iterations per WALL-second.
    iterations_per_sec: u64,
    /// Nanoseconds per duty-loop iteration, from the probe's OWN wall clock — DEBT-7's `cycle_cost`.
    /// `null` when the iteration rate rounds to zero (the run is then INVALID). NEVER `0`: "one iteration
    /// costs zero nanoseconds" is a fabricated number, and `absent ≠ null ≠ 0` on evidence.
    cycle_cost_ns: Option<u64>,
    /// The LARGEST gap between two consecutive clock reads — the WORST-CASE liveness detection slack, which
    /// is what hypothesis (c) actually asks. The AVERAGE gap is the wrong statistic: under a CFS quota one
    /// ~50 ms throttle stall is ~68× the mean, and averaging hides precisely the excursion in question.
    ///
    /// **A SPIN-CELL INSTRUMENT.** Under `backoff` the park ladder makes one cadence window ~1.02 SECONDS,
    /// so this measures THE LADDER, not any stall — see the `REGIME` line the probe prints beside it.
    max_read_gap_ns: u64,
    /// The SECOND WITNESS: nanoseconds per iteration as the KERNEL accounted them (`Δusage_usec × 1000 /
    /// iterations`). Always PRESENT as a key, `null` when the kernel exposed no `cpu.stat` — an absent key
    /// and a captured-and-empty fact are different things, and a reader must be able to tell them apart.
    /// Never `0`, which would read as "this loop consumed no CPU per iteration".
    cpu_cycle_cost_ns: Option<u64>,
    /// The conservation law's residual: `wall_ns − cpu_ns − throttled_ns`. Where did the time go?
    identity_residual_ns: Option<i64>,
    /// Whether `wall ≈ cpu + throttled` CLOSES. DISCLOSED, never gated: under gVisor the Sentry burns CPU
    /// on our behalf and the identity is EXPECTED not to close — that non-closure is itself the evidence.
    identity_closes: Option<bool>,
    /// Where/how/which run produced this — including the environment facts read FROM THE KERNEL.
    provenance: Provenance,
}

/// Serialize an artifact as pretty JSON (readable git diffs for the committed baseline) with a
/// trailing newline. Generic over the artifact type: a sweep writes a
/// [`RunArtifact`](conclave_bench::drift::RunArtifact), the cadence
/// probe writes a [`CadenceArtifact`].
fn write_json<T: serde::Serialize>(path: &Path, artifact: &T) -> Result<(), std::io::Error> {
    let file = File::create(path)?;
    let mut writer = BufWriter::new(file);
    serde_json::to_writer_pretty(&mut writer, artifact)?;
    writer.write_all(b"\n")?;
    writer.flush()
}

/// Parsed `floor` command line.
struct Cli {
    probe: String,
    out: PathBuf,
    /// Per-rate sample CEILING. Required for every SWEEP probe; the `cadence` probe measures no rates
    /// and takes `--duration` instead, so it does not require this.
    n: Option<u64>,
    /// Unrecorded warmup round-trips per rate. OPTIONAL on the command line; defaults to
    /// [`WARMUP`] when `--warmup` is absent.
    warmup: u64,
    /// Scratch directory for the `fdatasync` probe. OPTIONAL; `None` ⇒ the probe's durable
    /// default (`/var/tmp`). Read only by the fdatasync arm; ring/udp ignore it.
    scratch_dir: Option<PathBuf>,
    /// Node idle strategy for the `log` and `cadence` probes (`spin` | `backoff`). OPTIONAL; defaults
    /// to `spin` (the committed baseline regime). The other probes ignore it — a `session` sweep's node
    /// runs in its own container and takes its own `--idle`.
    idle: String,
    /// The offered-rate grid OVERRIDE (`--rates 10000,50000`). OPTIONAL; `None` ⇒ the probe's COMMITTED
    /// grid, so every D10 baseline and every `just ci` diff means exactly what it meant before this flag
    /// existed. L3.C needs it (M2): under a 0.5-CPU quota every point of the committed 500k–2M log grid
    /// is unsustainable, so the cell would publish an EMPTY curve and measure nothing.
    rates: Option<Vec<u64>>,
    /// The socket client's read deadline OVERRIDE. OPTIONAL; `None` ⇒ each probe's committed default
    /// (1 s — the value the committed `tcp-loopback-rt` / `session-tcp-rt` baselines were recorded
    /// under). L3.C needs it (M3): a >1 s CFS-throttle stall would otherwise become a lost sample that
    /// voids the WHOLE rate — deleting the exact tail the cell came to measure.
    read_timeout: Option<Duration>,
    /// EXTERNAL-NODE mode for the `session` probe: bind THIS port and await a node somebody else started
    /// (the L3.C two-pod cell, M1/D7). OPTIONAL; `None` ⇒ spawn a child on `127.0.0.1:0`, exactly as
    /// today — the topology the committed `session-tcp-rt` baseline was recorded through.
    listen: Option<u16>,
    /// The ADDRESS external-node mode binds. Defaults to `127.0.0.1` ([`DEFAULT_LISTEN_ADDR`]), so the
    /// committed `session-tcp-rt` recording path is byte-identical. The two-pod cell passes its own pod IP
    /// (downward API `status.podIP`), which is what makes the driver reachable from the node's pod — and
    /// which DERIVES the `session-pod2pod-rt` metric, because a CNI/veth hop is a different physical path.
    listen_addr: IpAddr,
    /// EXTERNAL-PEER mode for the `tcp` probe: connect OUT to a `tcp-echo --listen` peer in another pod
    /// (the `tcp-pod2pod-rt` FLOOR, D7/D8). OPTIONAL; `None` ⇒ spawn a local `tcp-echo` child on
    /// loopback, exactly as today — the topology the committed `tcp-loopback-rt` baseline was recorded
    /// through.
    ///
    /// **REQUIRED by `--probe repl`** (L4.1b): the replication rig has no local-spawn fallback — its peer
    /// is a stateful `conclave-follower`, and a missing `--peer` is refused at parse rather than defaulted
    /// to a geometry nobody asked for. Still optional for `--probe tcp`.
    peer: Option<SocketAddr>,
    /// **L4.1b CELL 2** for the `session` probe: the box-B `conclave-follower` the SPAWNED node child
    /// replicates TO (design §F2). OPTIONAL; `None` ⇒ the child composes a plain `SessionNode`, exactly
    /// as today — the topology the committed `session-tcp-rt` baseline was recorded through. With it the
    /// child composes a `LeaderNode` and the artifact wears the DERIVED `session-tcp-repl-…` id, because
    /// a client edge measured while the leader is replicating is a different layer.
    follower_peer: Option<SocketAddr>,
    /// How long external-node/-peer mode waits for that peer before failing CLOSED. Defaults to
    /// [`LISTEN_TIMEOUT`].
    listen_timeout: Duration,
    /// Where to stamp the MEASURED WINDOW (design D3): `<dir>/<run>.sweep-begin` before the first offered
    /// rate, `<dir>/<run>.sweep-end` after the last. OPTIONAL; `None` ⇒ no marks are written and every
    /// existing invocation is byte-identical. The L3.C cell passes the shared hostPath the host-side
    /// collector also sees, because **pod creation is not measurement start**: without a host-observed
    /// window, the collector's counter deltas silently become pod-LIFETIME absolutes.
    mark_window: Option<PathBuf>,
    /// The host-facts file(s) to await a BRACKET-ELIGIBLE sample in before opening the measured window
    /// (design L3C-4 BUCKET 1). REPEATABLE — a two-pod cell passes both `/facts/<cell>.jsonl` and the peer
    /// instrument's `/facts/<cell>-peer.jsonl`, since the peer's pre-window bracket is the same race class.
    /// EMPTY ⇒ no rendezvous is awaited and every existing invocation is byte-identical; the L3.C cell
    /// passes the shared readOnly `/facts` hostPath the collector writes, because the container scope cgroup
    /// becomes host-observable a few ms AFTER the pod slice — so a window opened at `.sweep-begin` races it.
    await_observed: Vec<PathBuf>,
    /// Like [`await_observed`](Cli::await_observed), but for the PEER/INSTRUMENT facts of a two-pod cell —
    /// awaited with the gate's WEAKER instrument-bracket requirement (`is_instrument_bracket_eligible`: pod
    /// cgroup present only), because `l3c-verify` checks the `--instrument-facts` series with only
    /// `check_instrument_facts`, never the subject's full per-sample checks (security FIND-1-1). REPEATABLE.
    await_observed_instrument: Vec<PathBuf>,
    /// How long the rendezvous awaits poll each file before failing CLOSED. Defaults to
    /// [`AWAIT_OBSERVED_DEFAULT`] (~60 s); the offline floor tests override it down so a blocked wait costs
    /// a few seconds, not a minute.
    await_observed_timeout: Duration,
    /// Wall-clock duration of the `cadence` probe's idle observation window, in seconds. Required by
    /// that probe; ignored by every other.
    duration: Option<u64>,
    /// The root the kernel's environment facts are read under (`<root>/sys/fs/cgroup/cpu.max`, …).
    /// Defaults to `/` — the real kernel. Injectable so the capture is a natively-executed, first-class
    /// outcome on a dev box with no cgroup, instead of a `#[cfg]`-skipped phantom.
    env_root: PathBuf,
    env_note: String,
    run: String,
}

impl Cli {
    /// Parse the `floor` command line (see [`main`]'s usage line). `--probe`, `--out`, `--env-note` and
    /// `--run` are always required, and `--n` is required by every SWEEP probe; a missing required flag
    /// or any missing value is a hard error (no defaults, no stubs).
    ///
    /// Every L3.C flag is ADDITIVE and DEFAULTS TO TODAY'S BEHAVIOUR — that is the co-equal oracle of
    /// the slice, not a nicety. `just ci` diffs five peer floors and three layers against baselines
    /// recorded on the D10 Graviton; if the offered-rate grid, the client read deadline, or the session
    /// probe's spawn-a-child topology moved by default, every one of those committed numbers would
    /// silently mean something else.
    ///
    /// Durations are INTEGER SECONDS (the repo's `--n` / `--warmup` idiom); a humantime-style `8s` is
    /// REFUSED rather than parsed, because D9 does not license a new dependency for CLI sugar.
    fn parse(args: &[String]) -> Result<Cli, String> {
        let mut probe = None;
        let mut out = None;
        let mut n = None;
        let mut warmup = None;
        let mut scratch_dir = None;
        let mut idle = None;
        let mut rates = None;
        let mut read_timeout = None;
        let mut listen = None;
        let mut listen_addr = None;
        let mut peer = None;
        let mut follower_peer = None;
        let mut listen_timeout = None;
        let mut mark_window = None;
        let mut await_observed: Vec<PathBuf> = Vec::new();
        let mut await_observed_instrument: Vec<PathBuf> = Vec::new();
        let mut await_observed_timeout = None;
        let mut duration = None;
        let mut env_root = None;
        let mut env_note = None;
        let mut run = None;

        let mut index = 0;
        while index < args.len() {
            let flag = args[index].as_str();
            match flag {
                "--probe" => probe = Some(take_value(args, index, flag)?),
                "--out" => out = Some(PathBuf::from(take_value(args, index, flag)?)),
                "--n" => {
                    n = Some(
                        take_value(args, index, flag)?
                            .parse::<u64>()
                            .map_err(|e| format!("--n must be a non-negative integer: {e}"))?,
                    )
                }
                "--warmup" => {
                    warmup = Some(
                        take_value(args, index, flag)?
                            .parse::<u64>()
                            .map_err(|e| format!("--warmup must be a non-negative integer: {e}"))?,
                    )
                }
                "--scratch-dir" => scratch_dir = Some(PathBuf::from(take_value(args, index, flag)?)),
                "--idle" => idle = Some(take_value(args, index, flag)?),
                "--rates" => rates = Some(parse_rates(&take_value(args, index, flag)?)?),
                "--read-timeout" => {
                    read_timeout = Some(parse_seconds(&take_value(args, index, flag)?, "--read-timeout")?)
                }
                "--listen" => {
                    listen = Some(
                        take_value(args, index, flag)?
                            .parse::<u16>()
                            .map_err(|e| format!("--listen must be a TCP port (0 = ephemeral): {e}"))?,
                    )
                }
                // Parsed and validated HERE, before any socket is opened: a mis-rendered pod IP must fail
                // LOUDLY at once, not after the cluster has been paid for and the sweep has run.
                "--listen-addr" => {
                    let value = take_value(args, index, flag)?;
                    let addr = value
                        .parse::<IpAddr>()
                        .map_err(|e| format!("--listen-addr must be an IP address (e.g. 10.0.1.23): {e}"))?;
                    // `is_wildcard`, not `is_unspecified`: the IPv4-MAPPED form `[::ffff:0.0.0.0]` is not
                    // unspecified by that test and yet binds the true wildcard (see
                    // `probes::tcp::canonical_ip` for the measured bypass).
                    if is_wildcard(addr) {
                        return Err(format!(
                            "--listen-addr {addr} is the WILDCARD: the driver must bind the ONE address the \
                             node will reach it on (its own pod IP, from the downward API `status.podIP`), \
                             never every address on the host"
                        ));
                    }
                    listen_addr = Some(addr);
                }
                "--peer" => {
                    peer = Some(
                        take_value(args, index, flag)?
                            .parse::<SocketAddr>()
                            .map_err(|e| format!("--peer must be a socket address (host:port): {e}"))?,
                    )
                }
                "--follower-peer" => {
                    follower_peer = Some(
                        take_value(args, index, flag)?
                            .parse::<SocketAddr>()
                            .map_err(|e| format!("--follower-peer must be a socket address (host:port): {e}"))?,
                    )
                }
                "--listen-timeout" => {
                    listen_timeout = Some(parse_seconds(&take_value(args, index, flag)?, "--listen-timeout")?)
                }
                "--mark-window" => mark_window = Some(PathBuf::from(take_value(args, index, flag)?)),
                // REPEATABLE: each occurrence adds a SUBJECT facts file to await (full eligibility).
                "--await-observed" => await_observed.push(PathBuf::from(take_value(args, index, flag)?)),
                // REPEATABLE: each occurrence adds a PEER/INSTRUMENT facts file (weaker instrument bracket).
                "--await-observed-instrument" => {
                    await_observed_instrument.push(PathBuf::from(take_value(args, index, flag)?))
                }
                "--await-observed-timeout" => {
                    await_observed_timeout = Some(parse_seconds(
                        &take_value(args, index, flag)?,
                        "--await-observed-timeout",
                    )?)
                }
                "--duration" => {
                    duration = Some(
                        take_value(args, index, flag)?
                            .parse::<u64>()
                            .map_err(|e| format!("--duration must be an integer number of SECONDS: {e}"))?,
                    )
                }
                "--env-root" => env_root = Some(PathBuf::from(take_value(args, index, flag)?)),
                "--env-note" => env_note = Some(take_value(args, index, flag)?),
                "--run" => run = Some(take_value(args, index, flag)?),
                other => return Err(format!("unexpected argument: {other}")),
            }
            index += 2;
        }

        let probe = probe.ok_or("--probe <name> is required")?;
        // ★ `--follower-peer` is read by EXACTLY ONE geometry, so every other one REFUSES it — and
        // this check runs BEFORE the required-flag checks below, deliberately. ★ A caller who typed
        // `--probe repl --follower-peer …` must be told the flag belongs to the session cell, not
        // that `--n` is missing: an incoherent geometry is the more informative refusal and the
        // security-relevant one, and it must not be masked by an unrelated omission.
        //
        // It is the cell-2 selector: it turns the SPAWNED node child into a `LeaderNode` and, with it,
        // the artifact's id into the DERIVED `session-tcp-repl-…`. In `--listen` mode there is no child
        // to spawn, and under any other `--probe` there is no session child at all — so in both cases the
        // flag would be SILENTLY IGNORED, and the run would publish a replicating leader's client edge
        // (or a plain floor curve) under the committed `session-tcp-rt` id. That is the collapsed-bucket
        // hazard reached by a plausible typo, so it is refused HERE, before any socket work, rather than
        // dropped (the `conclave-node --corrupt` / `--follower-peer` and `tcp-echo --connect` /
        // `--listen` mutual exclusions, same reasoning: a caller who rendered both believed something
        // false, and silently picking one measures a geometry nobody asked for).
        if follower_peer.is_some() {
            if probe != "session" {
                return Err(format!(
                    "--follower-peer is the L4.1b CELL-2 selector and is read ONLY by `--probe session`; \
                     got --probe {probe:?}. (The replication LEG is `--probe repl --peer <ip:port>`.)"
                ));
            }
            if listen.is_some() {
                return Err(
                    "--follower-peer and --listen are mutually exclusive: --follower-peer configures the \
                     node child this driver SPAWNS, and --listen awaits a node somebody else started, so \
                     there is no child to configure. Silently ignoring it would publish a replicating \
                     leader's client edge under the committed `session-tcp-rt` id"
                        .to_string(),
                );
            }
        }

        // `--n` is the per-rate sample ceiling of a RATE SWEEP. The cadence probe sweeps no rates (it
        // times an idle duty loop for `--duration`), so requiring it there would be a flag with nothing
        // to mean. Every sweep probe still requires it, exactly as before.
        if probe != CADENCE_PROBE && n.is_none() {
            return Err("--n <N> is required".to_string());
        }
        // ★ WHOSE WINDOW IS IT? ★ — and why `--listen` does NOT forbid `--mark-window`.
        //
        // In `--listen` mode this process is the DRIVER of a two-pod cell: the quota under test is on the
        // `conclave-node` pod and this one sits in its own generous cgroup (that separation IS the fix), so
        // the SUBJECT is the node and the gate authenticates the NODE's cgroup counters. It would be easy to
        // conclude that the node must therefore stamp its own window — and to REFUSE this combination. That
        // conclusion is WRONG, and refusing it would forbid the ratified two-pod geometry outright:
        //
        //  * The mark is a HOST-OBSERVED TIMESTAMP on a shared hostPath. Whichever pod touches the file, the
        //    HOST kernel sets its mtime — so the driver's marks are exactly as trustworthy as the node's.
        //  * The driver's window is the SWEEP's window, and it is the TIGHTER one. The node's own window runs
        //    from its `connect` to EOF, which includes the time it sat there BUSY-SPINNING while the driver
        //    was still constructing and warming up — and under a tight quota that idle spin THROTTLES. A
        //    node-stamped window would fold that pre-measurement throttling into the cell's evidence and
        //    inflate the very number the naive-cell trap reads.
        //
        // So exactly ONE process per execution stamps, and it is the one that runs the SWEEP. `run-matrix.sh`
        // enforces that by construction ("--mark-window goes to EXACTLY ONE process per execution").

        Ok(Cli {
            probe,
            out: out.ok_or("--out <path> is required")?,
            n,
            warmup: warmup.unwrap_or(WARMUP),
            scratch_dir,
            idle: idle.unwrap_or_else(|| "spin".to_string()),
            rates,
            read_timeout,
            listen,
            listen_addr: listen_addr.unwrap_or(DEFAULT_LISTEN_ADDR),
            peer,
            follower_peer,
            listen_timeout: listen_timeout.unwrap_or(LISTEN_TIMEOUT),
            mark_window,
            await_observed,
            await_observed_instrument,
            await_observed_timeout: await_observed_timeout.unwrap_or(AWAIT_OBSERVED_DEFAULT),
            duration,
            env_root: env_root.unwrap_or_else(|| PathBuf::from(DEFAULT_ENV_ROOT)),
            env_note: env_note.ok_or("--env-note <s> is required")?,
            run: run.ok_or("--run <id> is required")?,
        })
    }
}

/// Parse the `--rates` CSV into a STRICTLY ASCENDING grid of positive offered rates.
///
/// Fail-closed on every grid the measurement engine cannot honestly sweep, because each one publishes a
/// plausible number that means something else:
///  * **`0`** — `harness::measure_rate` divides by the offered rate to schedule each sample; a zero rate
///    is a divide-by-zero. The CLI is the only place it can be refused.
///  * **empty / non-numeric** — a silent fallback to the committed grid would publish a cell measured at
///    rates nobody asked for, labelled as if they were the ones requested.
///  * **not strictly ascending** — `run_probe` derives `max_throughput_ops_per_sec` from `curve.last()`,
///    so a descending or duplicated grid records a max throughput that is NOT its highest sustained
///    rate, and the drift gate would then diff it as if it were.
fn parse_rates(csv: &str) -> Result<Vec<u64>, String> {
    let mut rates: Vec<u64> = Vec::new();
    for field in csv.split(',') {
        let field = field.trim();
        let rate: u64 = field
            .parse()
            .map_err(|e| format!("--rates must be a comma-separated list of offered rates: {field:?}: {e}"))?;
        if rate == 0 {
            return Err("--rates must name POSITIVE offered rates (0 is not a schedulable rate)".to_string());
        }
        if let Some(&previous) = rates.last()
            && rate <= previous
        {
            return Err(format!(
                "--rates must be STRICTLY ASCENDING (max_throughput_ops_per_sec is taken from the \
                 last sustained point); {rate} follows {previous}"
            ));
        }
        rates.push(rate);
    }
    if rates.is_empty() {
        return Err("--rates must name at least one offered rate".to_string());
    }
    Ok(rates)
}

/// Parse an INTEGER-SECONDS duration flag, refusing `0` (a zero read deadline errors every sample; a
/// zero listen deadline never waits) and anything that is not a plain non-negative integer (`8s`, `-1`).
fn parse_seconds(value: &str, flag: &str) -> Result<Duration, String> {
    let seconds: u64 = value
        .parse()
        .map_err(|e| format!("{flag} must be an integer number of SECONDS (no unit suffix): {e}"))?;
    if seconds == 0 {
        return Err(format!("{flag} must be at least 1 second"));
    }
    Ok(Duration::from_secs(seconds))
}

/// The value following `flag` at `args[index]`, or a "requires a value" error.
fn take_value(args: &[String], index: usize, flag: &str) -> Result<String, String> {
    args.get(index + 1)
        .cloned()
        .ok_or_else(|| format!("{flag} requires a value"))
}
