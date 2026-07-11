# Testing a `current_exe()`-relative child-binary resolver's NotFound fail-closed path

The shm/udp/tcp floor probes resolve their echo child binary (`shm-echo`/`tcp-echo`)
RELATIVE TO `std::env::current_exe()` (next to the running binary, else one dir up) — NOT
relative to the CWD. Consequence: a "run from an empty CWD" test of the fail-closed
missing-binary path is VACUOUS — the binary is always found next to the test runner, so
`Probe::new()` SUCCEEDS and the test proves nothing.

Genuine, deterministic way to drive the resolver's `NotFound` path (used for L3.0 FIND-1-5):
copy the production entry-point binary (`CARGO_BIN_EXE_floor`) into a FRESH isolated temp dir
tree — `<base>/sub/floor` — whose sibling (`<base>/sub/`) AND parent (`<base>/`) both lack the
child binary (you own `<base>`, so it is empty regardless of what the system temp root holds).
Then `<base>/sub/floor --probe tcp` must exit NON-ZERO and stderr must contain the resolver's
error ("could not locate the `tcp-echo` binary"). `fs::copy` preserves the unix exec bit and
produces an independent (non-symlink) file, so the copy's `current_exe()` resolves to the
isolated path.

No `floor_serial()` (DEBT-3) lock needed for this test: it fails at `resolve_echo_binary()` —
the FIRST thing construction does — BEFORE binding any socket, spawning any child, or running
a sweep, so it cannot oversubscribe the box. State that reasoning in a comment so a reviewer
does not flag "floor spawn without the lock."
