# L5 / D8 consensus consult (2026-07-27) — durable lessons

(D8 RESOLVED at SPEC v1.21 = fresh Aeron-lineage build, refutation condition recorded; D21 amended,
D22 narrowed to L7. Verify SPEC's status header before relying — this file is the lesson trail, not
the decision record.)

1. **★ QUORUM k IS FIXED BY THE CONFIGURED CLUSTER SIZE — NEVER RECOMPUTED FROM LIVE MEMBERSHIP. ★**
   (Team-lead correction to this consult's original Q3a rule; verified at source both by them and by
   me.) The consult's first formulation — members = open links ∪ leader, n = |members|,
   k = (n>>1)+1 — is WRONG in the dangerous direction: at configured n=3 with both followers dead it
   yields n=1, k=1, quorum = the leader's own append position, i.e. a silent reversion to
   LEADER-LOCAL COMMIT while reporting a majority — the exact failure majority commit exists to
   prevent. The tell was internal: the same memo's AC3 ("kill the only follower ⇒ commit STALLS")
   contradicted the rule. Aeron's mechanism: `rankedPositions` is allocated ONCE at
   `quorumThreshold(activeMembers.length)` — the CONFIGURED size (`ConsensusModuleAgent.java:241`);
   `quorumPosition` zero-fills each call and only ACTIVE members insert
   (`ClusterMember.java:867-895`), so fewer than k contributors leaves the last slot 0 and
   `proposeMaxRelease(0)` cannot raise the monotone watermark (`:2861-2863`) ⇒ commit STALLS.
   **isActive gates CONTRIBUTING a position, never the size of the quorum.** What survives the
   correction: a genuinely CONFIGURED single-node cluster still degenerates to leader-local commit
   (k=1 by configuration — the committed single-node baselines stay safe by arithmetic), and
   exclusion-lowers-the-estimate-never-the-watermark is unchanged (fixed and dynamic k agree until
   survivors drop BELOW k — precisely the dangerous case, which is why the bug hides in tests that
   only kill a minority).

2. **A claim-register row that contradicts an AC in the same document is a tripped wire, not a
   nuance.** The wrong rule and the right oracle coexisted in one memo; the AC was correct because it
   was written from the FAILURE story (what must a dead majority do?) while the rule was written from
   the CODE story (what do I have handles to?). When they disagree, trust the failure story and
   re-derive the rule.

3. **Write the claim register FIRST (or atomically with the claims).** This memo was written in three
   sequential appends and the register landed LAST — so for a window the file cited [CR-n] rows that
   did not exist. Confirmed a write-ordering artifact, but the team lead is right that an interrupted
   session would have produced exactly the rule-1 failure the register exists to prevent: inferences
   travelling as prose with their evidence cells never landing.

4. **The commit-dissemination wire fork is real and settled for L5** (survives the correction): the
   D20 leader→follower direction is raw log bytes spliced verbatim into the follower region, so a
   commit position cannot ride it without a per-byte demux copy; a logged commit-mark is circular
   (needs quorum to commit itself); Aeron uses a SEPARATE consensus channel
   (`publishCommitPosition`, `ConsensusModuleAgent.java:2873-2882`). Ratified: defer dissemination +
   follower `limit=commit` + truncation triggers to L7 as ONE package with election (versioned D21
   amendment) — apply-bounded-by-commit is what makes truncate-above-commit legal, so the three are
   not separable.

5. **Byte-position quorum ≡ index quorum under two named preconditions** — boundary-only acks
   (DEBT-22's check, load-bearing the moment quorum consumes the ack) and prefix-identical logs
   (D20 + no election; at L7 term-qualified boundaries take over). Aeron itself quorums over BYTE
   positions (`RecordingPos`). The O(1)-amortized ack boundary check = an incremental per-link
   boundary-walk cursor (each frame walked once per link over a run), never a `read_len` sniff
   (payload bytes can imitate a header — field infidelity).

6. **Timeout constants derive from measured stall classes, and the dominant term was OURS.** The
   T≈5 s / I=100 ms derivation (vs Aeron's 10 s / 200 ms, which budget ~50 missed heartbeats for
   GC-class stalls) is dominated not by the network or the CFS quota (~0.4 s composed) but by the
   detector's OWN idle sampling cadence under Backoff (1024 cycles × 1 ms park ≈ 1 s). The lever for
   faster detection is a tighter liveness-duty cadence, never a smaller constant. One input (TCP
   RTO_MIN ≈ 200 ms) is still UNVERIFIED and must be measured/cited before ratification; the v1.17
   re-anchor discipline applies verbatim to peer-liveness detectors (don't declare peers dead after
   one's OWN freeze).

7. **Speculative-generality standard, applied back at me** (team-lead cuts, both correct): a
   `Log::truncate` primitive with no L5 trigger and a `current_term: u64` that is always 0 and never
   compared are behaviourally identical to the shipped code — both cut from L5.0 and recorded as L7
   obligations. The wire seam (the u64 term already in JOIN/ACK, D20) is the only term artifact L5
   needs, and it already exists.

8. **A fact present without its consequence is how a correct document still produces a wrong port.**
   (Team-lead's framing at the close of this consult, earned twice in one file.) AERON_REFERENCE
   already cited the `rankedPositions` allocation site (`ConsensusModuleAgent.java:241`) in Cluster
   §1.3 and the Lens-2 table — every FACT needed to avoid the dynamic-k error was on the page — yet
   the L5 PORTING paragraph (the line a future session actually copies from) stated only the
   insertion algorithm, so the fixed-array-length-vs-live-membership SAFETY INVARIANT was invisible
   exactly where it was load-bearing. Rule for this reference doc: the mapping/porting sections must
   carry each fact's CONSEQUENCE ("k is fixed by configuration; isActive gates contribution, not
   quorum size"), not just its citation; a deep-dive fact does not protect a porter who never reads
   the deep-dive. Corollary proven the same day: independent citation of the same fact by two parties
   is a cheap, effective error detector — two of the team lead's line cites (":2861" for
   `proposeMaxRelease`, ":241 is nowhere in the text") were caught only because I re-derived the same
   cites from source rather than inheriting theirs, and my own dynamic-k error was caught the same
   way in reverse. Never inherit a cite; re-verify at the moment of writing.
