# A constant-token / PSK authenticator must REJECT an empty configured secret at construction (fail-closed): a byte-equality `credentials == expected` compare authenticates empty credentials against an empty secret — an authenticate-everything fail-open the moment provisioning (env / mounted-secret) yields empty/unset. Close it where the control is BUILT, not where it is first made untrusted.

L3.1a shipped the D15 auth SEAM: `ConstantToken` (a length-bounded `credentials == expected` compare,
injected into `SessionNode`, the closed default). Round-1 finding (WARNING, `session.rs`):

- **The exact hole.** `ConstantToken::new(vec![])` + `authenticate(&[])` evaluates `[] == []` →
  `Authenticated`. An attacker sends `SESSION_CONNECT` with a zero-length credentials payload (a bare
  8-byte header, `frame_len == HEADER`) and gets a session. This is precisely the
  authenticate-everything posture SPEC §7 forbids (and which the slice's own doctrine calls a BLOCKER).
- **Why it was only WARNING, not BLOCKER, at first sight.** No current instantiation produces an empty
  token (the bench child + tests inject a real non-empty token), and the mandatory-negative test proves
  empty CREDENTIALS are rejected — but only because the node TOKEN is non-empty; nothing pinned the
  token itself. The exploit goes LIVE the moment L9 provisioning lands (an unset `CONCLAVE_TOKEN`, an
  empty/absent mounted secret → empty bytes) — a foreseeable misprovision that silently fails OPEN.
- **The fix (fail-closed at the seam that BUILDS the control).** Two layers:
  (a) `ConstantToken::new` `assert!(!expected.is_empty(), …)` — a documented constructor precondition
  (the FrameRing/Log::with_capacity convention), a plain `assert!` (fires in release), on TRUSTED
  node/deploy config (NOT attacker wire input, so no attacker-reachable panic/DoS); the fail-open
  becomes IMPOSSIBLE, not merely unused. (b) `authenticate` short-circuits
  `if credentials.is_empty() || self.expected.is_empty() { return Rejected }` FIRST — belt-and-suspenders
  so an empty credential never authenticates even if the constructor were bypassed.
- **The generalizable rule.** For ANY shared-secret / PSK / token / HMAC-key control: reject an empty (or
  all-zero / sentinel) configured secret at CONSTRUCTION, because equality/keyed comparisons degenerate to
  accept-everything on an empty key. This is the S0.3 `O_EXCL` / S0.4 `O_NOFOLLOW` substrate-fail-closed
  discipline applied to auth: close the hole where the secret is chosen, not where it is first checked.
- **Deferred-not-ignored (proper, not findings).** A timing-safe/constant-time compare stays L9 — the `==`
  is one-guess-per-TCP-connection (a rejected credential closes the connection), so an online timing/
  guessing attack is impractical over a ~14 µs-jitter socket. Slow-loris/read-timeout stays L3.1b (no
  clock this slice; memory is bounded by the fixed recv buffer + a single-session cap). Unbounded valid-
  traffic log growth stays L8 — but note it becomes a CROSS-session availability concern once L4 multi-
  session + L10 listener land: the log bound must exist before the log is shared across sessions.

Seen at L3.1a (2026-07-11), the first untrusted-input boundary. GENUINELY_FIXED round 2.
