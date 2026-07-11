//! L1-AC1..AC4 — the commit-latch framing ring, proven at its OBSERVABLE boundary:
//! what a `FrameReader::poll` handler actually receives (version, typ, payload bytes),
//! and whether `FrameWriter::try_claim` succeeds or is back-pressured.
//!
//! These drive the REAL production framing primitive (`conclave_bench::framing`, the
//! same module `FramedRingProbe` and `floor --probe framed` build on) directly. Every
//! assertion is on an outside-observable effect — the exact payload bytes delivered to
//! the poll handler, the DATA/PADDING/version fields it is handed, the count of frames
//! delivered, and the Ok/Err result of a claim — never on an internal field, a latch
//! value, or a buffer offset. A stub that "wires" the ring without honoring the
//! three-state latch, the never-wrap rule, the back-pressure return, or the fail-closed
//! decode is caught by the byte-level deliveries here.
//!
//! INTENDED RED (does not compile until Step 3 lands `conclave_bench::framing`):
//!  * `FrameRing::with_capacity(cap_pow2) -> (FrameWriter, FrameReader)`
//!  * `FrameWriter::try_claim(payload_len) -> Result<Claim, _>` (Ok on space, an Err
//!    when reserving would lap the unread reader — the non-blocking back-pressure return)
//!  * `Claim::payload_mut() -> &mut [u8]`, `Claim::commit(self)`
//!  * `FrameReader::poll(handler: FnMut(u8 version, u8 typ, &[u8] payload) -> Result<(), _>)
//!     -> PollOutcome`
//!  * `FrameWriter::try_claim_with_header(payload_len, version: u8, typ: u8)` — a TEST-ONLY
//!    seam that writes a chosen `version`/`typ` into the frame header so the fail-closed
//!    decode (AC4) can be exercised through the real `poll` path (the clean `try_claim`
//!    always writes the valid `version=1`/`typ=DATA`, so a corrupt frame cannot otherwise
//!    reach the reader). The exact NAMES above are a coordination point with the
//!    implementer; the un-fakeable SEMANTICS asserted below are design-mandated.
//!
//! Header/latch grammar this file assumes (design §2.1/§2.2, pinned for L1): 8-byte
//! header + 8-byte frame alignment; `FRAME_VERSION = 1`; typ `DATA = 1`, `PADDING = 2`;
//! the first word is the commit latch (0 empty / <0 claimed / >0 committed).

use conclave_bench::framing::{ClaimError, FrameReader, FrameRing};

/// `FRAME_VERSION` for L1 (design §2.1). A literal (not an imported const) so the test
/// does not couple to the const's name; the value is design-pinned for this slice.
const VERSION: u8 = 1;
/// `typ = DATA` (design §2.1).
const DATA: u8 = 1;
/// `typ = PADDING` (design §2.1).
const PADDING: u8 = 2;
/// The fixed 8-byte frame header: a frame is `HEADER_LEN + payload_len` bytes (design §2.1). A
/// literal (not an imported const) so the test does not couple to the const's name; the value is
/// design-pinned for this slice.
const HEADER_LEN: usize = 8;

/// Poll `reader` up to `polls` times, appending every `(version, typ, payload)` the
/// handler is called with to `out`. A dumb always-`Ok` recorder: it performs NO
/// validation of its own, so whatever lands in `out` is exactly what `poll` chose to
/// DELIVER as a valid DATA frame — which is what makes the fail-closed assertions
/// (AC4) un-fakeable (a `poll` that skipped version/typ validation would deliver a
/// corrupt frame straight into `out`). Over-polling is harmless: a poll with nothing
/// committed at the cursor simply records nothing.
fn drain(reader: &mut FrameReader, out: &mut Vec<(u8, u8, Vec<u8>)>, polls: usize) {
    for _ in 0..polls {
        let _ = reader.poll(|version, typ, payload| {
            out.push((version, typ, payload.to_vec()));
            Ok(())
        });
    }
}

/// PROVES (L1-AC1, the three-state commit latch): a committed DATA frame's payload is
/// delivered to the reader byte-for-byte as `(version=1, typ=DATA, payload)`, exactly
/// once; a fresh ring delivers nothing; and — the heart of the latch — a frame that has
/// been CLAIMED and had its payload written but NOT yet committed is NOT delivered.
///
/// ANTI-FAKE: the payload is written into the ring BEFORE `commit`, so the bytes are
/// physically present while the latch is still negative. A reader that delivers on
/// "the buffer looks non-zero" instead of "the latch acquire-reads > 0" would hand the
/// pre-commit payload to the handler at the mid-test poll and fail the empty assertion —
/// that poll is the un-fakeable teeth of the commit latch. A `poll` that never delivers
/// fails the post-commit byte-equality; a `poll` that does not advance its cursor
/// delivers the same frame twice and fails the exactly-once count. Byte-equality (not
/// `is_some`/`len > 0`) proves real payload transport across the claim/commit protocol.
#[test]
fn commit_latch_delivers_a_committed_payload_once_and_never_an_uncommitted_one() {
    const PAYLOAD: &[u8] = b"conclave-L1-fr!!"; // 16 bytes, distinctive
    let (mut writer, mut reader) = FrameRing::with_capacity(256);

    // A fresh, all-zero ring: the latch at the cursor is 0 (empty) ⇒ nothing delivered.
    let mut delivered = Vec::new();
    drain(&mut reader, &mut delivered, 4);
    assert!(
        delivered.is_empty(),
        "a fresh ring (latch == 0 everywhere) must deliver nothing; got {delivered:?}"
    );

    // Claim a frame and write its payload, but do NOT commit yet: the latch is negative
    // (claimed, in flight) even though the payload bytes are already in the buffer.
    let mut claim = writer
        .try_claim(PAYLOAD.len())
        .expect("a claim on an empty ring must succeed");
    claim.payload_mut().copy_from_slice(PAYLOAD);

    // THE COMMIT-LATCH TEETH: with the frame claimed-but-uncommitted (latch < 0), the
    // reader must STOP at the cursor and deliver nothing — never the pre-commit payload.
    drain(&mut reader, &mut delivered, 4);
    assert!(
        delivered.is_empty(),
        "a claimed-but-uncommitted frame (latch < 0) must NOT be delivered — the reader \
         must stop at a non-positive latch; got {delivered:?}"
    );

    // Commit (release-stores the positive latch), then poll: the payload crosses.
    claim.commit();
    drain(&mut reader, &mut delivered, 4);
    assert_eq!(
        delivered,
        vec![(VERSION, DATA, PAYLOAD.to_vec())],
        "a committed DATA frame must be delivered exactly once as (version=1, typ=DATA, \
         payload) with the payload bytes byte-identical to what was written"
    );

    // Consumed: further polls deliver nothing more (the cursor advanced past the frame).
    drain(&mut reader, &mut delivered, 4);
    assert_eq!(
        delivered.len(),
        1,
        "an already-delivered frame must not be delivered again — poll must advance its \
         read cursor exactly one frame; got {delivered:?}"
    );
}

/// PROVES (L1-AC2, never wrap a frame): when a claim would straddle the physical end of
/// the ring, the writer lays a PADDING frame over the remainder and places the DATA
/// frame at offset 0; the reader SKIPS the padding (delivering nothing for it) and
/// delivers the wrapped DATA frame's payload contiguously and byte-identically.
///
/// ANTI-FAKE: the third 40-byte frame is FORCED to wrap — after two 48-byte frames a
/// 128-byte ring has only 32 bytes to its end, less than one 48-byte frame — so the
/// only way the third payload can come back as an intact `[0xC3; 40]` is if the writer
/// refused to straddle it (wrote padding, restarted at 0) AND the reader skipped the
/// padding frame rather than delivering it as data. A writer that wrapped the payload
/// across the ring end would return a torn `C3` payload; a reader that delivered the
/// PADDING frame as DATA would produce a fourth (bogus) delivery. Asserting the delivered
/// sequence is EXACTLY the three distinct payloads, in order, catches both.
#[test]
fn a_claim_that_would_straddle_the_end_pads_and_wraps_and_the_reader_skips_the_padding() {
    let (mut writer, mut reader) = FrameRing::with_capacity(128);
    let frames: [[u8; 40]; 3] = [[0xA1; 40], [0xB2; 40], [0xC3; 40]];

    let mut delivered = Vec::new();
    for payload in &frames {
        // read-as-you-go (one frame in flight) so the ring never back-pressures; the
        // THIRD claim (offset 96, only 32 bytes to the 128-byte end < a 48-byte frame)
        // is the one forced to pad-and-wrap.
        let mut claim = writer
            .try_claim(payload.len())
            .expect("each claim must succeed (read-as-you-go leaves ample space; the wrap is not back-pressure)");
        claim.payload_mut().copy_from_slice(payload);
        claim.commit();
        // Drain generously: on the wrapping frame the first poll skips the padding and a
        // later poll delivers the data — a bounded loop covers both one-frame-per-poll
        // and skip-then-deliver semantics without depending on the PollOutcome variant.
        drain(&mut reader, &mut delivered, 8);
    }

    let expected: Vec<(u8, u8, Vec<u8>)> = frames.iter().map(|p| (VERSION, DATA, p.to_vec())).collect();
    assert_eq!(
        delivered, expected,
        "exactly the three DATA payloads must be delivered in order, each byte-identical \
         and contiguous (the wrapped third frame proves it was NOT straddled across the \
         ring end); a padding frame delivered as DATA, or a torn wrapped payload, fails here"
    );
    // Every delivery is a DATA frame; NONE carries the PADDING typ — a padding frame
    // advances the cursor but is never handed to the handler.
    assert!(
        delivered.iter().all(|(_, typ, _)| *typ == DATA),
        "the reader must only ever deliver DATA frames to the handler; got {delivered:?}"
    );
    assert!(
        delivered.iter().all(|(_, typ, _)| *typ != PADDING),
        "the reader must never deliver a PADDING frame (typ=2) to the handler — the wrap \
         padding must be skipped, not delivered; got {delivered:?}"
    );
}

/// PROVES (L1-AC3, non-blocking back-pressure): once the ring is full of unread committed
/// data, `try_claim` RETURNS an error (it never blocks) rather than overwriting unread
/// frames; every frame that WAS admitted is then read back intact and in order.
///
/// ANTI-FAKE: each 8-byte payload encodes its own frame index, so the read-back proves
/// no committed frame was clobbered or reordered. Two independent teeth: (1) a `try_claim`
/// that ignored back-pressure and always returned `Ok` would run the whole 64-iteration
/// loop without an error and fail the `backpressured` assertion (a 128-byte ring holds
/// only a handful of 16-byte frames); (2) even a `try_claim` that back-pressured at the
/// wrong time and let a wrap clobber an unread frame would produce a read-back whose
/// decoded indices differ from `0..committed` and fail the ordered-identity assertion.
/// The test COMPLETING at all (no hang) is itself the "never blocks" proof — a blocking
/// claim would wedge here rather than return an error.
#[test]
fn try_claim_backpressures_without_blocking_and_never_overwrites_unread_data() {
    let (mut writer, mut reader) = FrameRing::with_capacity(128);

    let mut committed: u64 = 0;
    let mut backpressured = false;
    // Fill WITHOUT reading. A valid, small payload means the only reason a claim can fail
    // is that reserving would lap the unread reader (back-pressure) — not a size error.
    for _ in 0..64 {
        match writer.try_claim(8) {
            Ok(mut claim) => {
                claim.payload_mut().copy_from_slice(&committed.to_le_bytes());
                claim.commit();
                committed += 1;
            }
            Err(_) => {
                backpressured = true;
                break;
            }
        }
    }

    assert!(
        backpressured,
        "try_claim must return a (non-blocking) back-pressure error once the ring is full: \
         a 128-byte ring cannot hold {committed} 16-byte frames, so admitting them all with \
         no error means back-pressure is absent and unread data is being overwritten"
    );
    assert!(
        committed >= 1,
        "the first claim on an empty ring must have been admitted"
    );

    // Every admitted frame must still be present, intact, and in order — no overwrite.
    let mut delivered = Vec::new();
    drain(&mut reader, &mut delivered, (committed as usize) * 2 + 16);
    let decoded: Vec<u64> = delivered
        .iter()
        .map(|(_, _, payload)| {
            let bytes: [u8; 8] = payload
                .as_slice()
                .try_into()
                .expect("each DATA payload is the 8-byte index");
            u64::from_le_bytes(bytes)
        })
        .collect();
    let expected: Vec<u64> = (0..committed).collect();
    assert_eq!(
        decoded, expected,
        "every committed frame must be read back intact and in order (0..{committed}); a \
         mismatch proves back-pressure let a claim overwrite unread committed data"
    );
}

/// PROVES (L1-AC4, the MANDATORY NEGATIVE / fail-closed decode): a committed frame whose
/// header carries an UNKNOWN `version` is REJECTED by `poll` — never delivered to the
/// handler as valid DATA — while a well-formed frame through the same reader IS delivered.
///
/// ANTI-FAKE: the always-`Ok` recording handler validates NOTHING, so if `poll` skipped
/// its version check and delivered the corrupt frame, the payload would land in
/// `delivered_bad` and the emptiness assertion would fail. That empty assertion is the
/// fail-closed teeth: deleting the version check in `poll` flips it red. The paired
/// well-formed delivery is the counterweight — it proves the reader path CAN deliver, so
/// the empty result above is a genuine REJECTION, not a `poll` that never delivers
/// anything. Together they pin "an unexpected version is rejected, a valid one is not".
#[test]
fn poll_fails_closed_on_an_unknown_frame_version() {
    // A frame with a bogus version (0xFF != FRAME_VERSION) but an otherwise valid DATA typ.
    let (mut writer, mut reader) = FrameRing::with_capacity(256);
    let mut bad_claim = writer
        .try_claim_with_header(8, 0xFF, DATA)
        .expect("the test seam must reserve a frame regardless of the (bogus) header it stamps");
    bad_claim.payload_mut().copy_from_slice(&[0u8; 8]);
    bad_claim.commit();

    let mut delivered_bad = Vec::new();
    drain(&mut reader, &mut delivered_bad, 8);
    assert!(
        delivered_bad.is_empty(),
        "a committed frame whose version != FRAME_VERSION must be REJECTED (fail-closed), \
         never delivered as valid DATA; got {delivered_bad:?}"
    );

    // Counterweight: a well-formed frame through the same reader path IS delivered, so the
    // empty result above is a real rejection, not a never-deliver poll.
    let (mut writer_ok, mut reader_ok) = FrameRing::with_capacity(256);
    let mut ok_claim = writer_ok.try_claim(8).expect("a valid claim must succeed");
    ok_claim.payload_mut().copy_from_slice(&[7u8; 8]);
    ok_claim.commit();
    let mut delivered_ok = Vec::new();
    drain(&mut reader_ok, &mut delivered_ok, 8);
    assert_eq!(
        delivered_ok,
        vec![(VERSION, DATA, vec![7u8; 8])],
        "a well-formed (version=1, typ=DATA) frame MUST be delivered — this is the \
         counterweight proving the fail-closed rejection above is not a never-deliver poll"
    );
}

/// PROVES (L1-AC4, the MANDATORY NEGATIVE / fail-closed decode): a committed frame whose
/// header carries a `typ` outside {DATA, PADDING} is REJECTED — never delivered as valid
/// DATA — while a well-formed frame through the same reader IS delivered.
///
/// ANTI-FAKE: the recording handler validates nothing, so an implementer who dispatched
/// on `typ` with a permissive default (treating any non-PADDING typ as DATA) would
/// deliver the unknown-typ frame and fail the empty assertion. The well-formed
/// counterweight rules out a vacuously-green never-deliver poll. Together they pin
/// "an unknown typ is rejected, DATA is delivered" — deserialization fails closed.
#[test]
fn poll_fails_closed_on_an_unknown_frame_typ() {
    // A frame with a valid version but an unknown typ (7 is neither DATA=1 nor PADDING=2).
    let (mut writer, mut reader) = FrameRing::with_capacity(256);
    let mut bad_claim = writer
        .try_claim_with_header(8, VERSION, 7)
        .expect("the test seam must reserve a frame regardless of the (unknown) typ it stamps");
    bad_claim.payload_mut().copy_from_slice(&[0u8; 8]);
    bad_claim.commit();

    let mut delivered_bad = Vec::new();
    drain(&mut reader, &mut delivered_bad, 8);
    assert!(
        delivered_bad.is_empty(),
        "a committed frame whose typ is outside {{DATA, PADDING}} must be REJECTED \
         (fail-closed), never delivered as valid DATA; got {delivered_bad:?}"
    );

    // Counterweight: a well-formed frame through the same reader path IS delivered.
    let (mut writer_ok, mut reader_ok) = FrameRing::with_capacity(256);
    let mut ok_claim = writer_ok.try_claim(8).expect("a valid claim must succeed");
    ok_claim.payload_mut().copy_from_slice(&[9u8; 8]);
    ok_claim.commit();
    let mut delivered_ok = Vec::new();
    drain(&mut reader_ok, &mut delivered_ok, 8);
    assert_eq!(
        delivered_ok,
        vec![(VERSION, DATA, vec![9u8; 8])],
        "a well-formed (version=1, typ=DATA) frame MUST be delivered — the counterweight \
         proving the unknown-typ rejection above is not a never-deliver poll"
    );
}

/// PROVES (L1-AC3 terminal-vs-retryable, the hardened overflow-safe size guard): a `try_claim`
/// for a payload that can NEVER fit the ring returns the TERMINAL `ClaimError::FrameTooLarge`
/// carrying the EXACT unaligned requested length (`HEADER_LEN + payload_len`, saturating on
/// overflow) and the ring's byte capacity — NOT the retry-able `Backpressured` — while the
/// largest payload that JUST fits an empty ring is ADMITTED. This pins the impossible/
/// back-pressure boundary so a caller retrying on `Backpressured` never spins forever on a
/// claim that can never fit, and locks the security fix that bounds `payload_len` BEFORE the
/// `HEADER_LEN + payload_len` add.
///
/// ANTI-FAKE: three independent teeth. (1) VARIANT — the too-large claim must be
/// `FrameTooLarge`, not `Backpressured`; a stub that returns the retry-able `Backpressured`
/// for every rejected claim (the easy way to green AC3's back-pressure test) makes a caller
/// busy-spin forever on an impossible frame and is caught by the exact-variant match here.
/// (2) EXACT `frame_len` — the requested length is deliberately non-8-aligned (payload 201 ⇒
/// frame_len 209, aligned 216), so reporting the 8-ALIGNED length (216), the capacity, or a
/// placeholder instead of the unaligned `HEADER_LEN + payload_len` (209) fails the field match.
/// (3) OVERFLOW GUARD — `try_claim(usize::MAX)` must return `FrameTooLarge { frame_len:
/// usize::MAX, capacity }` (saturating). A NAIVE guard that computes `HEADER_LEN + payload_len`
/// BEFORE the fit check — the pre-fix bug — instead wraps `8 + usize::MAX` to `7`, passes a
/// post-add `> capacity` test, and hands out a ~2^64-byte `payload_mut()` slice (an OOB write)
/// or panics on debug overflow; either way it cannot return this clean saturated
/// `FrameTooLarge`, so this assertion is the security fix's regression lock. The just-fits
/// counterweight (`payload_len == capacity - HEADER_LEN`) proves the guard rejects only the
/// genuinely impossible — a `>=`-instead-of-`>` boundary bug would wrongly reject the exact-fit
/// frame — and proves the two rejections left the writer fully usable (no state corrupted).
#[test]
fn try_claim_rejects_an_impossible_frame_as_terminal_frame_too_large_not_backpressure() {
    const CAPACITY: usize = 128;
    let (mut writer, _reader) = FrameRing::with_capacity(CAPACITY);

    // A payload that CANNOT fit even an empty ring: HEADER_LEN + 201 = 209 > 128. 209 is
    // deliberately NOT 8-aligned (align_up(209, 8) == 216) so the exact-value assert distinguishes
    // the UNALIGNED requested length the contract mandates from an implementation that reported the
    // aligned frame length (216) or the capacity instead.
    let too_large: usize = 201;
    // `Claim` is intentionally not `Debug` (it borrows raw ring bytes), so match to extract the
    // error rather than `expect_err`.
    let err = match writer.try_claim(too_large) {
        Ok(_) => panic!("a 201-byte payload cannot fit a 128-byte ring — the claim must be rejected"),
        Err(e) => e,
    };
    assert_eq!(
        err,
        ClaimError::FrameTooLarge {
            frame_len: HEADER_LEN + too_large, // 209 — the EXACT UNALIGNED length (aligned == 216)
            capacity: CAPACITY,                // 128
        },
        "an impossible claim must return the TERMINAL FrameTooLarge carrying the exact unaligned \
         frame_len (HEADER_LEN + payload_len == {}, NOT the 8-aligned 216) and the ring capacity \
         ({CAPACITY}); a (retry-able) Backpressured here would make a caller spin forever on a \
         frame that can never fit, and an aligned/placeholder frame_len fails the exact-value match",
        HEADER_LEN + too_large,
    );

    // OVERFLOW GUARD (the security fix): a payload_len at usize::MAX must ALSO be rejected as
    // FrameTooLarge with a SATURATED frame_len — never admitted via a `HEADER_LEN + payload_len`
    // add that wraps to a tiny value and slips a post-add size guard into a ~2^64-byte slice.
    let overflow_err = match writer.try_claim(usize::MAX) {
        Ok(_) => panic!("a usize::MAX payload can never fit — it must be rejected, never wrapped into a fit"),
        Err(e) => e,
    };
    assert_eq!(
        overflow_err,
        ClaimError::FrameTooLarge {
            frame_len: usize::MAX, // HEADER_LEN + usize::MAX, saturating
            capacity: CAPACITY,
        },
        "a usize::MAX payload_len must be bounded BEFORE the HEADER_LEN add and return a \
         saturated FrameTooLarge; a naive add-first guard wraps to a tiny frame_len, passes a \
         post-add size check, and hands out an out-of-bounds payload slice (the pre-fix bug)"
    );

    // BOUNDARY / COUNTERWEIGHT: the largest payload that DOES fit an empty ring
    // (payload_len == capacity - HEADER_LEN == 120) is ADMITTED — on the SAME writer, proving
    // the two terminal rejections corrupted no writer state and the guard rejects only the
    // genuinely impossible (a `>=` boundary bug would reject this exact-fit frame one byte early).
    let just_fits = CAPACITY - HEADER_LEN; // 120
    assert!(
        writer.try_claim(just_fits).is_ok(),
        "the largest fitting payload (capacity - HEADER_LEN == {just_fits}) must be ADMITTED on \
         an empty ring — the FrameTooLarge guard must reject only the genuinely impossible, not \
         one byte early, and the ring must remain usable after a terminal rejection"
    );
}
