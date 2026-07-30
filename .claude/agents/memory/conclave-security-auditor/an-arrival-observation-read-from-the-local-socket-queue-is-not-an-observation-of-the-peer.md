# An arrival observation read from the LOCAL SOCKET QUEUE is not an observation of the PEER

**Earned at L5.1 (leadership liveness), FIND-1-2. The RC8 shape, one layer up: the instrument reads
something ADJACENT to the thing it names.**

A liveness detector said *"a frame arrived from the peer."* What it actually measured was
**the local duty cycle's DEQUEUE cadence**, because three shipped properties compose:

1. the control-frame reader consumes **at most ONE frame per link per duty cycle** (a 24-byte accumulator
   that returns as soon as one frame completes);
2. a heartbeat is non-advancing, so it **reports ZERO work** — correct, and required, since counting it
   would re-arm an unrelated idle deadline forever;
3. zero work ⇒ the backoff ladder escalates to its **1 ms park cap** ⇒ the leader drains buffered control
   frames at **~1 frame/ms**.

**So the peer can pre-load the leader's socket receive queue and then stop sending entirely** — partition,
freeze, or a clean close after draining. Arrivals keep moving for the whole drain, the progress deadline
re-anchors on each one, and the frozen position keeps counting toward NEW commits: exactly what the
mechanism's own docstring says it prevents.

## The three properties that make it dangerous

- **DIRECTIONAL** — it always *delays* exclusion, never accelerates it. Fail-OPEN on the defence path.
- **PEER-CHOSEN** — the enqueue depth is the attacker's to fill; the dequeue rate is a product constant.
- **BOUNDED BY AN OS KNOB THE PRODUCT NEVER SETS** — no `setsockopt(SO_RCVBUF)` anywhere, so the ceiling is
  `tcp_rmem`/`rmem_default` and scales linearly on throughput-tuned cloud images.

## How to apply

1. **For any "N arrived" observation, ask where the boundary is.** If a bounded number are consumed per
   cycle, the observation's RATE is a product constant × the idle ladder — not the peer's send rate. The
   queue between them is the attacker's storage.
2. **Name the layer in the docstring** — *"this observes the local receive queue, not the wire"* — or drain
   to `WouldBlock` under an explicit per-cycle bound so the observation tracks the wire.
3. **A drain fix is not free and must land WITH its cost bound.** Draining N frames per cycle multiplies any
   per-frame walk the same path performs; if that walk is already unbounded per cycle, the batch cap and the
   walk cap are one obligation, not two.
4. **Enumerate which failure variants the fix does and does not cover.** Here an abrupt `SIGKILL` with unread
   data makes Linux emit **RST**, discarding the leader's buffered inbound data ⇒ immediate close — so the
   abrupt-death variant defeats itself. The variants that survive are **partition** (no FIN at all) and
   **clean close after draining** — and partition is precisely the case where retention is wrong.
5. **State magnitude as INFERRED when it is inferred.** A buffer-depth estimate from documented defaults is a
   calculation, not a measurement, and saying so is what lets the next reader decide whether to measure it.

Links [[enumerate-the-DUAL-of-every-liveness-predicate-before-accepting-the-detector]] ·
[[project_l3c_rc8_unauthenticated_instrument]]
