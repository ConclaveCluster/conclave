# A floor probe that measures a COMPOSITION ROOT wires the real thing on `new()`/the sized ctor (so the wiring auditor traces it from the entry point); the anti-phantom corrupting seam is a SEPARATE bench-local loop, NOT the production type with a transform field

When a floor probe measures a runtime composition root (L2: `conclave_core::node::Node`), the
production constructors (`LogApplyProbe::new` / `with_log_capacity[_and_idle]` — what `floor --probe
log` instantiates) MUST run the REAL `Node::run`, so the Step-5.5 wiring auditor can trace
production-entry → probe → Node and Node is not phantom (deleting it breaks a behavioral test). Do
NOT make `new() = with_transform(identity)` running a bench loop — that would leave Node reachable
ONLY from a `#[test]`, i.e. phantom-wired.

The anti-phantom mandatory-negative (`with_apply_transform(fn(u64)->u64)`, the `with_echo_transform`
analogue) is a SEPARATE, bench-local corrupting node-side loop: decode the command with the core's
public API (`Command::decode`), `state.apply(cmd)`, respond `transform(post_apply)`. Do NOT add a
`transform: fn(u64)->u64` field to the production `Node`/`Log` (core crate) — in production it is
always identity, so it is a phantom/speculative field (forbidden-pattern-11) that pollutes the
composition root. The negative test's JOB is to prove the DRIVER's `round_trip` VERIFICATION is real
(it detects a wrong-but-state-derived response as `LostSample`); a phantom `round_trip` that returns
Ok without verifying fails the `assert!(matches!(verdict, Invalid(LostSample)))`. The POSITIVE test
(`new()`, real Node) proves the full log+apply pipeline round-trips correct values. Together they pin
the round-trip without polluting core — exactly how `RingProbe`/`FramedRingProbe` do it (real echo vs
corrupting echo, both probe-side; the log probe additionally runs the real Node on the production
path).

State-entangled response (stronger than L1's identity echo): frame `ADD key=0 operand=1`, so the
node's post-apply `reg[0]` IS the running round-trip count; the driver's transform-UNAWARE expected
counter increments in lockstep (warmup rounds included — both sides increment every round_trip). A
skipped/duplicated/reordered apply, or a constant echo, desyncs `reg[0]` from the counter ⇒ mismatch
⇒ LostSample. Seen at L2 (2026-07-11).
