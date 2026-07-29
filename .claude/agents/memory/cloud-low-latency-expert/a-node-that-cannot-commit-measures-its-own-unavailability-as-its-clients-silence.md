**A node that stops consuming ingress BECAUSE IT CANNOT COMMIT will, under a client idle-timeout keyed on
DISPATCHED FRAMES, measure its OWN unavailability as its CLIENT's silence and evict a live client. Any
bend-not-break oracle that injects a frozen clock is blind to it — and a container makes the triggering
outage routine.**

The case (L5.0, quorum commit, found at the Step-4.7 seat; a BLOCKER). At a configured 2-node cluster,
losing the only follower loses quorum, and the chain closes on itself:

1. commit stalls ⇒ the apply poll is Idle ⇒ the pending-seq FIFO never drains ⇒ ingress ABORTs at the
   in-flight cap;
2. the ABORT returns "no activity" and **does not consume the frame**;
3. so the liveness duty never re-anchors, and after the default session timeout it returns `Timeout`;
4. the node closes its own client connection;
5. the leader's `run` loop returns on "the client is closed" — the duty loop ENDS.

**Keep-alives cannot save it**, and that is the part a reader will get wrong: the receive path only pulls
more bytes when it does *not* already hold a complete frame, so the complete, ABORTing COMMAND frame pins
the classifier at `Ready` forever and a keep-alive queued behind it **in the same stream is unreachable**.
A docstring promising "a client back-pressured on commands keeps its session alive with keep-alives alone"
becomes FALSE at exactly this rung — and it is the sentence a reviewer would otherwise use to dismiss the
bug.

**Why no test caught it:** every bend-not-break oracle injected a clock reading 0 forever, with the comment
*"so the client liveness never fires."* Correct for determinism, and the consequence is that the one
mechanism that closes the session under a stall is disabled in the only tests asserting it stays open.
**A frozen clock in a resilience test is a coverage hole with a rationale.** Add an arm with a short
injected timeout and an ADVANCING clock; keep the frozen arms for the determinism assertions.

**The fix is a rule-5 un-collapse, not a timeout bump.** "We chose not to consume" and "nothing arrived"
are two different facts wearing one value. An ABORT taken because *we* cannot commit is POSITIVE EVIDENCE
THE CLIENT IS ALIVE — we are holding a complete, well-formed, authenticated frame from it. Give it its own
activity variant and refresh the deadline from the CACHED clock (no new clock read on the command path, so
a reused baseline stays honest). Check the defences it must NOT weaken: a silent session, a silent pre-auth
squatter, and a partial-frame dribbler must all still time out — none can produce the new signal, because
it requires a complete authenticated frame.

**Cloud-specific reason this is severe rather than theoretical:** a peer being gone for longer than a
10 s session timeout is a *routine* container event — rolling restart, reschedule, drain, spot preemption.
Time-to-eviction is `in_flight_cap / offered_rate + timeout`, so even a modest client rate evicts within
seconds of a majority loss. And with the log still in memory, a consequent leader restart destroys it.

**Generalisation:** whenever a rung makes "cannot make progress" a NORMAL state, re-audit every timeout
whose discriminator is client-originated activity. The prior slice's timeout was correct for a node that
could always progress.
