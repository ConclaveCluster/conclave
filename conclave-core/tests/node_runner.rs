//! L2-AC2/AC5/AC6 — the node duty-cycle runner (`conclave_core::node::Node`), the new
//! PRODUCTION composition root, proven END-TO-END at the crate level: a command submitted over
//! the request ring is ingress-appended to the log, apply-polled, applied, and responded on the
//! response ring — the whole `ingress_poll() + apply_poll()` duty loop, exercised the way the
//! `log-apply-rt` floor probe (the only other production caller at L2, design §7) drives it.
//!
//! The observable is the RESPONSE the driver reads back off the response ring (the post-apply
//! register value), never an internal field. The runner is driven on its own thread and stopped
//! via a shared `AtomicBool`; the response is awaited with a DEADLINE poll (a deterministic
//! condition wait, never a fixed `sleep`).
//!
//! Idle injection (AC6): the runner is exercised BOTH with its default construction and with an
//! injected `BusySpin`, proving the `with_idle` seam works and both constructions round-trip.
//! NOTE (flagged to the orchestrator, per "assert the invariant, flag under-specification"):
//! that the DEFAULT strategy is specifically `Backoff` (not `BusySpin`) has no clean behavioral
//! observable at L2 that does not peek internal state or measure CPU usage (both fragile) — the
//! wiring auditor / process reviewer should confirm `Node::new` defaults to `Backoff` by reading
//! the constructor. This test proves the DEFAULT construction and the injected-`BusySpin`
//! construction each WORK end-to-end.
//!
//! INTENDED RED until Step 3 (design §7). Coordination seams (names open, SEMANTICS
//! design-mandated):
//!   * `Node::new(request_reader: FrameReader, log: Log, state: State, response_writer:
//!      FrameWriter) -> Node` — defaults `idle = Backoff` (product default).
//!   * `Node::with_idle(self, idle: IdleStrategy) -> Node` — override (the ruler injects
//!     `BusySpin`).
//!   * `Node::run(&mut self, stop: &AtomicBool)` — the duty loop; returns when `stop` is set.
//!   * `Node` must be `Send` (it runs on the probe's node thread, design §8).

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use conclave_core::command::State;
use conclave_core::framing::{FrameReader, FrameRing, FrameWriter};
use conclave_core::idle::IdleStrategy;
use conclave_core::log::Log;
use conclave_core::node::Node;

/// SET opcode (design §4). Design-pinned literal.
const SET: u8 = 1;
/// ADD opcode (design §4).
const ADD: u8 = 2;
/// Upper bound on how long the driver waits for a response before failing (never a hang).
const RESPONSE_DEADLINE: Duration = Duration::from_secs(5);

/// Build the 16-byte native-endian command wire record (design §4: opcode@0, key@1, operand@8).
fn cmd_bytes(opcode: u8, key: u8, operand: u64) -> [u8; 16] {
    let mut buf = [0u8; 16];
    buf[0] = opcode;
    buf[1] = key;
    buf[8..16].copy_from_slice(&operand.to_ne_bytes());
    buf
}

/// Submit `commands` over the request ring, run a `Node` (built by `build_node`, so the test can
/// choose default vs injected idle) on its own thread, and collect the first `commands.len()`
/// responses with a deadline. Returns the response values in the order they were delivered.
fn round_trip_through_node(
    commands: &[[u8; 16]],
    build_node: impl FnOnce(FrameReader, Log, State, FrameWriter) -> Node + Send + 'static,
) -> Vec<u64> {
    let (mut request_writer, request_reader) = FrameRing::with_capacity(1024);
    let (response_writer, mut response_reader) = FrameRing::with_capacity(1024);
    let log = Log::with_capacity(8192);
    let state = State::default();

    let stop = Arc::new(AtomicBool::new(false));
    let node_stop = Arc::clone(&stop);
    let node_thread = std::thread::spawn(move || {
        let mut node = build_node(request_reader, log, state, response_writer);
        node.run(&node_stop);
    });

    // Submit every command over the request ring (the node ingress-polls it).
    for cmd in commands {
        let mut claim = request_writer
            .try_claim(cmd.len())
            .unwrap_or_else(|_| panic!("the request ring must admit the command frame"));
        claim.payload_mut().copy_from_slice(cmd);
        claim.commit();
    }

    // Await the responses with a deadline (deterministic condition wait — no fixed sleep).
    let mut responses = Vec::new();
    let deadline = Instant::now() + RESPONSE_DEADLINE;
    while responses.len() < commands.len() {
        response_reader.poll(|_version, _typ, payload| {
            let bytes: [u8; 8] = payload.try_into().expect("a response payload is exactly 8 bytes");
            responses.push(u64::from_le_bytes(bytes));
            Ok(())
        });
        assert!(
            Instant::now() < deadline,
            "the node runner did not respond to all {} commands within the deadline (got {} so \
             far: {responses:?}) — the ingress→append→apply→respond duty loop is not wired",
            commands.len(),
            responses.len()
        );
        std::hint::spin_loop();
    }

    stop.store(true, Ordering::Release);
    let _ = node_thread.join();
    responses
}

/// PROVES (L2-AC2/AC5 happy path, the composition root is wired): the default-constructed `Node`
/// duty loop turns a command submitted on the request ring into the correct post-apply response
/// on the response ring — the full ingress→append→apply→respond pipeline through the production
/// composition root, in command order.
///
/// ANTI-FAKE: two order-sensitive commands (`SET key=1 = 40` then `ADD key=1 + 2`) must yield
/// EXACTLY `[40, 42]`. The second response (42) can only be produced if the node genuinely
/// appended BOTH commands to the log and applied them IN ORDER (a node that dropped the ingress
/// step, or applied out of order, or echoed a constant, produces the wrong sequence). The values
/// come from real decode+apply, not the test. The whole loop must run WITHOUT the driver
/// blocking — the deadline poll turns a wiring gap into a clear failure, not a hang.
#[test]
fn the_default_node_runner_round_trips_commands_through_the_apply_pipeline() {
    let responses = round_trip_through_node(
        &[cmd_bytes(SET, 1, 40), cmd_bytes(ADD, 1, 2)],
        Node::new, // product default construction (idle = Backoff)
    );
    assert_eq!(
        responses,
        vec![40, 42],
        "the default Node duty loop must ingress-append, apply IN ORDER, and respond: \
         SET key=1 = 40 ⇒ 40, then ADD key=1 + 2 ⇒ 42"
    );
}

/// PROVES (L2-AC6, the idle injection seam works): a `Node` built with an injected `BusySpin`
/// idle strategy round-trips commands identically — the ruler's `with_idle(BusySpin)` override
/// (the regime the floor probe records under) is wired and functional.
///
/// ANTI-FAKE: the same order-sensitive `[40, 42]` contract must hold under the injected
/// strategy, proving `with_idle` produces a fully-working node (not a no-op that discards the
/// duties). If `with_idle` were unwired or broke the duty loop, the responses would be wrong or
/// the deadline would trip. Together with the default-construction test this proves BOTH the
/// default and the injected constructions build a working composition root.
#[test]
fn a_node_with_injected_busyspin_idle_round_trips_identically() {
    let responses = round_trip_through_node(
        &[cmd_bytes(SET, 1, 40), cmd_bytes(ADD, 1, 2)],
        |request_reader, log, state, response_writer| {
            Node::new(request_reader, log, state, response_writer).with_idle(IdleStrategy::BusySpin)
        },
    );
    assert_eq!(
        responses,
        vec![40, 42],
        "a Node with an injected BusySpin idle strategy must round-trip identically — the \
         with_idle injection seam must produce a fully-working composition root"
    );
}
