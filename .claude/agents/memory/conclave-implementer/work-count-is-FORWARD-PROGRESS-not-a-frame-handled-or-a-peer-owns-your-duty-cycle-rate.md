# A duty's WORK COUNT means FORWARD PROGRESS, never "a frame was handled" — otherwise an untrusted peer owns your duty-cycle rate

L5.0, found by a security seat with a one-variable differential. `FollowerLink::ack_poll` returned `1` for
every ACCEPTED ack, including a repeat at the frontier the link already held — which the validation accepts
on purpose (the monotonicity clause is `<`, not `<=`) and which is **exactly what a heartbeat ack is**. That
count feeds `idle.idle(work)`. So a peer that JOINs and floods duplicate acks resets the D13 backoff ladder
every cycle and the node never parks:

A JOINed peer flooding duplicate acks accelerated the leader's cycle rate by **~3 ORDERS OF MAGNITUDE**
versus a control peer that JOINed and went silent — with `link_closed=false`, `follower_durable` unmoved
and nothing malformed on the wire, so the peer does nothing the node can detect. Anything denominated in
CYCLES is then peer-controlled: a work budget meant to last ~32 h burned in minutes, and a client sending
keep-alives throughout was evicted.

*(D3 label, and it applies to this file as much as to the shipped docstrings: those are an **UNARCHIVED
in-process observation on the dev box, MAGNITUDE ONLY** — no harness, environment or run artifact was
kept. The argument needs only the direction and the order, and both survive the weaker label. A memory
file is not exempt from FP-8 just because it is not shipped: it is precisely where a number gets quoted
into a future slice as if it were measured, which is how `~282 ns` reached three production docstrings.)* **It also falsified the budget's own stated premise** ("a work budget can
delay reclamation and never accelerate an eviction") — true of the client duty alone, false for
`service_cycle = client + replication_cycle()`. The quantity that cancelled was the peer's contribution:
CLAUDE.md rule 1, in a claim about a budget rather than about a check.

THE RULE: **`work_count` is an input to a scheduling decision, so it must count PROGRESS, not activity.** For
every duty, ask: *can a peer make this non-zero without the system advancing?* If yes, the peer sets your
cycle rate.

THE FIX IS ONE LINE, and its shape matters — **at a configured n=2** it closes the channel provably rather
than by degree. At n >= 3 it does not, and that qualification is the whole of
[[a-fix-that-closes-a-channel-PROVABLY-usually-closes-it-only-at-the-arity-you-tested]] — read the two
together, because an implementer who greps only this file gets the refuted unbounded form:

```rust
let advanced = position > self.follower_durable;   // …then assign, then:
advanced as usize
```

To manufacture work the peer must now ADVANCE the frontier — and **at n=2** the watermark IS that frontier,
so advancing it is real replication progress that resets the budget anyway. No rate limit, no heuristic, no
new state. (At n >= 3 the two come apart: a laggard advancing below the k-th largest reports work while
commit stands still. See the linked file.)

THE PART THAT STINGS: **the codebase already had this rule and had not carried it across the two duties.** I
had written, for `IngressActivity::work_count`, that a back-pressure ABORT reports 0 because "it consumed
nothing and mutated nothing, so counting it as work would keep the duty loop off its idle strategy" — the
identical argument, in the identical file family, weeks earlier. **When you establish a rule for one duty,
enumerate the others that feed the same consumer and check each.** Grep the consumer (`idle.idle(`), not the
producer.

Two smaller lessons from the same fix:

* **A no-op that is ACCEPTED BY DESIGN is exactly where this hides.** The repeat ack is not a bug, is
  registry-guarded as acceptable, and ships as a FEATURE at the next sub-slice (heartbeat acks). The defect
  was never the acceptance; it was the accounting.
* **Purify the measurement window before believing a work count.** My first oracle read 16 instead of 0 —
  client work still draining from the positive control's own advancing ack, leaking into the flood window. I
  quiesced first and asserted a quiesced cycle reports 0, rather than adjusting the expectation. Same class
  as a fabricated denominator: the number was real, the window was wrong.
