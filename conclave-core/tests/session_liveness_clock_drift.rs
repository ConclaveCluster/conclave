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
//! SECOND ARM (L3.1b-002, the MEASURED-regime wire-level oracle): the saturated burst above runs under
//! `backoff` idle with ~0 inter-command gap — a DIFFERENT regime from the committed `session-tcp-rt`
//! baseline, which is a SYNCHRONOUS ping-pong under `BusySpin` at the 10k/50k open-loop rates (a genuine
//! idle gap between commands). A per-command clock read that only fires AFTER an idle gap is INVISIBLE to
//! the saturated arm yet present in the measured regime (the drift reviewer measured the round-1 defect at
//! ~1.0 reads/command at a ~100µs gap while the saturated arm saw ~0.001/command). The second test
//! therefore drives a ping-pong under `BusySpin` with a ~100µs idle gap (the 10k rate) IN THE REGIME THE
//! BASELINE WAS RECORDED, and proves the per-command-read invariant with a BOX-INDEPENDENT DIFFERENTIAL.
//!
//! Why a differential (DEBT-5 resolved): the node's correct clock-read count in this regime is
//! CADENCE-denominated — the real clock is sampled once per `CLOCK_REFRESH_CYCLES` duty cycles, and the
//! number of cycles that fit into the test's fixed idle gaps scales with the box's per-cycle speed. So a
//! FIXED, COMMAND-denominated budget (the original `reads < commands/2`) could false-FAIL a CORRECT run on
//! a box materially faster per cycle. The fix CANCELS that box term algebraically: run TWO windows over the
//! SAME wall-duration `T` — window A with N commands one `PACING_GAP` apart, window B with N/2 commands at
//! DOUBLE the gap (so B spans the same `T`) — so the cadence reads (a function of `T`, identical in both)
//! SUBTRACT OUT. What survives `reads_A − reads_B` is purely the per-command term: correct code gives a
//! SMALL residual ≪ N/4 (two near-cancelling effects — window A's larger command count gives it a bit more
//! total wall-time ⇒ a few more cadence reads, while window B's higher idle-spin fraction gives it a higher
//! read RATE; measured ≈ +100–260 (isolated & lightly-loaded) vs the N/4 = 1000 ceiling on the dev box, and box-STABLE because it is a
//! round-trip-to-poll work ratio, not an absolute count), while a per-command read adds a decisive ≈ +N/2
//! that no box speed cancels. Asserting `reads_A − reads_B < N/4` is therefore
//! box-independent to first order — the DOMINANT box-scaling term (the unbounded 1/c_idle cadence-over-pacing term) cancels, leaving only a box-STABLE ratio residual (ρ=RTT/c_idle), ~5.6× from the narrow safe-direction false-FAIL corner. Both windows keep an
//! AC7-style environmental-validity guard (a starved window RUN-INVALID-skips rather than false-FAILs, so
//! the two windows are compared only when BOTH hit their shared paced `T` and the cadence term genuinely
//! cancels). The always-on box-independent backstop remains the deterministic single-thread oracle
//! `liveness_stale_anchor::a_command_cycle_reads_no_clock_and_the_clock_cadence_stays_bounded` (a
//! `Cell`-clock, no sockets/threads, that CANNOT flake and asserts the invariant on EVERY run). This arm
//! makes the reuse of `session-tcp-rt` honest in the recorded regime.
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

/// Commands in WINDOW A of the box-independent differential (design §2) — the full-rate arm of the
/// SYNCHRONOUS ping-pong that reproduces the MEASURED `session-tcp-rt` regime (design §11, L3.1b-002): `N`
/// commands one `PACING_GAP` apart, spanning the target wall-duration `T ≈ N · PACING_GAP`. Large enough
/// that the per-command-read defect's `+N/2` differential stands well clear of the `N/4` ceiling; small
/// enough that each window is well under a second.
const PINGPONG_COMMANDS: u64 = 4_000;

/// Commands in WINDOW B: HALF of window A's. Run at DOUBLE the gap (`2 · PACING_GAP`), window B spans the
/// SAME wall-duration `T` as window A (`(N/2) · 2·PACING_GAP = N · PACING_GAP = T`). Holding `T` fixed while
/// halving the command count is what makes the wall-time-driven cadence reads identical in both windows so
/// they CANCEL in the `reads_A − reads_B` differential — leaving only the per-command term the oracle tests.
const PINGPONG_COMMANDS_B: u64 = PINGPONG_COMMANDS / 2;

/// Window A's inter-command idle gap: ~one 10k-offered-rate period (100µs), the rate the committed
/// `session-tcp-rt` baseline was recorded at under `BusySpin` (the drift reviewer measured the round-1
/// quiet-transition defect at ~1.0 clock reads/command at this gap). Window B doubles it (`2 · PACING_GAP`)
/// to span the SAME wall-duration `T` with half the commands. This is PACING to reproduce the open-loop
/// regime — NOT synchronization (the blocking response read is the sync barrier). Applied via a precise
/// spin-wait (`pace`), never `thread::sleep`, so a coarse OS timer cannot overshoot the gap and inflate a
/// window's wall-time (which would break the `T_A ≈ T_B` premise the differential's cancellation rests on).
const PACING_GAP: Duration = Duration::from_micros(100);

/// The box-independent differential ceiling (design §2). The two windows are paced to the SAME wall-duration
/// `T`, so the correct code's clock reads — CADENCE-denominated, a function of `T` and NOT of command count
/// (design §5: the real clock is sampled once per `CLOCK_REFRESH_CYCLES`=1024 duty cycles; a COMMAND uses
/// the CACHED value with NO read) — are equal in both windows and CANCEL in `reads_A − reads_B`. That
/// cancellation removes the LOAD- and BOX-sensitive term entirely (`≈ T / (cycle_cost · CLOCK_REFRESH_CYCLES)`
/// scales with the box's per-cycle speed, but appears in BOTH windows), which is exactly the fixed-budget
/// fragility DEBT-5 recorded. What survives the subtraction is purely the per-command term: a per-command
/// clock read adds `N` reads to window A and `N/2` to window B ⇒ `reads_A − reads_B ≈ +N/2`, while correct
/// cadence-only code gives a SMALL residual ≪ N/4 — near zero, box-STABLE (it is a round-trip-to-poll work
/// ratio, `≈ (N/2)·ρ/1024` for `ρ` = duty-loop iterations per command round-trip, which scales with neither
/// box speed nor an absolute count), measured ≈ +100–260 (isolated & lightly-loaded) on the dev box. The ceiling is set at `N/4`, cleanly
/// between the two: a per-command defect (`+N/2` = 2000) FAILS, correct code (a small residual ≪ 1000)
/// PASSES, and — the point of the fix — there is NO absolute, command-denominated budget left to
/// false-FAIL a faster-per-cycle box.
/// L3.1b reuses the byte-identical committed `session-tcp-rt.json` baseline with NO new recording, so the
/// baseline REUSE is honest, and this differential now proves it box-independently in the recorded regime.
const DIFFERENTIAL_CLOCK_READ_CEILING: u64 = PINGPONG_COMMANDS / 4;

/// How many times the paced ping-pong window PAIR (window A then window B) is ATTEMPTED to obtain a
/// representative (non-starved) sample pair of the measured 10k regime before this arm declares the box
/// environmentally oversubscribed and skips — the SAME discipline the floor harness applies at AC7: an
/// unsustainable measurement is `RUN INVALID`,
/// excluded, NEVER a FAIL (gating on placement/oversubscription noise would violate the D10 reproducibility
/// bar). An environmental skip here leaves the per-command-read invariant fully proven this run anyway: the
/// always-on deterministic sibling oracle
/// (`liveness_stale_anchor::a_command_cycle_reads_no_clock_and_the_clock_cadence_stays_bounded`, a
/// single-thread `Cell`-clock with zero sockets/threads that CANNOT flake) asserts it on EVERY run.
const PINGPONG_ATTEMPTS: u32 = 3;

/// The rational multiple (`_NUMER`/`_DENOM` = 1.8×) of the intended window duration past which a ping-pong
/// window is treated as STARVED and excluded — now the CROSS-WINDOW COMPARABILITY bound the differential
/// rests on. The differential cancels the cadence term ONLY when both windows hit their shared paced target
/// `T` (so `cadence(T_A) ≈ cadence(T_B)`); the pacing is a precise spin-wait, so on any non-oversubscribed
/// box both windows land at `≈ T`. Under CPU oversubscription, though, the CLIENT thread is descheduled, so
/// a window's wall-clock time balloons far past its paced `T` and the BusySpin node fires extra cadence
/// reads across the stretched span — which no longer matches its partner window's, breaking the
/// cancellation. So BOTH windows must land within this ceiling of the SAME intended `T` to be comparable; a
/// window past it means the box could not sustain the regime, which is excluded (retry, then a loud
/// environmental skip) — never a FAIL. This is SAFE-DIRECTION: a real per-command read adds its `+N/2`
/// differential at NON-stretched, ~intended-length windows (its reads are per-COMMAND, not per-wall-time),
/// so it always lands within the ceiling and always FAILs the strict differential — a starved-window skip
/// can never HIDE a defect.
///
/// The multiple is inherited from the pre-differential v1.17 arm (where it was derived as the point below
/// the fixed-budget-reach wall-time). Under the differential its role is the tighter one above — keeping the
/// two windows' wall-times close enough that their cadence reads cancel — and it is amply conservative for
/// it: the intended `T` is 400ms of pacing (both windows: `N · 100µs` and `N/2 · 200µs`), and on the dev box
/// two representative windows land within microseconds of each other (both spin-paced to the same `T`), so
/// the surviving `reads_A − reads_B` sits near 0, far under the `N/4` = 1000 ceiling — while the always-on
/// deterministic sibling oracle backstops any residual box-conditional asymmetry regardless.
const STARVATION_WINDOW_NUMER: u32 = 9;
const STARVATION_WINDOW_DENOM: u32 = 5;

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

/// Run ONE paced synchronous `BusySpin` ping-pong window of `commands` commands, each `gap` apart, over
/// `client`, CONTINUING the session's monotonic `seq` and running register sum (the node fail-closes a
/// non-monotonic `seq`, so a subsequent window — window B, or a retried pair — EXTENDS the same command
/// stream; it is never reset to `seq = 1`). Every response is checked to be the order-sensitive running
/// register sum, so a low clock-read count can never be bought by dropping / duplicating / reordering apply
/// work. Returns the injected real-clock reads the node accrued DURING the window (bracketed
/// first-response..last-response, excluding pre/post-window idle sampling — the same bracketing the
/// saturated arm uses) and the window's wall-clock duration.
///
/// The two windows of the differential call this with `(N, PACING_GAP)` and `(N/2, 2·PACING_GAP)`, so both
/// span the SAME paced wall-duration `T`. The returned duration is the STARVATION observable: a
/// representative window lands near its intended open-loop pacing time `T`, while a window whose CLIENT
/// thread was descheduled runs many multiples of it (the caller excludes such a window as an AC7-style
/// unsustainable sample — never a FAIL). Both windows are the same `T`, so the node's wall-time-driven
/// cadence reads are equal in both and cancel in the caller's `reads_A − reads_B` differential.
fn run_pingpong_window(
    client: &mut TcpStream,
    clock: &wire::CountingClock,
    session_id: u64,
    seq: &mut u64,
    running: &mut u64,
    commands: u64,
    gap: Duration,
) -> (u64, Duration) {
    let mut reads_at_first = 0u64;
    let window_start = Instant::now();
    for i in 1..=commands {
        *seq += 1;
        let operand = (*seq % 97) + 1; // varying → the response value is the order-sensitive running sum
        *running = running.wrapping_add(operand);

        client
            .write_all(&frame(
                wire::TYP_SESSION_COMMAND,
                &command_payload(session_id, *seq, add_cmd(operand)),
            ))
            .unwrap_or_else(|e| panic!("send command seq={}: {e}", *seq));

        // SYNC BARRIER: block on this command's response before pacing the next one (this blocking read —
        // NOT the pace below — is the synchronization).
        let (echoed, value) = read_frame(client)
            .and_then(|(_v, t, p)| {
                if t != TYP_SESSION_RESPONSE || p.len() != 16 {
                    return None;
                }
                let echoed = u64::from_le_bytes(p[0..8].try_into().unwrap());
                let value = u64::from_le_bytes(p[8..16].try_into().unwrap());
                Some((echoed, value))
            })
            .unwrap_or_else(|| {
                panic!(
                    "expected a SESSION_RESPONSE for seq={} — the node dropped/closed under the ping-pong",
                    *seq
                )
            });
        assert_eq!(
            echoed, *seq,
            "ping-pong responses must arrive one-per-command in order (seq {})",
            *seq
        );
        assert_eq!(
            value, *running,
            "response value for seq={} must be the running register sum {} — the low clock-read count must \
             not be bought by skipping/duplicating/reordering apply work",
            *seq, *running
        );

        if i == 1 {
            reads_at_first = clock.read_count();
        }
        // PACE (not sync): let the node GENUINELY IDLE one open-loop period (`gap`) before the next command,
        // so it accrues a real idle gap like the recorded open-loop regime. No pace after the final command
        // — the window closes at the last response.
        if i < commands {
            pace(gap);
        }
    }
    let reads_during_window = clock.read_count().saturating_sub(reads_at_first);
    (reads_during_window, window_start.elapsed())
}

/// PROVES (SPEC §6 / L3.1b design §11, the MEASURED-regime drift oracle — no per-command clock read on the
/// path the reused `session-tcp-rt` baseline was recorded in): a SYNCHRONOUS ping-pong under `BusySpin` with
/// a ~100µs inter-command idle gap (the 10k open-loop rate) reads the injected real clock a number of times
/// that scales with WALL-TIME, not command count — proven by a BOX-INDEPENDENT DIFFERENTIAL — while
/// answering every command with the correct running-sum value, so a COMMAND never triggers a clock read and
/// the baseline reuse is honest in its OWN regime.
///
/// THE DIFFERENTIAL (design §2 — the DOMINANT box term cancelled (box-stable residual ratio remains), resolving DEBT-5): the node's correct
/// clock-read count here is CADENCE-denominated (design §5: sampled once per `CLOCK_REFRESH_CYCLES`=1024
/// duty cycles; a COMMAND uses the CACHED value with NO read), so the number of reads that fit into the
/// test's fixed idle gaps scales with the box's per-cycle speed. A FIXED, command-denominated budget could
/// therefore false-FAIL a CORRECT run on a faster-per-cycle box. So instead of one absolute budget, this
/// runs TWO windows over the SAME paced wall-duration `T` — WINDOW A is `PINGPONG_COMMANDS` (`N`) commands
/// one `PACING_GAP` apart, WINDOW B is `N/2` commands at DOUBLE the gap (so B spans the same `T`) — and
/// asserts `reads_A − reads_B < N/4`. The wall-time-driven cadence reads (`≈ T / (cycle_cost ·
/// CLOCK_REFRESH_CYCLES)`, the ONLY box-dependent quantity) are equal in both windows and CANCEL in the
/// subtraction; what survives is purely the per-command term the oracle is testing for.
///
/// ANTI-FAKE (why the round-1 code is RED here and the correct fix is GREEN): the injected `CountingClock`
/// counts every `now_nanos()` the node performs — a wire-external observable, not an internal field. Unlike
/// the saturated-`backoff` arm (which has ~0 inter-command gap and therefore cannot SEE a read that only
/// fires after an idle gap), this arm makes the node GENUINELY IDLE one open-loop period between commands (a
/// precise spin-wait `pace`, so no coarse-timer overshoot inflates a window's wall-time and breaks the
/// `T_A ≈ T_B` cancellation premise). The round-1 quiet-transition defect reads the clock FRESH on every
/// idle→command transition ⇒ ~1.0 reads/command ⇒ adds `N` reads to window A and `N/2` to window B ⇒
/// `reads_A − reads_B ≈ +N/2` (= 2000) ⇒ ABOVE the `N/4` (= 1000) ceiling ⇒ FAILS. The corrected
/// keepalive-only-fresh-read mechanism (a COMMAND refreshes the deadline from the CACHED clock, sampling the
/// real clock only on the cadence) makes cadence reads a function of `T`, so `reads_A − reads_B` is a SMALL
/// box-stable residual ≪ N/4 (near zero — window A's extra commands add a little total wall-time while
/// window B has a higher idle-spin read rate; ≈ +100–260 vs the 1000 ceiling on the dev box) ⇒ PASSES with a
/// wide, box-independent margin. Each window is bracketed between its first and last
/// response (excluding pre/post-window idle sampling), and every response is checked to be the
/// order-sensitive running register sum, so the low read count cannot be bought by dropping / duplicating /
/// reordering apply work. Co-equal with the behavioral tests; not weakenable.
///
/// STARVED-WINDOW HANDLING (AC7 discipline, zero-flake): the cadence term cancels only when both windows hit
/// their shared paced `T` (so `cadence(T_A) ≈ cadence(T_B)`). Under CPU oversubscription the CLIENT thread
/// is descheduled and a window's wall-time balloons past its paced `T`, firing extra cadence reads that its
/// partner window does not share — breaking the cancellation (a false FAIL in the SAFE direction: a real
/// per-command read adds its `+N/2` differential at non-stretched, ~intended-length windows regardless). So
/// this arm MEASURES each window's wall-clock duration and applies the STRICT differential only when BOTH
/// windows are representative (≤ the starvation ceiling, 1.8× the intended pacing time — the normal/isolated
/// case AND a normally-loaded `just ci`). A pair with a demonstrably starved window is retried up to
/// `PINGPONG_ATTEMPTS` times; if a representative pair is obtained the strict differential is asserted on
/// THAT; if every attempt is starved the box is genuinely oversubscribed and cannot reproduce the
/// measured-regime premise, so — exactly as the floor harness excludes an unsustainable run as `RUN INVALID`
/// rather than FAILing it — the arm emits a LOUD environmental disclosure and returns WITHOUT the strict
/// assertion. This is NOT suppression: the strict differential still runs (and can still FAIL) on any
/// non-starved box, and the always-on deterministic sibling oracle
/// `liveness_stale_anchor::a_command_cycle_reads_no_clock_and_the_clock_cadence_stays_bounded` (single-thread
/// `Cell`-clock, zero sockets/threads, cannot flake) proves the per-command-read invariant on EVERY run
/// regardless.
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

    // The clock is a real, live production source: the node seeds liveness from it at construction, so it
    // must already have been read at least once (a zero count means the clock/liveness duty is not wired at
    // all — phantom). This anti-phantom check runs on EVERY path, including the environmental skip below.
    assert!(
        clock.read_count() >= 1,
        "the node must actually READ the injected clock (seed at construction + duty-loop cadence) — a zero \
         count means the clock/liveness duty is not wired"
    );

    // The intended wall-clock duration BOTH windows share: the pure open-loop pacing time. Window A is
    // `PINGPONG_COMMANDS` commands one `PACING_GAP` apart; window B is `PINGPONG_COMMANDS_B` (= N/2) commands
    // at DOUBLE the gap — so both pace out to `N · PACING_GAP` (loopback per-command processing adds only
    // microseconds). A window past the starvation ceiling (1.8× intended) means the CLIENT thread was
    // descheduled and that window's wall-time no longer matches its partner's, so the cadence term would not
    // cancel — such a pair is excluded as a starved sample of a DIFFERENT regime (never a FAIL).
    let gap_b = PACING_GAP * 2;
    let intended = PACING_GAP * (PINGPONG_COMMANDS as u32);
    let starvation_ceiling = intended * STARVATION_WINDOW_NUMER / STARVATION_WINDOW_DENOM;

    // Thread the session's monotonic seq + running register sum across BOTH windows AND across retries: each
    // window EXTENDS the same command stream (the node fail-closes a non-monotonic seq), so nothing is ever
    // reset to seq=1 — window B continues where window A left off, and a retried pair continues from there.
    let mut seq: u64 = 0;
    let mut running: u64 = 0;

    for attempt in 1..=PINGPONG_ATTEMPTS {
        // WINDOW A: N commands at PACING_GAP. WINDOW B: N/2 commands at 2·PACING_GAP — both spanning the same
        // paced wall-duration T, so the node's wall-time-driven cadence reads are equal in both and cancel.
        let (reads_a, window_a) = run_pingpong_window(
            &mut client,
            &clock,
            session_id,
            &mut seq,
            &mut running,
            PINGPONG_COMMANDS,
            PACING_GAP,
        );
        let (reads_b, window_b) = run_pingpong_window(
            &mut client,
            &clock,
            session_id,
            &mut seq,
            &mut running,
            PINGPONG_COMMANDS_B,
            gap_b,
        );

        // BOTH windows must be representative (near the shared intended T) for the differential to be valid —
        // the cadence term cancels only when T_A ≈ T_B. If either is starved, the pair is not comparable.
        if window_a <= starvation_ceiling && window_b <= starvation_ceiling {
            // REPRESENTATIVE pair → apply the STRICT box-independent differential. Signed, because correct
            // code gives a SMALL residual ≪ N/4 (near zero, box-stable — window A's extra commands add a
            // little total wall-time, window B has a higher idle-spin read rate; the two nearly cancel). A
            // per-command clock read (the round-1 quiet-transition defect) adds N reads to window A and N/2
            // to window B ⇒ differential ≈ +N/2 = 2000 > the N/4 = 1000 ceiling ⇒ FAILS here,
            // box-independently — its per-COMMAND reads make representative-length windows and cannot dodge
            // this. The cadence(T) term, the ONLY box-dependent quantity, cancels in the subtraction.
            let differential = reads_a as i64 - reads_b as i64;
            let ceiling = DIFFERENTIAL_CLOCK_READ_CEILING as i64;
            eprintln!(
                "session_liveness_clock_drift: box-independent differential (strict path) — window A \
                 ({PINGPONG_COMMANDS} cmds @ {gap_a}µs, {window_a:?}) read the clock {reads_a} times; window \
                 B ({PINGPONG_COMMANDS_B} cmds @ {gap_b}µs, {window_b:?}) read it {reads_b} times; \
                 reads_A − reads_B = {differential} (ceiling N/4 = {ceiling}).",
                gap_a = PACING_GAP.as_micros(),
                gap_b = gap_b.as_micros(),
            );
            assert!(
                differential < ceiling,
                "STRUCTURAL DRIFT (measured regime, box-independent differential): window A \
                 ({PINGPONG_COMMANDS} synchronous BusySpin ping-pong commands ~{gap_a}µs apart, {window_a:?}) \
                 read the real clock {reads_a} times; window B ({PINGPONG_COMMANDS_B} commands ~{gap_b}µs \
                 apart over the SAME wall-duration, {window_b:?}) read it {reads_b} times; the differential \
                 reads_A − reads_B = {differential} must stay below N/4 = {ceiling}. The wall-time-driven \
                 cadence reads cancel in this subtraction, so a positive differential is a PER-COMMAND clock \
                 read (the round-1 quiet-transition defect adds ~N to A and ~N/2 to B ⇒ ≈ +N/2 = \
                 {half_n}) — a per-command syscall on the measured command path that invalidates the reused \
                 session-tcp-rt baseline (design §11)",
                gap_a = PACING_GAP.as_micros(),
                gap_b = gap_b.as_micros(),
                half_n = PINGPONG_COMMANDS / 2,
            );
            return;
        }

        // STARVED: at least one window ran far longer than its paced T, so the client could not sustain the
        // regime and that window's cadence reads no longer match its partner's — the pair is not a valid
        // differential sample. Retry for a representative pair (AC7: exclude, never FAIL).
        eprintln!(
            "session_liveness_clock_drift: ping-pong differential attempt {attempt}/{PINGPONG_ATTEMPTS} \
             STARVED — window A took {window_a:?} ({reads_a} reads) and window B took {window_b:?} \
             ({reads_b} reads); at least one exceeded the {starvation_ceiling:?} starvation ceiling (1.8× \
             the intended {intended:?}), so the client thread was descheduled and the two windows' wall-times \
             no longer match — the cadence term would not cancel. Retrying for a representative pair."
        );
    }

    // Every attempt was starved: the box is genuinely oversubscribed and cannot reproduce the measured 10k
    // regime, so a comparable window PAIR cannot be obtained here. Mirror the floor harness's AC7 `RUN
    // INVALID` disclosure — a LOUD environmental skip, NOT a FAIL (gating on oversubscription noise would
    // violate the D10 reproducibility bar). The per-command-read invariant is still proven this run by the
    // always-on box-independent deterministic sibling oracle in liveness_stale_anchor.rs.
    eprintln!(
        "session_liveness_clock_drift: RUN INVALID (environmental) — across all {PINGPONG_ATTEMPTS} \
         attempts at least one window per pair ran > the {starvation_ceiling:?} starvation ceiling (1.8× \
         the intended {intended:?}); this box is too oversubscribed to obtain a comparable window pair, so \
         the box-independent differential cannot be applied meaningfully here (AC7-style exclusion, never a \
         FAIL). The per-command-read invariant is still proven this run by the deterministic sibling oracle \
         liveness_stale_anchor::a_command_cycle_reads_no_clock_and_the_clock_cadence_stays_bounded."
    );
}
