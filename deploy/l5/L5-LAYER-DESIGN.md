# L5 — majority-commit consensus (the first 3-node rung), sub-sliced

> Design doc for SPEC §12 rung **L5**, authored by the orchestrator at the L5 opening.
> Inputs: the mandated `aeron-distributed-architect` consult (this session), the operator
> **Ambiguity Sweep** (4 forks, all ratified — §1.1), the frozen §8 rows D17/D18/D19/D20/D21/D22,
> and `AERON_REFERENCE.md`. **SPEC wins over this doc; the drift gate decides.**
>
> Every Aeron claim below was re-verified against `../aeron` **this session** at the cited line.
> Every Conclave claim cites shipped code read this session. The load-bearing claim register is §3;
> an `inference` row with an empty evidence cell is a HARD REVIEW FAILURE (CLAUDE.md rule 1).

## 0. What this slice is

L5 is the rung where a command becomes **committed by a majority** rather than by the leader alone.
It is where `follower_durable` — observed-but-never-consumed since L4.1a — gains its **first product
consumer**, and where the client's response stops meaning *"applied on one process"* and starts
meaning *"held by a majority"* (at D7's weakest setting: **in memory** on a majority — say it in
every doc; L6 strengthens it).

The whole rung reduces to **one changed expression on the client path** —
`conclave-core/src/session_node.rs:177`, `let limit = self.log.append_position();` — plus the
arithmetic that produces the new value. `log.rs:216` anticipated exactly this in a shipped comment:
*"At L5 the commit-position dissemination changes the VALUE of `limit`, not the code shape."*

### 0.1 The sub-series (operator-ratified, §1.1 fork 3)

| sub-slice | what | venue | cost |
|---|---|---|---|
| **L5.0** | the quorum-commit core + the DEBT-22 ack-contract closure — **THIS SLICE** | offline | $0 |
| L5.1 | leadership liveness: heartbeat acks + the leader's per-link progress timeout (DERIVED constants) | offline | $0 |
| L5.2 | PAID: `session-tcp-commit-rt` — the commit-gated client edge at n=2 on the existing D19 **pair** | D19 pair | ~14 boxes |
| L5.3 | PAID: `session-tcp-quorum-rt` — real 3-node quorum on a **triple** (versioned D19 amendment) | D19 triple | ~21 boxes |

L5.1 lands **before** the paid cells deliberately: the L4.1b lesson is that a paid cell must price the
**product** duty cycle, and adding a duty after the campaign leaves its cycle cost unmeasured.

## 1. The §8 decisions this slice carries (SPEC v1.21)

- **D8 (consensus) — RESOLVED** as the **fresh Aeron-lineage integrated build**. See §1.2.
- **D21 — WORDING AMENDMENT** (versioned, the v1.20 precedent; no code change): its
  *"at L5 the commit-position dissemination changes the VALUE of `limit`"* is correct **for the
  leader** and is discharged here; the **follower's** `limit = disseminated commit` moves to **L7**,
  packaged with election + truncation triggers. Rationale in §2.9 / claim register row 6.
- **D22 — ANNOTATION** (within its own frozen "L5/L7" language, so a pointer fix, not a decision):
  the peer-address **provider seam** defers to **L7**. At L5 there is still exactly ONE address
  mechanism (launcher/CLI on bare EC2), so the one-impl-trait objection that killed the seam at
  L4.1 applies verbatim.
- **D19 — AMENDMENT OWED AT L5.3** (not now): the sampling unit becomes box→pair→**triple**. Recorded
  as a PLAN ladder obligation so it cannot live only in conversation.

### 1.1 The operator Ambiguity Sweep (this session — all four RATIFIED as recommended)

| # | fork | ratified |
|---|---|---|
| 1 | L5 scope vs election | **Seams only; election / commit dissemination / truncation triggers → L7 per SPEC §12; D21 amended by versioned revision.** |
| 2 | D8 resolution shape | **Resolve now = fresh Aeron-lineage build; the $0 local raft-rs differential is the named contingency if the L5 gate breaches for structural reasons.** |
| 3 | the paid ladder | **Pair first (L5.2), then triple (L5.3).** |
| 4 | triple reduction | **N=7 triples × M=3 (D10-identical).** |

### 1.2 D8 — why "fresh Aeron-lineage integrated build", and what would re-open it

The data plane a Raft library does **not** give is already built, measured, and frozen:
`Log::append` + `FollowerLink::replicate_poll` streaming `committed_bytes()` with zero re-encode
(`replication.rs:491-516`, `log.rs:266`), followers acking ONE recorded position on-advance
(`replication.rs:740-768`), the bounded-poll apply barrier (`log.rs:218-243`), and the retained log
as the retransmit buffer (`replication.rs:510`) — with `repl-ack-rt` and `session-tcp-repl-rt` both
PAID, committed, and PASSing (ENVELOPE §1g).

What L5 adds is the safety-critical control core, and it has shrunk to functions a test can exhaust:
the top-k commit rule (§2.2), the monotone watermark with regression-reported-never-applied, and one
apply bound. `raft-rs` cannot be adopted for this without overturning **D20/D21/§9**: its unit is
`Entry{term, index, data}` against Conclave's byte-offset `Position` (forcing an index↔Position
side-structure that `log.rs:21-30` deliberately refuses), it re-encodes every frame into protobuf
`Message`s (D20's zero-re-encode is the frozen protocol, not an optimization), and it *owns*
replication via AppendEntries — replacing a shipped, measured layer.

**D9 does not force it**: D9 says use the standard where it *meets the requirement*; raft-rs meets
"a correct vote core" but not "the log stream IS the replication", which is frozen and measured.
**The refutation condition, recorded in the §8 row**: if the L5 gate breaches D4/D12 and the breach
traces to the control core's *structure* rather than to physics the recomposed prior already prices,
a **$0 local** raft-rs differential (3 in-process mem-nodes vs. the shipped in-process
leader+followers, wire removed as common-mode — rule 3b) is built **before any further paid spend**
and D8 re-opens. `openraft` stays DEMOTED (frozen; async task hops collide with §5 FP-3).

## 2. The 9-axis Ambiguity Sweep, resolved (workflow Step 1)

**2.1 Direction / perspective.** All positions are **byte offsets in the LEADER's log**. A follower's
`follower_durable` is a position in that same coordinate system — sound only because every follower's
log is a byte-identical PREFIX of the leader's (D20, ordered TCP, single leader, no election at L5).
Terms are unchanged at L5 (wire carries `term: u64 == 0`; no term logic — §2.6).

**2.2 Quorum / conservation — THE COMMIT RULE (the arithmetic, worked).**

> **k is fixed by the CONFIGURED cluster size, NOT by how many links are currently open.**

```
k                = quorum_threshold(configured_members) = (configured_members >> 1) + 1
positions        = { leader.append_position } ∪ { link.follower_durable : link NOT closed }
quorum_estimate  = the k-th largest of `positions`, with FEWER-THAN-k positions ⇒ 0
commit           = max(commit, quorum_estimate)          // monotone; a regression is REPORTED, never applied
```

This is Aeron's own shape: `rankedPositions` is allocated **once** with length
`quorumThreshold(activeMembers.length)` — the configured size ★(`ConsensusModuleAgent.java:241`) —
zeroed each call, and only *active* members insert ★(`ClusterMember.java:867-895`); fewer than k
active ⇒ the last slot stays 0 ⇒ `proposeMaxRelease(0)` cannot lower the monotone watermark ⇒ commit
**stalls** ★(`ConsensusModuleAgent.java:2863`; `:2861` is `publishCommitPosition`, a different call).

**★ Why the fixed-k formulation is load-bearing, and the defect it prevents (register row 2).** A
tempting alternative recomputes `k` from the *currently open* links. Work it at configured n=3 with
both followers dead: open members = {leader}, n=1, k=(1>>1)+1=1, quorum = the leader's own append
position — **the cluster silently reverts to leader-local commit while reporting a majority.** That
is precisely the failure majority commit exists to prevent. The same error at configured n=2 makes
"kill the follower ⇒ commit stalls" FALSE. Fixed-k is therefore not a stylistic choice; **AC3 is its
executable oracle.**

**Exclusion lowers the ESTIMATE, never the WATERMARK.** {L=100, F1=100→closed, F2=50} ⇒ estimate
falls 100→50, commit stays 100, and the backtrack is counted (once per distinct backtrack, Aeron's
`lastQuorumBacktrackCommitPosition` guard ★`:2853-2859`). Exclusion-on-EOF is load-bearing under
Branch-B-at-its-weakest: an in-memory ack dies with its process, so a dead link's frozen position
must stop counting toward NEW commits. The inherent Branch-B window (ack, then die, after commit) is
**D7's priced risk, not L5's bug** — state it, do not paper it.

**n=1 degeneracy — the drift oracle (register row 3).** A configured single-node cluster has k=1 and
positions={append}, so quorum = `append_position`: **quorum-of-one IS leader-local commit, through the
same code path, by arithmetic and not by a special case.** Every committed single-node baseline
therefore stands untouched — and that is an *executable* claim: every existing `just ci` drift line
must still pass byte-identically.

**Conservation (exactly-once).** For every ACCEPTED command appended at frame `[P_s, P_e)`: exactly
one frame; applied exactly once and only when `commit ≥ P_e` (apply is bounded by `limit = commit`);
responded exactly once, in seq order (the FIFO pairing is untouched, `connection.rs:238-265`). At
quiesce after a drain: `append == applied == commit` ∧ pending == ∅ ∧ #responses == #accepted.

**2.3 Cold-boot / empty state.** Fresh leader: `commit = 0`, links un-joined; a JOIN at position 0 is
already valid (`validate_join`). With zero followers configured, §2.2's degeneracy applies. A leader
whose links have not yet JOINed has fewer than k positions ⇒ **commit stays 0 and the client's
commands are appended but not yet applied** — the honest, safe cold-boot behavior (BEND: the FIFO
fills, ingress back-pressures; it is not a stall bug).

**2.4 Error classes.** Unchanged fail-closed posture: a malformed control frame, a non-zero term, a
beyond-`follower_sent` ack, a regressing ack, or a non-frame-boundary ack ⇒ **close that link**,
never a skip (§9: a skip forks byte-identity). A closed link is excluded from `positions` (§2.2). A
closed link never impairs the client path (D17-L4, unchanged).

**2.5 Cadence.** The quorum estimate is recomputed once per duty cycle from plain fields (no clock,
no syscall); the watermark is monotone-max. Acks stay **on-advance** (heartbeat acks are L5.1).

**2.6 Wire / frame grammar — UNCHANGED AT L5.0.** No new frame typ, no header change, no format
version bump. `term` continues to travel as the frozen `u64` and continues to be validated `== 0`.
**A `current_term` field is deliberately NOT added**: a variable that is always 0 and is never
compared against anything else is behaviourally identical to the shipped literal
(`replication.rs:589`) — the D22 one-impl-trait objection in another costume. The seam is the wire
field, which already exists. Terms gain semantics at **L7** (as a term-change **log entry**, Aeron's
`NewLeadershipTermEvent` shape — *not* per-entry, which would need a `FRAME_VERSION` bump and a
re-floor of every framing baseline, since the 8-byte header has only 2 spare pad bytes,
`frame.rs:30-32`).

**2.7 Production data SOURCE (the phantom-in-production trap, FP-11/12).** `follower_durable` becomes
a **product-path input**. Every writer to it, enumerated: exactly one —
`FollowerLink::ack_poll` (`replication.rs:593`), fail-closed-validated at `replication.rs:589`. Every
reader after this slice: the quorum computation (new, product), the L4.1b rig's completion frontier,
and the bench leader child's exit gate. There is no test-only writer and no default value path.

**2.8 Determinism (the spine — argue it explicitly).** The apply path is **byte-for-byte unchanged**;
`limit` is a *bound on when* a frame applies, never an input to *what* it applies or *in what order*.
The applied state therefore remains a pure function of the log bytes, so byte-identical replay
(`Log::replay`, `Follower::replay_serialized`) is untouched and the L2/L3.1a/L4.1a determinism
oracles still hold unchanged. The watermark itself is a pure function of positions — no clock, no
RNG, no `HashMap`, no float. **Nothing new is logged** (§9: acks are liveness-class transport
signals, not state).

**2.9 On-disk / format migration.** None. No frame format change, no log format change, no baseline
re-record.

## 2.10 Scope CUT from L5.0 (banned speculative generality — recorded, not forgotten)

| cut | why | lands |
|---|---|---|
| `Log::truncate` primitive + contract tests | Nothing at L5 triggers truncation (no election ⇒ no conflicting suffix). `log.rs:27-30` already records it as a one-liner *by construction*; building it with zero consumers is the banned pattern. | **L7**, with truncation triggers |
| `current_term: u64` field | §2.6 — behaviourally identical to the shipped literal; the wire seam already exists. | **L7**, with term semantics |
| leader→follower commit dissemination | Register row 6 — the D20 wire cannot carry it without a per-byte demux copy (§5 forbidden) or a second connection; nothing at L5 consumes a follower-side commit bound. | **L7**, with election |

## 2.11 Public surface ADDED at L5.0 (the mirror of §2.10 — an addition is as reviewable as a cut)

**★ Added at round 6. The finding was the asymmetry itself: §2.10 records every scope CUT diligently and
nothing recorded an ADDITION to the shipped public API. ★** A cut left unrecorded is forgotten work; an
addition left unrecorded is **unreviewed surface**, which is the worse of the two.

★ **ATTRIBUTION, CORRECTED — and the correction is itself the finding that forced it.** ★ This row first read
*"added at the Step-4 round-6 seat"*, singular, when **TWO** Step-4 seats ran round 6 (an original and a
replacement the orchestrator spawned after wrongly declaring the first dead). **Both reached this
independently, by different routes**, and the singular wording erased that:
- **`FIND-9-2`** — a caller census (`SessionNode::append_position` had exactly one caller tree-wide, a test;
  `LeaderNode::append_position` did not delegate to it and *did* have a production caller), plus the
  discriminator that makes it a defect rather than a judgement call: `commit_position()` and its siblings
  also have zero production callers **but were ratified at Step 2 in a surface contract**, and this one was
  recorded nowhere.
- **`FIND-6-P3`** — the same census reached independently, plus the precedent contrast: `LeaderNode::with_links`
  at n ≥ 2 is the identical situation and **IS** recorded, in `PLAN.md`'s L5.3 row (*"justified today … must
  not become permanently test-only"*).

**Two independent derivations are stronger evidence than one, and the original wording discarded that.**
Worse — it was written *while the second seat's finding was still unfiled*, on a tree that moved under it, so
the artifact recorded a finding as **pre-resolved**. That is the mechanism by which *"zero findings on a clean
round"* becomes unfalsifiable: **a finding that appears already-credited cannot be filed.** Recorded here
rather than silently repaired, because the erasure was the orchestrator's and the round it corrupted was not.

| added | why it is not speculative generality (SPEC §11 / FP-11) | wired |
|---|---|---|
| `SessionNode::append_position(&self) -> Position` | (a) **Symmetry, made real rather than asserted:** `LeaderNode::append_position` has exposed exactly this quantity publicly since L4.1b; the two composition roots answer the same question about the same log. **As first shipped the rationale was FALSE in code** — `LeaderNode` still reached through `self.session.log()` (`repl_node.rs:289`, and a second site at `:317`), so the crate had TWO public paths to one `u64` and the new one was on NO production path: *test-only surface with a good story*. **FIXED by routing both `LeaderNode` sites through the accessor**, which makes the symmetry true and lands it transitively on the production path via `bench/src/bin/conclave-node.rs:309`. (b) It has an immediate consumer — the cycle-exact read-order oracle — and `SessionNode::log()` is `pub(crate)`, so an integration test (an EXTERNAL crate) genuinely cannot reach the frontier without it. (c) It is the observable that removes a **delivery race from an oracle's control flow** rather than waiting it out: *"has this node appended command k"* is a NODE-SIDE fact, whereas every client-side answer has the socket in the way. | `repl_node.rs` (both sites) → `conclave-node.rs:309`; oracle's anchor loop in `l5_commit_read_order.rs::a_single_member_cluster_answers_in_the_same_cycle_it_appends` *(cited BY NAME, not by line: this cell first said `:189`, which is a DOCSTRING line — the call is at `:238`, and the file moved INSIDE the same batch that wrote this row, so the citation was stale on arrival. Second stale line-citation of this campaign from the same author; the L4.1b working agreement already binds **cite by NAME, never by line**, and a check needs it more than a citation does — a stale citation misleads a reader, a stale scope silently measures the wrong thing.)* |

**Cost, measured not argued (Step-4.5 round 6):** `__TEXT,__text` of `conclave-node` is **byte-identical** to
the pre-slice build, `SessionNode::service_cycle` sits at the **same address**, and `nm` finds **no
`append_position` symbol at all** — an inherent method on a generic struct is monomorphized only where
called. Adding a **method** cannot change layout (Rust layout is a function of FIELDS alone), which is why
this is NOT the DEBT-23 class; the hazard that argument does *not* cover is **address shift**, closed
separately by the zero-byte `__TEXT` delta.

**Security envelope (Step-4.6 round 6):** nothing maps a log position into a client-visible frame — exactly
three `enqueue` sites (`connection.rs:374,445,453`) and `Position` appears **zero** times in `session.rs`.
It is an **OBSERVATION handle, never an input** to a security, admission or commit decision (the discipline
`replication.rs::is_joined` already states for itself). **L9 RE-DERIVATION TRIGGER:** today each
`SessionNode` OWNS its `Log`, so the cursor is per-session *by construction*; if L9 gives many sessions one
shared log, this becomes a cross-session volume side channel and the argument must be re-made.

## 3. The load-bearing claim register (rule 1 — an empty `inference` cell is a HARD REVIEW FAILURE)

| # | claim | type | evidence |
|---|---|---|---|
| 1 | Aeron's quorum = `(n>>1)+1` threshold over a zero-alloc descending top-k of member positions; the ranked values are BYTE positions, not entry indices | `world-fact` | ★ re-verified this session: `../aeron/aeron-cluster/src/main/java/io/aeron/cluster/ClusterMember.java:853-856` (`(memberCount >> 1) + 1`) and `:867-895` (insertion, `return rankedPositions[length - 1]`) |
| 2 | **k must be fixed by the CONFIGURED cluster size; a dynamic `k = (open_links>>1)+1` silently degrades to leader-local commit when a majority dies** | `inference` | worked in §2.2: configured n=3, both followers dead ⇒ dynamic n=1 ⇒ k=1 ⇒ quorum = leader's own append. Aeron allocates `rankedPositions` ONCE from the configured size ★(`ConsensusModuleAgent.java:241`) and zeroes it per call, so <k active ⇒ last slot 0 ⇒ `proposeMaxRelease(0)` cannot raise a monotone watermark ★(`:2863`) ⇒ stall. **Mechanism: AC3.** |
| 3 | a configured single-node cluster's quorum ≡ leader-local commit through the same code path, so committed single-node baselines are unaffected | `inference` | k=(1>>1)+1=1; positions={append_position}; 1st largest = append_position — identical to `session_node.rs:177` today. **Mechanism: every existing `just ci` drift line must still pass byte-identically (AC7).** |
| 4 | majority-of-byte-positions ≡ majority-of-entry-indices | `inference` | D20 streams ONE leader's bytes over ordered TCP ⇒ every follower log is a byte-identical PREFIX ⇒ frame boundaries form one cluster-wide strictly-monotone sequence `B_0<B_1<…` ⇒ index↔boundary is a monotone bijection ⇒ order statistics commute with it. Premises: (i) acks are boundaries (AC5's check), (ii) prefix-identity (D20 + no election at L5; at L7 term-qualified boundaries take over). |
| 5 | a MID-FRAME ack is a contract violation but is **not** a commit-safety hazard — the boundary check's value is fail-closed peer discipline + premise (i) of row 4, NOT "quorum is unsafe without it" | `inference` | worked: if commit lands mid-frame inside `[B_i, B_{i+1})`, `poll_apply(limit=commit)` applies only frames WHOLLY within it, i.e. up to `B_i` — and the follower demonstrably holds ≥ `B_i` bytes, so the committed prefix IS replicated. The effect is **under**-commit (conservative), never over-commit. **Stated this way deliberately: the opposite rationale would be a false one, and a false rationale is worse than no check (rule 1).** |
| 6 | leader→follower commit dissemination cannot ride the D20 wire at L5 | `inference` | leader→follower carries ONLY raw log bytes spliced VERBATIM into the region (`Log::read_into_tail`, `log.rs:297-302`); an interleaved control frame would be spliced into the log unless the follower demuxes first — forcing a bounce buffer + per-byte copy (§5 "no copy a borrow avoids"). A commit mark APPENDED as a log entry is circular (it would need quorum to commit itself). Aeron publishes commit on a SEPARATE channel ★(`ConsensusModuleAgent.java:2873-2882`). Nothing at L5 consumes a follower-side commit bound (no election ⇒ no uncommitted-suffix hazard) ⇒ defer, do not build. |
| 7 | the DEBT-22 boundary check can be O(1) amortized without a side-index | `inference` | per-link `validated_boundary` cursor seeded at the JOIN position (already boundary-validated by `validate_join`); a new ack at P walks frames forward from `validated_boundary`, accepting iff the walk lands exactly on P. Each frame is walked at most once per link over the run, and allocation-free. ~~the same order of work the send duty already performs~~ **★ STRUCK — MEASURED FALSE BY THIS SLICE, and left visible because a register row whose evidence cell contains a claim the same slice refuted is the exact failure this register exists to prevent (Step-4.6 round 4). ★** The send duty IS bounded per cycle — `MAX_REPL_BURST`, 64 KiB/link — and **this walk is NOT**: amortized O(1) per frame is a TOTAL-work claim and says nothing about the per-cycle bound a peer can concentrate the cost into. At n=2 the in-flight window self-bounds it; **at n ≥ 3 that bound disappears** (a live majority keeps commit moving while a laggard falls behind, bounded only by `--log-capacity`) — observed at ~469× the in-flight window, ~277 µs per event, ~1.04 ms for a full 8 MiB log — **all four figures are an UNARCHIVED IN-PROCESS OBSERVATION on the dev box, MAGNITUDE ONLY: no harness, environment or run artifact was kept, and none exists under `deploy/` (D3 / SPEC §5 FP-8, labelled at the Step-4.5 round-5 seat). The DIRECTION and the ORDER are what this row's obligation needs, and both survive the weaker label; the exact digits parameterise nothing shipped.** What is NOT merely observed is the per-cycle unboundedness itself, which is structural and reasoned from `MAX_REPL_BURST` bounding the send duty while this walk has no per-cycle bound at all. **Read `conclave-core/src/replication.rs`'s `walks_to_boundary` docstring and the PLAN L5.3 row before deciding the per-cycle cap is unnecessary — as written, the struck phrase says the opposite.** Rejected: an O(1) `read_len(region[P])` sniff (payload bytes can imitate a header — field infidelity), a boundary bitmap (memory + speculative). |
| 7b | ~~`rewind_received_to`'s precondition is tightened to `applied_position ≤ boundary ≤ append_position` IN THIS SLICE~~ **STRUCK — landed prematurely and REVERTED at Step 3.5. DEBT-22's trigger condition is unmet; the tightening itself is NOT refuted.** | `inference` | **The scheduling error was mine** — I copied the architect consult's Q3c(ii) into §6 step 3 without checking DEBT-22's own wording, which owes this tightening *"when L5 wires a real socket reconnect."* **That trigger has not fired:** `Follower::rejoin_at` has NO production caller (only `replication_convergence.rs`, `replication_resilience.rs`, `l41b_follower_peer.rs`; `bench/src/probes/repl.rs:462` already documents the absence), and L5.0 wires no reconnect path. Landing it early bought nothing and broke a ratified L4 oracle: `replication_resilience.rs::reconnect_re_sending_an_already_held_range_does_not_double_apply` (L4.1a-AC6 / D17-L4) applies 6 frames then re-JOINs at frame 4's boundary — deliberately below the applied frontier — and the assert panicked inside `log.rs`. **What is NOT claimed: that the tightening is wrong.** The Step-3 implementer's hazard argument survives and is now recorded on the DEBT-22 ledger row for whoever lands it — a rewind below applied violates the documented `acked_position ≤ received_position` invariant (`replication.rs:389`) and makes `replay_serialized()` transiently disagree with `state_serialized()`, which stops being cosmetic once `follower_durable` is a position in the quorum bag. My own counter-argument (no double-apply: `poll_apply(limit=B)` returns Idle while `applied ≥ B`, and the resumed bytes are byte-identical so overwriting in place changes nothing) is correct about SAFETY and does not answer the INVARIANT point. Both are true; the tightening is deferred on scheduling, not refuted on merit. *(Kept struck rather than deleted: a register that silently drops a wrong row hides that the wrong inference was made.)* |
| 8b | **★ `compose_prior` IS ASYMMETRIC — the L5.2 recomposition MUST be ordered `--recomposed-transport repl-ack-rt --recomposed-software session-tcp-repl-rt`, and the reverse (the order row 8 originally wrote) MECHANICALLY FAILS D4. ★** | `inference` | Found by the Step-4.5 drift seat; verified in source. `compose_prior(transport, software)` takes its GRID and its `max_throughput_ops_per_sec` from **`transport`** — *"the bottleneck governs"* (`bench/src/drift.rs:1083`) — while `software` contributes only its lowest-rate point as a rate-independent additive constant. `diff_cross_layer` fails when `candidate.max_throughput * 100 < prior.max_throughput * 80` (`drift.rs:728-731`). **Worked:** written order ⇒ prior ceiling = `session-tcp-repl-rt`'s **50 000**, against this design's own projected candidate ceiling of **20–25 k/s** ⇒ 40–50 % ⇒ **Throughput regression on physics the prior layer already priced — the exact failure the recomposition exists to prevent** — and only ONE grid point (10 k) survives the intersection. Reversed ⇒ prior ceiling = **10 000**, the grid is repl-ack's `{1k,3k,6k,10k}` matching the re-anchored candidate, and `session-tcp-repl-rt` is genuinely the rate-independent term the doctrine requires (its p99 is flat to 1.3 % across 10 k→50 k). **No code change; the ORDER is the fix, and it must be stated in the PLAN L5.2 row too — argument position sets the ceiling regardless of the candidate's grid, so re-anchoring the grid alone does NOT save it.** |
| 8c | **★ THE ZERO-WORK ACK WINDOW MULTIPLIES DUTY CYCLES / SYSCALLS / CPU PER COMMAND, and NO model, register row or scheduled cell carries that term. ★** | `inference` | Step-4.7 round 2, code-traced; magnitude DERIVED from committed measured inputs, **no number claimed as measured (D3)**. **The ratio, with what cancels named:** the idle time BETWEEN arrivals cancels (the leader was idle there at L4 too, and its ladder escalated there too). What does NOT cancel is the extra **LADDER RESET** — `IdleStrategy::idle` resets on any reported work, and L5.0 splits ONE command's work into **TWO** reporting events (append+stream; then ack→apply→respond) separated by a zero-work window, where L4 had ONE. So the ladder's prefix — **10 spins + 20 `sched_yield`s before the first park** (`idle.rs`) — is traversed **once more per command**: ~30 extra duty cycles, 20 of them real syscalls, plus ~30 × (1 + N) extra non-blocking `read`s. **Under `--idle spin` — the arm BOTH replication baselines and the scheduled L5.2 GATED arm use** — cycles-in-window = `R/C` ≈ **109–269 (runc, `C` = 320 ns)**, i.e. **~218–538 extra `read` syscalls per command** at N=1, against L4's ~4 total; **≈2–24 cycles under gVisor**, where each cycle costs 11–24× more — **the arm MUST be named, because this row carries two values of `C` and a reader working the ratio otherwise gets a different answer half the time, and the gVisor arm is the one where the CPU consequence is LARGEST despite the smaller cycle count.** `R` = 35–86 µs (`tcp-crossnode-rt`); `C` = 320 ns runc / **3592–15236 ns gVisor** (ENVELOPE §1d). At the gVisor coefficient those ~30 prefix cycles alone cost **108–457 µs of sentry CPU** — the wait machinery costing more CPU than the network leg it waits for. Live across the ENTIRE pre-registered L5.2 grid (1k–10k), since the window is genuinely zero-work whenever inter-arrival > `R` (≈ below 12–28 k/s). **★ AND THE MEASUREMENT TRAP: on the dedicated D10 box SPIN IS THE FASTEST ARM; in a container it is the MOST EXPENSIVE one** (§1d: gVisor's overhead is syscall-confined, 0.79–1.05× on pure compute; spin's p99 is 45–726× Backoff's under a quota). So the gated spin-vs-spin arm is not merely BLIND to the product regime — **it is ANTI-CORRELATED with it on the axis a container meters.** **Owed:** ~~a `W_wait` term in ENVELOPE §2 (today a pure sum of network floors)~~ — **DISCHARGED** at `bench/baselines/ENVELOPE.md` §2, which carries `W_wait ★ ADDED AT L5.0 (Step-4.7 round 2)` as a full term and states the pure-sum-of-network-floors fact in the PAST tense (*"Until L5.0 this term was ZERO … which is exactly why it had no row"*), so the parenthetical was false at HEAD when the Step-4 round-5 seat measured it, CPU-per-command recorded on L5.2's disclosed arm (the L3.C rig already reads cgroup `usage_usec`), and ~~DEBT-17 restated in **syscalls/CPU per command**, not only park latency~~ — **DISCHARGED** at `PLAN.md`'s DEBT-17 row, item (b). **★ SO OF THIS ROW'S THREE OWED ITEMS ONLY ONE — L5.2's disclosed arm — IS STILL LIVE. ★** *(Step-4 round 5. The finding is not the staleness, it is the ASYMMETRY: rows 7, 7b, 8b, 9, 10 and 11 all carry explicit `★ STRUCK`/`CORRECTED at …` annotations when they went false, and 8c is the one that quietly did not — the register's own stated failure mode, "a rationale that was true when written and became false when the code around it changed", occurring inside the register built to catch it. A discharged obligation left standing invites L5.2 to redo finished work, which is the mirror image of a live obligation left unrecorded and costs the same.)* The structural remedy is the same single `poll(2)`/`epoll_wait` over `{client fd} ∪ {link fds}` — this raises its value by ~2 orders of magnitude on the metered axis, so the two obligations are ONE and one cell answers both. |
| 8 | the client's response moves BEHIND the commit watermark, costing a full replication leg — **★ SPIN-REGIME: both inputs to this projection were recorded under `--idle spin`, and the row originally did not say so (Step-4.7 round 2; an unlabelled regime in a projection is the rule-1 shape). See row 8c for what that omission hides. ★** | `hypothesis` | responses are produced only by `poll_apply` (`log.rs:418-429`) and drained by `egress_poll`, so gating apply on commit puts the leader→follower→leader crossing inside the client round-trip. Projected `session-tcp-commit-rt` p99 ≈ Σ(`session-tcp-repl-rt`, `repl-ack-rt`) ≈ 50–70 µs vs ~10 µs today — **NO NUMBER IS CLAIMED (D3); the L5.2 campaign decides.** Consequence that binds now: the L5.2 D4 basis MUST be the recomposed prior, or the gate fails on physics the prior layer already priced. |
| 9 | `MAX_IN_FLIGHT` (256) does not bind in the gated band under commit-gating | `inference` | in-flight ≈ offered_rate × commit_latency ≈ 10 000/s × ~60 µs ≈ 0.6 ≪ 256 (`connection.rs:68`). ~~Holds only for the pre-registered L5.2 grid; a higher-rate or pipelined regime must re-derive it.~~ **★ THE RE-DERIVATION TRIGGER NAMED RATE AND PIPELINING AND OMITTED THE ONE AXIS D11 EXISTS FOR — THE VENUE. On a quota'd or sandboxed runtime the cap BINDS at 3 of the 4 pre-registered anchors. ★** *(Step-4.7 round 4. Shape of the miss: round 3 corrected the venue of the DENOMINATOR — the reclaim budget's cycle cost became a four-row table — and left the NUMERATOR on the quiet box. **Whenever a venue correction lands on one side of a ratio, check the other side in the same pass.**)* The arithmetic, from two committed measured facts and no new number (D3): pending grows at the offered rate while commit is frozen (the harness is open-loop), so time-to-cap = `256/R`; ENVELOPE §1d headline 2 measures **50–89 ms** as the CFS-throttle window at `cpu=0.5` and signature (b) measures **167–224 ms** gVisor spin tails. Time-to-cap is **256 ms @1k · 85 ms @3k · 43 ms @6k · 25.6 ms @10k** — so a single throttle window crosses it at **3k, 6k and 10k**, and in-flight demand at 10k/s is **500–890 (2.0–3.5× the cap)**, or **1670–2240 (6.5–8.8×)** under the gVisor spin tail. So `≈0.6` is low by ~3 orders on the D11 venue. **What cancels, and what does not:** the LEADER's own throttle largely cancels (while descheduled it neither appends nor commits); a **FOLLOWER-side** stall does not — separate pod, separate cgroup, unsynchronised CFS periods, so the leader keeps appending through it. **The worst case is therefore the HETEROGENEOUS pair (a fast leader with a slow follower), which is exactly the case no single-venue sentence names** — because the venue that inflates the cycle cost also inflates the budget and so looks *safer* in isolation. **Row 9's conclusion still holds for the SCHEDULED campaign** (L5.2 runs on the D19 bare-EC2 pair — no cgroup, no sandbox), which is why this is a WARNING and not a defect; and crossing the cap is D17's DESIGNED bend (ABORT/redeliver, no loss), now safe under the DEBT-26 fix. What changes is the record: the back-pressure/ABORT path — the path that produced this slice's BLOCKER and all of the `BackPressured`/`StalledAbortBudget` machinery — is **a routine container operating mode at 3 of 4 grid anchors, not an overload-only regime.** Measurable at zero extra fleet: add **peak `pending` depth** to L5.2's `{backoff,backoff}` disclosed arm, which already owes cgroup `usage_usec` per ENVELOPE §4 H5. |
| 10 | `drift::compose_prior` is 2-term, so L5.2's D12 axis (ring ⊕ tcp-loopback ⊕ tcp-crossnode) needs a 3-term composition | `world-fact` (our source) | `bench/src/drift.rs:1044` — `compose_prior(transport, software)`; `drift-gate` takes three single-value inputs but composes them PAIRWISE (`--recomposed-transport` ⊕ software for D4, ⊕ floor for D12; `bench/src/bin/drift-gate.rs:96-97`). **CORRECTED by the Step-4.5 seat — "a genuine 3-term floor does not exist today" is true of the CLI ONLY, and the original wording overstated the work.** `compose_prior` composes ASSOCIATIVELY: `compose_prior(compose_prior(a, b), c)` is a valid 3-term floor and the `valid` flag propagates through both applications, so **L5.2's D12 item is CLI PLUMBING (a second floor flag), not a new algorithm.** Recording the distinction so L5.2 does not over-build. |
| 11b | **row A's tree-wide clause was DELETED rather than corrected, and that was the only non-wrong move — MEASURED** | `world-fact` | ★ The mutation matrix in `l5_three_node_quorum.rs` had a row A that volunteered a TREE-WIDE red set while being measured at L5-binary scope. Round 5 filed it as incomplete (naming 4); round 7 measured the truth as **FIVE tests / 4 binaries** — the fifth being `l41b_cell2_leader::a_follower_that_dies_mid_run_…`, in the **bench** crate. ★ **The decisive fact: the round-5 "correction" would ALSO have named four**, because its command was `cargo test -p conclave-core`, which **structurally cannot see the bench crate** — so the struck clause was a strict subset AND the proposed replacement was a strict subset. **Both process seats converged on five from opposite directions** — one measured it correctly the first time (tree-wide, 10/10 RED in isolation), the other found *why* its own figure had been four. *(That seat's own framing, kept because it generalises: **a disclosed command does not immunise the claim built on it** — the transcript said `-p conclave-core` and the sentence around it said "at row G's scope".)* **This row class had been wrong six times, every failure a volunteered tree-wide claim that was a strict subset — and a strict subset is indistinguishable from a correct answer from the inside.** Extension would have been the seventh. **The rule that replaced it: a tree-wide set is a row's own DECLARED scope, measured with `--no-fail-fast`; never an aside volunteered by a row measured at L5 scope.** Rows G and H declare it; nothing else enumerates wider. |
| 11 | no guard is deleted by this slice | `mechanism` | rule 1b. The touched guards — the ack monotonicity predicate (`replication.rs:589`) and the leader `limit` (`session_node.rs:177`) — are TIGHTENED or re-pointed, never removed, and **`deploy/l3c/guard-registry.json` gains FOURTEEN L5.0 rows — enumerated here because `bench/tests/guard_registry.rs` holds its must-survive list against THIS DESIGN rather than against the suite, so arm (b)'s independence rests on every name tracing to a ratified document** (Step-4 round 4: the row previously named only "the AC1/AC3/AC5 rows", leaving seven of the twelve ratified by nothing but the code comment that added them). The twelve: **(1–5) the AC1/AC3/AC5 commit-and-ack guards** — `a_client_response_is_withheld_until_a_majority_ack_covers_that_commands_frame`, `killing_the_only_follower_freezes_the_commit_watermark_and_the_client_stops_being_answered`, `killing_both_followers_stalls_commit_even_though_the_leader_alone_is_a_majority_of_the_open_links`, `an_ack_landing_one_byte_off_a_frame_boundary_fails_the_link_closed`, `an_ack_below_the_position_the_follower_joined_at_is_refused`; **(6) the read-order drift guard** `a_single_member_cluster_answers_in_the_same_cycle_it_appends` (the sole cover for the property justifying reuse of the committed `session-tcp-rt` baseline — the analogue of L3.1b's counting-clock oracle); **(7–12) the six guards protecting the round-2/3 BLOCKER fixes** — ~~the peer-GONE reclaim arms, the stalled-abort budget's transition oracles, and~~ **★ ENUMERATED AT STEP-4 ROUND 6, BECAUSE A DESCRIPTION PLUS A COUNT IS NOT A LIST. ★** *(The round-4 correction to this row named six more and left these five DESCRIBED, resolvable only by arithmetic — 6 total − 2 reclaim − 1 named = 3 — which is exactly the shape row 11 exists to forbid: **a list is checkable element by element; a description plus a count is not**, and while these five were unnamed the authority chain ran THROUGH the artifact arm (b) is checking, which is the circularity arm (b) exists to avoid.)* The six: `a_stalled_majority_never_evicts_the_client_it_is_back_pressuring`, `a_client_that_hangs_up_while_the_in_flight_cap_pins_its_frame_is_reclaimed`, `a_client_that_hangs_up_while_a_full_log_pins_its_frame_is_reclaimed`, `a_waiting_client_survives_a_stall_only_by_keeping_alive`, `the_back_pressure_signal_is_trusted_for_exactly_the_budget_and_not_one_cycle_longer`, and `a_peer_flooding_non_advancing_acks_reports_no_work_and_cannot_own_the_leaders_cycle_rate`. *(Each verified present in BOTH `deploy/l3c/guard-registry.json` AND as a real `#[test]` fn before being written here — the names are checked against the mechanism, not transcribed from a reviewer's message.)* **All twelve are orchestrator-ratified at Step 4/4.6 rounds 2–4** (the same standing the DEBT-3 block carries). **(13–14) DISCHARGED at Step-4 round 4 — `bench/tests/l5_committed_baselines_untouched.rs`'s two sole-cover arms ARE now registered** (`every_committed_baseline_is_byte_untouched_by_the_l5_commit_slice`, `the_two_bases_the_next_sub_slice_recomposes_carry_their_recorded_figures`), in the registry and in `DESIGN_RATIFIED_MUST_SURVIVE`, with the later-ratification note recorded in `guard_registry.rs` so the authority chain is explicit. That file is the ONLY pin on `repl-ack-rt.json` and `session-tcp-repl-rt.json` (the L4.1b table predates both) and the only tripwire on the two baselines L5.2's D4 basis is composed from. *(Its other two arms — the `ci:`-invocation and doctored-candidate arms — are deliberately NOT sole-cover: `l41b_committed_baselines_untouched.rs` duplicates both, which is what "sole-cover" above is distinguishing.)* **★ CORRECTED at Step 3.5 — do NOT read "each keeps an executable oracle" as covering the monotonicity CLAUSE. ★** The Step-3 implementer MEASURED (deleted the clause, ran both suites, restored it) that `l41b_ack_validation.rs` stays 4/4 green and `l5_ack_contract.rs` stays 5/5 green WITHOUT `|| position < self.follower_durable`: the new DEBT-22 forward-only cursor is seeded at the JOIN position while `follower_durable` starts at 0, so `validated_boundary ≥ follower_durable` always holds and the cursor refuses every rewind before the monotonicity clause is reached. **The clause is SUBSUMED and therefore has no independent executable oracle.** It is KEPT anyway (rule 1b — a guard that became redundant is not one you may delete: it is O(1), it keeps a rewind attributable to monotonicity rather than to cursor geometry, and the subsumption depends entirely on the cursor's seeding, which a future change could alter). Two SHIPPED prose sites asserted the opposite and are corrected in this slice: the `guard-registry.json` hazard for `an_ack_that_rewinds_below_the_observed_durable_frontier_fails_the_link_closed` and `l41b_ack_validation.rs`'s module-header mutation table. **This is a rule-1 finding of exactly the kind the register exists to surface — a rationale that was true when written and became false when the code around it changed.** **`rewind_received_to`'s precondition is NOT touched** (row 7b: the proposed tightening was retracted and reverted — it is left exactly as L4 shipped it). **Rule 1b applies to the L4-semantics tests updated at Step 3.5 too:** four shipped tests asserted leader-local commit, which the rung supersedes by ratified design; each keeps its INTENT (a dead follower must not BREAK the leader — D17) and gains the L5 contract (accepted-and-bounded-but-not-answered, draining on rejoin), each is renamed where its name contradicted its new body, and each docstring names SPEC v1.21 §10 + the operator fork as the authority. **A ratified semantic change and an assertion adjusted to match output are different things, and the record must let a reader tell them apart.** |
| 12 | one TCP retransmit ≈ 200 ms (Linux `RTO_MIN`) — a term in L5.1's timeout derivation | `inference` | **UNVERIFIED** — carried forward to L5.1; must be verified (kernel source/docs or a $0 local loss-injection measurement) BEFORE any constant is ratified. Recorded here so the row exists before it is needed. |

## 4. What L5.0 measures + the gate basis

**L5.0 records NO new baseline and adds NO `just ci` line.** Its drift oracle is therefore
**structural + preservation**, in the shape L4.1b's AC10 established:

1. **Preservation (the co-equal drift oracle).** Every committed baseline is untouched and **every
   existing `just ci` drift verdict still passes byte-identically** — not by special-casing the
   single-node path, but by the row-3 arithmetic (quorum-of-one *is* leader-local commit). A pinned
   whole-file digest set over `bench/baselines/*.json` plus the real `ci:` gate invocations executed
   is the mechanism (AC7).
2. **The §5 forbidden-pattern trace — ★ RE-STATED AT ROUND 4 FROM MEASURED RELEASE ASM, because the
   original enumeration described a path the code no longer has, and this trace is HALF THIS SLICE'S DRIFT
   ORACLE. ★** *(The struck original: "the client path's ONLY per-cycle delta is the quorum computation over
   ≤N plain `u64` fields plus one `max`". Written at the L5 opening; three further deltas landed on the
   client path through review rounds 2–3, one of them a SYSCALL — and the original also put the quorum
   computation on the wrong path. An oracle that confirms a path the code does not have is the
   "check nothing is guarding" shape.)* The measured per-cycle delta on the **client COMMAND arm**, candidate
   vs HEAD `dbc233d`, aarch64 release, addresses resolved:
   - **(a) the `CommitBound` select** — `ldr` (the same unconditional load HEAD did) + `tst` + `csel`:
     **+2 ALU, 0 branches**;
   - **(b) `BackPressured` as a 4th `IngressActivity` variant** — the liveness dispatch got **−1** op
     (`cmp;b.eq;cmp;b.ne` → `cmp;b.gt;cbnz`), `work_count` **+1**;
   - **(c) `StalledAbortBudget::observe`** — one compare + one store, merged by LLVM into a single `str` to
     an already-hot line; the `Command` arm takes the reset branch;
   - **(d) ★ the ABORT-arm `fill_recv()` — a `read(2)` HEAD's `ingress_poll` did not take. ★** `ingress_poll`
     went from **1** `bl fill_recv` call site to **2**, and **the guard is the load-bearing part**: the second
     is reachable ONLY through `cmp w25, #0x3; b.ne` — i.e. only when `dispatch_command` returned
     `BackPressured`. It is therefore **unreachable on any measured path**, because `SessionTcpProbe::round_trip`
     is a strict `write_all` → `read_exact` **1-in-flight ping-pong**, so the in-flight FIFO never reaches
     `MAX_IN_FLIGHT` and the ABORT arm never fires while a baseline is being recorded.
   **Net ≈ +7 instructions and one store**, against a measured `session-tcp-rt` p99 of ~10 µs — order 2 ns,
   ~0.02%, four orders below D4's 2× and well under the D10 reproducibility bar. **Every §5 category is ZERO
   on the measured path**: clock reads 2 sites in BOTH binaries (the 1024 cadence + the Keepalive arm; the
   Command arm reaches neither), syscalls unchanged under the guard above, 0 allocations, 0 lock/CAS
   (the only barrier in `LeaderNode::run` is the pre-existing `stop.load(Acquire)`), 0 copies.
   **And the path distinction the original blurred:** `quorum_position` and `recompute_commit`'s two
   never-taken `RawVec::grow_one` call sites are on the leader's duty **CYCLE**, not the client **PATH** —
   `recompute_commit` runs before `session.service_cycle`. That is the same distinction `repl_node.rs` states
   for L4 ("the client PATH gains nothing per command; the duty CYCLE gains the two polls"). The ranked
   scratch is allocated ONCE at construction (Aeron's shape, `ConsensusModuleAgent.java:241`), never per
   cycle, and `l5_quorum_zero_alloc.rs` now asserts that over the REAL `LeaderNode::service_cycle` in a cold
   and a steady window.

**Forward (not this slice):** L5.2 `session-tcp-commit-rt`, D4 vs the RECOMPOSED
`session-tcp-repl-rt ⊕ repl-ack-rt` (register row 8) with the grid re-anchored to the repl-ack family
(the committed 50k session anchor cannot sustain a commit-gated 1-in-flight ping-pong whose ceiling
is ≈ 1/(loopback RTT + ack leg) ≈ 20–25k/s); L5.3 `session-tcp-quorum-rt`, D4 vs
`session-tcp-commit-rt`.

## 5. Acceptance criteria (for the Step-2 test writer — the FULL claim register is §3)

- **AC1 — THE COMMIT GATE (write FIRST; it must be RED against shipped code).** With a leader and one
  scripted follower link in-process, the client response for the command whose frame END is `P` is
  emitted **only after** an ack `≥ P` has been consumed. Shipped code responds immediately
  (leader-local commit), so this test is RED before the change — the existence proof that the gate is
  real and not a re-description of current behavior.
- **AC2 — `quorum_position` exhaustively.** Pure-function tests over configured n ∈ {1, 2, 3, 5}:
  ordering, duplicates, all-equal, the k-th-largest boundary cases, and **fewer-than-k positions ⇒ 0**.
  Zero allocation on the computation path (the ranked scratch is caller-owned).
- **AC3 — FIXED-k / the register row-2 defect (the mutation oracle).** Configured n=3: kill ONE
  follower ⇒ commit CONTINUES on the survivor majority. Configured n=3: kill BOTH ⇒ commit **STALLS**
  (must NOT advance to the leader's own append position). Configured n=2: kill the follower ⇒ commit
  **STALLS**. A mutation to dynamic-k must turn these RED.
- **AC4 — monotone watermark + regression reported-never-applied.** A scripted schedule that lowers
  the quorum estimate (a member excluded) leaves `commit` unchanged and increments the backtrack
  observation exactly once per distinct backtrack.
- **AC5 — the ack contract, fail-closed + mutation-proven.** A mid-frame, regressing, beyond-`sent`,
  or non-zero-term ack ⇒ the link fails closed, never a skip. The boundary check is the O(1)-amortized
  cursor (register row 7); a test must pin that it accepts a legitimate multi-frame advance and
  refuses a position one byte off a boundary. (Follows the shipped `l41b_ack_validation.rs` pattern.)
- **AC6 — determinism, unchanged.** Byte-identical leader/follower state at the ack boundary with
  **two** followers; both replay oracles still reproduce their live state; the apply path is proven
  unchanged (§2.8).
- **AC7 — PRESERVATION (the co-equal drift oracle).** Every committed baseline file is byte-identical
  (pinned digests) and the real `ci:` gate invocations execute and pass — the row-3 claim, made
  executable.
- **AC8 — D17 bend-not-break.** Under a stalled majority: pending grows, ingress ABORT/redelivers, TCP
  back-pressures the client, memory stays bounded, **no ACCEPTED command is lost**, and on rejoin the
  backlog drains to full conservation (§2.2). A break is a BLOCKER, not a NOTE.
- **AC9 — conservation at drain.** offered == appended == applied == responded, each exactly once, and
  `commit == append == applied` at quiesce.

## 6. Build order

1. **Step 2 (test writer)** authors AC1–AC9 from THIS DOC ONLY. AC1 and AC3 must be RED against
   shipped code; AC7 must pass before and after.
2. **Step 1.5** coverage + conformance + **cross-invariant consistency** (the check that caught
   register row 2's defect in the consult memo — re-run it against the tests themselves).
3. **Step 3 (implementer)**: `quorum_position` + threshold (pure, zero-alloc, caller-owned scratch);
   `LeaderNode` over N links with a construction-time ranked scratch; the monotone watermark +
   backtrack observation; `SessionNode::service_cycle(commit_limit)` threading the bound (standalone
   `SessionNode` passes its own `append_position` — byte-identical L3.1a/L3.1b behavior); the
   per-link `validated_boundary` cursor. ~~`rewind_received_to`'s precondition tightened to
   `applied_position ≤ boundary ≤ append_position`~~ — **STRUCK at Step 3.5; see claim-register row 7b.**
   The tightening forbids the shipped L4 reconnect contract (a re-JOIN below the applied frontier is
   safe and intended); it was reverted, and the rewind precondition is deferred to L7 with truncation.
4. **Steps 4 / 4.5 / 4.6 / 4.7** in parallel; **Step 5** iterate to zero on one round; **Step 5.5**
   wiring audit; **Step 6** `just ci` + the signed commit that also updates the PLAN ▶ block.
