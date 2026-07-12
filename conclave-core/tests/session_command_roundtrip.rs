//! L3.1a — the happy-path command layer end-to-end over a REAL TCP connection through the REAL
//! `SessionNode`, proven at its observable boundary: the `SESSION_RESPONSE{seq, value}` frames the
//! client reads back. Plus the determinism-class proof: `session_id` is a node-local monotonic
//! counter (NOT RNG) and the applied-state projection is byte-reproducible across fresh nodes.
//!
//! The pipeline proven (design §1 step 3–4): a correct `SESSION_CONNECT` OPENs the session; each
//! `SESSION_COMMAND{session_id, seq, ADD}` is validated (session_id match, seq strictly-monotonic),
//! appended to the log, applied by the UNCHANGED L2 apply path, and answered
//! `SESSION_RESPONSE{seq, post-apply value}`. The response `value` is entangled with the applied
//! STATE (the running register sum), not an echo of `seq` — so a skipped/duplicated/constant apply
//! is caught.
//!
//! INTENDED RED until Step 3. Drives the shared `session_wire` harness; every assertion is on wire
//! bytes, never a node internal.

#[path = "session_wire/mod.rs"]
mod wire;

use wire::{SessionHarness, add_cmd};

/// A generous SessionNode log capacity (each command appends a 24-byte frame; a few hundred fit easily).
const LOG_CAPACITY: usize = 1 << 20;

/// A deterministic, VARYING per-command operand so the running register sum is a distinctive
/// sequence the node can only produce by actually applying commands IN ORDER — stronger than a
/// constant operand (whose sum would track `seq` and be echo-fakeable).
fn operand_for(i: u64) -> u64 {
    (i % 97) + 1
}

/// PROVES (design §1 step 3–4, the deliverable happy path): through the REAL `SessionNode` over a
/// real loopback TCP connection, a correct handshake OPENs a session and then EVERY
/// `SESSION_COMMAND{ADD}` is answered `SESSION_RESPONSE{seq, value}` with the ECHOED seq matching and
/// the value equal to the running register sum — for many round-trips, with NO loss and NO close.
///
/// ANTI-FAKE: the value is STATE-ENTANGLED — after applying `ADD key=0 operand_i` for i=1..=N, the
/// post-apply `reg[0]` is `Σ operand_i`, the value the response must carry. A phantom node that
/// echoed a constant, returned the operand, or echoed `seq` diverges at the first varying operand and
/// fails; a node that SKIPPED an apply falls behind the running sum; a DUPLICATED/reordered apply
/// runs ahead — all caught by `value == running_sum`. The `seq` echo must also match (correlation).
/// The `session_id` threaded from the OPEN event into every command proves the assigned id is real
/// and required (a node that ignored it could not have OPENed a session to echo). This is the
/// end-to-end pipeline test, entering through the same wire surface a real client uses.
#[test]
fn a_correct_session_round_trips_many_state_entangled_commands_with_no_loss() {
    let mut node = SessionHarness::start(wire::NODE_TOKEN, LOG_CAPACITY);
    let session_id = node.open_session();

    let mut running: u64 = 0;
    const ROUND_TRIPS: u64 = 300;
    for seq in 1..=ROUND_TRIPS {
        let operand = operand_for(seq);
        running = running.wrapping_add(operand);

        node.send_command(session_id, seq, add_cmd(operand));
        let (echoed_seq, value) = node
            .read_response()
            .unwrap_or_else(|| panic!("the node must answer command seq={seq} with a SESSION_RESPONSE (no loss)"));

        assert_eq!(
            echoed_seq, seq,
            "the RESPONSE must echo the command's seq (per-session correlation) — got {echoed_seq}, sent {seq}"
        );
        assert_eq!(
            value, running,
            "the RESPONSE value must be the POST-apply register (the running sum {running}) — a \
             skipped/duplicated/constant apply, or a seq-echo, diverges here (got {value})"
        );
    }
}

/// PROVES (design §6, determinism — session_id is a node-local COUNTER, not RNG, AND the applied-state
/// projection is reproducible): two FRESH `SessionNode`s, each fed the IDENTICAL command sequence,
/// assign the SAME first `session_id` and emit the BYTE-IDENTICAL sequence of `SESSION_RESPONSE`
/// values.
///
/// ANTI-FAKE: this is the determinism-class oracle at the wire boundary. If `session_id` were drawn
/// from an RNG (or a wall clock), two independent fresh nodes would assign DIFFERENT first ids and the
/// `id_a == id_b` assertion would fail — pinning "a plain monotonic counter, NOT RNG" (design §6). The
/// response VALUE sequence is the observable projection of the applied state (the running register
/// sum); identical ordered inputs must produce the identical sequence on every replica — any
/// divergence means a non-deterministic input (clock/RNG/HashMap order) leaked onto the apply path,
/// exactly what the correctness spine forbids. `id != 0` keeps the equality off the REJECTED sentinel.
#[test]
fn session_id_is_a_deterministic_counter_and_responses_reproduce_across_fresh_nodes() {
    let operands: [u64; 6] = [5, 9, 900, 1, 100, 7];

    let run_once = || -> (u64, Vec<u64>) {
        let mut node = SessionHarness::start(wire::NODE_TOKEN, LOG_CAPACITY);
        let session_id = node.open_session();
        let mut values = Vec::with_capacity(operands.len());
        for (i, &operand) in operands.iter().enumerate() {
            let seq = (i + 1) as u64;
            node.send_command(session_id, seq, add_cmd(operand));
            let (echoed, value) = node.read_response().expect("each command must be answered");
            assert_eq!(echoed, seq, "seq correlation must hold");
            values.push(value);
        }
        (session_id, values)
    };

    let (id_a, values_a) = run_once();
    let (id_b, values_b) = run_once();

    assert_ne!(
        id_a, 0,
        "an OPEN session_id must be non-zero (0 is the REJECTED sentinel)"
    );
    assert_eq!(
        id_a, id_b,
        "two FRESH nodes must assign the SAME first session_id — it is a node-local monotonic counter, \
         NOT an RNG (design §6). Differing ids here prove a random/clock-derived id leaked in"
    );
    assert_eq!(
        values_a, values_b,
        "the IDENTICAL command sequence must produce the IDENTICAL response-value sequence on both \
         fresh nodes — the deterministic-state-machine guarantee; any divergence means a \
         non-deterministic input reached the apply path"
    );
    // The values must be the order-sensitive running sum (non-vacuous): 5, 14, 914, 915, 1015, 1022.
    assert_eq!(
        values_a,
        vec![5, 14, 914, 915, 1015, 1022],
        "the response values must be the running register sum of the ADD sequence (order-sensitive) — \
         proving the equality above is over real applied state, not a vacuous constant"
    );
}
