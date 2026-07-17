# The partial-frame apply trap is proven through a byte-pipe follower, one byte at a time, with distinctive non-zero SET operands

Earned at L4.1a (the first inter-node replication). The load-bearing correctness hazard: TCP delivers
BYTES, a frame's `len` is its FIRST 4 bytes, and the L2 `decode_apply_one` bounds the frame extent by
`capacity`, NOT a received frontier — so a chunk boundary that lands after a frame's length word but
before its payload lets a follower decode the (zeroed) region tail as a valid `SET r0=0`, silently
forking byte-identity.

## How to make it a HARD-TO-FAKE, MUTATION-PROVEN test (not a compiles-check)

1. **Drive the follower through the same surface a real stream uses: `feed(bytes)` ONE BYTE AT A TIME.**
   Byte-by-byte delivery GUARANTEES a delivery boundary lands inside every frame's payload — you exercise
   the exact hazard without hand-crafting the split. A second variant splits each frame at header+2 payload
   bytes so the "positive length word + truncated payload" shape is explicit.
2. **Assert on the OBSERVABLE at every step: `follower.state_serialized() == leader.state_at(follower.acked_position())`.**
   Never inspect an internal cursor. The follower's applied state must equal the leader's state at the
   follower's ACK BOUNDARY (a frame boundary the leader produced) — this pins "applied exactly the frames
   wholly received, never a partial, never lagging a complete one." A `leader.state_at(acked)` that returns
   `None` (acked is not a boundary) is itself a failure (a mid-frame ack = frontier advanced into a partial).
3. **Use `SET key=0` with DISTINCTIVE NON-ZERO operands** (e.g. `0xDEAD_BEEF`). The trap's spurious
   `SET r0=0` sets reg[0] to a value the real stream never produces, so byte-identity reds the instant a
   partial applies. A zero/constant operand would let the garbage alias the real value and hide the trap.

## Mutation-proving it BITES (do this — a test you didn't watch fail is not proven)

Build a scratchpad reference impl (copy the crate, add the proposed API), run GREEN, then apply the trap
mutation and confirm RED, revert, GREEN. Two distinct sub-mutations of "poll_apply ignores `limit`":
- **AC1 (extent):** `decode_apply_one`'s `offset + aligned_len > limit` → `> capacity`. Kills the
  split-frame tests (a zero-payload command applied; or a decode-error close at the header-only moment).
- **AC2 (frontier):** `poll_apply`'s `applied_position >= limit` → `>= append_position`. Kills the
  limit-truncation tests (applies past the withheld tail).
Report WHICH test each mutation kills.

## The two-cursor model that makes both the fix and the trap expressible

`received_position` (raw bytes spliced, may be mid-frame) is DISTINCT from the complete-frame frontier
(= `append_position` for a follower, advanced by `splice` only across wholly-received frames). The
follower passes `limit = received_position`; `decode_apply_one` treats a frame extending past `limit` as
`Incomplete` (a wait, NOT an error — distinct from malformed → DecodeError). A leader's `append` keeps
`received_position == append_position`, so a leader passing `limit = append_position` is unchanged behavior.
Keep TESTS agnostic to whether the implementer puts the frontier logic in `splice` (Model 1) or `poll_apply`
(Model 2) — assert only the follower's state/ack observable, which both models must satisfy.

Related: [[framing-codec-failclosed-negative-is-a-writer-header-injection-seam-driving-real-poll]],
[[hand-written-fixtures-validate-nothing-feed-the-real-producers-output]],
[[structural-cached-clock-drift-oracle-is-a-counting-clock-under-a-pipelined-burst]].
