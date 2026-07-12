//! L3.1b — the determinism REGRESSION: the unlogged liveness layer must NOT perturb the byte-identical
//! replay contract (SPEC §1 correctness spine; L3.1b design §6/§11). The clock is read only by the
//! liveness duty and NEVER enters the log, a response, or the serialized applied state; keep-alives
//! mutate no state and are not logged. So identical COMMAND sequences must produce the identical
//! response-value projection whether or not keep-alives are interleaved, and reproduce byte-identically
//! across fresh nodes — exactly as at L2/L3.1a.
//!
//! Proven at the wire boundary: the sequence of `SESSION_RESPONSE` values (the observable projection of
//! the applied register state) — never a node internal. INTENDED RED until Step 3.

#[path = "session_wire/mod.rs"]
mod wire;

use wire::{SessionHarness, add_cmd};

/// A generous SessionNode log capacity.
const LOG_CAPACITY: usize = 1 << 20;

/// A fixed, byte-asymmetric, order-sensitive ADD sequence: the running sum is a distinctive sequence a
/// skipped/duplicated/constant apply cannot reproduce, so equality across runs is non-vacuous.
const OPERANDS: [u64; 6] = [5, 9, 900, 1, 100, 7];

/// Drive one fresh node through `OPERANDS` as ADD commands; if `interleave`, surround EACH command with
/// a well-formed keep-alive. Returns the assigned `session_id` and the observed response-value sequence.
fn run(interleave: bool) -> (u64, Vec<u64>) {
    let mut node = SessionHarness::start(wire::NODE_TOKEN, LOG_CAPACITY);
    let session_id = node.open_session();

    let mut values = Vec::with_capacity(OPERANDS.len());
    for (i, &operand) in OPERANDS.iter().enumerate() {
        let seq = (i + 1) as u64;
        if interleave {
            node.send_keepalive(session_id);
        }
        node.send_command(session_id, seq, add_cmd(operand));
        if interleave {
            node.send_keepalive(session_id);
        }
        let (echoed, value) = node.read_response().expect("each command must be answered");
        assert_eq!(echoed, seq, "seq correlation must hold (interleave={interleave})");
        values.push(value);
    }
    (session_id, values)
}

/// PROVES (L3.1b design §6/§11, the determinism regression): interleaving keep-alives with a command
/// stream does NOT change the applied-state projection, and the projection reproduces byte-identically
/// across fresh nodes — the liveness layer/clock never leaks onto the apply/replay path.
///
/// ANTI-FAKE: three runs are compared. `plain` (no keep-alives) vs `interleaved` (a keep-alive before
/// and after every command) must yield the IDENTICAL response-value sequence — if a keep-alive were
/// logged, applied, or if the liveness clock reached the apply path, the interleaved run would diverge
/// (an extra/moved value). Two independent `interleaved` runs on FRESH nodes must be byte-identical
/// (`values` AND the assigned `session_id`) — the determinism guarantee; a divergence means a
/// non-deterministic input (clock/RNG/HashMap order) leaked in. The absolute value sequence is pinned to
/// the order-sensitive running sum so the equalities are over real applied state, not a vacuous constant.
/// This is RED against any implementation that mishandles a keep-alive as state or lets the new clock
/// touch replay.
#[test]
fn interleaving_keepalives_does_not_change_the_deterministic_applied_state() {
    let (_id_plain, plain) = run(false);
    let (id_a, interleaved_a) = run(true);
    let (id_b, interleaved_b) = run(true);

    assert_eq!(
        plain, interleaved_a,
        "interleaving keep-alives must NOT change the applied-state projection — a keep-alive that was \
         logged/applied, or a liveness clock reaching the apply path, would diverge here"
    );
    assert_eq!(
        interleaved_a, interleaved_b,
        "two FRESH nodes fed the identical (keep-alive-interleaved) command sequence must emit the \
         BYTE-IDENTICAL response-value sequence — the deterministic-state-machine guarantee"
    );
    assert_ne!(
        id_a, 0,
        "an OPEN session_id must be non-zero (0 is the REJECTED sentinel)"
    );
    assert_eq!(
        id_a, id_b,
        "two fresh nodes must assign the SAME first session_id even with keep-alives present — it is a \
         node-local monotonic counter, NOT derived from the clock/RNG (design §6)"
    );
    assert_eq!(
        plain,
        vec![5, 14, 914, 915, 1015, 1022],
        "the response values must be the order-sensitive running register sum — proving the equalities \
         above are over real applied state, not a vacuous constant"
    );
}
