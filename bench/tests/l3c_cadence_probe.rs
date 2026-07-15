//! L3.C-1 — `floor --probe cadence`: the DEBT-7 capture (the node's `cycle_cost` under a CFS quota).
//!
//! # What it is for
//!
//! DEBT-7's differential margin (≈1.63×) rests on the cadence coefficient, which is fixed by
//! `cycle_cost` — the wall-time cost of ONE node duty-cycle iteration. The dev box says ~363 ns
//! (`r_idle` 2.69 reads/ms × 1024 cycles/read ⇒ ~2.75 M iterations/s); the oracle false-FAILs below
//! ~223 ns at ANY ρ. No existing `floor` probe captures it, and it must be measured INSIDE the quota'd
//! cgroup (the `conclave-node` container), not the generous driver's.
//!
//! # M1, recurring one level down (the reason this probe exists at all)
//!
//! The `session_liveness_clock_drift` TEST binary drives a busy-spinning paced CLIENT *and* the node in
//! ONE process. Under a 0.5-CPU quota that client contends with the very duty loop being timed — M1
//! exactly, inside the instrument built to fix M1. It would manufacture the `cycle_cost` it claims to
//! measure. So the probe must be **client-free** (nothing else runnable in the cgroup) and
//! **single-threaded**.
//!
//! # CLIENT-FREE, NOT SOCKET-FREE (a correction to the design — see the Step-2 report)
//!
//! The probe keeps an OPEN BUT IDLE connection and drops the CLIENT. It does not drop the SOCKET, for
//! two reasons that are load-bearing for the number:
//!
//!  * `SessionNode::new` takes a `TcpStream`. A socket-free probe cannot run the REAL duty loop at all —
//!    it would have to re-implement one, and would then be measuring a bench loop rather than the
//!    product's duty cycle (a component-in-isolation phantom).
//!  * The real duty cycle's `ingress_poll` performs a NON-BLOCKING `read()` EVERY iteration (it returns
//!    `WouldBlock` on an idle connection). That syscall is part of `cycle_cost` — and it is precisely
//!    the thing gVisor's userspace netstack inflates (hypothesis (b)). A socket-free probe would omit it
//!    and UNDERSTATE `cycle_cost` in the exact venue the number is being collected for.
//!
//! M1's harm is CPU CONTENTION, not the existence of a file descriptor. An idle peer socket that never
//! sends a byte contends with nothing. So "client-free" means **no client THREAD, no client TRAFFIC, no
//! child process** — never "no file descriptor". The anti-M1 property is pinned STRUCTURALLY as exactly
//! that (see [`cadence_probe_is_one_thread_with_no_child_and_no_client_traffic`], this file's most
//! important test), NOT as the absence of a socket.
//!
//! # The shape (FINAL — and note the stop mechanism is NOT the liveness timeout)
//!
//! bind → connect → accept on ONE thread; the client end held SILENT and never touched; the REAL
//! `SessionNode` over the server end with the requested `--idle`. The run is ended by the INJECTED
//! COUNTING CLOCK, which doubles as the stopwatch: it is already called on the cadence, so it compares
//! against the deadline and flips the `stop` `AtomicBool` that `SessionNode::run` already checks every
//! cycle. No stopper thread, no timer thread, no second thread anywhere.
//!
//! It would be tempting to stop the run with `with_timeout(duration)` and let the node's own liveness
//! duty close the connection. **That is CIRCULAR and is rejected:** timeout detection carries up to a
//! full cadence window of slack, and the cadence is the very quantity being measured — the window
//! boundary would be fuzzed by the measurand. So instead `with_timeout` is set **≫ duration**, and the
//! liveness duty NEVER fires (which is also what keeps it from truncating the run — see
//! [`cadence_runs_past_the_default_ten_second_session_timeout`]).
//!
//! # THE ARTIFACT CONTRACT (`CadenceArtifact` — the implementer's shape, adopted verbatim)
//!
//! It is deliberately NOT a `RunArtifact`: a cadence run has no latency curve, and inventing percentiles
//! to fit one would be a fabricated number (D3).
//!
//! ```json
//! {
//!   "schema_version": 1,
//!   "metric": "node-cadence-idle",
//!   "valid": true,                        // see "M7 fail-closed" below — NOT merely "iterations > 0"
//!   "invalid_reason": null,               // names WHICH condition failed, when valid is false
//!   "idle": "spin",                       // the injected idle strategy
//!   "requested_duration_secs": 3,          // what was ASKED for
//!   "wall_ns": 3000123456,                // what really ELAPSED — the rate's denominator
//!   "clock_reads": 8070,                  // real clock reads the counting clock observed
//!   "clock_refresh_cycles": 1024,         // the PRODUCT's CLOCK_REFRESH_CYCLES, disclosed
//!   "iterations": 8263680,                // == clock_reads * clock_refresh_cycles (exact: see below)
//!   "iterations_per_sec": 2754560,        // iterations / wall
//!   "cycle_cost_ns": 363,                 // WALL-derived: 1e9 / iterations_per_sec  ← DEBT-7's number
//!
//!   // THE SECOND WITNESS — the kernel's own CPU accounting (see the block above the tests)
//!   "cpu_cycle_cost_ns": 358,             // KERNEL-derived: usage_usec * 1000 / iterations; null if no cgroup
//!   "identity_residual_ns": 5000000,      // wall_ns - cpu_ns - throttled_ns; null if no cgroup
//!   "identity_closes": true,              // DISCLOSED, never gated — a residual is a FINDING
//!
//!   "provenance": { "harness": …, "environment": …, "run": …,
//!                   "env_facts": { "cpu_stat_delta": { …, "usage_usec": 1994000 }, … } }
//! }
//! ```
//! Plus a `CADENCE …` machine line on stdout, and a LOUD line when the identity does not close.
//!
//! # `valid` makes the SELF-TRUNCATION trap (M7) fail-closed instead of fixed-by-construction
//!
//! ```text
//! valid = (iterations > 0) AND (wall_ns is within tolerance of requested_duration_secs)
//! ```
//!
//! The second clause is the whole point. M7 — the node's own liveness duty closing its own silent
//! connection at the 10 s default and ending the run early — is currently prevented by construction
//! (`with_timeout` ≫ duration). But a fix by construction is a fix someone can silently undo. Defined
//! this way, ANY early exit (a reintroduced truncation, or any other cause) marks the artifact INVALID,
//! and `l3c-verify` REFUSES it — instead of publishing a `cycle_cost` derived from half a window while
//! looking perfectly reasonable. `invalid_reason` must NAME the failed condition: a bare `false` on an
//! artifact somebody reads a year from now is a mystery, not evidence.
//!
//! WHY `iterations = clock_reads × clock_refresh_cycles` IS EXACT HERE: the liveness duty reads the real
//! clock on the `CLOCK_REFRESH_CYCLES` cadence, PLUS one fresh read per KEEPALIVE. A client-free run
//! dispatches no frame at all (`IngressActivity::None` every cycle), so cadence reads are the ONLY reads
//! and the identity is exact. The client-free design is what makes the derivation honest — with a client
//! in the loop it would be an approximation. It is also a TRAFFIC TRIPWIRE: a client sending keep-alives
//! would add fresh reads and break the identity.
//!
//! `clock_refresh_cycles` MUST be disclosed in the artifact and MUST come from the product's constant
//! (`conclave_core::liveness::CLOCK_REFRESH_CYCLES`, which this slice makes `pub` for exactly this
//! reason). A probe that hard-codes `1024` publishes a silently wrong `cycle_cost` forever if that
//! constant is ever retuned.
//!
//! COMPILES TODAY (`CARGO_BIN_EXE_floor` + `serde_json::Value` — no new Rust API named). Every `floor`
//! spawn takes the DEBT-3 cross-binary `floor_serial()` lock — doubly so here, since a spin cadence run
//! deliberately pegs a core.

use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use serde_json::Value;

#[path = "common/mod.rs"]
mod common;

/// The metric a cadence cell records under. A literal — a `--probe cadence` arm wired to another probe
/// would emit a different one.
const CADENCE_METRIC: &str = "node-cadence-idle";

/// Poll interval for the bounded condition waits.
const POLL: Duration = Duration::from_millis(50);

fn out_path(tag: &str) -> PathBuf {
    std::env::temp_dir().join(format!("conclave-l3c-cadence-{}-{tag}.json", std::process::id()))
}

/// Run `floor --probe cadence` for `duration` seconds under `idle`; returns the artifact JSON.
/// Note there is NO `--n`: a cadence run has no offered-rate grid (the pod manifest passes none either).
fn run_cadence(tag: &str, idle: &str, duration_secs: u64) -> Value {
    run_cadence_with(tag, idle, duration_secs, &[]).0
}

/// As [`run_cadence`], plus arbitrary extra flags (`--env-root`), returning the artifact AND everything
/// the binary printed (the `CADENCE …` machine line and any disclosure lines live there).
fn run_cadence_with(tag: &str, idle: &str, duration_secs: u64, extra: &[&str]) -> (Value, String) {
    let out = out_path(tag);
    let _ = std::fs::remove_file(&out);
    let output = {
        let _serial = common::floor_serial();
        let mut command = Command::new(env!("CARGO_BIN_EXE_floor"));
        command.args([
            "--probe",
            "cadence",
            "--idle",
            idle,
            "--duration",
            &duration_secs.to_string(),
            "--out",
            &out.to_string_lossy(),
            "--env-note",
            &format!("l3c-1-cadence {tag}"),
            "--run",
            &format!("l3c-1-cadence-{tag}"),
        ]);
        command.args(extra);
        command.output().expect("floor binary must be invocable")
    };
    let printed = format!(
        "{}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(
        output.status.success(),
        "floor --probe cadence --idle {idle} --duration {duration_secs} must exit zero; printed:\n{printed}"
    );
    let text = std::fs::read_to_string(&out).unwrap_or_else(|e| panic!("cadence artifact must be written: {e}"));
    let _ = std::fs::remove_file(&out);
    let artifact: Value =
        serde_json::from_str(&text).unwrap_or_else(|e| panic!("the cadence artifact must be valid JSON: {e}\n{text}"));

    // Every completed run must be `valid: true`. `valid` is NOT merely "iterations > 0" — it also
    // requires the measured `wall_ns` to match the requested `duration_secs`, so a SELF-TRUNCATED run
    // (M7) marks itself invalid rather than publishing a cycle_cost derived from half a window. The exit
    // code is DERIVED from it, exactly as the sweep artifact's is (`floor.rs`), so a `valid: false` run
    // would already have failed the `success` assertion above; asserting the field too catches a probe
    // that reports invalid but exits zero.
    assert_eq!(
        artifact["valid"].as_bool(),
        Some(true),
        "a completed cadence run must be valid:true (and `floor` must exit non-zero when it is not); \
         invalid_reason: {}. Artifact: {artifact:#}",
        artifact["invalid_reason"]
    );
    (artifact, printed)
}

/// A required unsigned field, with a diagnostic naming the whole artifact when it is missing.
fn u64_field(artifact: &Value, field: &str) -> u64 {
    artifact[field]
        .as_u64()
        .unwrap_or_else(|| panic!("the cadence artifact must carry an integer `{field}`; got: {artifact:#}"))
}

/// The CPU seconds the OS has charged to `pid` (`[[DD-]HH:]MM:SS[.ff]`) — kernel-accounted, unfakeable.
fn cpu_seconds(pid: u32) -> f64 {
    let out = Command::new("ps")
        .args(["-o", "time=", "-p", &pid.to_string()])
        .output()
        .expect("ps must be invocable");
    let text = String::from_utf8_lossy(&out.stdout);
    let field = text.trim();
    assert!(
        !field.is_empty(),
        "ps reported no CPU time for pid {pid} — the cadence probe exited before its duration elapsed"
    );
    let colon_part = field.rsplit('-').next().unwrap_or(field);
    colon_part.split(':').fold(0.0f64, |acc, part| {
        acc * 60.0 + part.trim().parse::<f64>().unwrap_or(0.0)
    })
}

/// PROVES (the rate is a MEASUREMENT, not a constant, and it is divided by REAL elapsed time): two runs
/// of different durations report the SAME iteration rate while accumulating proportionally MORE duty
/// cycles, and each reports an `wall_ns` that really elapsed.
///
/// ANTI-FAKE, three independent ways:
///  * A probe that returns a CONSTANT rate is caught by the `iterations` scaling (a 3 s run must
///    accumulate materially more cycles than a 1 s run — a constant artifact cannot).
///  * A probe that reports raw iteration COUNTS without dividing by elapsed time is caught by the rate
///    agreement: its "rate" would scale with duration (≈3×), and the two runs would disagree.
///  * A probe that reports the REQUESTED duration instead of the MEASURED one is caught by
///    `wall_ns >= duration_secs` together with the wall-clock bound this test itself times.
///
/// The two directions are complementary: one asserts the numerator grows, the other that the quotient
/// does not.
#[test]
fn cadence_rate_is_measured_against_real_elapsed_time_and_is_not_a_constant() {
    let started = Instant::now();
    let short = run_cadence("short", "spin", 1);
    let long = run_cadence("long", "spin", 3);
    let wall = started.elapsed();

    assert_eq!(
        short["metric"].as_str(),
        Some(CADENCE_METRIC),
        "the cadence probe must record `{CADENCE_METRIC}`; got: {short:#}"
    );
    assert_eq!(
        short["idle"].as_str(),
        Some("spin"),
        "the artifact must disclose its idle strategy"
    );

    let short_elapsed = u64_field(&short, "wall_ns");
    let long_elapsed = u64_field(&long, "wall_ns");
    assert!(
        short_elapsed >= 1_000_000_000 && long_elapsed >= 3_000_000_000,
        "wall_ns must be the REAL elapsed wall time and must reach the requested duration \
         (1 s / 3 s); got {short_elapsed} ns and {long_elapsed} ns — a probe reporting the REQUESTED \
         duration, or stopping early, fails here"
    );
    assert!(
        wall >= Duration::from_secs(4),
        "the two runs together must really have taken >= 4 s of wall clock; they took {wall:?}, so the \
         probe is not running for the duration it claims"
    );

    let short_cycles = u64_field(&short, "iterations");
    let long_cycles = u64_field(&long, "iterations");
    assert!(
        long_cycles >= short_cycles * 2,
        "a 3× longer run must accumulate materially more duty cycles (>= 2×): 1 s ⇒ {short_cycles}, \
         3 s ⇒ {long_cycles}. A probe returning a CONSTANT cannot do this"
    );

    let short_rate = u64_field(&short, "iterations_per_sec");
    let long_rate = u64_field(&long, "iterations_per_sec");
    assert!(
        short_rate > 0 && long_rate > 0,
        "both runs must report a positive iteration rate; got {short_rate} and {long_rate}"
    );
    let ratio = short_rate.max(long_rate) as f64 / short_rate.min(long_rate) as f64;
    assert!(
        ratio <= 2.0,
        "the RATE must be iterations DIVIDED BY REAL ELAPSED TIME, so a 1 s and a 3 s run must agree \
         (within 2× for box jitter): 1 s ⇒ {short_rate}/s, 3 s ⇒ {long_rate}/s (ratio {ratio:.2}). A \
         probe reporting raw iteration counts as if they were a rate would show ≈3× here"
    );
}

/// PROVES (`cycle_cost` is derived, disclosed, and internally consistent): the artifact's
/// `cycle_cost_ns`, `iterations_per_sec`, `iterations`, `clock_reads` and `clock_refresh_cycles` all
/// agree, and the cadence constant is DISCLOSED rather than assumed.
///
/// `iterations == clock_reads × clock_refresh_cycles` is EXACT for a client-free run (no keep-alive, so
/// the cadence sample is the only clock read). `cycle_cost_ns == 1e9 / iterations_per_sec` is the number
/// DEBT-7 consumes.
///
/// ANTI-FAKE / WHY DISCLOSURE MATTERS: `CLOCK_REFRESH_CYCLES` is PRIVATE in `conclave-core` at HEAD, so
/// the tempting implementation hard-codes `1024` in the bench. If the product constant is ever retuned,
/// a hard-coded probe keeps publishing a `cycle_cost` that is wrong by exactly that factor — silently,
/// forever, with a perfectly plausible-looking number. Requiring the artifact to DISCLOSE the constant it
/// used, and to have derived `iterations` from it, forces the probe to read the product's real value
/// (make it `pub`) and makes any future divergence visible in the recorded evidence.
#[test]
fn cadence_cycle_cost_is_derived_from_the_disclosed_product_cadence_constant() {
    let artifact = run_cadence("derivation", "spin", 2);

    let reads = u64_field(&artifact, "clock_reads");
    let refresh = u64_field(&artifact, "clock_refresh_cycles");
    let cycles = u64_field(&artifact, "iterations");
    let rate = u64_field(&artifact, "iterations_per_sec");
    let cost = u64_field(&artifact, "cycle_cost_ns");
    let elapsed = u64_field(&artifact, "wall_ns");

    assert!(
        reads > 0,
        "a spinning duty loop must have sampled the real clock many times over 2 s; got {reads} reads"
    );
    assert_eq!(
        refresh, 1024,
        "the artifact must disclose the PRODUCT's CLOCK_REFRESH_CYCLES (1024 at the time of writing — \
         conclave-core/src/liveness.rs). If the product constant changed, change it HERE too, in the same \
         commit: a probe that hard-codes the old value publishes a silently wrong cycle_cost"
    );
    assert_eq!(
        cycles,
        reads * refresh,
        "iterations must be derived as clock_reads × clock_refresh_cycles — exact for a CLIENT-FREE run, \
         because a keep-alive is the only other thing that reads the clock and there is no client to send \
         one. Got {cycles} != {reads} × {refresh}"
    );

    // rate == cycles / elapsed_seconds, within integer rounding.
    let expected_rate = (cycles as u128 * 1_000_000_000 / elapsed.max(1) as u128) as u64;
    let rate_ratio = rate.max(expected_rate) as f64 / rate.min(expected_rate).max(1) as f64;
    assert!(
        rate_ratio <= 1.01,
        "iterations_per_sec must be iterations / elapsed: expected ≈{expected_rate}/s from \
         {cycles} cycles in {elapsed} ns, artifact says {rate}/s"
    );

    let expected_cost = 1_000_000_000u64 / rate.max(1);
    let cost_ratio = cost.max(expected_cost) as f64 / cost.min(expected_cost).max(1) as f64;
    assert!(
        cost_ratio <= 1.05,
        "cycle_cost_ns must be 1e9 / iterations_per_sec (the number DEBT-7 consumes): expected \
         ≈{expected_cost} ns from {rate}/s, artifact says {cost} ns"
    );
}

/// PROVES (the phantom pin for `--idle`): `spin` and `backoff` produce iteration rates that differ by
/// ORDERS OF MAGNITUDE — so the injected idle strategy really reaches the duty loop.
///
/// A BusySpin duty loop iterates as fast as the CPU allows (~2.7 M/s on the dev box). The Backoff ladder
/// parks up to 1 ms per idle call, so it iterates ~1e3/s — roughly three orders of magnitude fewer. If
/// the two come out equal, `--idle` is parsed and dropped and the whole D13 cell is meaningless.
///
/// ANTI-FAKE: the threshold (10×) is two orders of magnitude below the expected separation (~2700×), so
/// no amount of box load can close the gap; but ANY implementation that ignores `--idle` reports the same
/// rate twice and fails immediately. This is the cadence-probe analogue of the CPU-time test that pins
/// `conclave-node --idle` in `l3c_node_cli.rs`, and it is the only thing standing between us and a
/// `cycle_cost` measured under the wrong idle strategy.
#[test]
fn cadence_idle_flag_changes_the_iteration_rate_by_orders_of_magnitude() {
    let spin = run_cadence("idle-spin", "spin", 3);
    let backoff = run_cadence("idle-backoff", "backoff", 3);

    assert_eq!(spin["idle"].as_str(), Some("spin"));
    assert_eq!(backoff["idle"].as_str(), Some("backoff"));

    let spin_rate = u64_field(&spin, "iterations_per_sec");
    let backoff_rate = u64_field(&backoff, "iterations_per_sec");

    assert!(
        backoff_rate > 0,
        "even a parked duty loop must iterate (the Backoff ladder parks at most 1 ms per call); got 0/s"
    );
    assert!(
        spin_rate >= backoff_rate.saturating_mul(10),
        "--idle must reach the duty loop: a BusySpin loop iterates ~2.7 M/s and a parked Backoff loop \
         ~1e3/s (≈2700× apart). Measured spin {spin_rate}/s vs backoff {backoff_rate}/s — within 10× of \
         each other means the idle strategy was parsed and DROPPED, and every D13 cell would compare \
         spin against spin"
    );

    // And the cycle_cost DEBT-7 consumes must move with it (the spin cell's is the ~363 ns-class number).
    let spin_cost = u64_field(&spin, "cycle_cost_ns");
    let backoff_cost = u64_field(&backoff, "cycle_cost_ns");
    assert!(
        backoff_cost > spin_cost,
        "a parked cycle costs far MORE wall time than a spinning one: spin {spin_cost} ns vs backoff \
         {backoff_cost} ns"
    );
}

/// The number of OS THREADS in `pid` — kernel-accounted, portable across this repo's two platforms.
/// macOS `ps` has no `nlwp`/`thcount` keyword, but `ps -M` prints ONE ROW PER THREAD after the header
/// (verified against the single-threaded `conclave-node`: one data row). Linux `ps -o nlwp=` gives the
/// count directly.
fn thread_count(pid: u32) -> usize {
    if cfg!(target_os = "macos") {
        let out = Command::new("ps")
            .args(["-M", "-p", &pid.to_string()])
            .output()
            .expect("ps -M must be invocable");
        let text = String::from_utf8_lossy(&out.stdout);
        // One header line, then one line per thread.
        text.lines().filter(|line| !line.trim().is_empty()).count().max(1) - 1
    } else {
        let out = Command::new("ps")
            .args(["-o", "nlwp=", "-p", &pid.to_string()])
            .output()
            .expect("ps -o nlwp= must be invocable");
        String::from_utf8_lossy(&out.stdout)
            .trim()
            .parse::<usize>()
            .unwrap_or_else(|e| panic!("ps -o nlwp= must report a thread count for pid {pid}: {e}"))
    }
}

/// PROVES (**THE ANTI-M1 STRUCTURAL PIN — the most important test in this file**): the cadence probe runs
/// as ONE THREAD, with NO CHILD PROCESS and NO CLIENT TRAFFIC. Nothing else in the cgroup competes with
/// the duty loop whose cost is being measured.
///
/// This is the property the probe exists for. The rejected alternative — shipping the
/// `session_liveness_clock_drift` test binary — drives a busy-spinning paced CLIENT alongside the node in
/// one process: under a 0.5-CPU quota that client steals from the very loop being timed, manufacturing the
/// `cycle_cost` it reports. That is M1 recurring inside the fix for M1.
///
/// ANTI-FAKE — four independent teeth, each catching a different way to smuggle a second participant in:
///  * EXACTLY ONE OS THREAD (`ps -M` / `ps -o nlwp=`) — catches a client thread AND a stopper/timer thread,
///    including one that merely SLEEPS and would therefore hide from a CPU check. None is needed: the run
///    is stopped by the INJECTED COUNTING CLOCK, which is already called on the cadence and simply flips
///    the `stop` `AtomicBool` that `SessionNode::run` checks every cycle.
///  * NO CHILD PROCESS (`pgrep -P <floor pid>` empty) — catches a spawned `conclave-node` peer.
///  * AT MOST ~1 CPU (`cpu_time / wall <= 1.3`) — catches any BUSY second participant whatever its
///    mechanism, even one this test's other two teeth cannot see.
///  * AT LEAST ~0.5 CPU under `spin` — proves the thing being measured really IS a busy duty loop, not an
///    idle stub returning a fabricated number.
///
/// It deliberately does NOT assert "opens no socket". The probe MUST keep one idle connection: without it
/// there is no real `SessionNode` duty loop to time, and the per-cycle non-blocking recv — which DOMINATES
/// the idle cycle (~363 ns of it; a socketless loop measures ~10–20 ns) and is exactly what gVisor's
/// netstack is expected to inflate — would be deleted from the very number this probe exists to collect.
/// "Client-free" means no client thread, no client traffic, no child process; not "no file descriptor".
#[test]
fn cadence_probe_is_one_thread_with_no_child_and_no_client_traffic() {
    let _serial = common::floor_serial();
    let out = out_path("structural");
    let _ = std::fs::remove_file(&out);

    let started = Instant::now();
    let mut child = Command::new(env!("CARGO_BIN_EXE_floor"))
        .args([
            "--probe",
            "cadence",
            "--idle",
            "spin",
            "--duration",
            "5",
            "--out",
            &out.to_string_lossy(),
            "--env-note",
            "l3c-1-cadence structural",
            "--run",
            "l3c-1-cadence-structural",
        ])
        .stdout(Stdio::null())
        .spawn()
        .expect("floor binary must be invocable");

    // Observe the process mid-run (a sampling window, not a synchronisation sleep): it must still be
    // alive, own no children, run one thread, and be burning exactly one core.
    let sample_at = Instant::now() + Duration::from_secs(3);
    while Instant::now() < sample_at {
        assert!(
            child.try_wait().expect("try_wait must not fail").is_none(),
            "the cadence probe exited before its 5 s duration elapsed"
        );
        std::thread::sleep(POLL);
    }

    let pid = child.id();
    let children = Command::new("pgrep")
        .args(["-P", &pid.to_string()])
        .output()
        .expect("pgrep must be invocable");
    let children = String::from_utf8_lossy(&children.stdout).trim().to_string();
    let threads = thread_count(pid);
    let cpu = cpu_seconds(pid);
    let wall = started.elapsed().as_secs_f64();

    let _ = child.wait();
    let _ = std::fs::remove_file(&out);

    assert!(
        children.is_empty(),
        "the cadence probe must spawn NO CHILD PROCESS — a peer/client process in the quota'd cgroup \
         contends with the duty loop being timed, which is M1 recurring inside the fix for M1. \
         pgrep -P {pid} reported: {children:?}"
    );
    assert_eq!(
        threads, 1,
        "the cadence probe must run EXACTLY ONE OS THREAD — it reported {threads}. A client thread, or even \
         a purely SLEEPING stopper/timer thread, breaks the contract. No second thread is needed: the run is \
         ended by the INJECTED COUNTING CLOCK, which is already called on the cadence and flips the `stop` \
         AtomicBool that `SessionNode::run` checks every cycle. (Do NOT stop it with the liveness timeout \
         instead — that is CIRCULAR: timeout detection carries up to one cadence window of slack, and the \
         cadence is the very quantity being measured.) A sleeping thread would hide from the CPU check \
         below, which is why this tooth exists"
    );
    assert!(
        cpu <= 1.3 * wall,
        "the cadence probe must burn AT MOST ~1 CPU. It burned {cpu:.2} CPU-seconds over {wall:.2} \
         wall-seconds (ratio {:.2}); a ratio near 2 means a second RUNNABLE participant (a paced client) \
         is competing with the very duty loop whose cost is being measured, and the published cycle_cost \
         would be manufactured by the instrument",
        cpu / wall
    );
    assert!(
        cpu >= 0.5 * wall,
        "under --idle spin the duty loop must actually be SPINNING: it burned only {cpu:.2} \
         CPU-seconds over {wall:.2} wall-seconds. A probe that idles (or returns a fabricated number \
         without running the loop) fails here"
    );
}

/// PROVES (**M7 — THE SELF-TRUNCATION TRAP**): a cadence run LONGER than the D14 default session timeout
/// still runs to completion.
///
/// `SessionLiveness::new` seeds the activity anchor at the clock BASELINE and
/// `liveness::DEFAULT_SESSION_TIMEOUT` is **10 s** — and the probe's connection is, by design, silent
/// forever. So a node left at the default has its OWN liveness duty close its OWN connection at 10 s;
/// `SessionNode::run` returns and the run ENDS EARLY. The pod manifest asks for `--duration 20`, so
/// EVERY cadence cell in the matrix would silently have measured 10 s of a 20 s window. The probe must
/// therefore set `with_timeout` **≫ duration** so the liveness duty never fires at all.
///
/// (The liveness timeout is also NOT the stop mechanism — that would be circular, since timeout detection
/// carries up to one cadence window of slack and the cadence is the measurand. The run is stopped by the
/// injected counting clock, which doubles as the stopwatch. See the module docs.)
///
/// ANTI-FAKE, two layers — this is defense in depth on exactly one trap:
///  * 12 s is the cheapest duration that crosses the 10 s default, and a truncated run reports its short
///    `wall_ns` here;
///  * AND `valid` must be `true`, which by contract requires `wall_ns` to match the requested duration.
///    So even if someone silently reintroduces the truncation, the artifact marks ITSELF invalid,
///    `floor` exits non-zero, and `l3c-verify` refuses the cell (see
///    `l3c_verify_gate.rs::l3c_verify_refuses_a_self_truncated_cadence_cell`) — rather than publishing a
///    `cycle_cost` derived from half a window. Fixed-by-construction becomes fail-closed.
#[test]
fn cadence_runs_past_the_default_ten_second_session_timeout() {
    // `run_cadence` already asserts exit-zero AND `valid: true` — i.e. that the probe itself agrees its
    // window was not truncated. This adds the independent wall-clock check.
    let artifact = run_cadence("past-timeout", "spin", 12);
    let elapsed = u64_field(&artifact, "wall_ns");
    assert!(
        elapsed >= 11_500_000_000,
        "a 12 s cadence run must really last ~12 s, but it reported only {elapsed} ns. The liveness duty's \
         DEFAULT_SESSION_TIMEOUT is 10 s and the probe's connection is silent by design, so a node left at \
         the default CLOSES ITS OWN CONNECTION at 10 s and the run ends early — silently truncating every \
         cadence cell (the pod asks for --duration 20). The probe must set with_timeout >> duration"
    );
    assert!(
        u64_field(&artifact, "iterations_per_sec") > 0,
        "a completed cadence run must report a positive iteration rate; got: {artifact:#}"
    );
}

// ---------------------------------------------------------------------------------------------------
// THE SECOND WITNESS: the kernel's own CPU accounting (`cpu.stat`'s `usage_usec`).
//
// The probe's `cycle_cost_ns` is SELF-witnessed: it divides its OWN wall clock by its OWN iteration
// count. On the dev box that number was cross-validated against an independent derivation (the drift
// seat's two-window solve: 355–357 ns vs ~363 ns). IN THE POD there is no such prior — characterizing
// the container's difference is the whole point of L3.C, so the dev-box figure has no authority there.
//
// So the artifact carries a SECOND derivation the probe cannot fake:
//   * wall-derived   `cycle_cost_ns`      = wall_ns / iterations                (the probe's own clock)
//   * kernel-derived `cpu_cycle_cost_ns`  = usage_usec × 1000 / iterations      (the kernel's accounting)
// plus the disclosed identity `wall ≈ cpu + throttled` and its residual.
//
// THE INVARIANT THAT BOUNDS WHAT THIS WITNESS CAN EVER PROVE (read this before adding a tooth here):
//
//   cpu_cycle_cost_ns / cycle_cost_ns  ==  (usage_usec × 1000) / wall_ns
//
// The `iterations` denominator CANCELS. So comparing the two derivations is EXACTLY a statement about
// TIME ACCOUNTING — `wall` vs `cpu` — and can NEVER be a statement about the iteration count or about
// which loop was timed. Two claims were made for this witness and BOTH fail on that identity:
//   * it does NOT catch a "right about the WRONG LOOP" error (the socketless probe). A socketless spin
//     loop honestly burns every nanosecond of its wall time as CPU: the kernel agrees at ~15 ns/iteration
//     of real CPU really spent, the identity CLOSES PERFECTLY, and both witnesses concur — while both
//     describe a loop that is not the product's. Timing the wrong loop is ARITHMETICALLY HONEST, so no
//     accounting check can catch it.
//   * it does NOT catch a FABRICATED ITERATION COUNT either — same cancellation. Inflate `iterations` and
//     BOTH derived costs fall by the same factor; the ratio does not move.
//
// WHAT FORBIDS THE WRONG LOOP IS THE TYPE SYSTEM, NOT A CHECK:
// `SessionNode::new` cannot be constructed without a `TcpStream`. The probe builds the PRODUCT'S OWN TYPE
// and runs the PRODUCT'S OWN `run()`. A socketless probe would have had to RE-IMPLEMENT a duty loop — at
// which point it is measuring bench code, not the product. "Measuring the wrong loop" is not a bug to be
// detected here; it is a program that cannot be written. Likewise the ITERATION COUNT is not free-floating:
// `iterations == clock_reads × CLOCK_REFRESH_CYCLES`, where the constant is the PRODUCT's (`pub`, not a
// bench literal) and the reads are counted by a clock that only the product's own duty loop ever calls.
//
// SO THE WITNESS'S REAL TEETH ARE THESE THREE, AND ONLY THESE:
//   1. A LYING OR VIRTUALIZED WALL CLOCK — and this is the strongest reason it exists. The probe's
//      `Instant` is a SANDBOX-PROVIDED clock; `usage_usec` comes from the HOST kernel's cgroup accounting.
//      If gVisor's virtualized time diverges from real CPU accounting, the two derivations separate — and
//      without this witness we would have published a `cycle_cost` denominated in a clock the sandbox made
//      up. This is the M6 ALIBI PROBLEM RECURRING IN THE TIME DIMENSION rather than the cgroup dimension.
//   2. UNACCOUNTED TIME (the conservation law). For a SPIN cell, voluntary park is zero by definition, so
//      `wall − cpu − throttled ≈ 0` MUST hold. A material residual is time the box took from us and did
//      not account for: vCPU steal, preemption, or the gVisor Sentry burning CPU on our behalf —
//      hypothesis-(b) evidence arriving from an angle we did not plan for. "Where did the time go?" must
//      always have an answer; "we don't know" is a FINDING. Disclosed, NEVER gated.
//      ASYMMETRY — for a BACKOFF cell the residual is dominated by the INTENDED park and is large and
//      expected. The conservation law is a SPIN-CELL property. No test here may demand it close on backoff.
//   3. D13 AS A KERNEL-ACCOUNTED FACT (`--idle backoff` ⇒ `cpu ≪ wall`), rather than an inference from a
//      latency curve.
// ---------------------------------------------------------------------------------------------------

/// A fixture `cpu.stat` carrying a LARGE lifetime `usage_usec`, for the same reason the throttle
/// counters are large: a static fixture cannot change between the pre- and post-sweep reads, so the
/// honest DELTA is ZERO. A probe that stamps the RAW counter would report ~29 000 000 µs of CPU for a
/// two-second run — and would then "validate" every cell against a number it invented.
const FIXTURE_CPU_STAT_WITH_USAGE: &str = "usage_usec 29000000\n\
                                           user_usec 21000000\n\
                                           system_usec 8000000\n\
                                           nr_periods 9999\n\
                                           nr_throttled 4242\n\
                                           throttled_usec 7777777\n";

/// Build a fixture environment root exposing a cgroup (`cpu.max` + `cpu.stat`) and `/proc/version`.
fn cadence_env_root(tag: &str) -> PathBuf {
    let root = std::env::temp_dir().join(format!("conclave-l3c-cadence-envroot-{}-{tag}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    let cgroup = root.join("sys/fs/cgroup");
    let proc_dir = root.join("proc");
    std::fs::create_dir_all(&cgroup).expect("fixture cgroup dir must be creatable");
    std::fs::create_dir_all(&proc_dir).expect("fixture proc dir must be creatable");
    std::fs::write(cgroup.join("cpu.max"), "50000 100000\n").unwrap();
    std::fs::write(cgroup.join("cpu.stat"), FIXTURE_CPU_STAT_WITH_USAGE).unwrap();
    std::fs::write(
        proc_dir.join("version"),
        "Linux version 6.1.176-221.360.amzn2023.aarch64 #1 SMP Wed Jun 4 00:00:00 UTC 2025\n",
    )
    .unwrap();
    root
}

/// PROVES (the second witness is ABSENT-honest): where the kernel exposes no cgroup — this macOS dev box,
/// and any un-containerised run — the kernel-derived `cpu_cycle_cost_ns` is NULL. It is never fabricated,
/// and never reported as `0` (which would read as "this loop consumed no CPU per iteration", a plausible-
/// looking lie that would corrupt every comparison downstream).
///
/// ANTI-FAKE: `null` and `0` are the two tempting answers and only one is honest. The wall-derived
/// `cycle_cost_ns` must still be present — losing the cgroup must not cost us the primary number.
///
/// NOTE the field must be PRESENT-AND-NULL, not ABSENT. `serde_json::Value["missing_key"]` evaluates to
/// `Null`, so a naive `is_null()` check is satisfied by an artifact that never emits the field at all —
/// a vacuous green. (It was: this test passed against a build with no such field.) So it asserts on
/// `get(...)` and requires `Some(Null)`: the schema must always carry the key, and its VALUE says
/// whether the fact was captured.
#[test]
fn cadence_kernel_derived_cycle_cost_is_null_when_the_kernel_exposes_no_cgroup() {
    let (artifact, _printed) = run_cadence_with("witness-absent", "spin", 2, &[]);

    let field = artifact
        .get("cpu_cycle_cost_ns")
        .unwrap_or_else(|| panic!("the artifact must ALWAYS carry `cpu_cycle_cost_ns` (null when the kernel exposes no cgroup) — an ABSENT key is not the same as a captured-and-empty fact, and a reader cannot tell 'not measured' from 'not emitted'; got: {artifact:#}"));
    assert!(
        field.is_null(),
        "with no cgroup the kernel-derived cycle_cost must be NULL — never 0, which would read as `this \
         loop consumed no CPU per iteration` and would silently corrupt any comparison made against it. \
         Got: {field}"
    );
    assert!(
        u64_field(&artifact, "cycle_cost_ns") > 0,
        "the WALL-derived cycle_cost must still be present without a cgroup — the dev box is where the \
         probe is developed and cross-validated; losing the primary number off-Linux is not acceptable"
    );
}

/// PROVES (the second witness is a Δ, not a lifetime counter — the same trap as the throttle counters):
/// `cpu_cycle_cost_ns` is derived from the POST-minus-PRE `usage_usec`, so a STATIC fixture — whose
/// counter cannot move — yields exactly ZERO, not the fixture's large lifetime value.
///
/// ANTI-FAKE, and it is load-bearing: the fixture claims 29 000 000 µs (29 CPU-seconds) of lifetime
/// usage. A probe that stamped the RAW counter would report ~29 s of CPU consumed during a 2-second run
/// — an absurdity, but one that produces a perfectly plausible-looking `cpu_cycle_cost_ns` that nobody
/// would question. In a real container, start-up CPU alone guarantees a large lifetime `usage_usec`, so
/// a raw-counter implementation would "validate" every cell against a number that has nothing to do with
/// the measured window. Zero is the only honest answer for a fixture that did not move.
#[test]
fn cadence_kernel_derived_cycle_cost_is_a_pre_post_delta_never_a_lifetime_counter() {
    let root = cadence_env_root("witness-delta");
    let (artifact, _printed) = run_cadence_with("witness-delta", "spin", 2, &["--env-root", &root.to_string_lossy()]);

    let cpu_derived = artifact["cpu_cycle_cost_ns"]
        .as_u64()
        .unwrap_or_else(|| panic!("with a cgroup present, cpu_cycle_cost_ns must be an integer; got: {artifact:#}"));
    assert_eq!(
        cpu_derived, 0,
        "cpu_cycle_cost_ns must come from the POST-minus-PRE `usage_usec` delta. This fixture's cpu.stat \
         never moves, so the honest delta is 0 — but it carries a 29 000 000 µs LIFETIME usage, and the \
         probe reported {cpu_derived} ns/iteration. Stamping the raw counter means every cell in a real \
         container (where start-up CPU alone guarantees a large lifetime usage) gets 'validated' against \
         a number with no relation to the measured window"
    );

    // And the delta must be visible in the raw facts too, not only in the derived figure.
    let delta = &artifact["provenance"]["env_facts"]["cpu_stat_delta"];
    assert_eq!(
        delta["usage_usec"].as_u64(),
        Some(0),
        "env_facts.cpu_stat_delta must carry `usage_usec` (the new fact this witness rests on), as a \
         pre/post delta like its siblings; got: {delta:#}"
    );

    let _ = std::fs::remove_dir_all(&root);
}

/// PROVES (the identity is DISCLOSED and a non-closing one is LOUD — never gated): the probe emits the
/// `wall ≈ cpu + throttled` identity with its residual, and when the identity does NOT close it says so
/// LOUDLY — while still exiting zero and still marking the run `valid`.
///
/// A residual is a FINDING, not an authenticity failure. Under gVisor the Sentry burns CPU on our behalf,
/// so the identity is EXPECTED not to close — and that non-closure is itself hypothesis-(b) evidence.
/// Refusing on it would discard precisely the anomaly we went to the pod to see. So the contract is:
/// emit it, shout about it, never gate it.
///
/// THE ASYMMETRY, and it is why no test here demands the identity CLOSE: the conservation law
/// (`wall − cpu − throttled ≈ 0`) is a SPIN-CELL property, because voluntary park is zero by definition
/// only under spin. A BACKOFF cell's residual is dominated by the INTENDED park — large, correct, and
/// expected. A test that demanded closure would fire on every backoff cell in the matrix and would be
/// "fixed" by weakening it. So this test asserts the residual is DISCLOSED and its arithmetic is right;
/// interpreting the residual is the operator's job, and the spin/backoff distinction is theirs to make.
///
/// ANTI-FAKE: this fixture makes the identity fail to close BY CONSTRUCTION (a static cpu.stat ⇒ Δcpu = 0
/// and Δthrottled = 0, while the wall clock really advanced ~2 s), so the loud path is exercised on the
/// dev box rather than only in the pod. A probe that silently swallows a non-closing identity — or that
/// marks the run invalid / exits non-zero over it — fails here.
#[test]
fn cadence_discloses_a_non_closing_wall_cpu_identity_loudly_and_still_publishes() {
    let root = cadence_env_root("witness-identity");
    let (artifact, printed) = run_cadence_with("witness-identity", "spin", 2, &["--env-root", &root.to_string_lossy()]);

    // `run_cadence_with` already asserted exit-zero and `valid: true` — i.e. a non-closing identity is
    // NOT an authenticity failure. That is the point of this test as much as the loudness below.
    let wall = u64_field(&artifact, "wall_ns");
    let residual = artifact["identity_residual_ns"].as_i64().unwrap_or_else(|| {
        panic!("the artifact must disclose `identity_residual_ns` = wall_ns - cpu_ns - throttled_ns; got: {artifact:#}")
    });
    assert_eq!(
        artifact["identity_closes"].as_bool(),
        Some(false),
        "with a static cpu.stat the deltas are zero while the wall clock really advanced, so the identity \
         `wall ≈ cpu + throttled` CANNOT close — the probe must say so, not paper over it; got: {artifact:#}"
    );
    // Δcpu = 0 and Δthrottled = 0, so the residual IS the whole wall window. This pins the arithmetic.
    assert_eq!(
        residual, wall as i64,
        "identity_residual_ns must be wall_ns - cpu_ns - throttled_ns. Both deltas are zero here, so the \
         residual must equal the whole {wall} ns window; got {residual}"
    );
    assert!(
        printed.to_uppercase().contains("IDENTITY") || printed.to_uppercase().contains("RESIDUAL"),
        "a non-closing identity must be stated LOUDLY on the operator's output — under gVisor the Sentry \
         burns CPU on our behalf and the identity is EXPECTED not to close, which is itself hypothesis-(b) \
         evidence. Silently swallowing it discards the anomaly we went to the pod to find; printed:\n{printed}"
    );

    let _ = std::fs::remove_dir_all(&root);
}

/// PROVES (**D13 AS A KERNEL-ACCOUNTED FACT**): a `--idle backoff` duty loop consumes FAR less CPU than
/// wall time, while `--idle spin` consumes essentially all of it. This turns "spin burns the quota, park
/// doesn't" from an inference off a latency curve into a measured, kernel-attested fact.
///
/// It runs on the DEV BOX with no cgroup at all, because the second witness does not have to be
/// `cpu.stat`: `ps -o time=` is the same kernel accounting, reached another way. So D13's mechanism is
/// pinned in the everyday suite, not only in the pod — and the pod's `usage_usec` derivation is then the
/// same claim measured with the instrument the pod actually has.
///
/// ANTI-FAKE, and it is strictly stronger than the iteration-rate divergence already pinned in
/// [`cadence_idle_flag_changes_the_iteration_rate_by_orders_of_magnitude`]: a fake `--idle` could in
/// principle fudge an ITERATION COUNT (it is a number the probe computes), but it cannot make the kernel
/// report CPU seconds the process did not spend. The two arms are observed under identical box load, so
/// the verdict is a differential.
///
/// ★ IRREDUCIBLY LOAD-COUPLED BY DESIGN — DO NOT LOOSEN THE `SPIN_MIN_CPU_RATIO` (0.5) BOUND (DEBT-3
/// prong-3). ★ The spin assertion below asserts a spin duty actually SPUN (consumed >= half a core). Under
/// genuine EXTERNAL CPU starvation — a box driven to a pathological load by UNRELATED processes (measured:
/// ~12 spinners, load avg ~142, the spin arm got 0.41) — this FAILS, and that failure is the guard
/// WORKING, not a flake to engineer away: a starved spin loop's `cycle_cost = wall / iterations`
/// denominator is precisely the CONTAMINATED quantity this witness exists to refuse (rule 6 — gate on
/// PHYSICS). Loosening the bound to survive pathological load would blind the exact defect it guards. This
/// is the same irreducible category as a floor-probe sustain assertion failing on a box that genuinely
/// cannot sustain (DEBT-3 prong-3): the coupling is deliberate, not a defect. It is in its operating
/// envelope at realistic `just ci` load — measured GREEN across a full-suite `just test` 3× under 6 CPU
/// spinners (load ~24-47), where the DEBT-13 committed-grid sustain flake was fixed; it is expected to
/// fail ONLY under artificial starvation no real gate imposes, so do NOT stress it at 12+ spinners.
#[test]
fn cadence_backoff_burns_far_less_cpu_than_wall_while_spin_consumes_it_all() {
    /// Wall window each arm is observed over.
    const WINDOW: Duration = Duration::from_secs(5);
    /// Where the CPU is sampled (before the run ends, so `ps` still has a live pid).
    const SAMPLE_AT: Duration = Duration::from_secs(3);
    /// A SPINNING duty loop is always runnable: it must consume most of its wall time as CPU.
    const SPIN_MIN_CPU_RATIO: f64 = 0.5;
    /// A PARKED duty loop wakes at most once per 1 ms park: its real figure is a few milliseconds over
    /// seconds of wall time. 0.2 is two orders of magnitude of slack and still 2.5× below the spin bound.
    const BACKOFF_MAX_CPU_RATIO: f64 = 0.2;

    let _serial = common::floor_serial();

    let spawn = |idle: &str| {
        let out = out_path(&format!("witness-cpu-{idle}"));
        let child = Command::new(env!("CARGO_BIN_EXE_floor"))
            .args([
                "--probe",
                "cadence",
                "--idle",
                idle,
                "--duration",
                &WINDOW.as_secs().to_string(),
                "--out",
                &out.to_string_lossy(),
                "--env-note",
                "l3c-1-cadence cpu-witness",
                "--run",
                "l3c-1-cadence-cpu-witness",
            ])
            .stdout(Stdio::null())
            .spawn()
            .expect("floor binary must be invocable");
        (child, out)
    };

    // Both arms in ONE window under identical load: a differential, not two absolutes.
    let started = Instant::now();
    let (mut spin, spin_out) = spawn("spin");
    let (mut backoff, backoff_out) = spawn("backoff");

    while started.elapsed() < SAMPLE_AT {
        std::thread::sleep(POLL);
    }
    let spin_cpu = cpu_seconds(spin.id());
    let backoff_cpu = cpu_seconds(backoff.id());
    let wall = started.elapsed().as_secs_f64();

    let _ = spin.wait();
    let _ = backoff.wait();
    let _ = std::fs::remove_file(&spin_out);
    let _ = std::fs::remove_file(&backoff_out);

    assert!(
        backoff_cpu <= BACKOFF_MAX_CPU_RATIO * wall,
        "D13, kernel-accounted: a PARKED duty loop must not burn its quota. Over {wall:.2} wall-seconds \
         the backoff arm consumed {backoff_cpu:.2} CPU-seconds (ratio {:.2}, bound {BACKOFF_MAX_CPU_RATIO}). \
         A parked node that burns a core is still BusySpin — and the kernel cannot be fooled about CPU it \
         did not hand out. (spin arm: {spin_cpu:.2}s)",
        backoff_cpu / wall
    );
    assert!(
        spin_cpu >= SPIN_MIN_CPU_RATIO * wall,
        "a SPINNING duty loop is always runnable and must consume most of its wall time as CPU: it took \
         only {spin_cpu:.2} CPU-seconds over {wall:.2} wall-seconds (ratio {:.2}, bound \
         {SPIN_MIN_CPU_RATIO}). If spin is NOT consuming its wall time, then `cycle_cost = wall / \
         iterations` is charging the loop for time it never ran — the contaminated-denominator failure \
         this witness exists to detect",
        spin_cpu / wall
    );
    assert!(
        spin_cpu > backoff_cpu * 2.0,
        "the two arms must be unambiguously separated in the same window: spin {spin_cpu:.2}s vs backoff \
         {backoff_cpu:.2}s"
    );
}
