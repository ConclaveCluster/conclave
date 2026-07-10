//! S0.3 AC4 + AC7 (anti-phantom) — the durable page-cache write must ACTUALLY reach
//! the scratch file, and the durable bytes must DEPEND on the token written.
//!
//! These drive the REAL production `FdatasyncProbe` (the same type
//! `floor --probe fdatasync` instantiates) directly, then read the durable state back
//! OUT OF BAND (never on the timed path) and assert on the bytes on disk. fdatasync is
//! one-way durability, not a round-trip, so — unlike the ring/UDP echo test — there is
//! no returned value to corrupt; the anti-phantom proof is instead `committed_token()`,
//! an outside observer reading the 8 token bytes back from offset 0 of the scratch
//! FILE. `FdatasyncProbe::new()` seeds offset 0 with construction ZEROS (design §3), so
//! a phantom no-op `round_trip` (returns `Ok` without writing) leaves the durable bytes
//! at 0 and is DETECTED.
//!
//! Known limitation (design §3, not a gap): a read from the same handle hits the page
//! cache, so this cannot prove fdatasync flushed to MEDIA (that needs power-loss
//! testing, out of scope). It proves `round_trip` performs a token-DEPENDENT durable
//! write; that `sync_data()` is on the path and its error propagates is enforced by the
//! drift reviewer's code read and the measured latency magnitude on the D10 box.
//!
//! Intended RED: does not compile until Step 3 lands
//! `conclave_bench::probes::fdatasync` with `FdatasyncProbe::new()` (production,
//! identity write, fallible ⇒ `io::Result`), the test-seam
//! `with_write_transform(fn(u64) -> u64)`, and the out-of-band observers
//! `committed_token()` / `last_written_token()`. The exact NAMES are a coordination
//! point with the implementer; the un-fakeable SEMANTICS asserted here are
//! design-mandated: the durable bytes at offset 0 equal (the write transform applied
//! to) the last token the probe wrote.

use conclave_bench::harness::{InvalidReason, Probe, Validity, measure_rate};
use conclave_bench::probes::fdatasync::FdatasyncProbe;

/// Round-trips performed before reading durable state back. Five overwrites in place,
/// so the durable bytes hold the FINAL (largest) token — non-zero for any probe whose
/// monotonic counter starts at 0 or 1. The design does not pin the start, so the
/// assertions are RELATIONAL (durable == `last_written_token()`, never a hard-coded
/// value); only `!= 0` is absolute — the anti-construction-zeros tooth.
const K: u64 = 5;

/// The corruption the negative test injects into the per-sample write. Non-zero, so the
/// durable bytes MUST differ from the raw token — a constant / no-op / token-ignoring
/// phantom cannot track `token + CORRUPTION`. Referenced inside a non-capturing closure
/// (a `const` is substituted, not captured, so the closure still coerces to
/// `fn(u64) -> u64`).
const CORRUPTION: u64 = 1_000_000;

/// A rate the durable-write floor comfortably sustains on the dev box — the grid's
/// guaranteed-sustainable lowest (design §5, corrected R1). On macOS `sync_data` maps to
/// `fcntl(F_FULLFSYNC)`, a real ~5ms drive-cache flush; a single process sustains 25/sec
/// (40ms period) with wide headroom.
const SUSTAIN_RATE_OPS_PER_SEC: u64 = 25;

/// Samples for the sustain check. Small so the 25/sec (40ms-period) single-process sweep
/// stays a couple of seconds.
const SUSTAIN_N: u64 = 64;

/// PROVES (positive control): after K real `round_trip`s on the production
/// `FdatasyncProbe::new()` (identity write), the durable bytes at offset 0 of the
/// scratch file — read back OUT OF BAND via `committed_token()` — equal the last token
/// the probe wrote, and are non-zero.
///
/// ANTI-FAKE: `new()` seeds offset 0 with construction ZEROS. A phantom `round_trip`
/// that returns `Ok` without writing leaves the durable bytes at 0, so `committed_token()`
/// (== 0) differs from `last_written_token()` (>= 4 for K=5) and this fails. It is also
/// the counterweight to the corruption test: an over-eager write that ALWAYS corrupts
/// (to pass the negative test) would make `committed != last_written` here and fail. The
/// two together pin the durable bytes to the raw token on identity, and to
/// token+transform under corruption.
#[test]
fn identity_durable_write_lands_the_last_token_on_disk() {
    let mut probe = FdatasyncProbe::new().expect("creating and pre-allocating the 4096B scratch file must succeed");
    for _ in 0..K {
        probe
            .round_trip()
            .expect("each page write + fdatasync of the scratch file must succeed");
    }

    let committed = probe
        .committed_token()
        .expect("reading the 8 token bytes back from the durable scratch file must succeed");

    assert_eq!(
        committed,
        probe.last_written_token(),
        "the durable bytes at offset 0 must equal the last token the identity probe wrote; \
         a phantom no-op round_trip would leave the construction zeros here"
    );
    assert_ne!(
        committed, 0,
        "after {K} real writes the durable token must be non-zero — offset 0 must no longer \
         hold the construction zeros a phantom no-op would leave"
    );
}

/// PROVES (AC4 + AC7, the anti-phantom teeth / THE MANDATORY NEGATIVE TEST): the durable
/// bytes DEPEND on both the token AND the write transform. With a corrupting transform
/// `|t| t + CORRUPTION`, `committed_token()` equals `last_written_token() + CORRUPTION`
/// and DIFFERS from `last_written_token()`.
///
/// ANTI-FAKE: the transform lives ONLY inside `round_trip`'s write path; the durable
/// bytes can track `token + CORRUPTION` only if `round_trip` actually serialized the
/// transformed token and fdatasynced it. A PHANTOM `round_trip` — a no-op, a constant
/// write, or one that ignores the token — cannot make the durable bytes equal
/// `last_written_token() + CORRUPTION`, so it fails. This is the S0.3 analog of the
/// ring/UDP corrupting-echo test: change the new component's write behavior and the
/// observable durable state flips.
#[test]
fn a_corrupting_write_transform_flips_the_durable_bytes() {
    let mut probe = FdatasyncProbe::with_write_transform(|t| t.wrapping_add(CORRUPTION))
        .expect("creating and pre-allocating the 4096B scratch file must succeed");
    for _ in 0..K {
        probe
            .round_trip()
            .expect("each page write + fdatasync of the scratch file must succeed");
    }

    let committed = probe
        .committed_token()
        .expect("reading the 8 token bytes back from the durable scratch file must succeed");
    let raw = probe.last_written_token();

    assert_eq!(
        committed,
        raw.wrapping_add(CORRUPTION),
        "the durable bytes must equal the RAW token plus the injected write transform — proving \
         round_trip serialized the transformed token, not a constant or a phantom"
    );
    assert_ne!(
        committed, raw,
        "a non-zero write transform must make the durable bytes differ from the raw token; \
         equality here means round_trip ignored the transform (a phantom/token-independent write)"
    );
}

/// PROVES (AC7 sustain): the production durable-write probe completes and RECORDS every
/// scheduled sample at a comfortably sustainable rate — no lost/errored write.
///
/// ANTI-FAKE: `measure_rate` records every COMPLETED sample regardless of the timing
/// sustain verdict, so `point.n == SUSTAIN_N` drops below only on a genuine `LostSample`
/// (an IO error from write/fdatasync). Asserting `!LostSample` AND `n == SUSTAIN_N`
/// (rather than fully `Valid`) is robust to host jitter that could make the timing
/// verdict `Unsustainable` without any sample lost — the Unsustainable path is proven
/// metric-agnostically in the engine's own tests, so no flaky probe-specific timing
/// assertion is made here. A `round_trip` that errored every sample (a broken write
/// path) would be `LostSample` with `n == 0` and fail.
#[test]
fn the_durable_write_probe_records_every_sample_at_a_sustainable_rate() {
    let mut probe = FdatasyncProbe::new().expect("creating and pre-allocating the 4096B scratch file must succeed");
    let run = measure_rate(&mut probe, SUSTAIN_RATE_OPS_PER_SEC, SUSTAIN_N, 0);

    assert!(
        !matches!(run.verdict, Validity::Invalid(InvalidReason::LostSample)),
        "the durable-write probe must not lose a sample at a sustainable rate — every page \
         write + fdatasync must complete"
    );
    assert_eq!(
        run.point.n, SUSTAIN_N,
        "with no sample lost, every scheduled durable write must be recorded"
    );
}
