# L4 two-box RTT floor consult (2026-07-16) — durable lessons

1. **One-way cross-box latency is not honestly measurable** on EC2: NTP/chrony skew is the
   same order as the tens-of-µs quantity. A cross-node floor is RTT-only (D3 — a one-way
   number would be fabricated). If a slice ever needs the one-way split, it must first earn
   hardware-timestamping evidence.

2. **Aeron replication runs in PARALLEL with commit; the commit barrier is a separate consumer
   of ack positions.** Verified: `ConsensusModuleAgent.addLogPublication` ~:1600-1640 (one
   ExclusivePublication, MDC manual, per-follower `addDestination`) and
   `updateFollowerPosition` ~:2686-2718 (follower acks ONE recorded position, on-advance +
   heartbeat — never per-entry). Mapped to Conclave: **L4 commit stays leader-local; the
   quorum rule is L5's single variable.** SPEC's own tell: D17's L4 obligation "a slow
   follower must not stall the leader or commit" only parses if L4 commit ignores the
   follower. (Recommended to operator, not yet ratified — check SPEC before relying on it.)

3. **The cross-node RTT floor is the loopback tcp floor with ONE variable changed** (venue).
   The instrument mostly exists: `TcpProbe::connect_to_peer` + `tcp-echo --listen`
   (`bench/src/probes/tcp.rs`, built for L3.C pod2pod). The echo does NOTHING before replying
   — follower software is the LAYER's overhead; putting it in the floor would hide it.

4. **`RTT_x` is two numbers, not one**: same-AZ cluster-placement-group (the tight gating
   ruler, `tcp-crossnode-rt`) and cross-AZ (disclosed, `tcp-crossaz-rt`). D7/L6 needs BOTH —
   Branch B's risk is correlated host failure of a quorum, which a same-AZ CPG concentrates
   and cross-AZ dissolves at an RTT price. Gate on the tight arm; disclose the other
   (the L3.C runc-vs-gVisor two-arm precedent).

5. **Venue authentication must be physical (RC8)**: an IP cannot distinguish same-node-pod2pod
   / cross-node / cross-AZ. Derive the metric from IMDS instance-id + AZ exchanged in the
   peer's LISTEN announcement; same instance-id ⇒ REFUSE (and that refusal is the local
   smoke's positive control). cross-AZ > same-AZ is physics (a gate-able differential);
   the magnitudes are the hypothesis (disclosed only).

6. **A ping-pong floor's ceiling (1/RTT) is a FALSE throughput governor for a pipelined
   stream that acks ranges** — Aeron's acks-are-positions is exactly why stream throughput
   decouples from RTT. The L4 layer's saturation oracle needs in-flight depth >1; the
   one-in-flight session-probe shape cannot show it. Flagged into the layer design doc.

7. **Aeron Cluster has NO discovery protocol** — `aeron.cluster.members` is a static
   per-member endpoint string (verified `ConsensusModule.java:489-524`). Conclave's D14(5)
   auto-discovery diverges deliberately; the reconciliation is the D15-posture pattern:
   a peer-address provider SEAM (static impl at L4, k8s headless-Service DNS presumptive at
   L5/L7). Discovery = unlogged liveness; admission = logged consensus (PLAN's line).

   **CORRECTED 2026-07-25 (SPEC v1.20 / L4.1b §2/C3, FIND-5-9) — read this before advising at
   L5.** The "static impl at L4" half was a PREDICTION and it was NOT built: no provider trait
   exists in `conclave-core`, peer addresses never enter it at all (`FollowerNode::new` /
   `LeaderNode::new` take already-connected `TcpStream`s; the bench binaries own connection
   setup), and building a one-impl trait with no second consumer is §5 forbidden-pattern 11. The
   SEAM is deferred to L5/L7, which is when a second mechanism first exists to inject — so at L5
   it is a decision to MAKE, not a shape to inherit. Everything else in this item stands.
