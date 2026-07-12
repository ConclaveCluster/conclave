//! L3.1a — the `framing::Claim` Drop-abort-to-PADDING (design §5.3), proven at its observable
//! boundary: what a real `FrameReader::poll` handler receives. A dropped-uncommitted claim must ABORT
//! (rewrite its reservation to a PADDING frame the reader skips) so the ring is RELEASED — the reader
//! is never wedged at a permanently-claimed offset — and `commit` must DEFEAT the Drop (a committed
//! frame is delivered as DATA, never rewritten to PADDING).
//!
//! Drives the real, existing `conclave_core::framing` ring (a new `Drop` on the existing `Claim`);
//! behaviorally RED until the Drop-abort lands (today a dropped claim leaves the latch `< 0` forever
//! and the reader stops there — the second frame below would never be delivered).

use conclave_core::framing::{FrameReader, FrameRing};

/// `FRAME_VERSION` (design §1). A literal so the test does not couple to the const's name.
const VERSION: u8 = 1;
/// `typ = DATA` (design §1).
const DATA: u8 = 1;

/// Poll `reader` up to `polls` times, appending every `(version, typ, payload)` the handler is called
/// with to `out`. A dumb always-`Ok` recorder that validates nothing, so whatever lands in `out` is
/// exactly what `poll` chose to DELIVER as valid DATA. A PADDING frame is SKIPPED (the handler is not
/// called), so a released (aborted) claim leaves no entry here — it just lets the reader advance.
fn drain(reader: &mut FrameReader, out: &mut Vec<(u8, u8, Vec<u8>)>, polls: usize) {
    for _ in 0..polls {
        let _ = reader.poll(|version, typ, payload| {
            out.push((version, typ, payload.to_vec()));
            Ok(())
        });
    }
}

/// PROVES (design §5.3, the Claim Drop-abort releases the ring): a claim that is DROPPED without commit
/// is aborted to a PADDING frame, so a SUBSEQUENT committed DATA frame is still delivered — the reader
/// is NOT wedged at the dropped offset.
///
/// ANTI-FAKE: without the Drop-abort (L2's `Claim` has none), a dropped-uncommitted claim leaves its
/// latch NEGATIVE (claimed) forever; the reader stops at that offset and the second frame — committed
/// at the NEXT offset — can NEVER be delivered, so `delivered` stays empty and this assertion goes RED.
/// With the Drop-abort the first offset becomes PADDING (skipped) and the second DATA frame crosses.
/// The observable is the reader's actual deliveries (byte-level), never a latch value. The dropped
/// frame's payload must NOT appear as a DATA delivery (it was aborted, not published).
#[test]
fn a_dropped_uncommitted_claim_aborts_to_padding_so_the_reader_is_not_wedged() {
    let (mut writer, mut reader) = FrameRing::with_capacity(256);

    // Claim a frame, write its payload, then DROP it without committing (end of the block). The
    // Drop-abort must rewrite the reservation to a PADDING frame so the ring is released.
    {
        let mut claim = writer.try_claim(16).expect("a claim on an empty ring must succeed");
        claim.payload_mut().copy_from_slice(b"dropped-frame-16");
    }

    // Now claim + COMMIT a second DATA frame at the next offset.
    const SECOND: &[u8] = b"second-committed";
    {
        let mut claim = writer.try_claim(16).expect("the second claim must succeed");
        claim.payload_mut().copy_from_slice(SECOND);
        claim.commit();
    }

    let mut delivered = Vec::new();
    drain(&mut reader, &mut delivered, 8);

    assert_eq!(
        delivered,
        vec![(VERSION, DATA, SECOND.to_vec())],
        "the second committed DATA frame must be delivered — a dropped-uncommitted claim must ABORT to \
         PADDING (which the reader skips), never leave the ring wedged at a permanently-claimed offset"
    );
    assert!(
        !delivered
            .iter()
            .any(|(_, typ, payload)| *typ == DATA && payload.as_slice() == b"dropped-frame-16"),
        "the dropped-uncommitted frame must NOT be delivered as DATA (it was aborted, not published)"
    );
}

/// PROVES (design §5.3, commit DEFEATS the Drop-abort): a COMMITTED frame is delivered as DATA — the
/// Drop-abort must not turn a committed frame into PADDING.
///
/// ANTI-FAKE: if `commit` did not defeat the `Claim` Drop (e.g. the Drop ran unconditionally and
/// rewrote the frame to PADDING after commit), the reader would SKIP it as PADDING and the DATA
/// delivery would be empty — RED. This is the counterweight to the abort test: together they pin
/// "dropped ⇒ PADDING (skipped)" AND "committed ⇒ DATA (delivered)". The observable is the delivered
/// `(version, typ, payload)`.
#[test]
fn commit_defeats_the_drop_abort_so_a_committed_frame_is_delivered_as_data() {
    let (mut writer, mut reader) = FrameRing::with_capacity(256);

    const PAYLOAD: &[u8] = b"committed-16byte";
    {
        let mut claim = writer.try_claim(16).expect("claim on an empty ring");
        claim.payload_mut().copy_from_slice(PAYLOAD);
        claim.commit();
    }

    let mut delivered = Vec::new();
    drain(&mut reader, &mut delivered, 8);
    assert_eq!(
        delivered,
        vec![(VERSION, DATA, PAYLOAD.to_vec())],
        "a COMMITTED frame must be delivered as DATA (commit defeats the Claim Drop-abort — a committed \
         frame is never rewritten to PADDING)"
    );
}
