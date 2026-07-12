//! L3.1b — the CO-EQUAL drift oracle (SPEC §6; L3.1b design §11), STRUCTURAL form. L3.1b reuses the
//! committed `session-tcp-rt` baseline with NO new D10 recording (operator directive), so the drift
//! oracle is not a new tail-percentile benchmark but a hard STRUCTURAL proof that the added liveness
//! work is OFF the measured command path: under a saturated, pipelined command burst the node reads the
//! REAL clock FAR fewer times than it processes commands — proving there is NO per-command clock read
//! (a syscall/vDSO call a batch/cache avoids, forbidden-pattern-2/6) on the measured path, so the reused
//! baseline stays honest.
//!
//! The mechanism (design §5/§11, Aeron's CachedNanoClock): the hot loop reads a CACHED `u64` and samples
//! the real clock only on a bounded cadence (`CLOCK_REFRESH_CYCLES`) or when idle. This test injects a
//! `Clock` that COUNTS `now_nanos()` calls; a writer thread pipelines a large command burst while a
//! reader thread drains the responses (so the node's ingress is saturated — work>0 nearly every cycle,
//! the busy cadence, not the idle cadence); the clock-read count accrued WHILE the burst is in flight
//! must be `≪ commands`. A naive per-command (or per-cycle-with-work) clock read accrues `≥ commands` and
//! FAILS. This is the co-equal oracle the implementer may not weaken.
//!
//! SECOND ARM (L3.1b-002, the load-bearing MEASURED-regime proof): the saturated burst above runs under
//! `backoff` idle with ~0 inter-command gap — a DIFFERENT regime from the committed `session-tcp-rt`
//! baseline, which is a SYNCHRONOUS ping-pong under `BusySpin` at the 10k/50k open-loop rates (a genuine
//! idle gap between commands). A per-command clock read that only fires AFTER an idle gap is INVISIBLE to
//! the saturated arm yet present in the measured regime (the drift reviewer measured the round-1 defect at
//! ~1.0 reads/command at a ~100µs gap while the saturated arm saw ~0.001/command). The second test
//! therefore drives a ping-pong under `BusySpin` with a ~100µs idle gap (the 10k rate) and asserts the
//! same structural invariant IN THE REGIME THE BASELINE WAS RECORDED — reads accrued during the window are
//! ≪ commands — so the reuse of `session-tcp-rt` is honest where it counts.
//!
//! INTENDED RED until Step 3. Asserts on an injected-clock read COUNT (a wire-external observable of the
//! node's syscall behavior) and on wire responses — never a node internal field.

#[path = "session_wire/mod.rs"]
mod wire;

use std::io::{Read, Write};
use std::net::TcpStream;
use std::time::{Duration, Instant};

use conclave_core::idle::IdleStrategy;

use wire::{
    FRAME_VERSION, REASON_OPEN, TYP_SESSION_EVENT, TYP_SESSION_RESPONSE, add_cmd, command_payload, frame,
    start_split_counting,
};

/// Commands in the pipelined burst — large so `burst / CLOCK_REFRESH_CYCLES` (the expected correct
/// number of real clock reads during the burst) is tiny relative to the burst, giving the assertion a
/// wide, non-flaky margin. Matched to the back-pressure burst so the pipeline is genuinely saturated.
const BURST: u64 = 50_000;

/// Log capacity sized to hold the whole burst's appends with headroom (the L2 log never wraps).
const LOG_CAPACITY: usize = 8 * 1024 * 1024;

/// The structural budget: real clock reads accrued DURING the burst must be below a quarter of the
/// command count. A correct cached-clock impl accrues `≈ burst / CLOCK_REFRESH_CYCLES` (design pins
/// `CLOCK_REFRESH_CYCLES = 1024`, so ≈ 49) plus a handful of idle-cadence reads (bounded by the injected
/// `backoff` idle strategy, which parks rather than spinning the count up). A naive per-command clock
/// read accrues `≥ BURST` — 4× above this ceiling — and FAILS. The wide margin (≈ 49 expected vs a 12 500
/// ceiling) is why this is a hard, non-flaky structural oracle rather than a fragile exact count.
const MAX_CLOCK_READS_DURING_BURST: u64 = BURST / 4;

/// A timeout far above the counting clock's fixed reported value, so the node never times out mid-burst
/// (the subject is the READ COUNT, not the timeout).
const NO_TIMEOUT: Duration = Duration::from_secs(3600);

/// Commands in the SYNCHRONOUS ping-pong that reproduces the MEASURED `session-tcp-rt` regime (design §11,
/// L3.1b-002). Large enough that the correct cadence-only read count is a small, stable fraction and the
/// per-command-read defect stands well clear of the budget; small enough that the paced window is well
/// under a second.
const PINGPONG_COMMANDS: u64 = 4_000;

/// The inter-command idle gap: ~one 10k-offered-rate period (100µs), the rate the committed
/// `session-tcp-rt` baseline was recorded at under `BusySpin` (the drift reviewer measured the round-1
/// quiet-transition defect at ~1.0 clock reads/command at this gap). This is PACING to reproduce the
/// open-loop regime — NOT synchronization (the blocking response read is the sync barrier). Applied via a
/// precise spin-wait (`pace`), never `thread::sleep`, so a coarse OS timer cannot overshoot the gap (a
/// ~1ms overshoot would inflate the node's per-gap cadence reads and could push the CORRECT code over the
/// budget — a false RED).
const PACING_GAP: Duration = Duration::from_micros(100);

/// The structural budget for the measured regime: fewer than ONE real clock read per TWO commands — a
/// threshold that directly refutes a per-command clock read (which accrues ≥ 1 per command ⇒ ≥
/// `PINGPONG_COMMANDS` ≈ 4000 in the window). A correct cadence-only clock (design §5: the real clock is
/// sampled once per `CLOCK_REFRESH_CYCLES`=1024 duty cycles and a COMMAND uses the CACHED value with NO
/// read) accrues a count that is CADENCE/SPIN-driven — `≈ window / (cycle_cost · CLOCK_REFRESH_CYCLES)` —
/// so it is LOAD- and BOX-sensitive: a faster non-blocking-`recv` duty cycle fits MORE cadence samples
/// into each fixed ~100µs gap ⇒ MORE reads. Measured on the dev macOS box, the correct code ranges from
/// ≈0.10 reads/command (≈390, under `just ci` PARALLEL load — the node is CPU-starved so fewer duty
/// cycles fit each gap; this is the gate condition) up to ≈0.34 reads/command (≈1338, dev-box ISOLATED —
/// the fast-syscall end). So the HONEST design margin vs this N/2 = 2000 ceiling is the isolated ≈1.5×,
/// and the real discriminator is the ≈2× separation from the ≈4000 (≈1.0/command) per-command defect —
/// NOT a wide 2.5×–7× cushion. The load-bearing invariant still holds cleanly: the budget refutes a
/// per-command read (which accrues ≥ N ≈ 4000), and because L3.1b reuses the byte-identical committed
/// `session-tcp-rt.json` baseline with NO new recording, the baseline REUSE is honest regardless of the
/// oracle's margin.
const MAX_CLOCK_READS_PINGPONG: u64 = PINGPONG_COMMANDS / 2;

/// Read one complete frame from a raw stream, or `None` on EOF/timeout/error.
fn read_frame(stream: &mut TcpStream) -> Option<(u8, u8, Vec<u8>)> {
    let mut header = [0u8; 8];
    stream.read_exact(&mut header).ok()?;
    let len = i32::from_le_bytes([header[0], header[1], header[2], header[3]]);
    if len < 8 {
        return None;
    }
    let mut payload = vec![0u8; (len as usize) - 8];
    stream.read_exact(&mut payload).ok()?;
    Some((header[4], header[5], payload))
}

/// PROVES (SPEC §6 / L3.1b design §11, the STRUCTURAL drift oracle — no per-command clock read on the
/// measured path): under a saturated pipelined burst of `BURST` commands, the node reads the injected
/// real clock FAR fewer than `BURST` times (below `MAX_CLOCK_READS_DURING_BURST`), while still answering
/// every command — so the liveness work is off the measured command path and the reused `session-tcp-rt`
/// baseline stays valid.
///
/// ANTI-FAKE: the injected `CountingClock` counts every `now_nanos()` the node performs; the count is a
/// wire-EXTERNAL observable of the node's syscall behavior, not an internal field. The burst is
/// pipelined (a writer thread outruns the reader) so the node's ingress is saturated — `total_work > 0`
/// nearly every cycle — which is exactly the busy cadence where a correct cached-clock samples the real
/// clock only once per `CLOCK_REFRESH_CYCLES`. The reads accrued WHILE the burst is in flight (between
/// the first and last response) must stay under a quarter of the command count. A naive implementation
/// that reads the clock once per command (or once per cycle-with-work — the forbidden per-command
/// syscall) accrues `≥ BURST`, 4× above the ceiling, and FAILS. The `backoff` idle strategy bounds any
/// idle-cadence reads (it parks on sustained zero-work) so the count cannot be inflated by ambient
/// spinning. Every command is also answered exactly once with the correct running-sum value, so the low
/// clock-read count is not achieved by dropping work. This oracle is co-equal with the behavioral tests;
/// the implementer may not weaken it.
#[test]
fn the_node_reads_the_real_clock_far_fewer_times_than_commands_under_a_pipelined_burst() {
    let (mut client, _stopper, clock) =
        start_split_counting(wire::NODE_TOKEN, LOG_CAPACITY, NO_TIMEOUT, IdleStrategy::backoff());
    client
        .set_read_timeout(Some(Duration::from_secs(20)))
        .expect("client read timeout");

    // Handshake synchronously so the writer and reader share the assigned session_id.
    client
        .write_all(&frame(wire::TYP_SESSION_CONNECT, wire::NODE_TOKEN))
        .expect("send SESSION_CONNECT");
    let (version, typ, payload) = read_frame(&mut client).expect("node must answer the handshake with a SESSION_EVENT");
    assert_eq!(version, FRAME_VERSION, "event frame version");
    assert_eq!(typ, TYP_SESSION_EVENT, "handshake reply must be a SESSION_EVENT");
    assert_eq!(payload[8], REASON_OPEN, "the correct token must OPEN the session");
    let session_id = u64::from_le_bytes(payload[0..8].try_into().unwrap());
    assert_ne!(session_id, 0, "an OPEN session_id must be non-zero");

    // Writer thread: pipeline the whole burst back-to-back so the node's ingress stays saturated.
    let mut writer = client.try_clone().expect("clone client for the writer thread");
    let writer_handle = std::thread::spawn(move || -> u64 {
        let mut written = 0u64;
        for seq in 1..=BURST {
            let operand = (seq % 97) + 1; // varying → the response value is the order-sensitive running sum
            let f = frame(
                wire::TYP_SESSION_COMMAND,
                &command_payload(session_id, seq, add_cmd(operand)),
            );
            if writer.write_all(&f).is_err() {
                break;
            }
            written += 1;
        }
        let _ = writer.flush();
        written
    });

    // Reader (main thread): drain every response. Snapshot the clock-read count at the FIRST response
    // (the node is now mid-burst, busy) and at the LAST — so the measured window is dominated by the
    // saturated busy phase and excludes pre-burst / post-burst idle sampling.
    let mut reads_at_first = 0u64;
    let mut running: u64 = 0;
    for seq in 1..=BURST {
        running = running.wrapping_add((seq % 97) + 1);
        let (echoed, value) = read_frame(&mut client)
            .and_then(|(_v, t, p)| {
                if t != TYP_SESSION_RESPONSE || p.len() != 16 {
                    return None;
                }
                let echoed = u64::from_le_bytes(p[0..8].try_into().unwrap());
                let value = u64::from_le_bytes(p[8..16].try_into().unwrap());
                Some((echoed, value))
            })
            .unwrap_or_else(|| {
                panic!("expected a SESSION_RESPONSE for seq={seq} — the node dropped/closed under the burst")
            });
        assert_eq!(
            echoed, seq,
            "responses must arrive in order, one per command (seq {seq})"
        );
        assert_eq!(
            value, running,
            "response value for seq={seq} must be the running register sum {running} — the low clock-read \
             count must not be bought by skipping/duplicating apply work"
        );
        if seq == 1 {
            reads_at_first = clock.read_count();
        }
    }
    let reads_at_last = clock.read_count();

    let written = writer_handle.join().expect("writer thread must not panic");
    assert_eq!(
        written, BURST,
        "the writer must have delivered ALL {BURST} commands (the pipeline was saturated)"
    );

    // The clock is a real, live production source: the node seeds liveness from it at construction and
    // samples it on the duty loop, so it must have been read at least once.
    assert!(
        reads_at_last >= 1,
        "the node must actually READ the injected clock (seed at construction + duty-loop sampling) — a \
         zero count means the clock/liveness duty is not wired at all"
    );

    // THE STRUCTURAL BUDGET: reads accrued during the saturated burst must be ≪ commands.
    let reads_during_burst = reads_at_last - reads_at_first;
    assert!(
        reads_during_burst < MAX_CLOCK_READS_DURING_BURST,
        "STRUCTURAL DRIFT: the node read the real clock {reads_during_burst} times while processing \
         {BURST} pipelined commands — it must stay below {MAX_CLOCK_READS_DURING_BURST} (≈ \
         BURST/CLOCK_REFRESH_CYCLES). A per-command clock read accrues ≥ {BURST} and fails here; a \
         per-command syscall on the measured path invalidates the reused session-tcp-rt baseline (design §11)"
    );
}

/// Precise spin-wait of `dur` on the CLIENT thread to PACE the next command — reproducing the open-loop
/// offered-rate idle gap the `session-tcp-rt` baseline was recorded under (a genuine ~100µs node idle
/// between commands, the 10k rate). This is PACING, not synchronization: the real sync barrier is the
/// blocking `read_exact` of each response. A spin-wait — never `thread::sleep` — so the gap is PRECISE; a
/// coarse-timer sleep can overshoot to ~1ms, which would inflate the node's per-gap cadence reads and make
/// the CORRECT (cadence-only) code spuriously exceed the budget.
fn pace(dur: Duration) {
    let deadline = Instant::now() + dur;
    while Instant::now() < deadline {
        std::hint::spin_loop();
    }
}

/// PROVES (SPEC §6 / L3.1b design §11, the MEASURED-regime drift oracle — no per-command clock read on the
/// path the reused `session-tcp-rt` baseline was recorded in): a SYNCHRONOUS ping-pong under `BusySpin`
/// with a ~100µs inter-command idle gap (the 10k open-loop rate) reads the injected real clock FAR fewer
/// than `PINGPONG_COMMANDS` times (below `MAX_CLOCK_READS_PINGPONG` = N/2), while answering every command
/// with the correct running-sum value — so a COMMAND never triggers a clock read and the baseline reuse is
/// honest in its OWN regime.
///
/// ANTI-FAKE (why the round-1 code is RED here and the correct fix is GREEN): the injected `CountingClock`
/// counts every `now_nanos()` the node performs — a wire-external observable, not an internal field. Unlike
/// the saturated-`backoff` arm (which has ~0 inter-command gap and therefore cannot SEE a read that only
/// fires after an idle gap), this arm makes the node GENUINELY IDLE ~one 10k-rate period between commands
/// (a precise spin-wait `pace`, so no coarse-timer overshoot inflates the node's idle cadence). The round-1
/// quiet-transition defect reads the clock FRESH on every idle→command transition ⇒ ~1.0 reads/command (the
/// drift reviewer's measured figure) ⇒ ≥ `PINGPONG_COMMANDS` reads in the window ⇒ 2× ABOVE the budget ⇒
/// FAILS. The corrected keepalive-only-fresh-read mechanism (design §5: a COMMAND refreshes the deadline
/// from the CACHED clock, sampling the real clock only on the `CLOCK_REFRESH_CYCLES` cadence) reads the
/// clock a number of times that scales with duty CYCLES, not commands — a cadence/spin-driven, load- and
/// box-sensitive count (≈0.10 reads/command ≈390 under parallel load up to ≈0.34 ≈1338 dev-box isolated)
/// ⇒ stays under the N/2 = 2000 budget (by only ≈1.5× at the isolated worst end) while sitting ≈2× clear
/// of the ≈1.0/command per-command defect ⇒ PASSES. The
/// window is bracketed between the first and last response (excluding pre/post-window idle sampling), and
/// every response is checked to be the order-sensitive running register sum, so the low read count cannot
/// be bought by dropping or reordering apply work. Co-equal with the behavioral tests; not weakenable.
#[test]
fn the_measured_ping_pong_regime_incurs_no_per_command_clock_read() {
    let (mut client, _stopper, clock) =
        start_split_counting(wire::NODE_TOKEN, LOG_CAPACITY, NO_TIMEOUT, IdleStrategy::BusySpin);
    client
        .set_read_timeout(Some(Duration::from_secs(20)))
        .expect("client read timeout");

    // Handshake synchronously so we hold the assigned session_id for the command stream.
    client
        .write_all(&frame(wire::TYP_SESSION_CONNECT, wire::NODE_TOKEN))
        .expect("send SESSION_CONNECT");
    let (version, typ, payload) = read_frame(&mut client).expect("node must answer the handshake with a SESSION_EVENT");
    assert_eq!(version, FRAME_VERSION, "event frame version");
    assert_eq!(typ, TYP_SESSION_EVENT, "handshake reply must be a SESSION_EVENT");
    assert_eq!(payload[8], REASON_OPEN, "the correct token must OPEN the session");
    let session_id = u64::from_le_bytes(payload[0..8].try_into().unwrap());
    assert_ne!(session_id, 0, "an OPEN session_id must be non-zero");

    // Synchronous ping-pong WITH an inter-command idle gap — the measured open-loop `BusySpin` regime the
    // committed session-tcp-rt baseline was recorded in. Snapshot the clock-read count at the FIRST
    // response and after the LAST, so the window brackets the paced command stream and excludes pre- and
    // post-window idle sampling (the same bracketing the saturated arm uses).
    let mut reads_at_first = 0u64;
    let mut running: u64 = 0;
    for seq in 1..=PINGPONG_COMMANDS {
        let operand = (seq % 97) + 1; // varying → the response value is the order-sensitive running sum
        running = running.wrapping_add(operand);

        client
            .write_all(&frame(
                wire::TYP_SESSION_COMMAND,
                &command_payload(session_id, seq, add_cmd(operand)),
            ))
            .unwrap_or_else(|e| panic!("send command seq={seq}: {e}"));

        // SYNC BARRIER: block on this command's response before pacing the next one (this blocking read —
        // NOT the pace below — is the synchronization).
        let (echoed, value) = read_frame(&mut client)
            .and_then(|(_v, t, p)| {
                if t != TYP_SESSION_RESPONSE || p.len() != 16 {
                    return None;
                }
                let echoed = u64::from_le_bytes(p[0..8].try_into().unwrap());
                let value = u64::from_le_bytes(p[8..16].try_into().unwrap());
                Some((echoed, value))
            })
            .unwrap_or_else(|| {
                panic!("expected a SESSION_RESPONSE for seq={seq} — the node dropped/closed under the ping-pong")
            });
        assert_eq!(
            echoed, seq,
            "ping-pong responses must arrive one-per-command in order (seq {seq})"
        );
        assert_eq!(
            value, running,
            "response value for seq={seq} must be the running register sum {running} — the low clock-read \
             count must not be bought by skipping/duplicating/reordering apply work"
        );

        if seq == 1 {
            reads_at_first = clock.read_count();
        }
        // PACE (not sync): let the node GENUINELY IDLE ~one 10k-rate period before the next command, so it
        // accrues a real idle gap like the recorded open-loop regime. No pace after the final command — the
        // window closes at the last response.
        if seq < PINGPONG_COMMANDS {
            pace(PACING_GAP);
        }
    }
    let reads_at_last = clock.read_count();

    // The clock is a real, live production source: the node seeds liveness from it at construction and
    // samples it on the duty-loop cadence, so it must have been read at least once (a zero count means the
    // clock/liveness duty is not wired at all — phantom).
    assert!(
        reads_at_last >= 1,
        "the node must actually READ the injected clock (seed at construction + duty-loop cadence) — a zero \
         count means the clock/liveness duty is not wired"
    );

    // THE STRUCTURAL BUDGET (measured regime): reads accrued during the paced ping-pong must be ≪ commands.
    let reads_during_window = reads_at_last.saturating_sub(reads_at_first);
    assert!(
        reads_during_window < MAX_CLOCK_READS_PINGPONG,
        "STRUCTURAL DRIFT (measured regime): across {PINGPONG_COMMANDS} synchronous BusySpin ping-pong \
         commands with a ~{gap}µs inter-command idle gap (the 10k-rate open-loop regime the session-tcp-rt \
         baseline was recorded in), the node read the real clock {reads_during_window} times — it must stay \
         below {MAX_CLOCK_READS_PINGPONG} (< one read per two commands). A per-command clock read (the \
         round-1 quiet-transition defect, ~1.0 reads/command) accrues ≥ {PINGPONG_COMMANDS} and FAILS here; \
         a per-command clock read on the measured command path invalidates the reused session-tcp-rt \
         baseline (design §11)",
        gap = PACING_GAP.as_micros(),
    );
}
