# A cached-clock re-anchor that RELAXES an idle-eviction (the single-slot DoS defense) is fail-closed iff (a) the re-anchor flag is set ONLY on the validated-success ingress variant, (b) it is discharged in ONE sample() chokepoint, and (c) no unauthenticated ingress state can reach the flag. Verify a freeze/epoch-leap defect's RED-before by tracing the OLD code, not by trusting the docstring.

L3.1b-fix (2026-07-12, SPEC v1.17) repaired a STALE-ANCHOR false eviction: a COMMAND anchored its
liveness deadline to the CACHED clock, but the CLOCK_REFRESH_CYCLES cadence installed a fresh reading
WITHOUT touching the anchor, so after a node freeze > timeout the node evicted a client whose commands it
had just served (it measured the NODE's off-CPU span, not the CLIENT's silence). The fix: a
`dispatched_since_sample: bool` set on `IngressActivity::Command`; the cadence/keepalive `sample()` that
CLOSES that window re-anchors `last_activity = fresh cached` and clears the flag.

WHY THIS RELAXATION IS NOT A DoS HOLE (the exact review the task demanded, all CONFIRMED):
- The discriminator is a VALIDATED DISPATCHED FRAME, never received bytes. `IngressActivity::Command`
  is produced ONLY at `connection.rs` :337 (authenticated CONNECT success) and :444 (validated+appended
  command); `Keepalive` only at :391 (validated keepalive). Every fail-closed / partial / WouldBlock /
  back-pressure branch returns `IngressActivity::None`, which never sets the flag. So a partial-frame
  squatter (dribbling <8 header bytes = NeedMore = None), a silent pre-auth squatter (never CONNECTs,
  seed `last_activity=0` never refreshed), a rejected/non-CONNECT first frame (None+close), and a
  malformed-frame stream all STILL time out. An unauthenticated peer can reach NO flag-setter.
- A single dispatched frame buys ONE re-anchor then the flag clears (discharged in the single `sample()`
  chokepoint) — no immortality from finite traffic. Holding the one slot still needs authentication +
  one valid frame per timeout window, identical cost to pre-fix. `SESSION_CONNECT`-as-Command only fires
  on a SUCCESSFUL (authenticated) connect, so it is not an unauthenticated amplifier.
- The extension is bounded: `last_activity = cached` (a fresh monotonic reading ≤ true-now), so the
  deadline ≤ true-now + timeout, extended by at most one cadence window, only later (never fires early).

REUSABLE VERIFICATION STEPS for any liveness/eviction relaxation:
1. grep every writer of the re-anchor flag/field; confirm it rides the validated-success variant only,
   and that discharge is a single chokepoint no future caller can bypass.
2. Enumerate the UNAUTHENTICATED reachable ingress states; confirm none reach the flag-setter.
3. Prove RED-before by tracing the OLD code path (not the docstring): for the stale-anchor test, the old
   cadence sets `cached=freeze` while `last_activity` stays pre-freeze ⇒ `cached-last_activity≥timeout`
   ⇒ evicts ⇒ the "not evicted" assertion is RED. An "unverified fix for a bug whose test never went
   red is not a fix."
4. Determinism: grep `now_nanos`/`Instant::now` — must be confined to the liveness module; the apply
   path (log/command) stays clock-free (byte-identical replay). Here it was.
5. Monotonicity note (assessed, NOT a finding): the timeout `cached.saturating_sub(last_activity)`
   fails OPEN (never times out) under a non-monotonic Clock, but the Clock is TRUSTED operator
   injection (SystemClock = monotonic Instant) — not attacker-reachable — and the trait documents the
   contract. Pre-existing, unchanged by the re-anchor (both operands are monotonic readings).

The mandatory negatives here were exemplary: partial-frame squatter, pre-auth squatter, silent session,
rescued-still-times-out, bounded-slack from BOTH sides, and a read-count structural oracle — they catch
every DoS hole the relaxation could have opened. Clean pass, zero findings.
