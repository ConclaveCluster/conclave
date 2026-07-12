# A per-frame liveness/deadline refresh must ride the VALIDATED-SUCCESS return variant, never frame RECEIPT — else a failed/rejected frame refreshes the very deadline that would evict it (a fail-OPEN on the DoS-defense path)

L3.1b added a session idle-timeout (the DoS defense that evicts a silent pre-auth squatter holding the
hard-cap-of-1 session slot). The clock/deadline plumbing is driven by an `IngressActivity{None,Command,
Keepalive}` enum returned from `ingress_poll` and consumed by `SessionLiveness::on_cycle`:
- A valid KEEPALIVE reads the clock FRESH and refreshes `last_activity` (keeps the session alive).
- A COMMAND refreshes `last_activity` from the CACHED clock (no read).
- **None refreshes NOTHING** — no clock read, no deadline move.

THE REVIEW QUESTION (reusable for any liveness/keepalive/heartbeat slice). Does the deadline-refresh
signal fire on FRAME RECEIPT or on VALIDATED SUCCESS? It MUST be the latter. Concretely, verify every
fail-closed branch of the keep-alive/heartbeat handler returns the NO-ACTIVITY variant:
- `connection.rs dispatch_keepalive`: wrong length ⇒ `closed=true; return IngressActivity::None`; wrong
  `session_id` ⇒ `closed=true; return None`; ONLY the fully-validated tail returns `Keepalive`.
- A keep-alive as an UNAUTHENTICATED first frame never reaches the handler (`dispatch_connect` closes a
  non-CONNECT first frame, returns None) — so it cannot refresh a not-yet-authenticated deadline.
If a failed keep-alive returned the ACTIVITY variant (or if `on_cycle` refreshed on receipt), an attacker
could hold the session slot open forever by spraying MALFORMED keep-alives — refreshing the deadline that
is supposed to evict them — a fail-open squatter DoS. The eviction must be independent of, and unreachable
by, the rejected frame. (The connection ALSO closes on a failed keep-alive here, which is belt-and-braces;
but the load-bearing property is that the None return does not touch `last_activity`.)

WHY IT ESCAPES REVIEW. The happy path (a valid keep-alive refreshes liveness) looks correct; the trap is
the ERROR path silently sharing the same refresh. Trace each fail-closed branch to the exact variant it
returns and confirm the refresh sits AFTER every validation gate, not before. Companion determinism check:
the liveness clock must never reach the log/response/applied state — at single-node the timeout close is a
LOCAL unlogged decision (grep confirms the only `now_nanos()` sites are the liveness seed/cadence/keepalive;
`log.rs`/`command.rs` are clock-free), so an attacker-influenced scheduling-dependent read count cannot
drive replica divergence. That becomes a logged consensus decision at L5/L9 — a written forward obligation.

L3.1b (2026-07-12), the first clock read. Round-1 NOTE (a stale "unconditional idle refresh" docstring on
the cadence — the load-bearing idle-timeout mechanism) was GENUINELY_FIXED by rewriting the mechanism and
the docstrings; the cadence is now correctly documented as load-bearing (it advances the cache busy OR
idle, so an idle session is detected within CLOCK_REFRESH_CYCLES of the deadline).
