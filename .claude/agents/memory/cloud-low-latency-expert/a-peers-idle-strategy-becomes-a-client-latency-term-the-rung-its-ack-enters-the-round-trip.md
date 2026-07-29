**At the rung where a PEER's ack enters the client's round trip, the peer's IDLE STRATEGY becomes a
client-latency term — and if the campaign's D4 basis was recorded with that peer SPINNING, the scheduled
measurement is structurally incapable of observing the product regime. Work the schedule: which arm does
the gate actually consume?**

The case (L5.0, quorum commit). The leader's apply bound moved from its own `append_position` to the
majority-acked commit watermark, so the client's response now waits for a follower ack. That opens an
RTT-length ZERO-WORK window inside every client round trip — **at both ends**:

* the FOLLOWER's idle is hard-wired `IdleStrategy::backoff()` with an ARRIVAL-BLIND `thread::sleep` park
  capped at 1 ms (DEBT-17), and it parks before it *reads* the bytes;
* the LEADER's `service_cycle` returns `client + replication` work, **both zero while awaiting the ack**,
  so its own ladder escalates (10 spins → 20 yields → parks doubling to the same 1 ms cap) *inside* the
  command. The ladder resets on the previous cycle's work, so every command starts a fresh escalation.

The two parks are **in series**, and the remedy is a *different change at each end* — so an arm that varies
both together cannot tell you which end to fix. Vary them independently.

**The rule-1 trap this hid.** The obligation as originally written said the arrival-aware wait graduates
from option to demand *"if the campaign puts it in the gated band"*. But the campaign's D4 basis was
recorded under `--idle spin`, so the campaign **must** record under spin for a valid diff — the gated
measurement is blind to the park **by construction**. An obligation conditioned on evidence the campaign
cannot produce is not an obligation; it is a sentence. Re-word it to fire on the **STRUCTURE** (the peer's
ack is on the client's critical path — true today, no measurement required) and add a **DISCLOSED
product-default arm** at the low anchors on the same fleet.

Two more things that generalise:

1. **Check the anchor against the park.** At a re-anchored 1 k/s low anchor the inter-arrival period equals
   a 1 ms park cap exactly — the grid lands precisely where the park dominates.
2. **A wait-regime confound can fire an unrelated tripwire.** The consensus decision recorded a refutation
   condition ("re-open if the gate breaches for STRUCTURAL reasons"). A D4 breach traceable to a node's
   idle regime is **not** a structural breach, and the decision row must say so or a scheduling artifact
   re-opens a settled architectural question.

**Placement matters as much as wording.** A re-wording that lands only in the volatile resume block, while
the durable ledger row, the envelope, and the design's claim register keep the old framing, has not been
recorded — it has been mentioned. Mirror it into every durable home in the same commit.
