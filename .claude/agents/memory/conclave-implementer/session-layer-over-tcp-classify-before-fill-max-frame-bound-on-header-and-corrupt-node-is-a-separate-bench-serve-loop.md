# A streaming untrusted-socket session layer: classify-before-fill (bounded recv buffer), decide the max-frame bound + version + pad from the 8-byte HEADER before waiting for the payload; and the anti-phantom corrupt node is a SEPARATE bench blocking serve loop reusing the core's pub codec, never a transform field on the production SessionNode

L3.1a built the thin-client command layer over TCP (`conclave-core` `session.rs`/`connection.rs`/
`session_node.rs`; bench `probes/session_tcp.rs` + `bin/conclave-node.rs`). Durable lessons:

- **Bounded recv buffer = classify-before-fill.** Keep `recv_buf` a FIXED-length byte arena
  (`vec![0u8; MAX_WIRE_FRAME]`) + a `recv_len`; read into `&mut recv_buf[recv_len..]` (never grows).
  In `ingress_poll`, only `fill_recv()` when `classify()` says `NeedMore` — so the buffer holds at most
  one frame beyond a drained tail. `consume_front` = `copy_within(frame_len.., 0)` (memmove, no alloc).
  This drains streamed frames one-per-poll (controlledPoll ration) AND propagates back-pressure via the
  TCP window when the node stops reading.
- **Max-frame bound + version + require-zero pad are HEADER-decided, before the payload.** `classify`
  reads the 8-byte header and returns `Invalid` (⇒ close) for `len < HEADER`, `len > MAX_WIRE_FRAME`,
  `version != 1`, or non-zero pad @6/@7 — the moment 8 bytes arrive, WITHOUT waiting for `len-8` payload
  bytes. The pre-written oversized-len test sends ONLY an 8-byte header declaring ~1 MB; a node that
  waited for the payload HANGS and the client's `assert_closed` times out (RED). Reject on the header.
- **Back-pressure ABORT must not consume the frame OR mutate `last_seq`.** On a full in-flight FIFO or a
  full log, return 0 WITHOUT `consume_front` and WITHOUT advancing `last_seq` — so the frame redelivers
  and applies exactly once, and the redelivered seq still passes the strictly-monotonic check. Validate
  (session-id / seq>last_seq / decodable) BEFORE the back-pressure gate; commit `last_seq`+`pending`
  only on a successful `log.append`. A wrong-order last_seq update makes the redelivery falsely close.
- **The apply path stays UNCHANGED (reuse `log.poll_apply` + a reused L2 FrameRing).** Egress drains one
  8-byte value from the response ring, pops the oldest `pending` seq (append==apply==ring==FIFO order),
  encodes `RESPONSE{seq,value}`. Size the response ring `>=` MAX_IN_FLIGHT responses (const-assert) so
  the in-flight FIFO is the SOLE steady-state ingress back-pressure knob — one bound to reason about.
- **`Claim` Drop-abort-to-PADDING + `commit` defeats it via `ManuallyDrop`.** Drop writes the PADDING
  header + release-stores the positive (exact) frame_len; the reader `align_up`s it and skips exactly
  the reserved span (returns the latch to 0). `commit` wraps `self` in `ManuallyDrop` so the Drop never
  overwrites the just-published DATA latch. All existing commit-always call sites are unaffected.
- **Anti-phantom corrupt node = a SEPARATE bench-local BLOCKING serve loop, not a field on SessionNode.**
  Identity `conclave-node` runs the REAL `SessionNode::run` (production path, wiring-auditable). `--corrupt`
  runs `corrupting_session_serve` (bench bin): blocking read_frame → auth via `ConstantToken` → respond
  `encode_response(seq, state.apply(cmd)+1)`. It REUSES the core's PUB codec (`encode_event`/
  `encode_response`, `ConstantToken`, `Command::decode`, `State`) so the wire stays consistent — do NOT
  add a `transform: fn` field to the production `SessionNode` (that pollutes the composition root; the
  L2 `corrupting_apply_loop` lesson generalized to a bigger protocol). The corrupt loop's per-frame Vec
  alloc is fine — it is never tail-measured.
- **session_id is a node-local counter (FIRST_SESSION_ID=1), assigned once per connection.** Two fresh
  nodes assign the same first id (determinism test) — never RNG. 0 is the REJECTED sentinel.
- **`compose_prior` is a bench diff HELPER, fed to the EXISTING differs.** The recomposed prior =
  transport tail + software FLOOR (its LOWEST-rate point, per-percentile `saturating_add`) with the
  transport's (bottleneck) throughput; then D4 = `diff_cross_layer(compose_prior(tcp,log), cand)`, D12 =
  `diff_cumulative(compose_prior(tcp,ring), cand)`. Never a new differ; the composition is the honesty
  seam (documented, adversarially reviewed). drift-gate `--recomposed-transport/-software/-floor` prints
  both verdicts + `diff_cumulative().disclosure_lines()` (which contain `DISCLOSE D12`), exit 0 iff both pass.
- **doc_lazy_continuation bites pre-written test docs.** A doc line starting with `+ ` / `(N)` / `* ` /
  digit is read as a markdown list item; the next unindented line is a "lazy continuation" ⇒
  `clippy --all-targets -D warnings` RED. Fix by a blank `///`/`//!` paragraph break or reflow so no line
  begins with a marker — zero assertions/consts touched, flagged as hygiene (never test-weakening). Also
  an unused `use` in a pre-written test is the same fixable hygiene class. Seen at L3.1a (2026-07-11).
