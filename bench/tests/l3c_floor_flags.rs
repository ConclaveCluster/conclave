//! L3.C-1 — the ADDITIVE `floor` flags (`--rates`, `--read-timeout`) proven through the production
//! entry point, with DEFAULT PRESERVATION as the co-equal oracle of this slice.
//!
//! # Why default preservation IS this slice's drift oracle
//!
//! L3.C-1 ships ZERO measurements and lands NOTHING on a measured per-sample path (every new flag is
//! parsed once, before the sweep; the environment facts are read once before and once after it). So
//! there is no new tail-percentile budget to assert — fabricating one would violate D3 ("no fabricated
//! figures"), the same honesty move `fmt_units.rs` makes for a display-only change.
//!
//! What this slice CAN break is the ruler itself. `just ci` diffs five peer floors and three layers
//! against COMMITTED baselines recorded on the D10 Graviton. If ANY default moves — the offered-rate
//! grid, the client read deadline, the node's idle strategy, the node's session timeout, or the
//! session probe's spawn-a-child topology — then a committed number moves and every D10 baseline in
//! `bench/baselines/` is silently invalidated. So the co-equal oracle of L3.C-1 is:
//!
//!   **absent the new flag, the observable behaviour is EXACTLY what it is today.**
//!
//! These tests assert that at the process boundary: the `RUN VALID` / `RUN INVALID` machine lines
//! `floor` prints name EXACTLY the committed grid when `--rates` is absent, and a `--rates` override
//! replaces it exactly. Sibling default-preservation tests live in `l3c_session_listen.rs` (the read
//! deadline + the spawn-a-child topology) and `l3c_node_cli.rs` (the node's idle + timeout defaults).
//!
//! # What is proven here
//!
//! Assertions are ONLY on outside-observables: the process exit code and the machine lines `floor`
//! prints (one per offered rate, VALID or INVALID — `run_probe` emits a line for every grid rate
//! regardless of sustainability, so the printed rate set is a deterministic, load-independent view of
//! the grid the binary actually swept). No internal field is inspected.
//!
//! COMPILES TODAY (only `CARGO_BIN_EXE_floor`). Behaviourally INTENDED-RED until Step 3 lands the
//! flags: today `floor --rates …` exits non-zero with "unexpected argument: --rates", so both the
//! override and the fail-closed tests are red for the WRONG reason and the default test is green (it
//! is the regression lock). Every `floor` spawn takes the DEBT-3 cross-binary `floor_serial()` lock.

use std::path::{Path, PathBuf};
use std::process::Command;

#[path = "common/mod.rs"]
mod common;

/// The COMMITTED ring grid (`probes::ring::RING_OFFERED_RATES_OPS_PER_SEC`), as LITERALS — the test
/// must not read the constant it is pinning, or a moved default would move the expectation with it.
const COMMITTED_RING_GRID: &[u64] = &[500_000, 1_000_000, 2_000_000, 4_000_000, 8_000_000];

/// The L3.C low-anchor rates (design §1: "~10k/50k/100k, where work ≪ quota so idle-burn is the only
/// discriminating variable"). Used here as the `--rates` override — every one of them is far below
/// the ring's committed grid, so a `floor` that ignored `--rates` would print the 500k..8M lines and
/// fail loudly rather than coincidentally agreeing.
const OVERRIDE_RATES: &[u64] = &[100_000, 200_000];

/// Samples per rate. `2000 <= SAMPLE_FLOOR`, so `samples_for_rate` collapses to exactly this ceiling
/// at every rate (the artifact is byte-identical to flat-n) and the sweep stays fast.
const N: u64 = 2000;

/// A unique `--out` path keyed by test tag + pid so parallel test binaries never collide.
fn out_path(tag: &str) -> PathBuf {
    std::env::temp_dir().join(format!("conclave-l3c-flags-{}-{tag}.json", std::process::id()))
}

/// Invoke `floor` with `args` and return `(success, stdout, stderr)`. Holds the DEBT-3 cross-binary
/// `floor_serial()` lock across `.output()` (this is a `CARGO_BIN_EXE_floor` spawn site).
fn run_floor(args: &[&str]) -> (bool, String, String) {
    let _serial = common::floor_serial();
    let output = Command::new(env!("CARGO_BIN_EXE_floor"))
        .args(args)
        .output()
        .expect("floor binary must be invocable");
    (
        output.status.success(),
        String::from_utf8_lossy(&output.stdout).into_owned(),
        String::from_utf8_lossy(&output.stderr).into_owned(),
    )
}

/// The offered rates named by the `RUN VALID` / `RUN INVALID` machine lines in `stdout`, in printed
/// order. `run_probe` emits exactly one line per swept rate whether or not it sustained, so this is
/// the rate GRID the binary swept — a deterministic observable that does not depend on how much
/// headroom the box happened to have.
fn swept_rates(stdout: &str) -> Vec<u64> {
    stdout
        .lines()
        .filter(|line| line.starts_with("RUN VALID ") || line.starts_with("RUN INVALID "))
        .filter_map(|line| {
            line.split_whitespace()
                .find_map(|token| token.strip_prefix("offered_ops_per_sec="))
                .and_then(|value| value.parse::<u64>().ok())
        })
        .collect()
}

/// Base args for a ring sweep writing to `out`, with the L3.C-1 flag under test appended by the caller.
fn ring_args(out: &Path, tag: &str) -> Vec<String> {
    vec![
        "--probe".to_string(),
        "ring".to_string(),
        "--out".to_string(),
        out.to_string_lossy().into_owned(),
        "--n".to_string(),
        N.to_string(),
        "--env-note".to_string(),
        format!("l3c-1-flags {tag}"),
        "--run".to_string(),
        format!("l3c-1-{tag}"),
    ]
}

/// PROVES (THE ADDITIVITY ORACLE): absent `--rates`, `floor` sweeps EXACTLY the committed offered-rate
/// grid — the same five rates, in the same order — so every committed D10 baseline and every `just ci`
/// diff keeps meaning what it meant before the flag existed.
///
/// ANTI-FAKE: the expected grid is a LITERAL, not a read of the constant being pinned, so an
/// implementer who "helpfully" retunes the default grid to the L3.C low anchors (the tempting shortcut
/// for M2) fails here — which is the whole point: a moved default silently invalidates the D10 ruler.
/// The rate list comes from the machine lines the binary printed, so it is the grid the sweep ACTUALLY
/// ran, not a config echo. This test is GREEN at HEAD by construction: it is the regression lock the
/// rest of the slice must not break.
#[test]
fn floor_sweeps_the_committed_grid_unchanged_when_rates_is_absent() {
    let out = out_path("default-grid");
    let args = ring_args(&out, "default-grid");
    let borrowed: Vec<&str> = args.iter().map(String::as_str).collect();
    let (success, stdout, stderr) = run_floor(&borrowed);
    let _ = std::fs::remove_file(&out);

    assert!(
        success,
        "floor --probe ring with no new flags must still exit zero; stdout:\n{stdout}\nstderr:\n{stderr}"
    );
    assert_eq!(
        swept_rates(&stdout),
        COMMITTED_RING_GRID.to_vec(),
        "absent --rates, floor MUST sweep the committed ring grid unchanged (a moved default \
         invalidates every committed D10 baseline and every `just ci` diff); stdout:\n{stdout}"
    );
}

/// PROVES (M2, the fix): `--rates <csv>` REPLACES the probe's committed grid with exactly the listed
/// offered rates, in order — the flag L3.C needs so a 0.5-CPU cell measures the low anchors instead of
/// marking every 500k–2M point `RUN INVALID` and publishing an EMPTY curve.
///
/// ANTI-FAKE: the override rates (100k/200k) are DISJOINT from the committed ring grid (500k–8M), so a
/// `floor` that parses `--rates` and ignores it, or appends instead of replacing, prints the committed
/// rates and fails. The rates are read back out of the machine lines the sweep printed, so a config
/// echo cannot satisfy it — the engine must have been driven over the overridden grid. The artifact's
/// existence is not asserted here; the printed grid is the observable.
#[test]
fn floor_rates_flag_replaces_the_committed_grid_exactly() {
    let out = out_path("rates-override");
    let mut args = ring_args(&out, "rates-override");
    args.push("--rates".to_string());
    args.push(
        OVERRIDE_RATES
            .iter()
            .map(u64::to_string)
            .collect::<Vec<String>>()
            .join(","),
    );
    let borrowed: Vec<&str> = args.iter().map(String::as_str).collect();
    let (success, stdout, stderr) = run_floor(&borrowed);
    let _ = std::fs::remove_file(&out);

    assert!(
        success,
        "floor --probe ring --rates 100000,200000 must exit zero (the in-process ring sustains both \
         low anchors trivially); stdout:\n{stdout}\nstderr:\n{stderr}"
    );
    assert_eq!(
        swept_rates(&stdout),
        OVERRIDE_RATES.to_vec(),
        "--rates must REPLACE the committed grid with exactly the listed rates, in order — not append \
         to it, not be silently ignored; stdout:\n{stdout}"
    );
}

/// PROVES (fail-closed CLI): every malformed or UNUSABLE `--rates` grid is refused with a non-zero
/// exit — never a silent fallback to the committed grid, and never a grid the measurement engine
/// cannot honestly sweep.
///
/// The four refusals and why each is a CORRECTNESS requirement, not taste:
///  * `0` — `harness::measure_rate` divides by the offered rate (`intended_offset_ns`); a zero rate is
///    a divide-by-zero panic. The engine's contract is "never panics for any rate >= 1", so the CLI is
///    the only place a zero can be refused.
///  * `abc` / empty — an unparseable grid must not degrade to the default (a silent fallback would
///    publish a cell measured at rates nobody asked for, labelled as if they were).
///  * descending / duplicate — `run_probe` derives `max_throughput_ops_per_sec` from `curve.last()`
///    and every committed artifact's curve is strictly ascending; a non-ascending grid produces an
///    artifact whose recorded max throughput is NOT its highest sustained rate, which the drift gate
///    would then diff as if it were. Strictly-ascending is the emitter-side half of that contract.
///
/// ANTI-FAKE: each rejected invocation must exit NON-ZERO. A `floor` that accepts the flag and falls
/// back to the committed grid exits ZERO and fails here; a `floor` that accepts `0` PANICS (also
/// non-zero, but the stderr assertion on a "rates"-naming diagnostic distinguishes a refusal from a
/// crash). The out file must NOT be written for a refused invocation — a refusal that still emits an
/// artifact would let a bad cell reach the differ.
///
/// THE POSITIVE CONTROL comes first, and is load-bearing: without it this test would pass at HEAD for
/// the WRONG reason (today every `--rates` invocation exits non-zero with "unexpected argument:
/// --rates", whose text even contains "rates"). The control pins that a WELL-FORMED grid is ACCEPTED,
/// so the refusals below can only be about the VALUE, never about the flag being unimplemented.
#[test]
fn floor_rates_flag_fails_closed_on_a_grid_the_engine_cannot_honestly_sweep() {
    let control_out = out_path("rates-control");
    let mut control = ring_args(&control_out, "rates-control");
    control.push("--rates".to_string());
    control.push("100000".to_string());
    let borrowed: Vec<&str> = control.iter().map(String::as_str).collect();
    let (control_ok, control_stdout, control_stderr) = run_floor(&borrowed);
    let _ = std::fs::remove_file(&control_out);
    assert!(
        control_ok,
        "POSITIVE CONTROL: a well-formed `--rates 100000` must be ACCEPTED — otherwise the refusals \
         below prove nothing about the VALUE (they would just be the flag not existing); \
         stdout:\n{control_stdout}\nstderr:\n{control_stderr}"
    );

    for (tag, grid) in [
        ("zero", "0"),
        ("zero-among-good", "100000,0,200000"),
        ("non-numeric", "100000,abc"),
        ("empty", ""),
        ("descending", "200000,100000"),
        ("duplicate", "100000,100000"),
    ] {
        let out = out_path(&format!("rates-bad-{tag}"));
        let _ = std::fs::remove_file(&out);
        let mut args = ring_args(&out, &format!("rates-bad-{tag}"));
        args.push("--rates".to_string());
        args.push(grid.to_string());
        let borrowed: Vec<&str> = args.iter().map(String::as_str).collect();
        let (success, stdout, stderr) = run_floor(&borrowed);
        let artifact_written = out.exists();
        let _ = std::fs::remove_file(&out);

        assert!(
            !success,
            "floor must exit NON-ZERO on the unusable grid --rates {grid:?} ({tag}) — never a silent \
             fallback to the committed grid, never a divide-by-zero panic; stdout:\n{stdout}\nstderr:\n{stderr}"
        );
        assert!(
            stderr.to_lowercase().contains("rates"),
            "the refusal must NAME the offending flag (a bare panic/backtrace is not a fail-closed \
             refusal); --rates {grid:?} stderr:\n{stderr}"
        );
        assert!(
            !artifact_written,
            "a refused --rates {grid:?} must NOT write an artifact — a half-written cell must never \
             reach the differ"
        );
    }
}

/// PROVES (M3, additivity half): `--read-timeout` is accepted by `floor` and is INERT for a probe with
/// no socket — a ring sweep passed the flag still sweeps the committed grid and exits zero, exactly as
/// it does today. (The flag's real teeth — that it moves the session/tcp client's read deadline, and
/// that absent it the deadline is 1 s — are proven at the wire in `l3c_session_listen.rs`, where a
/// silent node makes the deadline observable.)
///
/// ANTI-FAKE: pairing acceptance with the grid assertion means an implementer cannot "support" the
/// flag by making the ring arm take a different code path — the committed grid must still come out.
#[test]
fn floor_read_timeout_flag_is_additive_and_inert_for_a_socketless_probe() {
    let out = out_path("read-timeout-inert");
    let mut args = ring_args(&out, "read-timeout-inert");
    args.push("--read-timeout".to_string());
    args.push("5".to_string());
    let borrowed: Vec<&str> = args.iter().map(String::as_str).collect();
    let (success, stdout, stderr) = run_floor(&borrowed);
    let _ = std::fs::remove_file(&out);

    assert!(
        success,
        "floor --probe ring --read-timeout 5 must exit zero (the flag is additive; a socketless probe \
         ignores it); stdout:\n{stdout}\nstderr:\n{stderr}"
    );
    assert_eq!(
        swept_rates(&stdout),
        COMMITTED_RING_GRID.to_vec(),
        "--read-timeout must not disturb the committed grid; stdout:\n{stdout}"
    );
}

/// PROVES (fail-closed CLI): a malformed `--read-timeout` is refused with a non-zero exit rather than
/// silently falling back to the 1 s default — a cell whose read deadline silently reverted to 1 s
/// would drop the >1 s throttle stalls L3.C exists to measure (M3), and its curve would look perfectly
/// plausible.
///
/// The accepted form is a POSITIVE INTEGER NUMBER OF SECONDS (the repo's `--n` / `--warmup` /
/// `--timeout` idiom; a humantime-style `8s` would need a new dependency, which D9 does not license
/// for a CLI convenience). `0` is refused: `TcpStream::set_read_timeout(Some(ZERO))` is an error on
/// every platform, and a zero deadline would turn every sample into a lost one.
///
/// ANTI-FAKE: a `floor` that parses leniently (`unwrap_or(1)`) exits ZERO and fails here. The POSITIVE
/// CONTROL below is load-bearing for the same reason as the `--rates` one: without it, this test would
/// pass at HEAD merely because the flag does not exist yet, proving nothing about the VALUE.
#[test]
fn floor_read_timeout_flag_fails_closed_on_a_malformed_value() {
    let control_out = out_path("read-timeout-control");
    let mut control = ring_args(&control_out, "read-timeout-control");
    control.push("--read-timeout".to_string());
    control.push("5".to_string());
    let borrowed: Vec<&str> = control.iter().map(String::as_str).collect();
    let (control_ok, control_stdout, control_stderr) = run_floor(&borrowed);
    let _ = std::fs::remove_file(&control_out);
    assert!(
        control_ok,
        "POSITIVE CONTROL: a well-formed `--read-timeout 5` must be ACCEPTED, so the refusals below are \
         about the VALUE and not about the flag being unimplemented; \
         stdout:\n{control_stdout}\nstderr:\n{control_stderr}"
    );

    for (tag, value) in [
        ("zero", "0"),
        ("non-numeric", "abc"),
        ("humantime", "8s"),
        ("negative", "-1"),
    ] {
        let out = out_path(&format!("read-timeout-bad-{tag}"));
        let _ = std::fs::remove_file(&out);
        let mut args = ring_args(&out, &format!("read-timeout-bad-{tag}"));
        args.push("--read-timeout".to_string());
        args.push(value.to_string());
        let borrowed: Vec<&str> = args.iter().map(String::as_str).collect();
        let (success, stdout, stderr) = run_floor(&borrowed);
        let _ = std::fs::remove_file(&out);

        assert!(
            !success,
            "floor must exit NON-ZERO on --read-timeout {value:?} ({tag}) — a silent fallback to the \
             1 s default would delete the throttle stalls L3.C came to measure; stdout:\n{stdout}\nstderr:\n{stderr}"
        );
    }
}
