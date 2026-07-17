# A socket kill-peer resilience test drives loopback duty-cycles deterministically and submits a SECOND client batch only AFTER the dead link is confirmed, so a client-stall mutation is a CLEAN assertion (never a hang)

Earned at L4.1a-AC6 (the D17 kill-follower socket-half, against the settled `LeaderNode` two-connection
composition). The property: a dead follower must NOT stall the leader or its commit — the leader detects
the dead link (`follower_link_closed()`) while it keeps serving its CLIENT unimpaired.

## The deterministic drive (the codebase's zero-flaky standard — no threads, no sleeps)
Single-thread-drive the composed duty CYCLES over NON-BLOCKING loopback sockets in a bounded loop
(`for _ in 0..MAX_DRIVE_ITERS`), not a threaded `run` + sleep. Copy the in-repo `replication_loopback.rs`
pattern. The bound only guards a stalled-leader BUG as a LOUD hang-failure; a loopback FIN is delivered +
durable, so the close is observed within the bound. Kill a peer by `drop`ping its runtime (closes the
socket → the other end sees EOF/RST). A `FixedClock` reading 0 keeps liveness from firing (no wall-clock).

## The load-bearing trick: make a client-STALL mutation a CLEAN assertion, not a hang
The naive form (pre-buffer all client work, kill mid-stream, drive until converged) does NOT reliably kill
a "service_cycle early-returns when the peer link is closed" mutation — on loopback the client often
converges BEFORE the leader detects the peer's FIN, so the mutant passes. Fix: split client work into TWO
batches. Batch 1 flows before/around the kill (proves the peer was alive). Then drive leader-only until the
dead link is CONFIRMED (`follower_link_closed()` true), asserting `!is_closed()` every cycle. ONLY THEN
submit batch 2 (via a bounded non-blocking write that does NOT drive the leader — so it can't mask a stall)
and require it served to completion. A stall-on-dead-link mutation leaves batch 2 unserved ⇒ the
"served to completion" assert fails cleanly (bounded loop ends, `converged == false`), instead of hanging.

## Two tests catch the two mutation sites
- Manual `service_cycle()` drive with the two-batch discriminator ⇒ catches a `service_cycle`-level stall.
- A `run()`-based test (peer JOINed-then-died before `run`; client CONNECT+cmds+write-EOF pre-buffered so
  `run` self-terminates on the CLIENT EOF) ⇒ catches a `run`-level "return on peer_link_closed()" mutation
  cleanly (run exits early ⇒ client response sequence short of the workload). Assert the peer link DID close
  during the run, proving run kept serving DESPITE it (not because the peer stayed alive).

Report which `closed=true` branch each covers, but key the assertion on the branch-agnostic observable
(`peer_link_closed()`): a clean `drop` may fire the read-EOF (`ack_poll` Ok(0)) OR the write-error
(`replicate_poll` Ok(0)/Err) branch depending on FIN-vs-RST timing — the D17 property holds either way.

Don't force a socket RECONNECT-converge test if the runtime has no re-attach seam (only an in-process
`rejoin_at`) — the in-process reconnect convergence already covers idempotence-by-restart-at-position.

Related: [[partial-frame-apply-trap-bites-through-a-byte-pipe-follower-with-distinctive-nonzero-operands]],
[[cross-process-ipc-floor-antiphantom-is-distinct-pid-plus-external-sigkill]],
[[session-failclosed-layer-tested-at-wire-boundary-via-inproc-socket-crate-harness]].
