# A fail-closed test PASSES for the WRONG REASON unless you pin why it failed

THE UMBRELLA RULE (three separate catches in L3.C-1 alone): **a non-zero exit is not evidence of a
clean refusal.** Many things exit non-zero — an unimplemented flag, a connection refused, a panic. So
a `!success` assertion alone is satisfied by the very defect you are hunting. Every fail-closed test
needs a SECOND thing pinned: either a POSITIVE CONTROL (proving the accept-path works, so the refusal
is about the VALUE) or a SECOND OBSERVABLE a crash cannot fake (proving the refusal happened BEFORE
the thing it was supposed to prevent). Both halves below.

## Half 1 — the missing flag makes the test green: use a POSITIVE CONTROL

When a slice adds a CLI flag (`--rates`, `--read-timeout`, `--idle`, `--timeout`), the natural
negative test — "a malformed value must exit non-zero" — is GREEN at HEAD, because the flag does
not exist yet and the parser answers `unexpected argument: --rates` with a non-zero exit. Worse,
these repos' error text CONTAINS the flag name, so even a `stderr.contains("rates")` tooth passes.
The test then proves nothing about the VALUE and only gains teeth after Step 3 — exactly the
"a test that passes at HEAD is testing nothing" failure.

FIX (cheap, and it makes the test RED at HEAD): open the test with a POSITIVE CONTROL asserting a
WELL-FORMED value is ACCEPTED (`--rates 100000` ⇒ exit 0; a node started with `--idle backoff
--timeout 60` ⇒ connects back and opens a session). Then every refusal below can only be about the
value. Verified on L3.C-1: the control flipped `floor_rates_flag_fails_closed…` and
`conclave_node_fails_closed…` from green-at-HEAD to red-at-HEAD.

Same trap, different shape, as the tcp-echo lesson ("avoid the network-refused form"): a LENIENT
binary must not be able to reach the same exit code by another route. For a peer binary
(`conclave-node --idle bogus`), point `--connect` at a REAL live listener the test never accepts
from: a fail-closed node refuses the argument in milliseconds, before any socket work; a lenient
one CONNECTS (into the kernel backlog) and blocks on the handshake, and is caught by a deadline
rather than being mistaken for a refusal. A dead `--connect` target would make the lenient node
exit non-zero too (ECONNREFUSED) and bless the fallback.

## Half 2 — a PANIC also exits non-zero: assert a SECOND OBSERVABLE a crash cannot satisfy

`assert!(!status.success())` cannot tell a CLI REFUSAL from a PANIC deep inside the run. Real case
(L3.C-1): `conclave-node --log-capacity 0` parses fine, CONNECTS, and only then panics in
`Log::with_capacity` (which asserts `capacity >= FRAME_HEADER_LEN`). Exit code non-zero — test green,
defect shipped. In a pod, where the manifest COMPUTES that value, a mis-rendered one then burns a
whole EKS cell on a mid-run crash instead of failing at argument parse.

THE SECOND OBSERVABLE: **did it reach the network at all?** A `connect` completes into the kernel
backlog whether or not the test ever calls `accept`, so a successful non-blocking `accept` PROVES the
binary got as far as opening a socket — i.e. it did NOT refuse up front. Assert BOTH
`!status.success()` AND `!connected`. That is genuinely RED against a panicking binary and green only
for a parse-time refusal. Generalizes: whenever "fail closed" means "before doing X", assert that X
did not happen — never just the exit code.

## Half 3 — `serde_json::Value["missing_key"]` IS `Null`: an ABSENT field satisfies `is_null()`

Asserting "this fact must be recorded as NULL when it could not be captured" with
`assert!(v["cpu_cycle_cost_ns"].is_null())` is **vacuously green against a build that never emits the
field at all** — `Value`'s `Index` returns `Null` for a missing key. Caught live in L3.C-1: the test
passed against a binary with no such field.

FIX: assert on `v.get("k")` and require `Some(Value::Null)`. The schema must ALWAYS carry the key; its
VALUE says whether the fact was captured. Otherwise a reader cannot tell "not measured" from "not
emitted" — and neither can your test. Same rule for any JSON-shaped contract: **present-and-null is a
fact; absent is a hole.**

Related: [[binary-e2e-two-stage-box-delimiter-closes-phantom-wiring-of-unit-guard]],
[[socket-option-correctness-guard-expose-the-handle-not-a-probe-bool]].
