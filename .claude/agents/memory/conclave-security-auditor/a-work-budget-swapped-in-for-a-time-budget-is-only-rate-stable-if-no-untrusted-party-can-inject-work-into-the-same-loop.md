**A WORK budget substituted for a TIME budget to survive descheduling is rate-stable ONLY if no untrusted
party can inject work into the same duty loop — audit every duty's `work_count` for a peer-controllable
NO-OP.**

The case (L5.0 round 3). A round-2 fix bounded an unfalsifiable liveness signal with a **cycle** budget
rather than a time one, deliberately and correctly: a time budget fires while the node is CFS-descheduled
(the SPEC v1.17 stale-anchor class), whereas cycles can only be spent by a node that is actually running.
Its written premise — *"a work budget can delay reclamation and never accelerate an eviction; under the
product default it accrues ~1e3 cycles/s ⇒ effectively never"* — silently assumed the **client** duty was
the only work source. It was not: `LeaderNode::service_cycle` sums the client duty **and every follower
link's polls**, and `FollowerLink::ack_poll` returned `1` for an ack that advanced nothing (a duplicate,
which the shipped validation deliberately accepts).

**OBSERVED — and the label matters, because this file exists to teach evidentiary discipline: these are an
UNARCHIVED IN-PROCESS OBSERVATION on a dev box, MAGNITUDE ONLY. No harness, environment or run artifact was
kept, and none exists in the repo (D3 / SPEC §5 FP-8; the shipped code sites carry the same label after the
Step-4.5 round-5 seat found the relabel had been applied to the quoted sentences and not to the class). The
ORDER OF MAGNITUDE and the DIRECTION are what the lesson needs, and both survive the weaker label. It did
carry a positive control that reproduced the documented parked figure:**

| arm | peer behaviour | cycles/s | budget reached in |
|---|---|---|---|
| control | JOIN then silent | **859** | 32.3 h (the documented number) |
| attack | duplicate-ACK flood | **1,109,315** | 90 s |
| attack + client keep-alives | as above | 1,152,395 | 87 s |

**1291× acceleration, peer-chosen.** In a 115 s run the client sent keep-alives throughout and was evicted
anyway, after which the duty loop returned and the process exited — the previously-fixed BLOCKER restored
on a peer's schedule, with no malformed frame required.

**The reusable check, in order:**
1. When a guard's denominator is the **LOOP RATE**, enumerate every duty that can report work into that
   loop and ask **which of them an untrusted party drives**.
2. Look for a duty that reports work for an operation that changed **NO STATE** — that is the free lever.
3. The fix is to make the work count follow the **STATE CHANGE**, not the frame arrival. Then generating
   work necessarily *resets* the budget, and the channel closes provably rather than by tuning.
4. The ROBUST shape for "must not fire while descheduled" is a **CONJUNCTION** of a work floor AND a time
   floor, never either alone: work guards against a frozen node, time guards against a peer inflating the
   schedule.

**And check whether the codebase already knows the rule somewhere else.** Here it did — `IngressActivity`
correctly reports **0** work for a back-pressure ABORT, with a docstring giving exactly this rationale
("would keep the duty loop off its idle strategy and spend a core on a node that has nothing to do"). The
rule existed and was simply not carried across to the sibling duty. A rule applied in one place and not its
twin is a stronger smell than a rule nobody wrote down.

**It is rarely adversarial-only.** Here the very next sub-slice ships *heartbeat acks* — and a heartbeat ack
is BY DEFINITION an ack that advances nothing. The attack traffic pattern was scheduled to become a feature.

**Corollary earned the same round.** A docstring that says a seam is *"conservative / unreachable today"*
**because our own client implementation would not do it** is fail-open reasoning at an untrusted boundary.
**Reachability at a trust boundary is a property of the CHECK, never of the peer's expected behaviour.**
Measured instance: a JOIN at the leader's live append position bought credit for the whole log —
`peer_log_bytes_received=0`, `client_responses=10`, attacker cost 48 bytes.

See [[a-deadline-refresh-added-on-a-back-pressure-ABORT-removes-the-only-reclaim-path-check-EVERY-abort-site-and-check-the-peer-GONE-case]] —
that one asks *"once the flag is reachable, what still reclaims the resource?"*; this is the fourth
question: **"who controls the RATE of the thing that reclaims it?"**
