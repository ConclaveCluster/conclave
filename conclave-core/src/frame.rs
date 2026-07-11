//! The shared frame format (SPEC §9 "the log is one artifact viewed many ways").
//!
//! ONE on-the-wire/in-memory frame shape, consumed by BOTH the commit-latch framing ring
//! ([`crate::framing`]) and the append-only log ([`crate::log`]). The layout is L1's 8-byte
//! header, unchanged (design §0.3): a `len: i32` @0 (the commit word), `version: u8` @4,
//! `typ: u8` @5, and two pad bytes @6..8; the payload follows at @8. Every frame occupies an
//! 8-byte multiple ([`FRAME_ALIGNMENT`] == [`FRAME_HEADER_LEN`]), so a sub-8 payload never leaks
//! its alignment padding and an end-of-ring remainder always fits at least one header.
//!
//! The ring realizes this format over a cross-thread shared byte region with the length word as
//! an `AtomicI32` commit latch (Release/Acquire — [`crate::framing`]); the log realizes the SAME
//! byte layout over a single-thread-owned `Vec<u8>` with the length word as a plain little-endian
//! `i32` (single-thread program order gives commit visibility at L2 — the cross-thread Release
//! the ring uses arrives with the reader that needs it, an L4 replica / L6 recorder). The bytes
//! are identical on the little-endian targets Conclave ships to (x86_64 / aarch64, D11); the
//! atomic machinery is the ring's, not the format's — the format is these constants + this codec.

/// The frame version stamped and validated by every frame producer/consumer (design §0.3). A
/// frame whose `version` byte is not this is rejected fail-closed — the wire-format-migration
/// seam (the L4 endianness pin is a separate deferred obligation).
pub const FRAME_VERSION: u8 = 1;

/// Frame type: an application DATA frame (carries a payload delivered/applied).
pub const TYP_DATA: u8 = 1;

/// Frame type: a PADDING frame written over a ring's end-of-buffer remainder so a DATA frame
/// never wraps (used by [`crate::framing`]; the never-wrapping log never writes one).
pub const TYP_PADDING: u8 = 2;

/// The fixed 8-byte frame header length. Layout: `len: i32` @0, `version: u8` @4, `typ: u8` @5,
/// `_pad: [u8; 2]` @6. A frame is `FRAME_HEADER_LEN + payload_len` bytes.
pub const FRAME_HEADER_LEN: usize = 8;

/// Frame alignment in bytes (== [`FRAME_HEADER_LEN`], the Aeron invariant): every frame occupies
/// an 8-byte multiple, so each frame's length word is 8-aligned (hence 4-aligned for the ring's
/// `AtomicI32`, sound) and a remainder always fits a padding header.
pub const FRAME_ALIGNMENT: usize = 8;

/// Byte offset of the length word (the commit word) within the header.
pub(crate) const LEN_OFFSET: usize = 0;
/// Byte offset of the `version` field within the header.
pub(crate) const VERSION_OFFSET: usize = 4;
/// Byte offset of the `typ` field within the header.
pub(crate) const TYP_OFFSET: usize = 5;

/// Round `value` up to the next multiple of `alignment` (a power of two). `const` so the frame
/// math folds at compile time.
pub(crate) const fn align_up(value: usize, alignment: usize) -> usize {
    (value + alignment - 1) & !(alignment - 1)
}

/// Write the plain (non-atomic) `version`/`typ` header bytes into a frame's header window
/// (`header.len() >= FRAME_HEADER_LEN`). The length word @0 is written separately (it is the
/// commit word, published last). Used by the single-thread-owned log; the ring writes its header
/// bytes directly through its shared raw pointer.
pub(crate) fn write_frame_header(header: &mut [u8], version: u8, typ: u8) {
    header[VERSION_OFFSET] = version;
    header[TYP_OFFSET] = typ;
}

/// Write the length word (the commit word) into a frame's header window as a little-endian `i32`.
/// A positive `len` marks the frame committed; the log publishes it LAST (after the header +
/// payload), mirroring the ring's commit-store discipline.
pub(crate) fn write_len(header: &mut [u8], len: i32) {
    header[LEN_OFFSET..LEN_OFFSET + 4].copy_from_slice(&len.to_le_bytes());
}

/// Read the length word (little-endian `i32`) from a frame's header window. `<= 0` means the frame
/// is not committed (empty), matching the ring's `<= 0` latch semantics.
pub(crate) fn read_len(header: &[u8]) -> i32 {
    i32::from_le_bytes([header[0], header[1], header[2], header[3]])
}

/// Read the `version` byte from a frame's header window (`header.len() >= FRAME_HEADER_LEN`).
pub(crate) fn read_version(header: &[u8]) -> u8 {
    header[VERSION_OFFSET]
}

/// Read the `typ` byte from a frame's header window (`header.len() >= FRAME_HEADER_LEN`).
pub(crate) fn read_typ(header: &[u8]) -> u8 {
    header[TYP_OFFSET]
}
