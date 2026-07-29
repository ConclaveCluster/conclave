# An ABORT taken because WE cannot make progress is POSITIVE EVIDENCE the peer is ALIVE — never let it share a return value with "nothing arrived"

Found at L5.0 (quorum commit) as a BLOCKER, and it is the SPEC v1.17 stale-anchor defect class arriving
through a PEER instead of through a freeze. The generalisation: **at a liveness boundary, "we chose not to
consume it" and "it never came" are two different FACTS** (CLAUDE.md rule 5 — `absent != null != 0` — applied
to an activity signal instead of to evidence). Collapsing them makes a node measure its OWN inability to
progress as its PEER's silence.

The chain, all of it shipped and green before anyone looked: quorum commit stalls (majority away) ⇒
`poll_apply` Idle ⇒ the pending-seq FIFO never drains ⇒ ingress ABORT/redelivers at `MAX_IN_FLIGHT` ⇒ that
ABORT returned `IngressActivity::None` ⇒ `SessionLiveness::on_cycle`'s `None => {}` never re-anchored ⇒ after
`DEFAULT_SESSION_TIMEOUT` the duty returned `Timeout` ⇒ `SessionNode::service_cycle` CLOSED the client ⇒
`LeaderNode::run` returned. Time to eviction is `MAX_IN_FLIGHT/rate + timeout`, so any client above ~26 cmd/s
lost its session ~20 s into a stall — and in a container a peer gone 10 s is ROUTINE (rolling restart,
reschedule, drain, spot preemption).

**The escape hatch you will reach for does not exist.** "Keep-alives keep a back-pressured client alive" was
written in the docstring and was FALSE: the ingress duty calls `fill_recv` only when `classify() == NeedMore`,
and the complete ABORTing frame pins `classify()` at `Ready` forever, so a keep-alive queued behind it is
never READ. Check that the alternative path is reachable before you rely on it in prose.

THE FIX SHAPE: a fourth enum variant (`IngressActivity::BackPressured`), routed through the **same CACHED
refresh** as a dispatched command — so it costs ZERO clock reads on the measured path and the reused baseline
plus the structural counting-clock oracle both stay honest. Three properties to hold while widening:

1. **`work_count()` stays 0.** The idle strategy asks "did work happen"; the liveness duty asks "did we hear
   from the peer". Different questions, same value — do not conflate them, or a stall busy-spins a core.
2. **The re-anchor discriminator widens, so RENAME the field.** `dispatched_since_sample` became
   `client_frame_since_sample`: the discriminator is now "a COMPLETE, VALID, AUTHENTICATED frame — dispatched
   OR held", and a name that still says `dispatched` is the FP-10 docstring–code divergence the next reviewer
   will (rightly) file.
3. **Enumerate every other return site of the value you widened and prove each is still honest.** Here the
   remaining `None`s are: already-closed, `NeedMore`, and thirteen fail-closed closes — all genuinely "nothing
   heard" or "the connection is dead anyway". Fixing one of two ABORT sites (the FIFO one but not `LogFull`)
   would have been the half-fix.

The negative half is not optional and belongs in the SAME test: the three squatters that must still time out
(silent session, silent pre-auth, incomplete-frame dribbler) cannot produce the new variant, because it
requires a complete frame past header + length + session-binding + monotonic-`seq` + command-decode on an
authenticated connection. Mutation-prove it: routing `None` through the refresh must turn the negative RED.
