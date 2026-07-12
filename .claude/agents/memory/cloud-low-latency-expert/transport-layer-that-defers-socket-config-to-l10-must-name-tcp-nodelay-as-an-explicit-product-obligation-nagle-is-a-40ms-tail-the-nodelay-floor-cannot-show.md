# Whenever a transport LAYER takes a PRE-CONFIGURED stream and defers "socket config → L10", verify TCP_NODELAY is either defaulted on the product connection OR named as an explicit product/L10 obligation — never merely implied under "config". A NODELAY-set loopback floor (both ends) is honest, but Nagle+delayed-ACK on a small-frame req/resp protocol = ~40 ms tail stalls the floor CANNOT reveal.

L3.1a — the first composed multi-duty PRODUCT transport LAYER (`SessionNode` over TCP). Verdict: D11-clean
(pure `std::net`, product default `Backoff` / ruler-only `BusySpin`, all buffers bounded, `LogFull`→
back-pressure not OOM). The one cloud-lens catch, round 1 (NOTE, `connection.rs`):

- **The gap.** `ClientConnection::new` set `set_nonblocking(true)` but NOT `TCP_NODELAY`, so a future
  product accept-side listener would inherit Nagle ON. The MEASURED floor sets NODELAY on BOTH ends
  (`session_tcp.rs` + `conclave-node.rs`), so the committed number is Nagle-free and honest — but the
  PRODUCT connection inherited whatever the caller configured, and NODELAY was named NOWHERE as an L10
  obligation (the L10 rung said only "minimal operator knobs"). A tail-critical, easy-to-forget socket
  option subsumed under a generic "config → L10" is a latent ~40 ms p99.9 regression on a small-frame
  req/resp protocol (command 40 B, response 24 B) that a NODELAY-set loopback floor can never surface.
- **The fix (stronger than the minimal rec — did both halves).** (a) `ClientConnection::new` now
  `stream.set_nodelay(true).expect(…)` as the safe low-latency PRODUCT default (get-out-the-way / D14
  safe-zero-config — Nagle-off is unambiguously correct for a latency runtime; the floor already treats
  NODELAY as a correctness requirement, not tuning), handled with the SAME `.expect(...)` pattern as the
  adjacent `set_nonblocking` (no divergent lone error-swallow). So the product connection defaults
  Nagle-off regardless of caller. (b) The L10 accept-side obligation is WRITTEN in PLAN.md ("the product
  listener/accept MUST `set_nodelay(true)` on every accepted client stream … Nagle+delayed-ACK ⇒ ~40 ms
  tail stalls" + cgroup-auto-derivation from `memory.max`).
- **The generalizable rule.** For any transport LAYER constructed FROM a pre-connected stream that defers
  socket configuration to a later ops rung: NODELAY (and any tail-critical socket option) must be either
  a safe product default at the layer OR an explicitly-named written obligation at the deferral rung —
  never merely implied. `setsockopt(IPPROTO_TCP, TCP_NODELAY)` is portable/unprivileged/default-seccomp/
  gVisor-safe, so defaulting it on is free and D11-clean.
- **What was already right (calibrates trust).** TCP over Aeron's shm-CnC for D5 is the D11 gold standard
  (cross-pod, default-seccomp/gVisor-safe). Product default `Backoff` (yields the CFS quota) with ruler-
  only `BusySpin` is the correct D13 posture on the first composed multi-duty loop. cgroup defense is
  real: bounded `recv`/`send` buffers + `MAX_IN_FLIGHT` FIFO + session cap 1 + `LogFull`→back-pressure.
  The quantitative CFS-quota spin-vs-park verdict is correctly deferred to the WRITTEN L3.C/D16 EKS
  characterization (a pod gates on placement noise — D10 stays the frozen ruler).
- **Measurement-regime note for L3.C.** The committed `session-tcp-rt` BusySpin baseline runs TWO
  busy-spinners (driver + the `conclave-node` child's `SessionNode` under BusySpin) on the shared-mask
  cores {2,3} → the shm-floor CFS-placement lottery: gated p99/p99.9 clean (two-stage median rejects the
  outlier boxes, reproduces cross-session) but the 50k EXTREME tail swung 5.30 ms (session-1) → 14.79 µs
  (session-2) = placement noise, disclosed-not-gated. The PRODUCT default Backoff yields, so a real
  deployment does not carry the two-spinner contention — the exact spin-vs-park-under-quota question L3.C
  measures.

Seen at L3.1a (2026-07-11). GENUINELY_FIXED round 2 (both halves verified).
