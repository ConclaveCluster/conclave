# A verify loop that brackets on a LIVE host-clock mark forces test fixtures to STRADDLE the window

L3.C-4 begin-rendezvous race fix. `floor` stamps `.sweep-begin`/`.sweep-end` at the REAL host clock (mtime =
NOW), then verifies the gate's brackets over a collector facts file: begin-bracket = last sample ≤ begin_ns
(NOW₁), end-bracket = first sample ≥ end_ns (NOW₂ > NOW₁, after the sweep). A PROCEED cell must satisfy BOTH.

The trap: pre-existing "proceed" fixtures were FUTURE-dated (`WINDOW_BEGIN_NS ≈ 2e18`, year 2033) so the OLD
existence-only end await's `sampled_at ≥ end_ns(NOW)` passed for free. My phase-2 begin verify needs a sample
≤ begin_ns(NOW) — future-dated samples satisfy NEITHER begin. And simply PAST-dating them (like the
end-fail-closed fixture) flips the failure to the END verify (no sample ≥ NOW). **One static timestamp cannot
be both ≤ begin and ≥ end.** The only correct proceed fixture STRADDLES: a past-dated eligible before-bracket
(≤ NOW₁) AND a future-dated eligible after-bracket (≥ NOW₂) — which is exactly the continuous collector's
reality (samples before AND after the window). Or the live-append shape: pre-write the future after-bracket,
block on `awaiting-rendezvous`, then append the before-bracket at `now`.

**Why:** when a verification's exit condition reads a mark stamped at the live wall clock (not a pinned test
mtime), the fixture's timestamps are compared against an instant the test does not control — so a fixture that
worked under an existence-only check (any timestamp) breaks under a bracket-SELECTION check (position relative
to NOW).

**How to apply:** the moment a verify/rendezvous loop selects a bracket relative to a HOST-clock mark, ask of
every "it proceeds" fixture: is there a sample on BOTH sides of NOW? Gate-consistency tests that pin the mark
mtime themselves (via `set_times`) are unaffected — only tests that let the binary stamp its own live mark are.
Related: [[cached-clock-anchor-and-cache-must-share-a-clock-epoch-resample-reanchors-on-a-dispatched-frame]],
[[a-required-fix-that-collides-with-a-must-survive-test-fixture-correct-the-stale-fixture-data]].
