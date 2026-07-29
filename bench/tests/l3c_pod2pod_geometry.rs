//! L3.C-3 — **THE TWO-POD GEOMETRY** (design D7/D8), and the fail-closed CLI that guards it.
//!
//! # The gap this file closes (the Step-2 author named it and could not test it)
//!
//! > *"`--listen-addr` and the two-pod geometry (D7) — I test only that the MANIFEST ratifies it. The flag
//! > itself wants a fail-closed CLI test … **it is a real hole today**: `session_tcp.rs:415` hard-binds
//! > `Ipv4Addr::LOCALHOST` and all 12 session cells would die `ECONNREFUSED` **after the cluster is paid
//! > for.**"*
//!
//! M9 measured the two-CONTAINER fix dead under gVisor: a driver and a node in one runsc pod land in ONE
//! *unlimited* sandbox scope under ONE shared pod quota, so the busy-spinning pacer eats the node's budget
//! and throttles itself — coordinated omission injected straight into the instrument. The session cells
//! therefore become TWO PODS, which means the driver must bind an address the OTHER POD can reach.
//!
//! # What this file pins
//!
//!  1. **THE DEFAULT IS BYTE-IDENTICAL.** Absent `--listen-addr`, the driver binds `127.0.0.1` and records
//!     `session-tcp-rt` — the committed baseline's path and the committed baseline's id.
//!  2. **THE METRIC FOLLOWS THE PHYSICAL PATH**, not a flag anybody can forget. A driver bound to a routable
//!     address is reachable from another pod, so the round-trip crosses a CNI/veth hop — a DIFFERENT path,
//!     and therefore `session-pod2pod-rt`. *The differ keys on `metric`*: a pod-to-pod curve recorded under
//!     the loopback baseline's id would be diffed against a baseline measured over a different physical
//!     path, and the ~10–30 µs the hop costs would be published as a REGRESSION of the layer.
//!  3. **THE FLOOR EXISTS, AND IT IS A FLOOR.** *Renaming a layer cell is not running a floor cell.* The
//!     pod2pod LAYER needs a same-geometry FLOOR (`tcp-pod2pod-rt`) to stand on — the L1/L2/L3.1a gating
//!     discipline. `TcpProbe` had no external-peer mode at all; now `tcp-echo --listen` binds and
//!     `floor --probe tcp --peer` connects out, and this file drives that path end to end.
//!  4. **FAIL-CLOSED, BEFORE ANY SOCKET.** A bogus IP, the WILDCARD, or a contradictory pair of rendezvous
//!     flags exits non-zero at once — in the pod, a mis-rendered manifest must fail LOUDLY, not measure the
//!     wrong geometry.
//!
//! # Why the ECHO listens while the session DRIVER listens
//!
//! `tcp-echo --connect` REFUSES a non-loopback target, and that refusal is a live behavioural guard
//! (`tcp_crossing.rs::tcp_echo_refuses_a_non_loopback_connect_target`, SPEC §7). We are not weakening it to
//! build a floor. So the geometry is INVERTED instead: the echo binds its own pod IP and the driver connects
//! out. The measured path is the same either way — one established TCP connection across one CNI/veth hop;
//! the direction of the initial SYN is not on the measured hot path — and no measurement peer ever gains the
//! ability to connect off-host.

use std::io::{BufRead, BufReader};
use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

use conclave_bench::probes::session_tcp::{SESSION_POD2POD_METRIC, SESSION_TCP_METRIC, session_metric_for};
use conclave_bench::probes::tcp::{TCP_METRIC, TCP_POD2POD_METRIC, tcp_metric_for};
use serde_json::Value;

#[path = "common/mod.rs"]
mod common;
// Included for `process_tag` alone: it is the one place the L3.C suite's "a scratch root must be unique
// per INVOCATION, and digit-free" rule is stated and implemented, and duplicating the encoder here is how
// the two would silently diverge.
#[path = "common/hostfacts.rs"]
mod hostfacts;

/// The single low-anchor rate the two SWEEPING tests here pin — one rate keeps every run short.
///
/// It is **25**, not the committed grid's 10k, for the DEBT-13 reason the sibling floor probes carry: at
/// `--n 2000` the 10k anchor is a 0.2 s window with only 4.2 ms of sustain slack — the DANGER ZONE — and
/// this file's two real-sweep tests were MEASURED flaking there under 12 CPU spinners (session-default
/// 5/8, tcp-peer 4/8 FAILED, load avg to 51). A rate sustains iff its sweep overran the window `n/R` by
/// <= 2.04%, so the slack `(0.0204*n + 1)/R` has ratio `0.0204 + 1/n` to the window — maximised at small
/// `n`. At `--n 5, --rates 25` that is a 200 ms window carrying **44 ms** of slack (the busy-spinning
/// peers never go cold), measured 0 failures under 12 spinners. Full derivation:
/// `floor_ring_probe.rs::PIPELINE_RATES`. The fail-closed test never reaches a sweep (its invocations are
/// refused at the CLI), so this value is neutral for it. These sweeps pin a SINGLE anchor, not the
/// committed grid, so no committed-grid coverage is lost (that grid is locked by
/// `floor_session_probe`/`floor_tcp_probe`'s `…_sweeps_the_committed_grid_unchanged_when_rates_is_absent`).
const LOW_ANCHOR_RATE: &str = "25";

/// Samples per rate — deliberately SMALL so the pinned sweep's window `n/R` stays short at the low anchor
/// (at `--n 5, --rates 25` it is 200 ms; at the old `--n 2000` it would be 80 s). `<= SAMPLE_FLOOR`, so
/// `samples_for_rate` collapses to exactly this. Every assertion here is validity/identity, holding for
/// any `n >= 1`. See [`LOW_ANCHOR_RATE`].
const N: &str = "5";

/// How long a test waits for a spawned peer to announce its bound address.
const LISTEN_LINE_TIMEOUT: Duration = Duration::from_secs(30);

/// This binary's scratch directory, scoped to the PROCESS.
///
/// `CARGO_TARGET_TMPDIR` is package-shared and stable across invocations, so a fixed name here is the
/// same path in two concurrent `cargo test` invocations — and these tests write FIXED file names into it
/// (`session-default.json`, `tcp-peer.json`, and `never-written.json`, whose whole point is that it must
/// NOT exist). A peer process writing those out from under a running assertion is a silent wrong answer;
/// see `common/hostfacts.rs::process_tag` for the encoding and why it is digit-free.
fn out_dir() -> PathBuf {
    let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!("l3c-pod2pod-{}", hostfacts::process_tag()));
    std::fs::create_dir_all(&dir).expect("out dir");
    dir
}

/// PROVES (**the METRIC follows the PHYSICAL PATH**): a loopback bind is the loopback metric; a routable
/// bind is the pod-to-pod metric. For BOTH the session layer and the TCP floor.
///
/// P0 MADE UN-REPEATABLE: *"`SESSION_TCP_METRIC` is the committed LOOPBACK baseline's id and **the differ
/// keys on `metric`**. The two-pod cell is `session-pod2pod-rt`."* A pod-to-pod path recorded under the
/// loopback id is diffed against a baseline measured over a different physical path — and the CNI/veth hop
/// (~10–30 µs, and its coefficient does not even transfer across sandboxes) is then published as layer
/// overhead, or silently absorbed into the D10 ruler on the next recording.
///
/// ANTI-FAKE: the rule is DERIVED FROM THE ADDRESS, so it cannot be forgotten. An operator who passes the
/// pod IP gets the pod2pod metric whether they remember to ask for it or not — and one who passes nothing
/// gets the loopback metric, which is what the committed baseline is. There is no third option and no flag
/// to mistype. (The e2e arms below can only bind loopback on a dev box, which is exactly why this rule is
/// stated as a pure function of the address: it is the half that a laptop CAN prove.)
#[test]
fn the_metric_is_derived_from_the_physical_path_the_packets_take() {
    let loopback = IpAddr::V4(Ipv4Addr::LOCALHOST);
    let pod_ip: IpAddr = "10.0.1.23".parse().expect("a routable pod IP");

    assert_eq!(
        session_metric_for(loopback),
        SESSION_TCP_METRIC,
        "a driver bound to LOOPBACK can only be reached from its own network namespace — its own pod. That \
         is the path the committed `session-tcp-rt` baseline was recorded over, so it keeps that id."
    );
    assert_eq!(
        session_metric_for(pod_ip),
        SESSION_POD2POD_METRIC,
        "a driver bound to its POD IP is reachable from ANOTHER POD, so the measured round-trip crosses a \
         CNI/veth hop. That is a DIFFERENT PHYSICAL PATH and it must NEVER be recorded under the loopback \
         baseline's id — the drift differ keys on `metric`, and it would diff a two-pod curve against a \
         loopback baseline"
    );

    assert_eq!(tcp_metric_for(loopback), TCP_METRIC);
    assert_eq!(
        tcp_metric_for(pod_ip),
        TCP_POD2POD_METRIC,
        "and the FLOOR beneath that layer must move with it: *renaming a layer cell is not running a floor \
         cell*. The pod2pod layer needs a same-geometry floor, or the L1/L2/L3.1a gating discipline is \
         diffing a layer against a floor measured over a different wire"
    );
}

/// PROVES (**THE DEFAULT IS BYTE-IDENTICAL**): absent `--listen-addr`, `floor --probe session --listen`
/// binds `127.0.0.1` and records `session-tcp-rt`.
///
/// This is the co-equal oracle of the whole L3.C instrument effort: `just ci` diffs the committed
/// `session-tcp-rt` baseline, recorded on the D10 Graviton through the loopback topology. If the new flag
/// moved the bind address, the read deadline, or the metric BY DEFAULT, every one of those committed numbers
/// would silently mean something else.
///
/// ANTI-FAKE: the assertion is on the address `floor` ANNOUNCES (the one it really bound, from
/// `TcpListener::local_addr`) and on the metric in the artifact it WRITES — not on a flag it was passed.
#[test]
fn the_session_driver_binds_loopback_by_default_and_records_the_committed_metric() {
    let out = out_dir().join("session-default.json");
    let _serial = common::floor_serial();
    let mut floor = spawn_floor(&[
        "--probe",
        "session",
        "--listen",
        "0",
        "--listen-timeout",
        "20",
        "--rates",
        LOW_ANCHOR_RATE,
        "--n",
        N,
        "--warmup",
        "8",
        "--out",
        &out.to_string_lossy(),
        "--env-note",
        "l3c-pod2pod-default",
        "--run",
        "l3c-pod2pod-default",
    ]);
    let addr = announced_addr(&mut floor, "floor");
    assert!(
        addr.ip().is_loopback(),
        "absent `--listen-addr`, the session driver MUST bind loopback ({addr} is not): the committed \
         `session-tcp-rt` baseline was recorded through that topology, and a default that moved would make \
         every one of those numbers mean something else"
    );

    // The external node the two-pod cell would start in the OTHER POD — here, the same box.
    let mut node = Command::new(env!("CARGO_BIN_EXE_conclave-node"))
        .args(["--connect", &addr.to_string(), "--log-capacity", "8388608"])
        .spawn()
        .expect("conclave-node must be invocable");

    let status = floor.wait().expect("floor must exit");
    let _ = node.wait();
    assert!(
        status.success(),
        "floor --probe session --listen (default address) must complete a real sweep against an EXTERNALLY \
         started node"
    );

    let artifact: Value = serde_json::from_str(&std::fs::read_to_string(&out).expect("artifact")).expect("json");
    assert_eq!(
        artifact["metric"], SESSION_TCP_METRIC,
        "a LOOPBACK session sweep is the committed baseline's path, so it carries the committed baseline's \
         metric id"
    );
}

/// PROVES (**THE TWO-POD FLOOR EXISTS AND REALLY MEASURES**): `tcp-echo --listen` binds and announces, and
/// `floor --probe tcp --peer <addr>` connects OUT to it and records a real curve.
///
/// P0 MADE UN-REPEATABLE: *"`TcpProbe` has NO external-peer mode — it binds `127.0.0.1:0` and spawns its
/// echo child locally. **Build it**, or the pod2pod layer has no same-geometry floor to stand on."* A
/// ratified cell that does not exist is not a cell; it is a row in a table.
///
/// ANTI-FAKE: the echo here is a SEPARATE OS PROCESS that this driver did NOT spawn (it is started first,
/// announces its own port, and the driver connects out to it) — exactly the pod-to-pod rendezvous, minus the
/// CNI. If `--peer` fell back to spawning a local child, the peer we started would never be connected to and
/// this test would still pass — so the echo is spawned with a PIPED stdout and the driver is pointed at the
/// address IT announced, which a fallback cannot satisfy.
#[test]
fn the_tcp_floor_measures_against_an_external_peer_that_it_did_not_spawn() {
    // ★ ACQUIRE THE FLOOR SERIAL LOCK **BEFORE** SPAWNING THE PEER — the ordering is load-bearing. ★
    // `tcp-echo` is spawned with a 30 s `--accept-timeout`, which is meant to bound the MEASURED window.
    // `common::floor_serial()` (the DEBT-3 cross-binary lock) queues for up to `ACQUIRE_TIMEOUT` = 300 s
    // (`bench/tests/common/mod.rs`). With the spawn first, the peer's 30 s deadline also had to cover the
    // QUEUE WAIT, so under `cargo test --all` contention the echo hit its accept deadline and exited while
    // this test was still waiting for the lock — `floor` then failed `Connection refused (os error 61)`
    // against a peer that had already given up. A schedule-dependent failure, not a slow box: fixed by
    // ordering, never by raising the peer's timeout (which would only widen the window it can lose in).
    let _serial = common::floor_serial();
    let mut echo = Command::new(env!("CARGO_BIN_EXE_tcp-echo"))
        .args(["--listen", "127.0.0.1:0", "--accept-timeout", "30"])
        .stdout(Stdio::piped())
        .spawn()
        .expect("tcp-echo must be invocable");
    let addr = announced_addr(&mut echo, "tcp-echo");

    let out = out_dir().join("tcp-peer.json");
    let status = Command::new(env!("CARGO_BIN_EXE_floor"))
        .args([
            "--probe",
            "tcp",
            "--peer",
            &addr.to_string(),
            "--rates",
            LOW_ANCHOR_RATE,
            "--n",
            N,
            "--warmup",
            "8",
            "--out",
            &out.to_string_lossy(),
            "--env-note",
            "l3c-tcp-peer",
            "--run",
            "l3c-tcp-peer",
        ])
        .status()
        .expect("floor must be invocable");
    let _ = echo.wait();
    assert!(
        status.success(),
        "floor --probe tcp --peer <addr> must complete a real sweep against an EXTERNAL tcp-echo peer — the \
         `tcp-pod2pod-rt` FLOOR cell the two-pod session LAYER stands on"
    );

    let artifact: Value = serde_json::from_str(&std::fs::read_to_string(&out).expect("artifact")).expect("json");
    assert_eq!(
        artifact["metric"], TCP_METRIC,
        "the peer here is on LOOPBACK, so the measured path IS the loopback floor's path and the metric is \
         the loopback floor's id. The metric follows the PATH, never the mode: an external peer reached over \
         loopback is not a pod-to-pod measurement, and pretending otherwise would fabricate a CNI hop that \
         never happened"
    );
    assert!(
        artifact["valid"].as_bool().unwrap_or(false),
        "the external-peer sweep must record a real curve: {artifact:#}"
    );
}

/// PROVES (**FAIL-CLOSED, BEFORE ANY SOCKET**): every way of mis-rendering the two-pod geometry exits
/// non-zero at once.
///
/// In the pod these values come from a MANIFEST — the downward API's `status.podIP` interpolated into an
/// arg list. A mis-rendered one must fail LOUDLY at start-up, because the alternative is a cell that binds
/// the wrong thing, measures the wrong geometry, and publishes a number nobody can attribute — after the
/// cluster is paid for.
///
/// The WILDCARD is refused on purpose: D7 says the driver binds *"its **own pod IP** — not `0.0.0.0`,
/// keeping the §7 posture as tight as a pod allows"*. A measurement peer that listens on every address on
/// the host is a wider posture than the geometry needs, and "wider than it needs" is how a measurement rig
/// becomes a security finding.
#[test]
fn a_misrendered_two_pod_geometry_fails_closed_before_any_socket_is_opened() {
    let out = out_dir().join("never-written.json");

    // (1) floor --listen-addr: the WILDCARD and a bogus value.
    for (tag, addr) in [
        (
            "the WILDCARD (D7: bind the pod IP, never every address on the host)",
            "0.0.0.0",
        ),
        ("a bogus IP (a mis-rendered downward-API value)", "not-an-ip"),
        ("an IPv6 wildcard", "::"),
    ] {
        let output = Command::new(env!("CARGO_BIN_EXE_floor"))
            .args([
                "--probe",
                "session",
                "--listen",
                "7777",
                "--listen-addr",
                addr,
                "--rates",
                LOW_ANCHOR_RATE,
                "--n",
                N,
                "--out",
                &out.to_string_lossy(),
                "--env-note",
                "fail-closed",
                "--run",
                "fail-closed",
            ])
            .output()
            .expect("floor must be invocable");
        assert!(
            !output.status.success(),
            "floor --listen-addr {addr:?} must exit NON-ZERO — {tag}. It must fail BEFORE the sweep, not \
             after: stdout: {}\nstderr: {}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        );
        assert!(
            !out.exists(),
            "and it must write NO ARTIFACT: an unmeasured cell must never be reported as a run"
        );
    }

    // (2) tcp-echo: the WILDCARD, and BOTH rendezvous flags at once.
    let wildcard = Command::new(env!("CARGO_BIN_EXE_tcp-echo"))
        .args(["--listen", "0.0.0.0:7777"])
        .output()
        .expect("tcp-echo must be invocable");
    assert!(
        !wildcard.status.success(),
        "tcp-echo --listen 0.0.0.0:7777 must exit NON-ZERO: a measurement peer binds the ONE address its \
         driver will reach it on, never every address on the host; stderr: {}",
        String::from_utf8_lossy(&wildcard.stderr)
    );

    let both = Command::new(env!("CARGO_BIN_EXE_tcp-echo"))
        .args(["--connect", "127.0.0.1:7777", "--listen", "127.0.0.1:7778"])
        .output()
        .expect("tcp-echo must be invocable");
    assert!(
        !both.status.success(),
        "tcp-echo --connect … --listen … must exit NON-ZERO: an echo either connects back to the driver that \
         spawned it (the loopback floor) or awaits a driver in another pod (the two-pod floor). Choosing one \
         for the operator would measure a geometry nobody asked for; stderr: {}",
        String::from_utf8_lossy(&both.stderr)
    );

    let neither = Command::new(env!("CARGO_BIN_EXE_tcp-echo"))
        .output()
        .expect("tcp-echo must be invocable");
    assert!(
        !neither.status.success(),
        "tcp-echo with NO rendezvous flag must exit NON-ZERO (no stub, no silent no-op)"
    );
}

/// PROVES (**the collector's CADENCE is a ratified parameter, not a default**): `l3c-hostfacts` refuses to
/// run without being told how often to sample, refuses a cadence slower than D3's ≥10 Hz, and refuses a
/// contradictory pair.
///
/// D3's bracketing is only as good as the SERIES it draws from: at 1 Hz the bracket quantizes to ±5 % of a
/// 20 s window, which is material for DEBT-7's coefficient. **A ratified design parameter that nothing
/// executable asserts is a parameter of which only one of *"the plan says X"* and *"the code does X"* is
/// true** — which is exactly how a ratified N=3×M=3 became a runner that did N=1.
///
/// And the in-process loop is not a nicety: a `while true; l3c-hostfacts --once; sleep 0.05; done` wrapper
/// is a process spawn plus a full re-parse of every containerd OCI spec, 20 times a second, inside the
/// 100 milli-CPU limit the collector was given so it would not perturb the node whose p99.9 we are
/// measuring. **A collector that throttles MISSES SAMPLES; a missed sample is a missing bracket; the gate
/// then refuses the cell** — and the instrument is defeated by the budget that was meant to protect the
/// subject.
#[test]
fn the_collectors_poll_cadence_is_required_bounded_and_unambiguous() {
    let facts = out_dir().join("facts");
    let run = |args: &[&str]| {
        let mut command = Command::new(env!("CARGO_BIN_EXE_l3c-hostfacts"));
        command.args([
            "--host-root",
            "/nonexistent-host-root",
            "--facts-dir",
            &facts.to_string_lossy(),
        ]);
        command.args(args);
        command.output().expect("l3c-hostfacts must be invocable")
    };

    for (tag, args) in [
        ("NO cadence at all", vec![]),
        ("BOTH --once and --interval-ms", vec!["--once", "--interval-ms", "50"]),
        ("a cadence SLOWER than D3's 10 Hz", vec!["--interval-ms", "1000"]),
        ("a zero interval (a busy-spin, not a poll)", vec!["--interval-ms", "0"]),
    ] {
        let output = run(&args);
        assert!(
            !output.status.success(),
            "l3c-hostfacts must exit NON-ZERO on `{tag}`; stderr: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        // It must refuse at the CLI, BEFORE it tries to read a host tree — otherwise the message an
        // operator sees is about a missing directory, and the real defect (a cadence nobody ratified) is
        // invisible.
        assert!(
            !String::from_utf8_lossy(&output.stderr).contains("containerd task directory"),
            "…and it must refuse at the CLI, before touching the host tree: the operator must see WHICH \
             parameter was wrong, not a downstream symptom of it. stderr: {}",
            String::from_utf8_lossy(&output.stderr)
        );
    }
}

// ─── helpers ─────────────────────────────────────────────────────────────────────────────────────────

/// Spawn `floor` with piped stdout so its `LISTEN addr=` announcement can be read.
fn spawn_floor(args: &[&str]) -> Child {
    Command::new(env!("CARGO_BIN_EXE_floor"))
        .args(args)
        .stdout(Stdio::piped())
        .spawn()
        .expect("floor must be invocable")
}

/// Read the `LISTEN addr=<ip:port>` line a peer announces BEFORE it starts waiting.
///
/// An ephemeral port (`:0`) has no other way of reaching the far side — in the pod, the manifest reads this
/// address (or the pod IP) and renders the other pod's command line from it. A peer that binds silently is a
/// rendezvous nobody can keep, so the line is part of the contract.
fn announced_addr(child: &mut Child, who: &str) -> SocketAddr {
    let stdout = child
        .stdout
        .take()
        .unwrap_or_else(|| panic!("{who} must have a piped stdout"));
    let deadline = Instant::now() + LISTEN_LINE_TIMEOUT;
    let mut reader = BufReader::new(stdout);
    let mut seen: Vec<String> = Vec::new();
    loop {
        assert!(
            Instant::now() < deadline,
            "{who} must print `LISTEN addr=<ip:port>` with the address it bound, before it starts waiting. \
             Waited {LISTEN_LINE_TIMEOUT:?}; lines seen: {seen:#?}"
        );
        let mut line = String::new();
        match reader.read_line(&mut line) {
            Ok(0) => panic!("{who} exited before announcing an address; lines seen: {seen:#?}"),
            Ok(_) => {
                if let Some(addr) = line.trim().strip_prefix("LISTEN addr=") {
                    // Put the reader back so the child's stdout is still drained by the OS pipe buffer.
                    child.stdout = Some(reader.into_inner());
                    return addr
                        .trim()
                        .parse()
                        .unwrap_or_else(|e| panic!("{who}'s LISTEN line must carry a socket address: {line:?}: {e}"));
                }
                seen.push(line);
            }
            Err(error) => panic!("{who}'s stdout could not be read: {error}"),
        }
    }
}
