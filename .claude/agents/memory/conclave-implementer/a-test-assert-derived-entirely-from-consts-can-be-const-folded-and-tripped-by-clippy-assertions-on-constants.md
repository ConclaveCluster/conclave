# A test `assert!` whose condition is derived entirely from `const`s can const-fold and trip `clippy::assertions_on_constants`

Rule-7 "derivation" tests (recompute a ratified value from the constants that imply it, assert it hasn't
drifted) have a clippy trap: if EVERY input is a `const`/literal, the compiler can const-fold the computed
value, and `clippy::assertions_on_constants` then flags the `assert!` as an assertion on a compile-time-known
value — a `-D warnings` BUILD failure. It is also intermittent-looking under concurrent edits (a teammate's
`just check` catching the file mid-edit reads as a "flap"), which wastes time chasing a race that is really a
latent lint.

Two clean fixes, by what the assertion is:

- **A pure-constant ORDERING** (e.g. `MEASURED_FASTEST(320) > CANARY_THRESHOLD(250)`): make it a COMPILE-TIME
  `const _: () = assert!(a > b, "message");` next to the constants. Stronger (fails to BUILD on inversion, not
  at test time), clippy-clean (const-context asserts are not flagged), and it is the idiom `liveness_stale_anchor.rs`
  already uses. A `320 > 250` written as a runtime `assert!` in a fn body IS flagged; the same as a `const _`
  is not.
- **A runtime re-derivation you WANT to keep runtime** (for a rich interpolated diagnostic — "line is 167 ns,
  not ~223, a constant moved"): wrap the derived value in `std::hint::black_box(...)`. That makes it a genuine
  runtime value the compiler can't fold, so the `assert!` stays a runtime check and clippy can't flag it.
  Document WHY (it reads as a smell otherwise).

Verify with a FULL recompile (`just check` after touching the file, or `cargo clippy -p <crate> --tests`) — a
cached `just check` (finishes in ~0.02s) does NOT re-run clippy, so it cannot confirm a lint fix. Related:
[[a-non-integer-value-in-bash-arithmetic-fails-open-validate-before-and-grep-in-an-if-condition-doesnt-trip-set-e]]
is the shell analogue (a guard that looks present but the toolchain evaluates differently than you assume).
And a shared physical constant the derivation needs (`CLOCK_REFRESH_CYCLES`) is IMPORTED from its owning
module, never re-typed — the owner's comment said "must not diverge."
