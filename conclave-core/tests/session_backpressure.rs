//! L3.1a — non-blocking back-pressure is ABORT/redeliver, NOT close and NOT loss (design §3/§7,
//! quorum/conservation axis 2), proven at its observable boundary: under a burst far larger than every
//! buffer in the chain, the client still receives EXACTLY ONE `SESSION_RESPONSE` per command, in
//! order, with the correct applied value, and the connection is NEVER closed.
//!
//! The mechanism (design §3): the connection duties are non-blocking. When a resource fills (the log,
//! the response ring, the send buffer, or the receive `WouldBlock`s), the node ABORTs — it does NOT
//! consume the command's bytes and does NOT close — so the command redelivers and applies exactly once
//! once the pressure clears; the client's TCP window fills, propagating back-pressure to the sender.
//! A burst of `BURST` commands issued by a writer thread while a reader thread drains GUARANTEES the
//! chain fills (BURST ≫ every buffer), so the ABORT/redeliver path is exercised — and correctness is
//! observed as "all responses, exactly once, in order, no close".
//!
//! INTENDED RED until Step 3. Uses the `session_wire` split harness; asserts on wire bytes only.

#[path = "session_wire/mod.rs"]
mod wire;

use std::io::{Read, Write};
use std::net::TcpStream;
use std::time::Duration;

use wire::{FRAME_VERSION, REASON_OPEN, TYP_SESSION_EVENT, add_cmd, command_payload, frame, start_split};

/// Commands in the burst — chosen far above the sum of every buffer in the chain (TCP socket buffers,
/// the node's bounded receive/send buffers, and the response ring), so the writer WILL block on a full
/// window and the node WILL exercise its non-blocking ABORT/redeliver path while the reader drains.
const BURST: u64 = 50_000;

/// Log capacity sized to hold the whole burst's 24-byte appends with headroom (the L2 log never wraps).
const LOG_CAPACITY: usize = 8 * 1024 * 1024;

/// A deterministic varying per-command operand, so the response values are the order-sensitive running
/// register sum — a distinctive sequence a skipped/duplicated apply cannot reproduce.
fn operand_for(seq: u64) -> u64 {
    (seq % 97) + 1
}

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

/// PROVES (design §3/§7, non-blocking back-pressure = ABORT/redeliver, exactly-once): under a burst of
/// `BURST` commands (far exceeding every buffer in the chain), the client receives EXACTLY ONE
/// response per command, in ascending seq order, each carrying the correct running-sum value, and the
/// connection is NEVER closed — proving back-pressure ABORTs (redelivers) rather than closing or
/// dropping a command.
///
/// ANTI-FAKE: the burst is sized so the node MUST hit its bounded buffers (a writer thread outruns the
/// reader), forcing the non-blocking back-pressure path. The observable then distinguishes the three
/// failure modes the design forbids:
///  * CLOSE-on-back-pressure — the reader would receive fewer than `BURST` frames then EOF, and the
///    "response for seq=k" expectation fails (a close is NOT a valid back-pressure response).
///  * DROP-a-command — a missing seq leaves a gap; fewer responses arrive; the count check fails.
///  * DOUBLE-APPLY — a repeated seq, or a running-sum value that runs ahead, fails the per-seq
///    exactly-once + value checks.
///
/// The writer thread also reports it wrote all `BURST` commands (no early broken-pipe), a second proof
/// the node never closed under load. `value == running_sum` entangles each response with real applied
/// state (design §3), so a constant/echo stub cannot pass. All assertions are wire-observable.
#[test]
fn a_command_burst_applies_exactly_once_under_back_pressure_without_closing() {
    let (mut client, _stopper) = start_split(wire::NODE_TOKEN, LOG_CAPACITY);
    client
        .set_read_timeout(Some(Duration::from_secs(15)))
        .expect("client read timeout");

    // Handshake synchronously so both threads share the assigned session_id.
    client
        .write_all(&frame(wire::TYP_SESSION_CONNECT, wire::NODE_TOKEN))
        .expect("send SESSION_CONNECT");
    let (version, typ, payload) = read_frame(&mut client).expect("node must answer the handshake with a SESSION_EVENT");
    assert_eq!(version, FRAME_VERSION, "event frame version");
    assert_eq!(typ, TYP_SESSION_EVENT, "handshake reply must be a SESSION_EVENT");
    assert_eq!(payload[8], REASON_OPEN, "the correct token must OPEN the session");
    let session_id = u64::from_le_bytes(payload[0..8].try_into().unwrap());
    assert_ne!(session_id, 0, "an OPEN session_id must be non-zero");

    // Writer thread: blast all BURST commands. write_all BLOCKS when the TCP window fills (the node is
    // back-pressuring) and resumes as the reader drains — the mechanism that exercises ABORT/redeliver.
    let mut writer = client.try_clone().expect("clone client for the writer thread");
    let writer_handle = std::thread::spawn(move || -> u64 {
        let mut written = 0u64;
        for seq in 1..=BURST {
            let frame = frame(
                wire::TYP_SESSION_COMMAND,
                &command_payload(session_id, seq, add_cmd(operand_for(seq))),
            );
            if writer.write_all(&frame).is_err() {
                break; // the node closed the connection under load — a bug the reader will surface too
            }
            written += 1;
        }
        let _ = writer.flush();
        written
    });

    // Reader (main thread): every command must be answered exactly once, in order, with the running sum.
    let mut running: u64 = 0;
    for seq in 1..=BURST {
        running = running.wrapping_add(operand_for(seq));
        let (echoed, value) = read_frame(&mut client)
            .and_then(|(_v, typ, payload)| {
                if typ != wire::TYP_SESSION_RESPONSE || payload.len() != 16 {
                    return None;
                }
                let echoed = u64::from_le_bytes(payload[0..8].try_into().unwrap());
                let value = u64::from_le_bytes(payload[8..16].try_into().unwrap());
                Some((echoed, value))
            })
            .unwrap_or_else(|| {
                panic!(
                    "expected a SESSION_RESPONSE for seq={seq} but the stream ended/errored — the node \
                     CLOSED or DROPPED a command under back-pressure instead of ABORT/redeliver"
                )
            });
        assert_eq!(
            echoed, seq,
            "responses must arrive in order, one per command (seq {seq})"
        );
        assert_eq!(
            value, running,
            "response value for seq={seq} must be the running register sum {running} — exactly-once \
             apply across the ABORT/redeliver cycle (a skip falls behind, a double-apply runs ahead)"
        );
    }

    let written = writer_handle.join().expect("writer thread must not panic");
    assert_eq!(
        written, BURST,
        "the writer must have delivered ALL {BURST} commands without an early broken pipe — the node \
         must never CLOSE the connection under back-pressure (it ABORTs/redelivers instead)"
    );
}
