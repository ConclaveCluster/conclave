# A wire field that is PARSED but "observed, not consumed" this slice carries a deferred fail-closed VALIDATION obligation for the next slice's consumer — check that obligation is WRITTEN into the repo, not just design prose

In the measure-one-variable-at-a-time build, a slice often parses a new untrusted field, stores
it, and leaves it OBSERVED-NOT-CONSUMED (no real path reads it yet) to keep the rung one-variable.
This is a legitimate, good discipline — but it hides a security trap: the field's STRUCTURAL decode
is fail-closed while its SEMANTIC validation is silently deferred to whenever the first consumer
arrives.

Concrete instance (L4.1a, `replication.rs:518-521`): `FollowerLink::ack_poll` stores the follower's
acked `position` into `follower_durable` with NO bound (`<= append_position`) and NO frame-boundary
check — while `validate_join` DOES validate the JOIN position. `decode_repl_ack` checks frame
structure only. Harmless at L4 (grep-confirm the getter is read only by tests), but its first
consumer is L5 quorum, where a forged/forward ack position forges a durable frontier and can drive
quorum/truncation — independent of the (separately-deferred) D18/L9 inter-node auth.

THE RULE for the auditor:
1. For every newly-parsed field, ask "is this VALUE consumed on a real path this slice?" If not, it
   is observed-not-consumed → not exploitable NOW, so NOTE not BLOCKER — but do step 2.
2. Grep the whole tree (getter uses) to PROVE observed-not-consumed (only tests/observation read it).
   If any real path reads it, re-audit as live.
3. Find the analogous field that IS validated (here: JOIN position vs ACK position) — the asymmetry
   is the tell that the deferral was implicit, not designed.
4. Check design/SPEC/PLAN for a WRITTEN forward obligation that the consumer-slice must validate it
   fail-closed. A design-prose ASSUMPTION about the honest peer ("ack positions ARE frame boundaries")
   is NOT a validation obligation on the receiving side. If it is not written, that is the finding
   (per CLAUDE.md "no forward obligation lives only in conversation") — recommend a PLAN rung
   annotation / DEBT row / §8 OPEN row, zero code at the current slice.
