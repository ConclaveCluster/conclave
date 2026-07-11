Pinning a TERMINAL error variant against a RETRY-able one (e.g. framing's
`ClaimError::FrameTooLarge` vs `Backpressured`) is the ONE place you DO assert the exact enum
variant + fields, overriding the usual "assert `is_err()` not the variant name" rule (that rule
holds only when a valid small input's SOLE possible error is the one variant). Here the whole
contract IS the distinction (a caller retrying on the retry-able one must never busy-spin forever
on an impossible claim), so a stub that canned the retry-able variant for every rejection — the
easy way to green the back-pressure test — is caught ONLY by an exact `assert_eq!(err,
FrameTooLarge { frame_len, capacity })`. The pub enum derives PartialEq/Eq ⇒ assert the whole value.

THREE real teeth for a size/overflow guard, in ONE test:
 1. VARIANT: too-large claim == FrameTooLarge, not Backpressured (catches the reject-everything
    -as-retryable stub).
 2. EXACT UNALIGNED VALUE: choose a payload whose `HEADER_LEN + payload_len` is NOT frame-aligned
    (e.g. payload 201 ⇒ frame_len 209, align_up==216) so `frame_len == 209` distinguishes the
    contract's unaligned length from an impl that reported the aligned length or the capacity. The
    task's "e.g. 200" gives 208 which IS already 8-aligned ⇒ aligned==unaligned ⇒ that tooth is
    DEAD; "e.g." is an example, the load-bearing requirement ("a wrong/aligned frame_len must
    fail") forces a non-aligned length. Don't take the example literally when it kills a tooth.
 3. OVERFLOW-GUARD (the security fix): pass `payload_len = usize::MAX` and assert
    `FrameTooLarge { frame_len: usize::MAX (saturating), capacity }`. This directly locks the
    "bound payload_len BEFORE the `HEADER_LEN + payload_len` add" fix: a naive add-first guard
    wraps `8 + usize::MAX` to 7, passes a post-add `> capacity` check, and hands out a ~2^64-byte
    `payload_mut()` slice (OOB write) in release, or panics on debug overflow — either way it can
    NOT return the clean saturated FrameTooLarge, so the assertion is the regression lock.

BOUNDARY COUNTERWEIGHT in the SAME test, on the SAME writer (reuse it after the rejections): the
largest fitting payload (`payload_len == capacity - HEADER_LEN`) must be `Ok`. Proves the guard
rejects only the genuinely-impossible (a `>=`-for-`>` bug rejects the exact-fit frame one byte
early) AND that a terminal rejection corrupted no writer state (ring still usable). Without it a
reject-everything impl passes the FrameTooLarge asserts vacuously.

GOTCHA: a reservation handle like `Claim` that borrows raw ring bytes is intentionally NOT `Debug`
⇒ `Result::expect_err`/`unwrap` won't compile (needs `Ok: Debug`). Extract the error with
`match r { Ok(_) => panic!(..), Err(e) => e }`; the fitting case uses `.is_ok()` (needs no Debug).
This is GREEN day 1 — coverage of a shipped security fix, a regression lock, not a red-until-built
stub. Related: [[framing-codec-failclosed-negative-is-a-writer-header-injection-seam-driving-real-poll]],
[[pin-a-security-open-flag-via-symlink-refusal-with-a-ge-page-victim]].
