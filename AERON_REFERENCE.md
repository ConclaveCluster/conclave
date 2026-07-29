# AERON_REFERENCE.md — Standing on the Shoulders of Giants

> **What this is.** A comprehensive architectural study of **Aeron** (the reference
> implementation of Conclave's problem domain — a replicated deterministic
> state-machine over a totally-ordered log), read from the actual source at
> `../aeron/` (Java, v1.53, ~530K lines) and mapped onto **Conclave's** OPEN
> decision points and ladder rungs. It is the canonical reference the
> `aeron-distributed-architect` agent (and any human) consults at a decision point.
>
> **How it was built.** Five parallel deep-dives (Fable model), one per subsystem,
> each instructed to cite `../aeron/<path>:line` for every claim (no
> paraphrase-from-memory), and to run every pattern through the **three lenses**
> below. Assembled 2026-07-10, after S0.4 (the S0 hardware floors are complete).
>
> **The three lenses** (applied to every borrowed Aeron pattern):
> 1. **D1 — Rust, no GC.** Aeron is Java/C++ and much of its machinery *fights the
>    GC* (off-heap `UnsafeBuffer`, object reuse, flyweight-reuse plumbing). Rust's
>    no-GC + deterministic drop + borrow-checked single-writer give much of that
>    **for free** — so some Aeron complexity is GC-tax to DROP, and some is
>    fundamental mechanical sympathy to KEEP. Each pattern says which.
> 2. **D11 — cloud/container-native.** Aeron's headline numbers use kernel-bypass
>    (Premium/DPDK), UDP multicast, and dedicated NICs — all **ruled out** for
>    Conclave's product runtime. So Aeron's *transport delivery mechanism* is often
>    the part we cannot copy; its *log, cluster, and durability* designs are far
>    more portable. Each pattern separates "the design idea" from "the
>    kernel-bypass/multicast delivery."
> 3. **Measure-first (D2).** Aeron's design is the strongest possible *prior*, but
>    it is still a prior. Every borrowed pattern is a **HYPOTHESIS the drift gate
>    must re-earn per layer** — never assumed. Each pattern names the measurement
>    that would confirm or refute it. This is the exact discipline separating this
>    rebuild from the legacy system; Aeron does not get to override it.
>
> **The competitive-latency reference** (the published Aeron-on-AWS numbers, banked
> for the L3/L5 forks): **Transport p99.9 ≈ 43 µs**, **Cluster p99.9 ≈ 158 µs**, both
> @ 1M msg/s, 3-node — but **kernel-bypass Premium**. Because D11 declines kernel
> bypass, the *fair* Conclave target is **standard-Aeron-class** (the plain-socket
> Java/C driver these sections describe), and SPEC §11 already disclaims beating a
> tuned C driver. The one measurement that turns "are we competitive?" from a guess
> into a number is the **L4 two-box cross-node RTT floor** (already a hard
> prerequisite in PLAN).

---

## Executive summary — the seven load-bearing ideas

1. **The log IS everything.** In Aeron the memory-mapped log is simultaneously the
   IPC buffer, the wire format, the replication stream, the retransmit buffer, and
   the durable store. Sends transmit directly from it; receives rebuild into it at
   the frame's own self-declared position; retransmit is a re-read; replication is
   the same publication fanned out; durability is a recorder tailing it. *No message
   queues, no reorder buffers, no unacked-lists exist anywhere.* This single unifying
   choice is the source of most of Aeron's performance and most of what Conclave
   should copy.

2. **The frame's length word is the entire synchronization protocol.** A three-state
   latch — `0` empty / `<0` claimed / `>0` committed — written last with release
   semantics, read with acquire. It costs the one store the ring needed anyway. The
   tail counter is only a reservation/progress signal, never the consumer's truth.

3. **Single-writer everywhere turns atomics into plain release stores.** Aeron
   enforces it by convention + Javadoc and ships both a single-writer and a
   multi-writer appender so exclusivity is an *API choice*. **Rust's `&mut` makes
   the same guarantee a compile-time proof** — Conclave gets Aeron's hardest,
   most-load-bearing discipline for free. This is the split-path hypothesis in
   Aeron's own code.

4. **If it affects state it is a log entry; if it is only liveness it must not be.**
   Commands, timer *expiries*, session open/close, term changes, and snapshot
   triggers are replicated entries applied at identical log positions on every
   replica; keep-alives and heartbeats stay leader-local. Time enters the system
   only as a stamped field in the log — no wall-clock on the apply path, ever. This
   is Conclave's determinism spine, already solved.

5. **Commit is a durability quorum enforced by bounded reads.** Followers ack a
   single monotone *recorded* position (not entries); commit = the k-th largest of
   those (`n/2+1`); nothing — consensus or service — can physically read past the
   commit-position counter. Per-follower replication state collapses to one `long`.

6. **Aeron does not fsync on the commit path by default — anywhere.** `fileSyncLevel`
   defaults to 0 for archive data, catalog, cluster recording-log, and even the Raft
   vote. Durability is quorum-replicated page cache. This is a direct, code-grounded
   **endorsement of Conclave's Branch B (replication-as-durability)**, and it reveals
   that Branch A vs Branch B is *one architecture with one knob* — the ack unit is a
   durable-position watermark the consensus protocol consumes opaquely, so moving the
   fsync barrier changes only what "recorded" means, nothing else.

7. **Thread topology is configuration, not architecture.** Every duty is a composable
   `doWork() -> workCount` unit with an *injected* idle strategy; DEDICATED / SHARED /
   INVOKER are launch-time configs of the same code. Notably Aeron's shipped **default
   idle strategy is backoff, not busy-spin** — busy-spin is an opt-in profile for
   dedicated cores. This directly resolves the D11 CFS-quota tension: default to
   bounded backoff, keep spin available, and let the drift gate decide per deployment.

---

## Decision-point index — open this doc at these anchors

| Conclave decision / rung | Aeron sections to read | The headline Aeron gives you |
|---|---|---|
| **L1** framing/encode through one ring | Log-Buffer §1.3–1.4, §3; Concurrency §1.5–1.6, §3(D6) | Length-word commit latch; 32-byte-aligned self-locating frames; `zerocopy`-style flyweight layout with a version+length header from day one |
| **L2** single-node log append+apply+respond | Log-Buffer §1.1–1.2, §1.6; Cluster §1.1; Concurrency §1.6 | mmap term-partition log; `controlledPoll` = the apply loop; positions as monotonic u64; counters region |
| **D5 / L3** client↔node transport | Driver §1.2, §2, §3; Concurrency §1.3 | The CnC shape (mmap command ring + mapped log + position counters) — direct lineage of the S0.4 shm floor |
| **D6** command / state-machine API | Concurrency §1.5, §3; Log-Buffer §1.3 | Flyweight discipline (offsets, in-place, documented bit layout) minus the reuse plumbing → `zerocopy`; SBE only when a public evolving protocol exists |
| **L4** replication to one follower | Cluster §1.2–1.3; Driver §1.3–1.6, §3; Archive §1.3, §1.7 | Replication is a *stream*, not an RPC; followers ack one recorded position; TCP is the D9 null hypothesis to measure first; MDC unicast is the multicast-free variant if UDP is justified |
| **L5** majority-commit consensus / **D8** | Cluster §1.3, §2, §3; Archive §1.3 | **D8 RESOLVED (SPEC v1.21, 2026-07-27; SPEC §8 D8 is the authority): a FRESH Aeron-lineage integrated build** — informed by the ~90%-not-Raft data-plane argument + commit-as-top-k-of-durable-positions (the L4.1b-measured data plane made library-owned replication structurally excluded; refutation condition recorded in the row). Still OPEN, for **L7**: election/canvass/vote, truncation triggers, commit dissemination on a SEPARATE consensus channel — read Cluster §1.3–1.4 there |
| **L6 / D7** durability / fsync policy | **Archive (all)**; Cluster §1.2 | **Aeron defaults to no-fsync (Branch B).** D7 is a sync-level knob on a durable-position watermark, not an architectural fork; group commit is structural (per ≤1 MiB block) |
| **L7** election | Cluster §1.4 | Pre-vote canvass + up-to-date check; fsync candidate term before voting; quorum-no-negatives ballot; new leader opens the term only after a quorum durably holds its full log |
| **L8** snapshot / truncation / recovery | Archive §1.5–1.7; Cluster §1.4, §1.7 | Snapshot = a recording at an all-services-ACKed position; recovery = load snapshot + replay through the *live* apply path; catch-up = replicate → replay → live-merge; recovery gets its own floor |
| **L9** timers & sessions through the log | Cluster §1.5–1.6 | Timers fire as log appends (leader-only poll, backpressure-safe); sessions are replicated state; keep-alives are not — copy this pattern wholesale |
| **Idle strategy (cross-cutting, D11)** | Concurrency §2 (idle tension) | Default bounded-backoff; injectable per duty; spin available; measure both quota regimes on the rig |
| **Split-path hypothesis (cross-cutting)** | Driver §1.1, §3; Concurrency §3 | Partition by *duty* with single-writer ownership; cross boundaries only via SPSC rings + atomic positions + seqlocks; thread mapping is config |

---

## How to use this document

- **At a decision point**, spawn the `aeron-distributed-architect` agent (Fable model)
  or read the mapped sections above. Every Aeron claim carries a `../aeron/…:line`
  cite — verify it against the source before you lean on it (the source is v1.53; a
  cite is a starting coordinate, not a guarantee the line is unchanged).
- **Every recommendation here is a HYPOTHESIS, not a decision.** A real decision is a
  versioned §8 revision the operator ratifies, backed by a drift-gate measurement.
  This doc tells you what the giant did and what to measure; the number decides.
- **When a §8 decision lands**, record — here and in the architect's memory dir — what
  Aeron lesson informed it and how the measurement came out, so this becomes a living
  record of where Conclave followed the giant and where the numbers said diverge.

---
## The Concurrency, Agent-Model & Encoding Core

Aeron v1.53 source at `../aeron`. Where a primitive lives in Agrona (a Maven dependency, not vendored), it is flagged **[Agrona]** and cited via its in-tree usage; the contract description is precise but implementation line numbers are not in this tree.

### 1. How Aeron does it

#### 1.1 The Agent / AgentRunner / IdleStrategy duty-cycle model

Every active thread in Aeron is one **Agent**: an object with `int doWork()` (returns a work count), `onStart()`, `onClose()`, and `roleName()` **[Agrona: `org.agrona.concurrent.Agent`]**. The in-tree implementations are the whole system: `DriverConductor` (aeron-driver/src/main/java/io/aeron/driver/DriverConductor.java:164), `Sender` (aeron-driver/src/main/java/io/aeron/driver/Sender.java:60), `Receiver` (aeron-driver/src/main/java/io/aeron/driver/Receiver.java:43), `ClientConductor` (aeron-client/src/main/java/io/aeron/ClientConductor.java:69), `ConsensusModuleAgent` (aeron-cluster/src/main/java/io/aeron/cluster/ConsensusModuleAgent.java:121), `ClusteredServiceAgent` (aeron-cluster/src/main/java/io/aeron/cluster/service/ClusteredServiceAgent.java:123), archive `SessionWorker` (aeron-archive/src/main/java/io/aeron/archive/SessionWorker.java:30).

An **AgentRunner** **[Agrona]** owns one agent on one thread and runs the canonical loop — `workCount = agent.doWork(); idleStrategy.idle(workCount);` — forever, with exceptions routed to an error handler plus an error *counter*, never killing the loop (`AgentTerminationException` is the sanctioned clean exit, rethrown at ConsensusModuleAgent.java:424-427). Construction is always `new AgentRunner(idleStrategy, errorHandler, errorCounter, agent)` (aeron-driver/src/main/java/io/aeron/driver/MediaDriver.java:279-287); start is `AgentRunner.startOnThread(runner, threadFactory)` (MediaDriver.java:370-392).

The decisive design move: **thread topology is deployment configuration, not architecture**. MediaDriver.java:220-293 switches on `ThreadingMode`:
- **DEDICATED** — conductor, sender, receiver each get their own AgentRunner/thread (MediaDriver.java:276-292);
- **SHARED_NETWORK** — sender + receiver composed onto one thread via `NamedCompositeAgent` (MediaDriver.java:255-273);
- **SHARED** — all agents on one thread (MediaDriver.java:238-253);
- **INVOKER** — no thread at all: an `AgentInvoker` lets the *caller* pump the duty cycle from its own loop (MediaDriver.java:222-235).

The same agent objects, unchanged, run in all four modes; a `CompositeAgent` is just an agent whose `doWork()` sums its children's.

**IdleStrategy** **[Agrona]** is the contract `idle(workCount)`: if `workCount > 0`, reset; else escalate through back-off states. The ladder (all Agrona, cited by in-tree usage):
- `NoOpIdleStrategy` — do nothing (hottest; sender/receiver in the low-latency profile, aeron-samples/src/main/java/io/aeron/samples/LowLatencyMediaDriver.java:47-48);
- `BusySpinIdleStrategy` — spin with a CPU pause hint (LowLatencyMediaDriver.java:46; benches, aeron-samples/src/main/java/io/aeron/samples/Ping.java:63);
- `YieldingIdleStrategy` — `Thread.yield()` per idle call;
- `BackoffIdleStrategy(maxSpins, maxYields, minParkNs, maxParkNs)` — spin, then yield, then `parkNanos` doubling from min to max; e.g. `new BackoffIdleStrategy(1, 1, 1000, 1000)` at aeron-samples/src/main/java/io/aeron/samples/EmbeddedPingPong.java:77;
- `SleepingIdleStrategy` / `SleepingMillisIdleStrategy` — fixed-period park.

Two defaults matter enormously: **the driver's default is `BackoffIdleStrategy`, not busy-spin** (aeron-driver/src/main/java/io/aeron/driver/Configuration.java:482), and the client conductor defaults to a 16 ms sleeper (aeron-client/src/main/java/io/aeron/Aeron.java:920,1217) because it is pure management path. Busy-spin is an opt-in profile. There is also `ControllableIdleStrategy` — the strategy is *switched at runtime via a shared-memory counter* (Configuration.java:507-509; factory switch at Configuration.java:2098-2115; `SetControllableIdleStrategy` sample).

**Duty cycles in action.** `DriverConductor.doWork()` (DriverConductor.java:295-307) is four polls: timers, client commands, internal command queue, stream-position tracking. `Sender.doWork()` (Sender.java:115-151) shows *ratio scheduling inside one duty cycle*: it sends data every cycle but polls control messages only when nothing was sent, every `dutyCycleRatio` cycles, on deadline, or after a short send (Sender.java:133-142) — hot work gets priority by construction. `ConsensusModuleAgent.doWork()` (ConsensusModuleAgent.java:390-444) runs a deadline-gated 10 ms "slow tick" for housekeeping (`SLOW_TICK_INTERVAL_NS`, line 123), then polls consensus, then election work or normal consensus work — the whole consensus module is one single-threaded event loop. Strikingly, `ConsensusModuleAgent` *implements IdleStrategy itself* (ConsensusModuleAgent.java:486-519): whenever an internal loop must wait, its `idle()` keeps invoking the embedded Aeron client and polling archive events, so waiting never deadlocks the things being waited on.

The duty cycle is also **self-measuring**: every agent updates a `DutyCycleTracker` at cycle start (Sender.java:119; DriverConductor.java:211,232), surfacing max-cycle-time and threshold-exceeded *counters* (imports at aeron-driver/src/main/java/io/aeron/driver/status/SystemCounterDescriptor.java:31-33) — the event loop's own tail is an observable.

#### 1.2 The single-writer principle

The phrase never appears in-tree; the *structure* is everywhere. Every mutable data structure has exactly one writing agent, and cross-agent mutation is done by messaging the owner:
- The conductor never touches the sender's state; it offers a closure into the sender's queue via `SenderProxy` (aeron-driver/src/main/java/io/aeron/driver/SenderProxy.java:28-60), and the sender executes it inside its own `doWork()` (Sender.java:122-127). Because the conductor is the *only* producer, the queue is a `OneToOneConcurrentArrayQueue` (Sender.java:68) — the single-writer guarantee is cashed in for a cheaper queue.
- Client commands from *many* client threads converge on the conductor through exactly one many-writer structure — the `ManyToOneRingBuffer` (§1.3); past that point everything is single-threaded, so `nextSessionId++` is a plain unsynchronized increment (DriverConductor.java:175,1150).
- `ExclusivePublication` documents the contract at the API edge: "Instances are NOT threadsafe for offer and tryClaim" (aeron-client/src/main/java/io/aeron/ExclusivePublication.java:108) and is *faster* than the concurrent `Publication` for exactly that reason (ExclusivePublication.java:103-104) — single-writer term appending needs no CAS on the tail.

The supporting discipline is **false-sharing padding**: `Sender` inherits `SenderLhsPadding` (64 pad bytes) → `SenderHotFields` → `SenderRhsPadding` (64 more) so its hot fields own their cache lines (Sender.java:32-54); `ExclusivePublication` does the same with inline pad bytes (ExclusivePublication.java:33-54,114-117).

Why: no lock, no CAS, no contention on the hot path; one core owns each line; batching falls out naturally. Note the enforcement mechanism in Java is *convention plus Javadoc* — the language cannot prove it.

#### 1.3 Off-heap ring buffers for handoff — the CnC channel

Client↔driver communication is one mapped file, `cnc.dat`, layout documented at aeron-client/src/main/java/io/aeron/CncFileDescriptor.java:31-77: metadata | to-driver buffer | to-clients buffer | counters metadata | counters values | error log. The version field is written volatile *last* as the readiness barrier (`signalCncReady`, CncFileDescriptor.java:322-325).

**to-driver** is a `ManyToOneRingBuffer` **[Agrona]** constructed over the mapped region at MediaDriver.java:4476. Contract: power-of-2 data region plus a trailer holding the tail counter, head (consumer) counter, a correlation-id counter, and a consumer-heartbeat timestamp. A record is 4-byte length + 4-byte type id + payload, 8-byte aligned. Producers CAS the tail to claim space, write the payload, then release-store the positive length to commit (readers treat non-positive length as not-ready; wrap gaps become padding records). The zero-copy write path is `tryClaim`/`commit`, used verbatim by the client: claim, wrap a flyweight over the ring's buffer at the returned index, set fields, commit (aeron-client/src/main/java/io/aeron/DriverProxy.java:84-99).

The extra machinery is instructive:
- **Back-pressure** — `tryClaim` returns negative when full and the client fails fast (DriverProxy.java:86-89); admin operations may fail, data operations never block on admin.
- **Liveness** — the driver stamps `consumerHeartbeatTime` every timer round (DriverConductor.java:1158) and nulls it on close (DriverConductor.java:279); clients read it to detect a dead driver (DriverProxy.java:69-72).
- **Dead-writer recovery** — if the consumer position stalls while the producer position is ahead for longer than the liveness timeout, the conductor calls `unblock()`, which patches an abandoned in-progress claim into padding, counted by `UNBLOCKED_COMMANDS` (DriverConductor.java:1169-1188). A crashed client cannot wedge the shared channel.
- **Shared ID authority** — correlation ids come from the ring buffer's own trailer counter, `nextCorrelationId()` (DriverProxy.java:83): all clients draw from one atomic sequence in the shared file.

**to-clients** is deliberately *not* a ring buffer: a `BroadcastTransmitter` **[Agrona]** (aeron-driver/src/main/java/io/aeron/driver/ClientProxy.java:36,50-52; `transmit(...)` calls at 74-158). One-to-many, **no back-pressure by design**: the transmitter overwrites; a slow receiver *loses* messages and detects the lap via sequence validation. Clients wrap the receiver in a `CopyBroadcastReceiver` that copies each message into a private scratch buffer to eliminate tearing (Aeron.java:1243-1245). Rationale: one dead client must never be able to stall the driver's event channel to everyone else — the loss/timeout path handles it instead.

**Driver-internal handoff**: conductor→sender/receiver via `OneToOneConcurrentArrayQueue<Runnable>` closures (allocation is fine — admin path); sender/receiver→conductor via a `ManyToOneConcurrentLinkedQueue` (DriverConductor.java:190). Allocation discipline is *per-path*, not absolute.

#### 1.4 Atomic counters & status indicators

All observability and much of the control plane is **shared-memory counters** in the cnc file's two counter regions (accessors at CncFileDescriptor.java:222-233). The `CountersManager` **[Agrona]** contract: a *metadata* buffer of records (type id, 112-byte structured key, label, reuse state) and a *values* buffer where each 8-byte counter value sits in its own cache-line-padded slot (2×64 B in current Agrona) so writers never false-share.
- **System counters**: the `SystemCounterDescriptor` enum (SystemCounterDescriptor.java:76+) — bytes sent, NAKs, retransmits, short sends, errors, max cycle times, unblocked commands…
- **Per-stream positions**: `SenderPos` ("snd-pos", aeron-driver/src/main/java/io/aeron/driver/status/SenderPos.java:28-39, allocated as an `UnsafeBufferPosition`), plus `SenderLimit`, `ReceiverPos`, `ReceiverHwm`, `PublisherPos`, `PublisherLimit`, `SubscriberPos` (directory listing of aeron-driver/.../driver/status/).
- **Structured keys** make counters machine-readable: `RecordingPos` documents its key layout (recording id, session id, source identity, archive id) as a bit diagram (aeron-archive/src/main/java/io/aeron/archive/status/RecordingPos.java:33-50).
- **Counters as control surfaces**, not just gauges: the publisher reads its flow-control limit from a `ReadablePosition` counter written by the conductor (aeron-client/src/main/java/io/aeron/Publication.java:99,387-394); `ControllableIdleStrategy` is switched through a counter; client liveness is a heartbeat-timestamp counter (`ClientHeartbeatTimestamp`).

Because it's all one mapped file, any external process (the `AeronStat` sample) can attach read-only and watch a live driver **without adding any work to any duty cycle**.

#### 1.5 Message encoding — hand flyweights and SBE

**Hand-written flyweights** carry the CnC control protocol. `CorrelatedMessageFlyweight` (aeron-client/src/main/java/io/aeron/command/CorrelatedMessageFlyweight.java:24-117) is the template: an ASCII-art bit layout in the Javadoc, a `wrap(buffer, offset)` method, and getters/setters that are direct absolute-offset buffer reads/writes (`buffer.getLong(offset + CORRELATION_ID_FIELD_OFFSET)`). `PublicationMessageFlyweight` extends it with a stream-id int and a length-prefixed variable ASCII channel (aeron-client/src/main/java/io/aeron/command/PublicationMessageFlyweight.java:25-140). No object per message ever exists — `DriverProxy` allocates **one instance of each flyweight for the life of the client** and re-wraps it per message (DriverProxy.java:35-47). Zero copy, zero allocation, versioned only coarsely by the file-level `CNC_VERSION`.

**SBE (Simple Binary Encoding)** carries the archive and cluster public protocols, defined as XML schemas: aeron-cluster/src/main/resources/cluster/aeron-cluster-codecs.xml (schema id 111, version 16, littleEndian — lines 2-8) plus aeron-archive/src/main/resources/archive/aeron-archive-codecs.xml. Every message begins with the `messageHeader` composite — `blockLength / templateId / schemaId / version`, four uint16s (aeron-cluster-codecs.xml:10-15) — which is what makes the format *versioned and extensible*: fixed "block" fields can be appended in later versions (fields carry `sinceVersion`, e.g. `SessionEvent.version` id=6 `sinceVersion="6"`), and old decoders skip unknown tails via `blockLength`. The hot-path message is `SessionMessageHeader` — just three int64s (leadershipTermId, clusterSessionId, timestamp) prefixing every application payload in and out of the cluster (aeron-cluster-codecs.xml:132-138). Generated codecs are themselves flyweights, held once and reused (`SessionMessageHeaderEncoder` as a field, ClusteredServiceAgent.java:157).

**Contrast**: hand flyweights = no codegen, total layout control, fine for a tiny frozen intra-process command set; SBE = schema-as-contract, generated codecs in multiple languages, principled per-message evolution — used exactly where third parties and rolling upgrades live. Both are the same runtime idea: *fields are offsets into a buffer, never objects*. (The UDP frame headers are flyweights too — `DataHeaderFlyweight`, used at DriverConductor.java:158,212.)

#### 1.6 Positions as monotonic longs

Aeron never passes raw buffer offsets between components. A stream position is a monotonic 64-bit value: `position = (termCount << positionBitsToShift) + termOffset` (aeron-client/src/main/java/io/aeron/logbuffer/LogBufferDescriptor.java:778-783), mapped back to one of the three rotating term buffers by `indexByPosition` (LogBufferDescriptor.java:764-766). Term length is a power of two, so conversion is shift/mask — the abstraction costs nothing.

Everything composes on position arithmetic: `offer()` returns the new position or a *negative reason code* (`NOT_CONNECTED = -1`, `BACK_PRESSURED = -2`, `ADMIN_ACTION = -3`, `MAX_POSITION_EXCEEDED = -5` — Publication.java:57-82); flow control is `position < positionLimit` where the limit is a counter written by another process (Publication.java:99,387-394); sender, receiver, subscribers, archive recordings (`RecordingPos`), and the cluster's commit point ("Cluster commit-pos:" counter, aeron-cluster/src/main/java/io/aeron/cluster/ConsensusModule.java:1957) all publish progress in the *same coordinate system*. Recovery, replay, catch-up, and back-pressure are all "compare two longs."

### 2. Three-lens reconciliation

#### The D1 GC-tax audit — what Rust gets free vs. what we must keep

| Aeron mechanism | Verdict | Why |
|---|---|---|
| Flyweight *object reuse* (one instance per proxy, re-wrapped forever — DriverProxy.java:35-47) | **GC-avoidance — unnecessary in Rust** | The reuse exists because a Java view object is a heap allocation. A Rust view struct over `&[u8]`/`&mut [u8]` is a stack value with zero drop cost — construct one per message freely. |
| Flyweight *layout discipline* (explicit offsets, documented bit layouts, in-place field access) | **Fundamental — keep** | Copy avoidance and wire-format control, orthogonal to GC. |
| `UnsafeBuffer` off-heap access **[Agrona]** | **Mostly GC-avoidance** | Exists to escape the managed heap and elide bounds checks. Rust slices over our mmap floor already are "off-heap"; the residual question is bounds-check cost — a measurement, not an architecture. |
| Command handoff as heap-allocated `Runnable` closures (SenderProxy.java:44-88) | **GC-tolerated admin-path idiom — improve on it** | Even Aeron only allows this off the data path. In Rust a bounded SPSC ring of a plain `enum Command` gives allocation-free handoff naturally. |
| Padding classes / inline pad bytes (Sender.java:32-54; ExclusivePublication.java:114-117) | **Fundamental — keep** | False sharing is hardware, not JVM. Rust: `#[repr(align(128))]` / `crossbeam_utils::CachePadded`; our rtrb/shm floors already do this. |
| Single-writer by convention + Javadoc (ExclusivePublication.java:108) | **Fundamental — and Rust upgrades it** | The principle is mechanical sympathy; the *enforcement* in Java is discipline. `&mut` makes exactly-one-writer a compile-time proof. The single largest "Rust makes Aeron's premise free" item. |
| `CachedNanoClock` — read the clock once per duty cycle, share the cached value (DriverConductor.java:166,206; 1 ms update interval) | **Fundamental — keep (syscall batching)** | Not GC-related; it's "no syscall a batch avoids." But see determinism below: cached or not, wall clock stays *off* the apply path. |
| Counters in shared memory | **Fundamental — keep** | Observability with zero hot-path work and zero heap. |
| Agent/duty-cycle/idle model | **Fundamental — keep** | Thread topology, scheduling, and back-off are hardware/OS concerns, untouched by GC. |
| SBE codegen | **Fundamental idea; tooling choice open** | Zero-copy versioned encoding matters in any language; SBE's Rust generator vs. a Rust-native crate is a D9 evaluation (§3). |

#### The D11 idle-strategy tension — spin vs. park under a CFS quota

Aeron's own defaults already answer this more conservatively than its reputation suggests: **the shipped default is `BackoffIdleStrategy`** (Configuration.java:482); `NoOp`/`BusySpin` live in an opt-in low-latency profile (LowLatencyMediaDriver.java:46-48) that presumes dedicated, isolated cores. Under a container CFS quota, a busy-spinning duty cycle consumes quota while doing nothing, gets throttled at the period boundary, and the *tail explodes* (throttle stalls are ~ms-to-100 ms — precisely what our cloud reviewer flagged at the shm floor). A parking strategy (`parkNanos` → futex wait) yields quota back and keeps the throttler away, at the price of ~µs-scale wakeup latency, which `BackoffIdleStrategy` bounds via its max-park parameter.

What Conclave should do (as a D2 hypothesis, gate-verified):
1. **Default to a bounded backoff strategy** (short spin → yield → park doubling to a low max), because the D11 product target is an unprivileged managed container where busy-spin is self-harm.
2. **Make the idle strategy an injected trait/enum on every duty cycle**, never hard-coded — Aeron's per-agent-configurable strategies (Configuration.java:512-572) and runtime-switchable `ControllableIdleStrategy` (counter-driven, Configuration.java:507-509,2098) are the template. Spin remains *available* for deployments that pin dedicated vCPUs.
3. **Measure both regimes**: the D10 rig (c7g.xlarge, unthrottled) gives the spin floor; a cgroup-quota'd run (`cpu.max` at 50–80% of a core) gives the cloud-realistic tail. The drift gate arbitrates; the expected result — spin wins unquotaed, backoff wins quotaed by a huge tail margin — becomes the recorded §8 rationale rather than folklore.

#### Measure-first (D2) and determinism lenses

- Every row above is a hypothesis with a cheap experiment: flyweight-vs-serialize round-trip in the L1 framing bench; SPSC-enum-ring handoff cost (we have the ring floor baseline); counter-write cost (one release store — should be invisible); idle-strategy tail curves per regime.
- **Determinism**: Aeron Cluster solves our exact no-wall-clock-on-apply problem the way Conclave must — *time enters the system only as a logged field*. The leader stamps `timestamp` into `SessionMessageHeader` (aeron-cluster-codecs.xml:132-138); services derive "now" from the log, so every replica computes identical state. Positions-as-monotonic-longs is likewise determinism-friendly: replicated progress is a totally ordered scalar, trivially comparable and replayable.

### 3. Conclave mapping

**D6 — command/log-entry encoding, ranked:**
1. **Flyweight-style explicit layout via the `zerocopy` crate** (derive `FromBytes`/`IntoBytes`/`KnownLayout` on `#[repr(C)]` structs). Aeron lineage: the `command/*Flyweight` discipline — explicit offsets, in-place access — minus the reuse machinery Rust doesn't need. Rust shape: e.g. `struct SessionMessageHeader { leadership_term_id: u64, session_id: u64, timestamp: u64 }` viewed directly over the log buffer, with a version+length frame header in front (SBE's `messageHeader` lesson) from day one. D9-compliant: `zerocopy` is a hardened, widely deployed standard (Fuchsia/Android), not a hand-roll. Drift hypothesis: ~0 — field access compiles to the same loads/stores as raw offset math; verify in the L1 framing bench.
2. **SBE proper (XML schema + sbe-tool's Rust generator)** — adopt *when* a public, evolving, multi-language client protocol exists (a later slice). Its per-message `blockLength/templateId/schemaId/version` header (aeron-cluster-codecs.xml:10-15) is the gold standard for rolling-upgrade compatibility; the Rust generator exists but is less battle-tested than the Java one — a D9 evaluation with numbers when that slice arrives, not now.
3. **`rkyv`** — only if snapshot slices need zero-copy *object graphs* (maps, vectors) rather than flat records; it adds relative-pointer machinery flat commands don't need. Not for the log-entry hot path.
4. **Serde-family (`bincode`/`postcard`)** — serialize-and-copy; fails "no copy a borrow avoids" for the hot path. Management/config plane only.

Regardless of choice: keep Aeron's habit of *documenting the byte layout as a bit diagram next to the code* (CorrelatedMessageFlyweight.java:26-37) — the layout is the contract, and replay of old logs is the acceptance test for versioning.

**The idle-strategy decision** — as in §2: injectable strategy per duty cycle, bounded-backoff default (D11), spin available and *measured* under both quota regimes; consider the counter-driven runtime switch once a counters file exists.

**The split-path hypothesis** — Aeron is the split-path materialized and validated at scale: a conductor (management: allocation permitted, many-to-one ring inbound, timers) strictly separated from sender/receiver/publication (hot: zero-alloc, single-writer, position-driven), communicating only through owned queues and counters. The deeper, more transferable lesson is the **ThreadingMode spectrum** (MediaDriver.java:220-293): because every duty is a composable `doWork() -> workCount` unit, DEDICATED/SHARED/INVOKER are launch-time configs of the *same code*. Conclave should shape its L2+ duties (ingress poll, log append, apply, egress) as exactly such units — then "how many threads, which duties share one" stays a per-deployment measured choice, which is precisely the split-path-as-hypothesis posture the drift gate demands. Also carry: per-agent error counters instead of loop-killing panics, and duty-cycle self-timing (`DutyCycleTracker`) so the event loop's own stalls are first-class observables.

**Counters & positions** — adopt a Conclave counters region in the existing mmap floor: `ingress-pos`, `append-pos`, `commit-pos`, `applied-pos`, `durable-pos`, plus error/stall counters — each a cache-line-padded u64 with single-writer ownership, readable by an external stat tool with zero apply-path cost. Express *all* replicated progress as monotonic u64 log positions from L2 onward (Aeron's `computePosition` composability, LogBufferDescriptor.java:778-783); flow control, catch-up, and snapshot points then reduce to comparisons of longs. Drift hypothesis: nil (release store per update); verify once at L2.

### 4. Top lessons

1. **Single-writer is Aeron's entire premise, enforced there by convention — Rust's `&mut` turns the same principle into a compile-time proof, so Conclave gets Aeron's hardest discipline for free and should structure every queue/counter/log segment around exactly-one-owner.**
2. **A large share of Aeron's celebrated machinery (flyweight reuse, UnsafeBuffer, object pooling) is GC-tax refund, not mechanical sympathy — copy the layouts, the padding, the batching, and the ownership; skip the reuse plumbing.**
3. **Thread topology is configuration, not architecture: composable `doWork() -> workCount` duties with injected idle strategies (Aeron's ThreadingMode + IdleStrategy) let the drift gate — not a design meeting — decide spin vs. park and dedicated vs. shared per deployment, which resolves the D11 CFS-quota tension empirically.**
4. **Time is a logged field, never a read: Aeron Cluster stamps the timestamp into `SessionMessageHeader` on the leader and every replica derives "now" from the log — the exact pattern Conclave's determinism spine requires.**
5. **Make all progress a monotonic u64 position and all observability a cache-padded shared-memory counter — flow control, recovery, catch-up, and monitoring then compose as arithmetic with zero hot-path overhead.**

---

## The Log-Buffer / Term Design

### 1. How Aeron does it

#### 1.1 The log is one mmapped file: three term partitions + one metadata page

A stream's log is a single sparse file mapped `READ_WRITE`, laid out as `Term 0 | Term 1 | Term 2 | Log Meta Data` (aeron-client/src/main/java/io/aeron/logbuffer/LogBufferDescriptor.java:29-39). `PARTITION_COUNT = 3` (LogBufferDescriptor.java:48). Term length is a power of two between 64 KiB and 1 GiB (LogBufferDescriptor.java:58-63, enforced at :452-470); the metadata section is one minimum page, 4 KiB (`LOG_META_DATA_LENGTH = PAGE_MIN_SIZE`, LogBufferDescriptor.java:439); total file length is `3*termLength + 4KiB` aligned to the file page size (`computeLogLength`, LogBufferDescriptor.java:825-828).

`LogBuffers` does the mapping (aeron-client/src/main/java/io/aeron/LogBuffers.java): the file is opened `READ, WRITE, SPARSE` (:50); if the whole log is < 2 GiB it is mapped **once** and sliced into three term views plus metadata (:82-104); larger logs get one mapping per term (:107-146). Sparse files mean untouched terms cost no physical pages until written; `preTouch()` optionally faults every page ahead of use with a no-op CAS per page (:200-215) — pre-faulting is a deliberate tail-latency tool (a page fault on the hot path is a hidden syscall). Each client thread gets duplicate buffer views (`duplicateTermBuffers`, :165-175) because Java `ByteBuffer` position/limit is stateful — a GC-language artifact.

**The metadata page** (layout diagram LogBufferDescriptor.java:291-392) begins with the concurrency-hot fields, cache-line-separated (`PADDING_SIZE = 64`, :43):
- **Three tail counters** (one per partition) at offset 0 (:397), each a packed 64-bit `rawTail = (termId << 32) | termOffset` (`packTail`, :960-963).
- **Active term count** right after (:398) — which rotation the producer is on.
- Then, padded onto separate cache lines: end-of-stream position and is-connected (:400-402); correlation id / initial term id / MTU / term length / page size (:404-419); and the **default frame header** — a pre-built 32-byte header template stored once at setup (`storeDefaultFrameHeader`, :837-847) so per-message header writing never re-derives static fields.

A `rawTail` reader clamps the offset: `termOffset(rawTail, termLength)` returns `min(tail, termLength)` (:935-940) — racing producers can push the tail *past* the term end (see 1.4); the stored value is a reservation counter, not a valid offset.

#### 1.2 Position arithmetic: one monotonic long, decoded by shift and mask

The stream position is a single monotonic byte count. Because term length is a power of two:

- `position = (termId - initialTermId) << positionBitsToShift + termOffset` (`computePosition`, LogBufferDescriptor.java:778-784; the subtraction "copes with negative activeTermId on rollover", :781)
- `termId = (position >>> bits) + initialTermId` (:810-814)
- `partitionIndex = (position >>> bits) % 3` (`indexByPosition`, :764-767)
- `termOffset = position & termLengthMask` (consumer side, aeron-client/src/main/java/io/aeron/Image.java:339)

`positionBitsToShift` is an exhaustive switch over the 15 legal term lengths (LogBufferDescriptor.java:1050-1071). Max position is `termLength * 2^31` (aeron-client/src/main/java/io/aeron/Publication.java:123) since termId is a 32-bit int. The initial term id is randomized "so that stream does not get reused accidentally" (LogBufferDescriptor.java:510-511) — session-identity defense, not hot-path logic.

**Why**: every coordinate a replica, sender, or consumer needs is derivable from one 64-bit number with a shift and a mask — no lookup structure, no modulo on the data path, and positions from different actors are directly comparable for flow control.

#### 1.3 Frame and header wire format

Every message is framed with a 32-byte data header (`HEADER_LENGTH = 32`, aeron-client/src/main/java/io/aeron/protocol/DataHeaderFlyweight.java:38), little-endian on the wire (FrameDescriptor forces `LITTLE_ENDIAN`, e.g. aeron-client/src/main/java/io/aeron/logbuffer/FrameDescriptor.java:261-264):

```
Frame Length (4) | Version (1) | Flags [B|E|...] (1) | Type (2)
Term Offset (4)  | Session ID (4)
Stream ID (4)    | Term ID (4)
Reserved Value (8)
Payload...
```
(field offsets DataHeaderFlyweight.java:83-108; frame diagram FrameDescriptor.java:30-46)

- **`FRAME_ALIGNMENT = 32`** (FrameDescriptor.java:66): every frame begins on a 32-byte boundary; the length field stores the *unaligned* length and readers align up when advancing. Critically, `FRAME_ALIGNMENT == HEADER_LENGTH`, so leftover space at the end of a term is always ≥ one header — a padding frame header always fits.
- **Flags**: `BEGIN_FRAG` (0x80), `END_FRAG` (0x40), both = `UNFRAGMENTED` (FrameDescriptor.java:71-81); `EOS` (0x20) on heartbeats after close (DataHeaderFlyweight.java:58).
- **Padding frames** are type `HDR_TYPE_PAD` (FrameDescriptor.java:116); consumers skip their payload but advance position past them.
- **Term Offset and Term ID inside the header** make every frame *self-locating*: a frame received out of order (or replayed from an archive) states exactly where in the log it belongs — this is what makes `TermRebuilder` idempotent (1.6).
- **Reserved Value** (8 bytes, DataHeaderFlyweight.java:103) is an application-owned slot filled in-place via `ReservedValueSupplier` *after* the payload is in the buffer but *before* the commit store (e.g. aeron-client/src/main/java/io/aeron/ConcurrentPublication.java:374-378) — canonical use: checksum/timestamp over the final bytes with zero extra copies.
- Max message = `min(termLength/8, 16 MiB)` (FrameDescriptor.java:61, 124-127) — bounding a message to ⅛ of a term caps how much of the ring one message can hog.

#### 1.4 Append = reserve space, write in place, commit by publishing the length

The mechanical heart. In v1.53 the TermAppender classes are inlined into the two publications; both follow the same three-phase protocol, differing **only** in how the tail advances.

**Phase 1 — reserve.** *Concurrent (multi-writer)*: `logMetaDataBuffer.getAndAddLong(tailCounterOffset, alignedLength)` — a wait-free fetch-add, **not** a CAS loop (ConcurrentPublication.java:359). Racing producers get disjoint ranges; no retry under contention. *Exclusive (single-writer)*: the publication caches `termOffset`, `termId`, `activePartitionIndex`, `termBeginPosition` as plain fields (aeron-client/src/main/java/io/aeron/ExclusivePublication.java:66-69) and merely *publishes* the new tail with a plain release store: `putLongRelease(tailCounterOffset, packTail(termId, resultingOffset))` (ExclusivePublication.java:634) — no atomic RMW instruction at all, because ownership makes the read-modify-write race-free. The tail must still be written because the *driver* reads it (producer position, blocked-publisher detection) — it is the cross-process progress signal, never the consumer-visibility signal.

**Phase 2 — write in place.** `HeaderWriter.write` applies the header in three 64-bit stores from pre-baked fields (versionFlagsType/sessionId/streamId pre-shifted at construction, aeron-client/src/main/java/io/aeron/logbuffer/HeaderWriter.java:42-54): first a **release store of the frame-length word holding the NEGATIVE length** (`versionFlagsType | ((-length) & 0xFFFF_FFFF)`), then a `storeStoreFence`, then term-offset+session-id and term-id+stream-id as two plain longs (HeaderWriter.java:82-89). Then the payload is copied after the header (ConcurrentPublication.java:372) — or, on the `tryClaim` path, *not* copied: `BufferClaim` wraps the claimed slice and the caller encodes directly into the log (ConcurrentPublication.java:735-736; aeron-client/src/main/java/io/aeron/logbuffer/BufferClaim.java:56-59; payload begins at `offset() = HEADER_LENGTH`, :76-79).

**Phase 3 — commit.** A single release store of the **positive** frame length: `frameLengthOrdered` (FrameDescriptor.java:316-325) for offers, or `BufferClaim.commit()` — `putIntRelease(FRAME_LENGTH_FIELD_OFFSET, frameLength)` (BufferClaim.java:185-194). `abort()` instead rewrites the type to `HDR_TYPE_PAD` then releases the length, turning the claim into skippable padding (BufferClaim.java:199-209).

**The length word is a three-state latch that IS the entire producer↔consumer synchronization protocol**: `0` = nothing here yet (terms are pre-zeroed — 1.5); `< 0` = header applied, body in flight (claimed, uncommitted); `> 0` = complete, with the release/acquire pair on that one word making header + payload visible. Consumers read it with `frameLengthVolatile` (acquire; FrameDescriptor.java:297-307) and stop at `<= 0` (aeron-client/src/main/java/io/aeron/logbuffer/TermReader.java:67-71). No consumer ever reads the tail counter to decide visibility.

**Why two publication types**: the concurrent path pays one XADD (full-barrier RMW) per message plus volatile re-reads of `activeTermCount` and rawTail per offer (ConcurrentPublication.java:102-108) and re-derived position; the exclusive path pays a single release store and plain arithmetic on cached fields. `ExclusivePublication` is padded on both sides against false sharing (64 `byte pNNN` fields before the hot fields, ExclusivePublication.java:33-38, and 64 after, :114-117); its javadoc states it has "the potential to provide greater throughput" (ExclusivePublication.java:103-104). Only `ExclusivePublication` offers `offerBlock` (pre-formatted multi-frame block append, :507-537) and `appendPadding` (:460-490) — which Aeron Cluster's log replication relies on. Single-writer is not assumed; it's shipped as the cheaper of two concrete APIs.

#### 1.5 Term rotation and the clean-term mechanism

A term never wraps mid-frame. When a reservation overruns (`resultingOffset > termLength`):

1. The producer that crossed the boundary writes a **padding frame** over the remainder (header + `PADDING_FRAME_TYPE` + committed length = leftover), so consumers can traverse to term end (ConcurrentPublication.java:742-765 `handleEndOfLog`; exclusive: ExclusivePublication.java:607-619).
2. **Rotation** — *concurrent*: `rotateLog` CAS-initializes the *next* partition's tail to `packTail(termId+1, 0)` (guarded by an expected-stale-termId check loop, LogBufferDescriptor.java:883-899) then CASes the active term count forward (:901) — idempotent for racing losers. *Exclusive*: plain stores — `initialiseTailWithTermId` + `activeTermCountOrdered` (ExclusivePublication.java:591-605).
3. The producer returns `ADMIN_ACTION` (−3); the caller retries (Publication.java:65-68: "likely to have succeeded by the next retry attempt").

**Cleaning is done by the driver, off the producer's path, one full term behind.** `cleanBufferTo` zeroes the dirty term payload-first and zeroes the frame-length word **last** with a release store (`setMemory(termOffset + 8, length - 8, 0)` then `putLongRelease(termOffset, 0)`, aeron-driver/src/main/java/io/aeron/driver/NetworkPublication.java:984-998) — a concurrent reader can never see length=0 over half-stale bytes. It is invoked with `minConsumerPosition - termBufferLength` (NetworkPublication.java:809): a term is zeroed only once consumers are a whole term past it.

**Cleaning is coupled to flow control**: the publisher limit only advances if the cleaner kept up — the termGap check refuses to raise `publisherLimit` if the dirty term is ≥ 2 terms behind the term the new limit would allow (NetworkPublication.java:806-821). This is why **three** partitions, not two: one active, one consumed-and-being-cleaned, one clean-and-ready. The producer rotates instantly into a pre-zeroed term without ever waiting on `memset`; the 0-means-empty invariant is maintained by construction.

#### 1.6 Consumption: poll, scan, rebuild

All consumers walk frames the same way: acquire-read the length word, stop at `<= 0`, align up by 32, skip padding, deliver `(buffer, offset + HEADER_LENGTH, frameLength - HEADER_LENGTH, header)` — a **zero-copy borrow of the term buffer** into the handler:

- **`TermReader.read`** (TermReader.java:48-98) and its inlined twin **`Image.poll`** (Image.java:330-382): bounded by `fragmentLimit`; position advanced once per poll via `subscriberPosition.setRelease(newPosition)` in a `finally` so progress survives a throwing handler (TermReader.java:88-95). The subscriber position is itself the input to driver flow control (1.5) — consumption *is* credit issuance.
- **`Image.controlledPoll`** (Image.java:396-459) adds per-fragment `Action`: `ABORT` (rewind fragment), `BREAK` (stop, keep position), `COMMIT` (flush position mid-poll) (:437-457) — the replay/apply-loop-friendly variant.
- **`TermScanner.scanForAvailability`** (aeron-client/src/main/java/io/aeron/logbuffer/TermScanner.java:46-81) is the driver *sender's* view: contiguous committed bytes from here, capped by MTU/window, returning `(available, padding)` packed in one long; only the padding *header* is transmitted while position advances past the full padding (NetworkPublication.java:862-875).
- **`TermBlockScanner.scan`** (aeron-client/src/main/java/io/aeron/logbuffer/TermBlockScanner.java:49-82) finds a whole-frames block up to a limit for bulk consumers (`Image.blockPoll`) — e.g. archiving a range with one write.
- **`TermRebuilder.insert`** (aeron-client/src/main/java/io/aeron/logbuffer/TermRebuilder.java:42-55) is the *receiver's* write path: a packet is copied to exactly the term offset its own header names. Idempotent via the length-word-still-0 check (:45); body first, header longs 24/16/8, then the length long **last with a release store** (:47-53) — the receive path re-implements the same commit protocol, so a subscriber polling a term being rebuilt out of order still only sees complete frames. Ordering is enforced by the scan stopping at a zero-length gap, not by sequence-number bookkeeping.

#### 1.7 Back-pressure: non-blocking return codes, one volatile read

`offer`/`tryClaim` never block. The producer reads one volatile — `positionLimit.getVolatile()`, a driver-owned counter — and compares its position (ConcurrentPublication.java:101, 115-117). Past the limit it returns a negative code (Publication.java:54-82): `NOT_CONNECTED` −1, `BACK_PRESSURED` −2, `ADMIN_ACTION` −3 (rotation raced you; retry now), `CLOSED` −4, `MAX_POSITION_EXCEEDED` −5 (2^31 terms consumed; terminal). `backPressureStatus` disambiguates: over max position → −5; connected → −2; else −1 (Publication.java:671-684). The limit is computed by the driver as `minConsumerPosition + termWindowLength`, gated on cleaning (1.5). The whole loop: consumers release positions → driver min-reduces, cleans, raises the limit → producer reads one word. Nobody parks a thread; the *caller* owns the waiting policy.

#### 1.8 Fragmentation and reassembly

Messages larger than `maxPayloadLength = MTU − 32` (Publication.java:121; default MTU 1408, aeron-driver/src/main/java/io/aeron/driver/Configuration.java:651) are split at append time into a chain of frames written in one reservation: first carries `BEGIN_FRAG`, last `END_FRAG`, each committed individually via `frameLengthOrdered` (ConcurrentPublication.java:386-449). **`FragmentAssembler`** (aeron-client/src/main/java/io/aeron/FragmentAssembler.java:112-163) passes `UNFRAGMENTED` through **without copy** (:116-119) and only copies into a per-session growable builder for true multi-fragment messages, validating contiguity via `nextTermOffset` (:142) and resetting on a gap. Reassembly cost is paid only by messages that need it.

#### 1.9 The failure mode the design accepts — and its repair kit

A producer that dies (or stalls past `aeron.publication.unblock.timeout`, ConcurrentPublication.java:281-283) between reserve and commit leaves the log **blocked**: consumers stop at the `≤ 0` length word forever. The driver detects a stuck sender position with a live producer position (`checkForBlockedPublisher`, NetworkPublication.java:1000-1009) and invokes **`TermUnblocker`** (aeron-client/src/main/java/io/aeron/logbuffer/TermUnblocker.java:77-127): length `< 0` → header applied, body unknown → overwrite as a padding frame of that size (:87-91); length `== 0` → scan forward by frame alignment for the next non-zero, scan *back* to confirm all-zero in between, then pad the gap (:92-123). The honest price of reserve-then-commit — and Aeron ships the repair tool alongside the protocol.

---

### 2. Three-lens reconciliation (D1 no-GC / D11 cloud-native / measure-first)

**Carries — fundamental mechanical sympathy, not GC-tax:**
- **The length-word commit latch (0 / negative / positive + release-acquire).** CPU memory-model physics, not Java. In Rust: the frame's first word as an atomic with `Release` store / `Acquire` load. The gate must prove the whole framing layer (claim → encode → commit → poll) adds ~nothing over the raw S0.1 ring floor.
- **Single monotonic position ↔ (termId, offset) by shift/mask; power-of-two terms.** Pure arithmetic; carries verbatim. Doubles as Conclave's log-index ↔ byte-position mapping at L2/L4.
- **Reserve → write-in-place → commit; padding frames; never wrap a frame.** Carries. The `FRAME_ALIGNMENT == header size` invariant (end-of-term leftover always fits a padding header) is worth stealing outright.
- **Single-writer tail as plain release store.** This IS Conclave's split-path hypothesis in Aeron's own code: Aeron built both appenders and made multi-writer opt-in. Rust `&mut` ownership makes the exclusive appender the natural shape; the XADD variant exists only if a measured need for multi-producer arises.
- **Clean-ahead (zero a retired term off the hot path) + coupling the publisher limit to cleaning.** Preserves 0-means-empty without a memset on the append path; the 3-partition rotation is the minimal structure making cleaning concurrent with appending.
- **Zero-copy consumption (borrow the term slice into the handler)** and **`controlledPoll` ABORT/BREAK/COMMIT** — the latter is almost exactly the L2 apply-loop contract (apply command, commit position, abort on downstream back-pressure).
- **Non-blocking negative-return-code back-pressure** — as a Rust `Result<Position, OfferError>`. Keeps waiting policy out of the runtime; "get out the way."
- **Reserved-value slot written pre-commit** — free checksum/timestamp slot; relevant to D6 framing.
- **Self-locating frames + idempotent `TermRebuilder`** — the L4 replication receive path in miniature: byte-identical replica logs by construction, no reorder buffer.

**GC-tax / Java artifacts to drop (D1):**
- **Flyweights over `UnsafeBuffer` + offset-constant classes** (FrameDescriptor's style) exist to dodge allocation/object headers. Rust: `#[repr(C)]` header views (zerocopy/bytemuck-style) — same layout, no ceremony.
- **`duplicateTermBuffers` per-thread ByteBuffer duplicates** (LogBuffers.java:165-175) — ByteBuffer-statefulness workaround; irrelevant to `&[u8]`.
- **Manual cache-line padding via 64 `byte pNNN` fields** (ExclusivePublication.java:35-38) — Rust: `#[repr(align(64))]` / `CachePadded`.
- **`BufferClaim` as a reusable wrapper object** — in Rust the claim is a lifetime-scoped `&mut [u8]` guard; deterministic drop can make "forgot to commit" a `Drop`-time concern instead of a driver-timeout concern.
- **The in-process unblock machinery is deferrable**: at L1/L2 (one process, borrow-checked single writer) a claim can't be silently abandoned without the process dying; TermUnblocker-style repair matters only once a *cross-process* shared log exists, and even then crash recovery can be a restart-time scan rather than a runtime protocol.

**D11 check — clean.** Plain `mmap` of a regular file + atomics: no io_uring, no multicast, no privileges; works under default seccomp/gVisor (our S0.4 shm floor already validates mmap on the rig). Two cloud cautions for the gate: (a) mmap write-back on EBS-backed filesystems behaves nothing like tmpfs — durability stays a separate concern (the S0.3 fdatasync floor; Aeron likewise keeps the log buffer volatile and delegates persistence to the Archive); (b) sparse-file first-touch page faults are a container tail spike — Aeron's `preTouch` (LogBuffers.java:200-215) is the mitigation and should be a measured startup option.

**What the drift gate must prove (each a hypothesis, per D2):**
1. Framing overhead: claim/commit through one term vs the raw S0.1 ring — the entire L1 budget.
2. Exclusive vs concurrent appender: measure the XADD tax on the rig before ever accepting a multi-writer design (Aeron's two-class split, re-earned).
3. Clean-ahead vs zero-on-append vs never-zero(+epoch/wrap-count validity): three invariant-maintenance schemes; the gate decides.
4. 3-partition rotation vs a single power-of-two ring with wrap arithmetic (S0.1 lineage): rotation buys pre-zeroed terms and bounded cleaning; the ring buys simpler indexing. Measure at term-rollover rates.

---

### 3. Conclave mapping

**L1 — framing/encode through one ring (immediate):**
- **Option A (Aeron lineage — recommended hypothesis):** fixed 32-byte-aligned frame, length-word-as-commit-latch, single-writer claim/commit API (`try_claim(len) -> Claim<'_>`, `Claim::commit(self)`), padding frames at wrap. Drift hypothesis: ≈0 over the bare ring — the commit store replaces the ring's own publish store (it is the *same* store). Measurement: L1 tail-vs-offered-rate curve diffed against the S0.1 in-proc ring baseline under D4.
- **Option B:** length-prefix framing with a separate ring-level sequence/publish counter (Disruptor shape). Costs a second synchronized word per message; wins only if variable padding proves expensive.
- **Option C:** SBE-style schema encoding atop A for the *payload* (D9: hardened standard); the frame protocol itself is small enough that Aeron's IS the standard.

**L2 — single-node log append+apply+respond:** the term-partition file + metadata page is the log-store shape; `controlledPoll` semantics (COMMIT = applied-position advance) map onto the apply loop; `position` is the command sequence. The **default-frame-header template in metadata** and the **reserved-value slot** inform D6: pre-bake session/stream constants once, leave one slot for a checksum.

**L4/L5 — replication:** self-locating frames + `TermRebuilder`-style idempotent insert give byte-identical replica logs without reorder buffers; `TermScanner`/`TermBlockScanner` are the sender/batch shapes; the release/acquire subscriber position is the follower-progress signal feeding majority-commit.

**Determinism note:** nothing on the append/consume path touches wall-clock or RNG — the only randomness (initial term id) is session identity chosen off the apply path, and the only time (unblock timeout) lives in the driver's management plane. Aeron's data-path/conductor split is exactly Conclave's hot-path/management split hypothesis.

### 4. Top lessons

1. **The frame's own length word, written last with release semantics, is the entire visibility protocol** — a three-state latch (0 empty / negative claimed / positive committed) costing one store the ring needed anyway; the tail counter is only a reservation/progress signal, never the consumer's truth.
2. **Single-writer turns the hot path's atomic RMW into a plain release store** — Aeron ships both appenders and makes exclusivity an API choice; Rust ownership gives Conclave the cheap one as the default shape, with the XADD variant to be earned by measurement, never assumed.
3. **Never do cleanup on the append path**: rotate into a pre-zeroed term and zero retired terms one term behind consumption, with the flow-control limit refusing to advance faster than the cleaner — deferred work, bounded and load-shedding by construction.
4. **Make every frame self-locating** (term id + term offset in the header): out-of-order arrival, replay, and replica rebuild all become idempotent writes to a computed address — the cheapest foundation for a byte-identical replicated log.
5. **Back-pressure is a return code, not a blocked thread** — one volatile read against a consumer-derived limit; and every optimistic-claim protocol must ship its repair tool (TermUnblocker) for the crash-between-reserve-and-commit window it knowingly opens.

---

## The Media Driver & Transport

### 1. How Aeron does it

#### 1.1 The three-agent split — Sender, Receiver, DriverConductor

The driver's work is partitioned by **duty**, not by layer: one agent does nothing but push bytes out (`Sender`), one does nothing but pull bytes in and rebuild streams (`Receiver`), and *everything rare* — stream setup, buffer allocation, client liveness, timers, counters — is quarantined on the `DriverConductor`. Each is an agrona `Agent` with a `doWork()` duty cycle, composable onto 1, 2, or 3 threads via `ThreadingMode` (`INVOKER`, `SHARED`, `SHARED_NETWORK`, `DEDICATED`) — aeron-driver/src/main/java/io/aeron/driver/ThreadingMode.java:21-46, composed in aeron-driver/src/main/java/io/aeron/driver/MediaDriver.java:222-283. The *duty partition* is fixed; the *thread mapping* is deployment configuration. That is the precise origin of Conclave's split-path hypothesis.

**Sender duty cycle** (aeron-driver/src/main/java/io/aeron/driver/Sender.java:115-151): sample time once into a `CachedNanoClock` (117-119); poll **one** command off its queue (122-127); round-robin `send()` across all `NetworkPublication`s (212-237); then poll the control transports (incoming Status Messages/NAKs) only when data-send returned 0 bytes, or every `dutyCycleRatio` cycles (`sendToStatusMessagePollRatio`, default 6 — Configuration.java:304), or a deadline of half the SM timeout expired (Sender.java:86, 133-142). Sending data is deliberately prioritized over reading control traffic by a bounded ratio — attention scheduling inside the hot loop.

**Receiver duty cycle** (aeron-driver/src/main/java/io/aeron/driver/Receiver.java:103-151): poll one command; poll all data transports; then for each live `PublicationImage`: send any pending Status Message, process any pending loss (send NAK), initiate RTT measurements (120-140); re-elicit pending SETUPs on a 1s timeout (341-366, `PENDING_SETUPS_TIMEOUT_NS` — Configuration.java:787).

**Conductor duty cycle** (aeron-driver/src/main/java/io/aeron/driver/DriverConductor.java:295-307): timers, client commands, its own command queue, then `trackStreamPositions` — which walks every image calling `trackRebuild()` (loss scanning + congestion-control window updates) and every publication calling `updatePublisherPositionAndLimit()` (DriverConductor.java:2088-2111). Note what this means: **even loss detection and flow-control math run on the management thread**, not the packet threads; the packet threads only *execute* the resulting sends.

**Inter-agent communication — the exact mechanics:**
- Commands flow conductor→sender/receiver as closures in `OneToOneConcurrentArrayQueue<Runnable>` SPSC queues (Sender.java:68, Receiver.java:50; e.g. `SenderProxy.newNetworkPublication` at SenderProxy.java:57-60). The offering side spins with `Thread.yield()` and a fail counter when full (aeron-driver/src/main/java/io/aeron/driver/CommandProxy.java:35-50), and the conductor **stops accepting client commands** while any queue is backpressured (DriverConductor.java:309-314) — backpressure propagates to the edge instead of buffering unboundedly.
- Continuous state flows through single-writer atomic **position counters** (`senderPosition`, `publisherLimit`, `hwmPosition`, `rebuildPosition`) and through hand-rolled **seqlocks**: the conductor computes the next SM position/window in `trackRebuild` and publishes it via `beginSmChange`/`endSmChange` versioned writes (aeron-driver/src/main/java/io/aeron/driver/PublicationImage.java:1148-1159); the Receiver thread reads it with acquire fences and sends the SM (PublicationImage.java:748-805). Loss is handed over identically via `beginLossChange`/`endLossChange` (417-440 written on conductor, 812-855 read on Receiver). No locks anywhere on either path.
- Every shared hot object is cache-line padded, with fields **grouped by owning thread**: `NetworkPublication` has a conductor-fields block and a sender-fields block separated by 64-byte pad classes (NetworkPublication.java:73-135); same for `PublicationImage` (68-112), `Sender` (32-54), even per-destination structs (SendChannelEndpoint.java:1093-1112).

**Why this partition (the rationale to carry):** per-packet work must never wait — not on a lock, not on an allocation, not on a rare code path. Aeron achieves that by making each hot path a single-writer loop over data it exclusively owns, and by making the *management* path pay all coordination costs (array copy-on-write via `ArrayUtil.add/remove` — Sender.java:174-183 — so hot loops iterate plain arrays without synchronization).

#### 1.2 The driver-as-separate-process model — the CnC file

Clients and driver are separate processes rendezvousing over a single memory-mapped file, `cnc.dat`: metadata | **to-driver buffer** | **to-clients buffer** | counters metadata | counters values | error log (aeron-client/src/main/java/io/aeron/CncFileDescriptor.java:30-77).

- **Client→driver commands** go through a `ManyToOneRingBuffer` mapped from the CnC file (MediaDriver.java:4476). The conductor drains it via `ClientCommandAdapter implements ControlledMessageHandler` (ClientCommandAdapter.java:65,101) handling `ADD_PUBLICATION` … `CLIENT_KEEPALIVE` (122, 215), at most `COMMAND_DRAIN_LIMIT = 1` command per duty cycle (Configuration.java:777) — admin work is rationed so it can't starve stream housekeeping.
- **Driver→client events** go through a `BroadcastTransmitter` (one-to-many; slow receivers can lose and must re-sync) — ClientProxy.java:36,50.
- **Data never touches these rings.** Publications/images are memory-mapped log-buffer files (`RawLog`) shared directly between client and driver; coordination is via mapped position counters (the `Position` objects injected at NetworkPublication.java:218-222). The command plane and the data plane are physically separate media.

#### 1.3 NetworkPublication — the send side of a stream

One object per outbound stream, driven by the Sender thread, administered by the conductor.

- `send(nowNs)` (NetworkPublication.java:670-704): from `senderPosition` compute term id/offset; if unconnected or re-elicited, send SETUP; `sendData` scans the mapped term buffer with `TermScanner.scanForAvailability` up to `min(availableWindow, mtuLength)` where `availableWindow = senderLimit − senderPosition` (853-899) — **the flow-control window is enforced here, one subtraction on the hot path**. On successful socket write, `senderPosition.setRelease(...)` advances (875). **Zero copy**: `sendBuffers` are `ByteBuffer` views over the mapped term buffers (286); send sets position/limit and writes the mapped memory straight to the socket (866-869).
- SETUP frames carry the full stream geometry — activeTermId, termOffset, initialTermId, termLength, mtuLength (902-938, resent every 100ms until connected — Configuration.java:792) — so the receiver can allocate a byte-identical log layout.
- Idle: heartbeat data-frame every 100ms carrying EOS/revoked flags (941-982, Configuration.java:797); `flowControl.onIdle` maintains the limit; `retransmitHandler.processTimeouts` runs pending resends (701).
- Conductor side: `updatePublisherPositionAndLimit` (777-833) computes min consumer position (sender + spies) and sets `publisherLimit = minConsumer + termWindowLength` — the *publisher's* backpressure — and incrementally zeroes reused term buffers behind consumers (`cleanBufferTo`, 984-998). A stalled non-exclusive publisher is force-unblocked after a timeout by writing a padding frame (`checkForBlockedPublisher` → `LogBufferUnblocker`, 1000-1017).
- Defense: an SM is accepted only if its implied position is within ±half a term of `senderPosition` (`isValidStatusMessage`, 524-535; enforced at SendChannelEndpoint.java:396-402); resends only from the valid window behind the sender (624-627). Per-receiver liveness is tracked by `receiverId` (`ReceiverLivenessTracker`, 209, 469-498).

#### 1.4 PublicationImage — the receive side of a stream

One object per (source session × stream), driven by the Receiver thread, administered by the conductor.

- `insertPacket` (PublicationImage.java:617-695): compute the packet's absolute position; **overrun check** — proposed position may not exceed `lastSmPosition + termLength/2` (296, 1065-1075: the sender can overrun a laggy SM by at most half a term); **underrun check** — packets behind `lastSmPosition` are dropped as already-delivered (1053-1063); then `TermRebuilder.insert` writes the payload **directly into the mapped term buffer at its offset** (684) — out-of-order arrival is handled by construction, no reorder queue exists — and `hwmPosition.proposeMaxRelease` advances the high-water mark (686).
- `trackRebuild` (conductor thread, 550-604): scan `[rebuildPosition, hwmPosition)` for gaps via the `LossDetector`; advance `rebuildPosition` (the contiguous frontier subscribers may consume to); feed the congestion controller; schedule an SM when consumption advanced past `windowLength/4` (CongestionControl.java:72-75) or the window changed or loss forced one (593-599). The Receiver thread also sends a keepalive SM every 200ms (`statusMessageTimeoutNs`, Configuration.java:292) regardless of progress (752, 774).

#### 1.5 Flow control — the receiver-window design

`FlowControl` is a per-publication strategy that converts incoming SMs into a new `senderLimit` (aeron-driver/src/main/java/io/aeron/driver/FlowControl.java:98-104, applied at NetworkPublication.java:507-513). An SM is `(consumptionTermId, consumptionTermOffset, receiverWindowLength)` — i.e. "my position plus how much I can absorb."

- **MaxMulticastFlowControl** (default multicast): `senderLimit = max(senderLimit, smPosition + window)` — track nothing, run at the *fastest* receiver; laggards recover via NAK within the term window or go stale (MaxMulticastFlowControl.java:82-97).
- **MinMulticastFlowControl / AbstractMinMulticastFlowControl**: track receivers by `receiverId`; `senderLimit = min over receivers of (position + window)` (AbstractMinMulticastFlowControl.java:230-295); receivers age out on SM silence (`onIdle`, 160-194); EOS-flagged receivers are removed (169). Critically, **`groupMinSize` gates connectedness**: the publication does not report connected until ≥ N receivers are present (`hasRequiredReceivers`, 201-204, consumed at NetworkPublication.java:1060-1063). `TaggedMulticastFlowControl` restricts membership to receivers carrying a matching `groupTag`. This min-of-group + minimum-group-size structure is a quorum-shaped primitive — it is what Aeron Cluster runs consensus over.
- **Congestion control** (receiver side, decides the advertised window): `StaticWindowCongestionControl` — fixed `min(initialWindow default 128KB, termLength/2)` (StaticWindowCongestionControl.java:65-69, Configuration.java:277,1729-1732). `CubicCongestionControl` (ext/) — cwnd counted in MTUs, `INITCWND=10`; on loss: `w_max = cwnd; cwnd *= (1−B)` with B=0.2; growth `W_cubic = C(T−K)³ + w_max` with C=0.4, plus optional TCP-region mode, RTT probed via RTTM frames (CubicCongestionControl.java:53-267). The loss signal comes from the rebuild scan, not from timers.

#### 1.6 Loss detection & retransmit — the NAK protocol

- **Detection** (receiver, conductor thread): `TermGapScanner.scanForGap` walks frame headers from `rebuildPosition`; the first zero-length slot begins a gap; the gap ends at the next non-zero header (aeron-client/src/main/java/io/aeron/logbuffer/TermGapScanner.java:63-101). `LossDetector` tracks **one active gap at a time** and arms a delay timer for it; only if the same gap persists past the deadline does it signal `onGapDetected` → NAK, then re-arms a retry delay (LossDetector.java:70-107, 153-168). Unicast NAK delay is effectively immediate (default 1µs, retry ratio ×100 — Configuration.java:836,846,858); multicast uses `OptimalMulticastDelayGenerator` random backoff to prevent NAK implosion across the group (OptimalMulticastDelayGenerator.java:25-60).
- **NAK send**: `processPendingLoss` on the Receiver thread sends the NAK for reliable streams; for `reliable=false` streams it instead **plugs the gap with a padding frame** (`TermGapFiller.tryFillGap` — TermGapFiller.java:45-71) so consumers keep progressing (PublicationImage.java:812-855).
- **Retransmit** (sender): NAK → `NetworkPublication.onNak` → `RetransmitHandler.onNak` (NetworkPublication.java:451-455). A fixed pool of `RetransmitAction`s: unicast keeps **one** outstanding retransmit (a non-overlapping new NAK replaces it — the previous one is assumed delivered), multicast up to `MAX_RESEND_DEFAULT = 16` with overlapping NAKs ignored and a delay+linger state machine to suppress duplicate resends (RetransmitHandler.java:22-30, 90-121, 179-226; Configuration.java:955; delay 0 / linger 10ms — 875,892). Resend length is clamped by flow control to a multiple of the receiver window (FlowControl.java:43-55). `resend()` **re-reads the mapped term buffer** and re-sends in MTU chunks (NetworkPublication.java:618-668) — *the log is the retransmit buffer; there is no queue of unacknowledged messages anywhere*.
- **Connection lifecycle**: unknown-session DATA at the receiver → state `PENDING_SETUP_FRAME` + an SM with `SEND_SETUP_FLAG` to elicit a SETUP (DataPacketDispatcher.java:303-315, 465-477); SETUP → `INIT_IN_PROGRESS` → conductor allocates congestion control, counters, `RawLog`, constructs the `PublicationImage`, and hands it to the Receiver via its proxy (DataPacketDispatcher.java:356-373; DriverConductor.java:3697-3755). Hot path detects; management path constructs.

#### 1.7 The media layer — sockets

Plain `java.nio.DatagramChannel`, non-blocking (UdpChannelTransport.java:184-236); unicast channels are `connect()`ed so the sender can use `write()` (220-223, SendChannelEndpoint.java:276-314); SO_SNDBUF/RCVBUF configurable (225-233); multicast join only when the URI asks for it (191-213). Polling never blocks: `pollTransports` iterates transports directly when few, `selectNow` (zero-timeout) when above `ITERATION_THRESHOLD` (DataTransportPoller.java:95-119). One preallocated, cache-aligned receive buffer per poller with flyweights over it — headers parsed in place, zero allocation (50-55). Frame-type dispatch splits the protocol by direction: DATA/PAD/SETUP/RTTM go to `ReceiveChannelEndpoint` (DataTransportPoller.java:234-249); SM/NAK/ERR/RTTM/RSP_SETUP go to `SendChannelEndpoint`, which routes to the publication by a `(sessionId,streamId)` compound-key map (ControlTransportPoller.java:213-233; SendChannelEndpoint.java:77, 254-267). Outgoing control frames (SM/NAK/RTTM) are built into preallocated thread-local buffers (ReceiveChannelEndpoint.java:171-181, 833-884). MDC unicast fan-out lives in `ManualSndMultiDestination`/`DynamicSndMultiDestination`: the same buffer is `send()`t to each destination round-robin, with per-destination liveness timeout (SendChannelEndpoint.java:802-843, 981-1044).

### 2. Three-lens reconciliation (D1 GC-tax / D11 container-native / gate)

| Aeron pattern | Carries to Conclave? | D1 / GC-tax | D11 verdict & substitute | What the gate must prove |
|---|---|---|---|---|
| Duty-partitioned agents + SPSC command queues + seqlock/position handoffs (§1.1) | **Yes — this IS the split-path hypothesis** | Aeron enqueues heap-allocated closures per command (SenderProxy.java:59) — fine on mgmt path; Rust uses an enum command in a fixed ring, zero-alloc | Clean. But **busy-spin duty cycles burn CFS quota** in a cgroup-limited pod → throttling destroys the tail. Idle strategy is per-agent config (MediaDriver.java:279-281); cloud needs backoff idling or a dedicated cpuset | Layer benchmark on the D10 rig **and** under a CFS quota: split-path must beat/match a single-thread event loop per D4, per layer — hypothesis, never assumed |
| Configurable thread mapping over fixed duty partition (`ThreadingMode`) | Yes — a 1-vCPU pod runs SHARED, a big node DEDICATED, no code change | none | Positively **required** by cloud: vCPU counts vary per deployment | Tail curves per threading mode; pick per-target empirically |
| CnC: mmap command ring + mapped log + position counters (§1.2) | Yes for **L3 same-host** — direct lineage of the S0 mmap floor (~1.6µs p99.9 @ 2M rt/s) | none (mapped files; no GC on the data plane) | Clean — mmap works unprivileged in containers; cross-container needs only a shared volume/tmpfs mount within the pod | L3 client↔node layer stays within drift budget of the S0.4 shared-memory floor |
| Driver as a **separate process** | **Not by default** — Aeron does it for multi-tenant clients + language independence; Conclave's node is one Rust process; in-process agents capture the benefit without the hop | irrelevant in Rust | Extra container/process = extra ops surface; unnecessary | Only revisit if a concrete multi-process need appears (else speculative generality — banned) |
| Zero-copy send from mapped log; rebuild-in-place receive; log-as-retransmit-buffer (§1.3, 1.4, 1.6) | **Yes — strongest single idea for L2–L4**: replication reads the same bytes the log wrote; retransmit is a re-read | none | Clean | "No copy a borrow avoids" audit + drift vs the raw floors |
| SETUP/SM/NAK reliable delivery + position-based flow control (§1.5, 1.6) | Design carries **only if** UDP is chosen at L4 (see ranked options) | none if frames are flyweight-parsed | **Multicast delivery is D11-forbidden (AWS VPC has no multicast). The substitute ships inside Aeron itself: MDC unicast fan-out** (SendChannelEndpoint.java:802-843) — identical SM/NAK protocol, N unicast sends. NAK-implosion machinery (OptimalMulticastDelayGenerator) becomes unnecessary; unicast immediate-NAK + single-outstanding-retransmit (RetransmitHandler.java:27-29) is the relevant variant | Head-to-head vs TCP (the D9 null hypothesis) on EKS pod-to-pod tail-vs-rate |
| CUBIC congestion control | **Defer** — CUBIC exists to share congested WANs; intra-VPC replication at bounded rates wants `StaticWindowCongestionControl` (min(128KB, term/2)) first | float math on the mgmt path only | Clean either way | Add CUBIC only if the gate shows loss-driven collapse at target rates |
| Min/Tagged flow control with `groupMinSize` | **Yes as a shape** for L4/L5: min-bounded sender + quorum-gated connectedness; consensus commit needs sorted-median, not min — built at L5 on the same per-follower position data | array copy-on-write on membership change (mgmt path) — fine | Clean | Determinism: positions in, limits out — a pure function, unit-testable |
| Kernel-bypass (Aeron Premium/DPDK) | No | — | **D11-forbidden.** The published 43µs/158µs Aeron-on-AWS tails are kernel-bypass numbers; the fair target is standard-driver-class. Note: `sendmmsg`/`recvmmsg` (used by Aeron's C driver) are **ordinary syscalls, seccomp-default-safe** — the legitimate container-native batching tool, unlike io_uring | Syscall-per-message count under the "no syscall a batch avoids" rule, measured |
| Cache-line padding + owner-grouped fields; preallocated flyweight frame buffers; bounded pools (retransmit actions, one active gap) | Yes — `#[repr(align(64))]` / `CachePadded`; fixed pools | This IS the anti-GC discipline | Clean | Forbidden-patterns audit + allocation counting in the bench |

### 3. Conclave mapping — D5, L3, L4, and the split-path hypothesis

**D5 / L3 (client↔node, same host).** Rank 1 and essentially settled by lineage + our own floor: **Aeron's CnC shape in Rust** — one mmap region per client: command SPSC ring (client→node), event ring (node→client), and the mapped log with single-writer position counters for data. S0.4's shared-memory floor is the speed-of-light this layer defends. UDS/TCP-localhost is the fallback only if mmap coordination measures poorly.

**L4 (replication transport) — ranked options.** The D11 question "what replaces multicast+NAK?" has a two-part answer: *Aeron already contains the multicast-free delivery variant (MDC unicast fan-out), and D9 demands the standards option be measured first.*

1. **TCP per-follower streams (D9 null hypothesis — measure FIRST).** Kernel-provided reliability, flow and congestion control; zero protocol code to hand-roll; trivially container-native. Aeron's raison d'être is that TCP's head-of-line blocking and retransmit timeouts wreck the tail under loss — but intra-VPC loss at bounded replication rates is rare, so for Conclave this is a hypothesis to *measure*, not inherit. Drift hypothesis: framing + write syscalls over the measured floors. Measurement: leader→2-follower append tail-vs-offered-rate on the D10 rig, plus an EKS pod-to-pod variant.
2. **Aeron-lineage reliable unicast UDP** — MDC-style fan-out loop (SendChannelEndpoint.java:802-843) + SETUP/SM/NAK + `StaticWindowCongestionControl` + min/tagged flow control, transmitting directly from the mapped log with the log as retransmit buffer. Unicast simplifications apply: immediate NAK, single outstanding retransmit, no NAK-backoff lottery. Hand-rolled reliability is justified **only** if option 1 measurably stands in the way (a new §8 row with the numbers).
3. **QUIC (quinn) / existing message libraries** — standards-compliant, container-native, but userspace crypto+reliability cost on every packet for properties (multiplexed streams, TLS, roaming) intra-cluster replication doesn't need. Evaluate only if 1 fails and 2 is judged too much surface.

**The split-path hypothesis, sharpened by the source.** What Aeron actually teaches is more specific than "hot path + management path": (a) partition by *duty* with **single-writer ownership** of every hot structure; (b) cross the boundary only via SPSC rings of commands, single-writer atomic positions, and seqlocks; (c) put *all* protocol timers, gap scanning, and window math on the management path, leaving the packet paths with one subtraction (window check) and one deadline compare per cycle; (d) ration management work (1 client command per cycle — Configuration.java:777) and prioritize data over control by bounded ratio (Sender.java:133-142); (e) keep the thread mapping configurable above the fixed duty partition. Each of (a)–(e) is separately testable by the drift gate when L3/L4 land.

### 4. Top lessons

1. **Partition by duty and ownership, not by layer**: per-packet paths are single-writer, lock-free, allocation-free loops; every rare operation — setup, allocation, loss scanning, flow-control math — is exiled to a management agent communicating via SPSC command rings, atomic position counters, and seqlocks (Sender.java:115-151, PublicationImage.java:1148-1159, DriverConductor.java:2088-2111).
2. **The reliability design is independent of the delivery mechanism** — Aeron's own MDC unicast fan-out (SendChannelEndpoint.java:802-843) runs the identical SETUP/SM/NAK protocol without multicast, which is exactly the D11-compliant variant Conclave would build if the gate ever justifies hand-rolled UDP reliability.
3. **The log is the transport**: sends transmit directly from mapped term buffers (NetworkPublication.java:286,866-869), receives rebuild packets in place at their absolute position (PublicationImage.java:684), and retransmission is just a bounded re-read of the log (NetworkPublication.java:618-668) — no message queues, no reorder buffers, no unacked-list.
4. **Everything is bounded and preallocated** — one active loss gap, a fixed retransmit-action pool, window-clamped in-flight data, rationed command drains, copy-on-write arrays for membership — so backpressure surfaces as a counter and a stalled position, never as an unbounded queue or an exception.
5. **Protocol time is deadline comparisons inside the duty cycle** against a once-per-cycle cached clock (Sender.java:117-119) — no timer threads or wheels near the hot path; a Conclave translation must additionally drive any apply-path deadline decisions off log-derived time to preserve determinism.

Caveat for the archive: the published Aeron-on-AWS tails (Transport ~43µs, Cluster ~158µs p99.9 @1M/s) are kernel-bypass Premium numbers; the standard Java/C driver on plain sockets — what this study describes — is the fair competitive reference for Conclave under D11.

---

## The Cluster — Consensus, Election, Replication

### 1. How Aeron does it

#### 1.1 The ConsensusModuleAgent duty loop — one thread owns everything

The consensus module is a single Agrona `Agent`: `final class ConsensusModuleAgent implements Agent, IdleStrategy, TimerService.TimerHandler, …` (aeron-cluster/src/main/java/io/aeron/cluster/ConsensusModuleAgent.java:120-121). One thread runs `doWork()` (ConsensusModuleAgent.java:390-444), and every cycle:

1. **Samples time exactly once**: `final long timestamp = clusterClock.time(); final long nowNs = clusterClock.convertToNanos(timestamp);` (:392-393). All decisions in the cycle use this one sample.
2. **Slow tick** every 10ms (`SLOW_TICK_INTERVAL_NS`, :123; gate at :400-406): mark-file heartbeat, archive events, session redirects/rejections, liveness checks (`slowTickWork`, :2316-2412).
3. **Polls the consensus channel** (`consensusAdapter.poll()`, :408) — votes, canvass positions, append positions, commit positions from peers.
4. **Either drives the election state machine or does consensus work**: `if (null != election) election.doWork(nowNs); else consensusWork(timestamp, nowNs);` (:410-417). The election object existing *is* the mode flag — there is no other concurrency.

`consensusWork` (:2414-2476) splits by role. **Leader** (:2418-2431): poll expired timers (`timerService.poll(timestamp)`, :2422), poll pending service-message trackers (:2423-2426), poll client ingress (:2427), then compute/publish the commit position (`updateLeaderPosition(nowNs)`, :2430). **Follower** (:2433-2466): consume the replicated log bounded by `min(notifiedCommitPosition, appendPosition)` (:2450-2451), advance the local commit-position counter (`commitPosition.proposeMaxRelease(logAdapter.position())`, :2459), and report the recorded position back to the leader (`updateFollowerPosition(nowNs)`, :2465).

**Why single-threaded**: total order is free — every input (ingress, timer expiry, peer message, admin toggle) is serialized by the one thread before it can touch the log, so there is nothing to lock and no interleaving to reason about. Determinism is enforced structurally: replicas never act on their own clock; the leader stamps `clusterClock.time()` *into each log entry* at append (e.g. `onIngressMessage`, :795-797), and appliers only ever read the entry's timestamp.

**The consensus/service split**: the user state machine lives in a *separate* agent (usually separate process), `ClusteredServiceAgent` (aeron-cluster/src/main/java/io/aeron/cluster/service/ClusteredServiceAgent.java:123), connected by an IPC control channel — a `ConsensusModuleProxy` publication and `ServiceAdapter` subscription (ClusteredServiceAgent.java:190-193). The service never talks to peers, never sees uncommitted data, and never reads a wall clock for state: its `time()` returns `clusterTime`, which is only ever assigned from log-entry timestamps (:491-492, 500-501, 599-600).

#### 1.2 Ingress → log → replication: the log stream IS the replication protocol

This is the deepest design divergence from textbook Raft and the core of Aeron's performance story.

- **Ingress**: `IngressAdapter` decodes a client `SessionMessage` and calls `onIngressMessage` (aeron-cluster/src/main/java/io/aeron/cluster/IngressAdapter.java:87-101). The leader validates term + role + open session, then appends directly: `logPublisher.appendMessage(leadershipTermId, clusterSessionId, timestamp, buffer, offset, length)` (ConsensusModuleAgent.java:790-805). There is no intermediate queue. If the log publication is back-pressured, the handler returns `Action.ABORT` (:803) — the fragment is left *unconsumed* in the ingress buffer and re-polled next cycle. Backpressure propagates from the log all the way to the client's flow-control window with zero added buffering.
- **Append = replicate**: the log is a single Aeron `ExclusivePublication` (`addLogPublication`, :1595-1642). For UDP it uses **multi-destination-cast in manual mode** — each follower's `logEndpoint` is added as a unicast destination (:1630-1639; `LogPublisher.addDestination`, aeron-cluster/src/main/java/io/aeron/cluster/LogPublisher.java:107-113). Appending an entry and sending it to every follower are the *same write*. There is no per-follower AppendEntries RPC, no per-entry ack bookkeeping, no leader-side retransmit logic — the transport handles reliability/flow-control per destination. Consensus control traffic (votes, positions) travels on a separate consensus channel (`ConsensusAdapter`/`ConsensusPublisher`, ConsensusModuleAgent.java:256-257, 176).
- **Append = persist**: the leader's archive records the log publication locally (`joinLogAsLeader` → `startLogRecording`, :1644-1671, 2282-2302); each follower subscribes to the log stream (`Election.addFollowerSubscription`, aeron-cluster/src/main/java/io/aeron/cluster/Election.java:1360-1377) and has *its own* archive record it (`tryJoinLogAsFollower` with `SourceLocation.REMOTE`, ConsensusModuleAgent.java:1727-1755).
- **The append position is a durability position**: each node's "append position" is a `ReadableCounter` over the *archive's* `RecordingPos` counter (`tryCreateAppendPosition`, :2659-2684) — the position the recorder has written (fsync depth governed by archive `fileSyncLevel`, default 0 — aeron-cluster/src/main/java/io/aeron/cluster/ConsensusModule.java:911). Followers ack **positions, not entries**: `consensusPublisher.appendPosition(publication, leadershipTermId, position, memberId, flags)`, sent when the position advances or on heartbeat interval (`updateFollowerPosition`, :2693-2718). Per-follower replication state on the leader is one monotone `long` plus a timestamp (`ClusterMember.logPosition`/`timeOfLastAppendPositionNs`, aeron-cluster/src/main/java/io/aeron/cluster/ClusterMember.java:54-55).

**Framing**: log entries are SBE-encoded — `SessionMessage` (leadershipTermId, clusterSessionId, timestamp + opaque payload), `TimerEvent`, `SessionOpenEvent`, `SessionCloseEvent`, `ClusterActionRequest`, `NewLeadershipTermEvent` (LogPublisher.java:49-55). Small control entries use zero-copy `tryClaim` into the log buffer (`appendTimer`, :213-239); payload messages use a vectored `offer` of a reusable pre-encoded header + user buffer — no payload copy (`appendMessage`, :115-144).

#### 1.3 Commit: quorum = the k-th largest durably-recorded position

- The leader tracks per-member positions (`onAppendPosition` → `updateMemberLogPosition`, ConsensusModuleAgent.java:1033-1061). The quorum position is computed with a pre-allocated array of size `quorumThreshold(n) = n/2 + 1` (`ClusterMember.quorumThreshold`, ClusterMember.java:853-856; array allocated once at ConsensusModuleAgent.java:241): insert each *active* member's position into the descending top-k array; the last slot is the position a majority has durably recorded (`ClusterMember.quorumPosition`, ClusterMember.java:867-895). O(n·k), zero allocation.
- Members count only if **active** — an appendPosition heard within `leaderHeartbeatTimeoutNs` (default 10s; interval 200ms — ConsensusModule.java:733, 745): `isActive`, ClusterMember.java:1287-1290.
- The result is clamped to the leader's own recorded position (`quorumPositionBoundedByLeaderLog`, ConsensusModuleAgent.java:2830-2839 — the comment documents the followers-outrun-the-leader's-archive case).
- `updateLeaderPosition` (:2846-2871): advance the shared **commit-position counter** (`commitPosition.proposeMaxRelease(quorumPosition)`, :2863), publish `CommitPosition` to every follower (`publishCommitPosition`, :2873-2882) on change or on the 200ms heartbeat, sweep uncommitted side-state. Quorum regression is detected and reported (:2854-2859).

**The commit barrier — where "not yet committed" is physically enforced**: all consumption is bounded polling of the log image, so nothing can *read* past commit:
- Follower consensus module: `logAdapter.poll(min(notifiedCommitPosition, appendPosition))` (:2450-2451) — never applies past the leader-announced commit, never past its own disk.
- Every service replica (including the leader's): `logAdapter.poll(commitPosition.get())` (ClusteredServiceAgent.java:262), where `BoundedLogAdapter.poll` is `image.boundedControlledPoll(this, limit, fragmentLimit)` (aeron-cluster/src/main/java/io/aeron/cluster/service/BoundedLogAdapter.java:130-133). The commit-position counter is the *only* synchronization between consensus and service.

Pipeline: **append (leader pub) → record (each node's archive) → ack (position message) → quorum (top-k of recorded positions) → commit counter advance → bounded poll applies → service responds via the session's egress publication** (leader-only — a follower's `ClientSession.offer` returns a mocked value, ClusteredServiceAgent.java:666-668). An entry reaches the state machine only after a majority has it **on disk** — the lost-commit failure mode this defends against.

**Rollback of optimistic side-state**: the leader mutates some local state at *append* time, before commit. Each mutation is queued with its append position — `uncommittedTimers` (ConsensusModuleAgent.java:180, 848-850), `uncommittedClosedSessions`/`uncommittedNextCommittedSessionIds` (aeron-cluster/src/main/java/io/aeron/cluster/SessionManager.java:78, 82), `uncommittedPreviousState` (:2597-2601) — swept as commit passes (`sweepUncommittedEntriesTo`, :2931-2951) and **restored** if leadership is lost before commit (`restoreUncommittedEntries`, :2953-2990; sessions: SessionManager.java:1077-1096). A log-only-state design needs exactly this machinery at the edges.

#### 1.4 The election — Raft-shaped, but position-centric and archive-aware

An explicit 17-state machine (aeron-cluster/src/main/java/io/aeron/cluster/ElectionState.java:25-115): `INIT → CANVASS → NOMINATE → CANDIDATE_BALLOT/FOLLOWER_BALLOT → {LEADER_LOG_REPLICATION → LEADER_REPLAY → LEADER_INIT → LEADER_READY} / {FOLLOWER_LOG_REPLICATION → FOLLOWER_REPLAY → FOLLOWER_CATCHUP_* → FOLLOWER_LOG_* → FOLLOWER_READY} → CLOSED`, dispatched in `Election.doWork` (Election.java:182-261). A node is *born* into an election (`onStart` constructs one with `isNodeStartup=true`, ConsensusModuleAgent.java:354-368); runtime failures re-enter it (`enterElection`, :2992-3027) on leader-heartbeat timeout (:2379-2384), leader losing its active follower quorum (:2353-2358), log-recording stop (:2072-2081), or observation of a higher term (:929-934, 1085-1099).

- **CANVASS (pre-vote)**: every node advertises `(logLeadershipTermId, appendPosition)` (`publishCanvassPosition`, Election.java:1226-1245) every 100ms (`ELECTION_STATUS_INTERVAL_DEFAULT_NS`, ConsensusModule.java:783). A node nominates itself only if it *can win*: immediately if unanimous, or after the deadline if a quorum would vote for it (Election.java:714-721), where `willVoteFor` is the Raft up-to-dateness check — `logPosition != NULL_POSITION && compareLog(this, candidate) <= 0` on (term, position) (ClusterMember.java:1292-1298; `compareLog` :1173-1197). This pre-vote prevents a stale/partitioned node from disrupting a healthy cluster with doomed candidacies. Startup uses an extended 60s canvass (Election.java:697-699; ConsensusModule.java:759).
- **NOMINATE**: randomized delay `random.nextDouble() * (electionTimeoutNs >> 1)` (Election.java:717-718; election timeout default 1s, ConsensusModule.java:771) — Raft's split-vote randomization. Then `candidateTermId + 1` is **persisted to disk before requesting votes**: `ctx.nodeStateFile().proposeMaxCandidateTermId(...)` (:730-731), which `mappedFile.force()`es the node-state file (aeron-cluster/src/main/java/io/aeron/cluster/NodeStateFile.java:257-263, 273-284, 387-391). The candidate votes for itself (`ClusterMember.becomeCandidate`, ClusterMember.java:947-965) and sends `RequestVote(logLeadershipTermId, appendPosition, candidateTermId)` (Election.java:776-784).
- **Voting** (`onRequestVote`, Election.java:340-387): reject if `candidateTermId <= this.candidateTermId` (:357-359 — single vote per term, safe across restart because the term is fsync-persisted); reject if own log is more recent (`compareLog(this.logLeadershipTermId, appendPosition, …) > 0`, :361 — Raft Election Safety: the winner holds every committed entry); otherwise persist the higher term, vote yes, become `FOLLOWER_BALLOT` (:379-386).
- **Ballot counting** (`candidateBallot`, :748-788): unanimous positive → leader immediately; else after the election timeout, quorum positive **and zero negative** → leader (`isQuorumLeader`, ClusterMember.java:1015-1036); else back to CANVASS.
- **Leader ascension gated on quorum durability of its own log**: `LEADER_LOG_REPLICATION` (Election.java:803-820) does not advance until `quorumPosition >= appendPosition` — the new leader's entire log must be replicated *and recorded* on a majority before the term opens. Then `LEADER_REPLAY` re-applies its unapplied suffix (:822-860), `LEADER_INIT` creates the log publication/recording (:862-869), and `LEADER_READY` (:871-889) waits for `hasQuorumAtPosition` (ClusterMember.java:907-925) and **appends the term change into the log itself** as a `NewLeadershipTermEvent` entry (`appendNewLeadershipTermEvent`, ConsensusModuleAgent.java:1849-1859; encoder LogPublisher.java:278-319) before `electionComplete` (:1861-1899). Term boundaries are replicated state, applied at the identical log position everywhere.
- **Follower repair — truncate divergence, replicate gaps archive-to-archive**: on `NewLeadershipTerm`, a follower appended *past* the new term's base **truncates**: `onTruncateLogEntry` → `archive.truncateRecording(logRecordingId, logPosition)` (Election.java:454-467, 616-640; `truncateLogEntry`, ConsensusModuleAgent.java:1838-1847) — Raft's conflicting-suffix deletion, done directly on the recording. A follower *missing whole terms* pulls them from the **leader's archive into its own archive** (`FOLLOWER_LOG_REPLICATION`, Election.java:891-952; `newLogReplication` → `RecordingReplication`, ConsensusModuleAgent.java:2884-2919) without touching the live stream. A follower behind within the term does `FOLLOWER_CATCHUP`: the leader starts an archive replay to the follower's catchup endpoint (`onCatchupPosition`, :1102-1123), consumed as a second destination on the same log subscription, merging to live inside a window (`isCatchupNearLive`, :1979-1991; `followerCatchup`, Election.java:1083-1107). Finally `FOLLOWER_READY` acks its position to the leader (:1160-1174).
- **Split-brain prevention in steady state**: any higher-term evidence throws the node back into election (ConsensusModuleAgent.java:929-934, 1025-1030, 1085-1099); a leader without an active quorum steps down (:2353-2358); commit only advances via quorum of current-term acks. Appointed-leader mode exists (Election.java:709-712); single-node clusters short-circuit the ballot (:677-685).
- The `RecordingLog` (term → recordingId/termBaseLogPosition/logPosition + snapshots) is kept coherent at each transition with configurable fsync (`ensureRecordingLogCoherent`, Election.java:1485-1515).

#### 1.5 ClusterSession lifecycle — sessions are replicated state; keep-alives are not

- **Open**: connects arrive on ingress (`onSessionConnect`, SessionManager.java:240-289); non-leaders answer REDIRECT-to-leader (:263-267). On the leader the session runs an async connect + authenticator pipeline (`processPendingSessions`, :583-761); on `AUTHENTICATED` the open is **appended to the log**: `session.appendSessionToLogAndSendOpen(logPublisher, …)` (:634-655; aeron-cluster/src/main/java/io/aeron/cluster/ClusterSession.java:347-368; `LogPublisher.appendSessionOpen` carries responseChannel/streamId/principal, LogPublisher.java:146-178). Every replica applies the `SessionOpenEvent`: the consensus module rebuilds it (`onReplaySessionOpen`, SessionManager.java:478-505) and every service container creates an identical `ClientSession` (`ClusteredServiceAgent.onSessionOpen`, ClusteredServiceAgent.java:505-533). Session state — including the `nextSessionId` high-water mark — is derived only from the log and snapshots (`snapshotSessions`, SessionManager.java:1107-1119), so it is byte-identical on every node.
- **Close**: also a log entry with a `CloseReason` — client request (`onSessionClose`, :291-309), service action (`onServiceCloseSession`, :454-476), or **timeout decided by the leader** (`checkSessions`, :841-930).
- **Keep-alive is deliberately NOT logged**: `onSessionKeepAlive` refreshes a leader-local `timeOfLastActivityNs` (ConsensusModuleAgent.java:811-822), a field explicitly marked `transient` (ClusterSession.java:73). Liveness *signals* stay off the log; only the timeout *decision* (a `SessionCloseEvent(TIMEOUT)`) is replicated.
- Uncommitted opens/closes are rollback-tracked as in §1.3 (SessionManager.java:1057-1096).

#### 1.6 Timers through the log — the determinism crown jewel, step by step

1. **Schedule**: the service calls `Cluster.scheduleTimer(correlationId, deadline)` → an IPC message to the consensus module (ClusteredServiceAgent.java:367-372), *not* a local timer. The CM schedules it in a `TimerService` (`onScheduleTimer`, ConsensusModuleAgent.java:1405-1415). Deadlines are in *cluster time*.
2. **Expiry polls only on the leader**: `timerService.poll(timestamp)` sits in the leader branch of `consensusWork` (:2418-2422) with the cycle's single cluster-time sample. Followers hold the same scheduled set but never poll it — it exists so any of them can take over.
3. **Expiry is an append, not a callback**: the `TimerHandler` is the agent itself — `onTimerEvent(correlationId)` appends a `TimerEvent(correlationId, leadershipTermId, timestamp)` entry (:844-855; `LogPublisher.appendTimer`, LogPublisher.java:213-239). If the log is back-pressured the handler returns `false` and **the timer stays scheduled** (contract: aeron-cluster/src/main/java/io/aeron/cluster/TimerService.java:29-37; `PriorityHeapTimerService.poll` halts the sweep on `false`, aeron-cluster/src/main/java/io/aeron/cluster/PriorityHeapTimerService.java:72-83). No fire is lost to backpressure.
4. **Application is log-position-identical everywhere**: each service sees the `TimerEvent` through its bounded log adapter and invokes `service.onTimerEvent(correlationId, timestamp)` (BoundedLogAdapter.java:169-180 → ClusteredServiceAgent.java:498-503). The state machine observes time only as data in the log — no wall-clock on the apply path, ever.
5. **Replica bookkeeping**: applying a `TimerEvent` cancels the local copy of the scheduled timer (`onReplayTimerEvent`, ConsensusModuleAgent.java:1495-1501). If the cancel misses (the service's schedule IPC hasn't arrived yet during replay), the expiry is counted in `expiredTimerCountByCorrelationIdMap` and the *next* schedule for that correlationId is swallowed (:1405-1415) — the async service-IPC vs. log-replay race made deterministic by pairing schedules against already-applied expiries.
6. **Failover**: fired-but-uncommitted timers (`uncommittedTimers`, :848-850) are **re-scheduled with deadline 0** on leadership loss (`restoreUncommittedEntries`, :2955-2965) so the new leader re-fires them — at-least-once across failover, exactly-once in the committed log. Live timers are snapshotted (`timerService.snapshot`, :3183) and reloaded (`onLoadTimer`, :699-703).

Implementations are pluggable: a zero-steady-state-allocation priority heap with a `Timer` free-list (PriorityHeapTimerService.java:284-288; caveat: equal deadlines mutually unordered, :29-34) or a timer wheel (WheelTimerService.java).

`PendingServiceMessageTracker` (aeron-cluster/src/main/java/io/aeron/cluster/PendingServiceMessageTracker.java) closes the last determinism hole: service-originated ("self") messages also round-trip through the log — enqueued in an `ExpandableRingBuffer` under a synthetic negative session id embedding the serviceId (`serviceSessionId`, :296-299), appended by the leader's duty loop (`messageAppender`, :207-233), swept on commit (leader :251-268; follower via log feedback :107-111), restored on leadership change (:122-131), and consistency-verified against snapshots (`verify()`, :155-195).

#### 1.7 The service container — ack barrier and snapshot boundary

- **ServiceAck**: every lifecycle barrier (start/recovery, log join, snapshot, termination) is acked by each service as `(logPosition, ackId, relevantId, serviceId)`; the CM demands in-sequence acks and throws on mismatch (`ServiceAck.hasReached`, aeron-cluster/src/main/java/io/aeron/cluster/ServiceAck.java:59-79; `awaitServicesReady`, ConsensusModuleAgent.java:1757-1794). `relevantId` doubles as client id at start and snapshot recordingId at snapshot ack (ClusteredServiceAgent.java:796-798, 1079-1083).
- **Snapshot is a log entry**: `ClusterActionRequest(SNAPSHOT)` is appended (`checkClusterControlToggle` → `appendAction`, ConsensusModuleAgent.java:2496-2504, 2643-2646), so every replica reaches the snapshot decision at the same position; `LogAdapter` returns `Action.BREAK` at the action to stop the poll exactly there (aeron-cluster/src/main/java/io/aeron/cluster/LogAdapter.java:261-277). Each service snapshots its state to its own archive recording and acks the recordingId (`executeAction` → `onTakeSnapshot`, ClusteredServiceAgent.java:1055-1090, 986-1017); the CM snapshots its own state — sessions, timers, pending service messages, id counters (`snapshotState`, ConsensusModuleAgent.java:3159-3191) — and records all recordingIds in the RecordingLog with fsync (`takeSnapshot`, :3091-3129).
- **Recovery**: the CM publishes the recovery plan via a `RecoveryState` counter (`addRecoveryStateCounter`, :2783-2808), each service loads its snapshot and acks (`recoverState`, ClusteredServiceAgent.java:763-812), then everyone replays the committed log tail.
- Mechanical-sympathy detail: the service agent's hot field is isolated with 64-byte cache-line padding classes (ClusteredServiceAgent.java:77-121).

### 2. Three-lens reconciliation

**Lens 1 — design that carries to Conclave:**
- Single-threaded consensus duty loop, one time sample per cycle → carries directly; it *is* Conclave's determinism spine made concrete.
- Log stream = replication; acks are positions → carries as the L4/L5 target shape: O(1) replication state per follower, no per-entry bookkeeping.
- Commit = k-th largest **recorded** position; apply via bounded poll of a commit counter → carries; it fuses L5 with L6 (an ack already means "on disk") and makes the commit barrier a single release-store counter.
- Timers/sessions/term-changes/snapshot-triggers as log entries; keep-alives leader-local → carries verbatim to L9.
- Uncommitted side-state rollback queues → carries; any leader-side optimistic mutation needs an append-position-tagged undo log.
- Pre-vote canvass + fsync'ed candidateTermId + randomized nomination + quorum-holds-full-log gate → carries to L7.
- Archive-to-archive gap replication + truncate-on-divergence → carries conceptually to L8, and constrains L6: design the durable-log format with truncate/extend/replicate-range in mind from the start.

**Lens 2 — GC-tax (D1)**: the steady-state hot path is engineered allocation-free — pre-allocated `rankedPositions` (ConsensusModuleAgent.java:241), `tryClaim` zero-copy claims, reusable SBE flyweights, timer free-list (PriorityHeapTimerService.java:284-288), `ExpandableRingBuffer`, padded hot fields. The Java tax appears as boxing-avoidance gymnastics (`Long2LongCounterMap`, `LongArrayQueue`), per-ack `new ServiceAck` (:2656), and cold-path allocation (a `new Election` + URI strings per election — acceptable). Nothing depends on GC; Aeron fights the JVM for what Rust gives by default (enums replace the nullable-`election` mode flag; ownership replaces the transient/rollback discipline).

**Lens 3 — D11 cloud/container-native**: clean. Log fan-out is **MDC over unicast UDP** — multicast is NOT required (`MDC_CONTROL_MODE_MANUAL` + explicit per-follower `addDestination`, ConsensusModuleAgent.java:1604-1613, 1630-1639); single-node degrades to IPC/spy (:1647-1660). Archives are plain files with configurable fsync. No io_uring or kernel bypass anywhere in cluster logic — Aeron's famous kernel-bypass numbers come from swapping the media driver *underneath*, exactly the layer D11 forgoes; the architecture survives on standard sockets. Cloud-tail risks to carry to Step-4.7: the busy-polling duty loop under CFS quota (a throttled duty cycle delays commit for the whole cluster), and the 10s/200ms/1s heartbeat/election constants (ConsensusModule.java:721-783) must be re-derived against our measured EBS fsync tails (S0.3), not copied.

**raft-rs/openraft vs. what Aeron adds — the D8-critical analysis:**
- A Raft library genuinely buys the *safety-critical control core*: term arithmetic, persisted vote, up-to-date check, commit-index rule, membership change — exactly where legacy Conclave's hand-roll produced its divergence hole, and where even Aeron needed subtle fixes (the comment at Election.java:571-573 admits the leader historically sent a wrong `leadershipTermId` in CommitPosition; the graceful-close and no-isActive-check vote subtleties at ClusterMember.java:967-1002, 1292-1297 are burned-in bug fixes). Mature libraries have pre-paid this class of bug.
- No Raft library gives the data plane, and Aeron proves how much that is: single-publication log fan-out, position acks, durability fused into commit, bounded-poll commit barrier, catch-up/replication of recordings, truncation, the session model, timers-through-log, pending service messages, service ack/snapshot barrier, ingress backpressure. By line count and drift-risk the cluster is overwhelmingly *not* Raft.
- The measurable friction: both raft-rs and openraft own replication — entries travel *inside* AppendEntries messages with per-batch acks, and openraft adds an async runtime to the hot path. Aeron's essence ("the log stream is the replication; consensus exchanges only positions") is architecturally incompatible with library-driven replication. raft-rs (tick-driven, sans-IO — you own loop, storage, transport) embeds far more naturally into an Aeron-style duty loop than openraft; but even raft-rs would serialize our framed log into protobuf `Message`s instead of one zero-copy stream. That delta is a measurable hypothesis — precisely what D8's library-first-then-gate stance requires.

### 3. Conclave mapping — D8 / L4 / L5 / L7 / L9

**D8 ranked options — ★ SUPERSEDED 2026-07-27 by the v1.21 resolution; retained as the PRE-RESOLUTION record of what was weighed. ★** SPEC §8 D8 is the authority: **option 2 (the Aeron-lineage build) was RESOLVED**, and option 1 was excluded STRUCTURALLY rather than out-measured — by the time L5 opened, the data plane a library would own had already shipped and been PAID-measured at L4.1b (`repl-ack-rt`, `session-tcp-repl-rt`), so adopting library-owned `AppendEntries` replication would have meant overturning frozen D20/D21/§9. Read the ranking below for the reasoning, not for the verdict. *(The ranked list below still reads "library evaluated FIRST per the frozen stance" — that stance was correct and was honoured; it is what made the exclusion argument have to be earned rather than assumed.)*

**D8 ranked options (library evaluated FIRST per the frozen stance):**
1. **raft-rs embedded in a Conclave duty loop** — single thread owns a `RawNode`; Conclave L2/L3 carries the messages; Conclave L6 implements `Storage`. Drift hypothesis: per-entry protobuf encode/decode + entry copies into `Message`s + ready-loop round trips cost tail vs. the L4 replication floor. Measurement that decides: L5 tail-vs-offered-rate curve of raft-rs 3-node commit vs. (a) the L4 one-follower baseline and (b) option 2's prototype; D4 threshold applies.
2. **Aeron-lineage hybrid** — library (or minimal verified core) for the election/term/vote control plane only; Conclave-native data plane: single-writer log stream to followers, position acks, commit = top-k of durable positions, bounded-poll apply. This is what Aeron's design most strongly argues for. Drift hypothesis: near-floor; cost is owning log-matching/truncation correctness — the legacy divergence hole must have an adversarial regression test before any hand-rolled truncation ships.
3. **openraft** — full framework, async storage/network traits. Lowest implementation risk, highest structural drift risk (task hops on the apply path collide with SPEC §5 forbidden-patterns unless measured innocent). Evaluate only if raft-rs integration proves awkward.
The gate arbitrates 1 vs 2; Aeron's lesson is to make the comparison *at the data plane*, where the options actually differ. **★ HOW IT ACTUALLY RESOLVED (v1.21):** the comparison WAS made at the data plane, exactly as this line prescribes — but by the L4.1b PAID campaign measuring the shipped Aeron-lineage data plane, not by building option 1 to race it. What remained for a library to own at L5 had shrunk to a top-k pure function, a monotone watermark, and one apply bound. **The refutation condition is recorded in SPEC §8 D8 and it is cheap:** if the L5 gate breaches D4/D12 for STRUCTURAL reasons, a **$0 local** raft-rs differential (3 in-process mem-nodes vs the shipped in-process leader+followers, wire removed as common-mode) is built before any further paid spend and D8 re-opens. A full PAID raft-rs arm was rejected as cost without decision power.

**L4 (replication to one follower)**: adopt stream-replication — leader log writer publishes; follower durability stage records; follower reports one recorded position. Baseline = L3 transport floor + S0.3 fdatasync floor; Aeron predicts replication adds one send + one small position message over those floors.

**L5 (majority commit)**: port `quorumThreshold = n/2+1` and the allocation-free top-k insertion over recorded positions (ClusterMember.java:853-895) — **with the load-bearing invariant the insertion code alone does not show: k is FIXED by the CONFIGURED member count, never recomputed from live membership.** The carrier is the allocation site: `rankedPositions = new long[ClusterMember.quorumThreshold(activeMembers.length)]` — sized ONCE at construction (ConsensusModuleAgent.java:241). `isActive` gates whether a member CONTRIBUTES a position, never the size of the quorum; with fewer than k contributors the zero-filled last slot stays 0, and `commitPosition.proposeMaxRelease(0)` cannot raise the monotone watermark (ConsensusModuleAgent.java:2863) ⇒ commit STALLS, which is the safe behavior. A dynamic k recomputed from currently-open links silently reverts a majority-dead cluster to leader-local commit under a majority label — the exact failure quorum commit exists to prevent (this error was made and corrected at the L5 opening consult, 2026-07-27; the correction is the reason this paragraph names the allocation line). Commit surface = one release-store counter; apply = bounded reads against it. Measured claim to defend: commit latency ≈ max(leader fdatasync, fastest-majority follower fdatasync + RTT) — our S0.3 EBS tail data plugs directly into that model.

**L7 (election)**: port the state-machine shape — pre-vote canvass with up-to-date check before nominating; fsync candidate term before voting/nominating; quorum-with-no-negatives ballot; leader opens the term only after a quorum durably holds its full log; term change as a log entry; follower repair = truncate → replicate range → catch-up → merge live. With a library core (option 1) most of this comes free, but repair of *our* L6 log (truncation, range replication) is ours regardless.

**L9 (timers/sessions through the log)**: copy the Aeron pattern wholesale — leader-only expiry polling in cluster time; expiry = log append with backpressure-safe retention (handler returns false → timer kept); replicas cancel-on-apply with the paired-count trick for replay races (ConsensusModuleAgent.java:1405-1415, 1495-1501); keep-alives leader-local with only timeout *decisions* logged; session open/close as log entries carrying the response route; uncommitted rollback queues; timers+sessions in every snapshot.

### 4. Top lessons

1. **Replication is a stream, not an RPC**: append-to-log and send-to-followers are one write on one publication, and followers ack a single monotone *recorded* position — per-follower consensus state collapses to one `long` (ConsensusModuleAgent.java:1630-1639, 2693-2718).
2. **Commit is a durability quorum enforced by bounded reads**: commit = k-th largest archive-recorded position, and no consumer — consensus or service — can physically read past it (ClusterMember.java:867-895; ClusteredServiceAgent.java:262).
3. **If it affects state it is a log entry; if it is only liveness it must not be**: timers, session opens/closes, term changes, and snapshot triggers are replicated entries applied at identical positions, while keep-alives/heartbeats stay off the log (ConsensusModuleAgent.java:844-855; SessionManager.java:634-655; ConsensusModuleAgent.java:811-822).
4. **Election safety lives in three small, easily-botched details**: fsync the candidate term before voting or nominating; never grant a second vote in a term; gate the new leader on a quorum durably holding its entire log before the term opens (NodeStateFile.java:273-284, 387-391; Election.java:357-361, 803-820).
5. **A production cluster is ~90% not-Raft**: sessions, timers, catch-up, truncation, snapshots, service barriers, and uncommitted-state rollback dwarf the vote/term core — a Raft library can de-risk the core, but the drift-relevant surface Conclave must build and measure is the data plane either way.

---

## The Archive & Durability

### 1. How Aeron does it

#### 1.1 The recording write path

The archive records a live Aeron stream (an `Image`) to disk via `RecordingSession` → `RecordingWriter`. The write path is a poll loop, not a per-message callback:

- `RecordingSession.record()` drains the image in **blocks**: `image.blockPoll(recordingWriter, blockLengthLimit)` (aeron-archive/src/main/java/io/aeron/archive/RecordingSession.java:236). The block limit is `min(termBufferLength, fileIoMaxLength)` (RecordingSession.java:80), and `FILE_IO_MAX_LENGTH_DEFAULT = 1024 * 1024` — **1 MiB** (aeron-archive/src/main/java/io/aeron/archive/Archive.java:283).
- `RecordingWriter.onBlock()` does one positional-write loop of the whole block into the current **preallocated segment file**, then the (conditional) barrier (aeron-archive/src/main/java/io/aeron/archive/RecordingWriter.java:130-140):

```java
int fileOffset = segmentOffset;
do { fileOffset += recordingFileChannel.write(byteBuffer, fileOffset); }
while (byteBuffer.remaining() > 0);

if (forceWrites)
{
    recordingFileChannel.force(forceMetadata);   // RecordingWriter.java:137-140 — THE barrier
}
```

- Segment files are fixed-size and preallocated with `RandomAccessFile.setLength(segmentLength)` (RecordingWriter.java:216-217); at a segment boundary the channel is closed and the next file opened (`onFileRollOver`, RecordingWriter.java:232-245). When syncing is on, the **directory** is also forced on file creation so the new file's existence survives a crash (RecordingWriter.java:219-222; helper `channelForDirectorySync`, Archive.java:3904-3918).
- Only **after** `onBlock` returns (i.e., after the write *and* the optional force) does the session publish progress: `this.position.setRelease(recordingWriter.position())` (RecordingSession.java:236-239).

#### 1.2 The durability/fsync policy — the exact answer

The barrier is governed by one integer, `fileSyncLevel`:

```java
forceWrites   = ctx.fileSyncLevel() > 0;   // RecordingWriter.java:88
forceMetadata = ctx.fileSyncLevel() > 1;   // RecordingWriter.java:89
```

The archive configuration defines the design space explicitly (Archive.java:340-357): **0 — normal writes; 1 — sync file data (`force(false)` ≈ fdatasync); 2 — sync file data + metadata (`force(true)` ≈ fsync)**. Property `aeron.archive.file.sync.level` (Archive.java:349). And the default:

```java
public static final int FILE_SYNC_LEVEL_DEFAULT = 0;   // Archive.java:357
```

with the javadoc stating the tradeoff in plain words: *"Default is to use normal file writes which may mean some data loss in the event of a power failure."* (Archive.java:352). The catalog has its own level defaulting to the same value (`aeron.archive.catalog.file.sync.level`, Archive.java:368-376), validated to be ≥ the data level (Archive.java:1190-1193).

**So: by default Aeron never fsyncs on the recording path — not per fragment, not per segment, not ever during normal operation.** Durability at level 0 is page cache + OS writeback + (in the cluster) replication. When sync IS enabled, the barrier is paid **once per polled block (up to 1 MiB), not per message**, and the progress counter only advances after the barrier — group commit is structural: while the writer is inside `force()`, the log buffer accumulates the next block for free.

The same knob governs every other durable artifact:
- The cluster's `RecordingLog` (term/snapshot index): `force()` is a no-op unless `fileSyncLevel > 0` (aeron-cluster/src/main/java/io/aeron/cluster/RecordingLog.java:604-617).
- Even the **Raft vote state** (`candidateTermId` in `node-state.dat`) is an mmap'd file forced only if `fileSyncLevel > 0` (aeron-cluster/src/main/java/io/aeron/cluster/NodeStateFile.java:387-393).
- The cluster's own `FILE_SYNC_LEVEL_DEFAULT = 0` (`aeron.cluster.file.sync.level`, aeron-cluster/src/main/java/io/aeron/cluster/ConsensusModule.java:905-911), and the cluster context inherits the archive's setting (ConsensusModule.java:1590).

Textbook Raft says term/vote must be durable before responding; Aeron's default deliberately relaxes even that — a node that loses page cache (host power loss) is treated as failed-and-recoverable from peers, not as a node that must trust its own disk.

#### 1.3 RecordingPos — the durable-position counter that IS the consensus input

`RecordingPos` is a shared-memory counter ("rec-pos") keyed by recording/session/archive id (aeron-archive/src/main/java/io/aeron/archive/status/RecordingPos.java:32-69). This is the load-bearing design move — the cluster's replication protocol consumes it directly:

- The consensus module **finds the archive's counter for the log recording and adopts it as its `appendPosition`**: `tryCreateAppendPosition` (aeron-cluster/src/main/java/io/aeron/cluster/ConsensusModuleAgent.java:2659-2684).
- Followers send that recorded position to the leader (`updateFollowerPosition`, ConsensusModuleAgent.java:2686-2718).
- The leader ranks positions and takes the majority-reached one: `ClusterMember.quorumPosition` (aeron-cluster/src/main/java/io/aeron/cluster/ClusterMember.java:867-895; majority threshold `(n>>1)+1` at :853-856), bounded by its own append position — with a code comment acknowledging followers can out-persist a slow leader archive (ConsensusModuleAgent.java:2830-2839).
- Commit: `commitPosition.proposeMaxRelease(quorumPosition)` and broadcast to followers (ConsensusModuleAgent.java:2846-2882).
- Services apply strictly bounded by the commit position: `image.boundedControlledPoll(...)` with `maxLogPosition` (aeron-cluster/src/main/java/io/aeron/cluster/service/BoundedLogAdapter.java:110-132), and client responses are emitted by the service after applying — so **the client-visible ack is gated on quorum-*recorded*, where "recorded" means whatever `fileSyncLevel` says it means.**

This is why the fsync policy is a *knob and not a fork*: moving the barrier changes the meaning of the counter, and nothing else in the protocol has to know.

#### 1.4 Replay — ReplaySession and RecordingReader

- `ReplaySession` (the archive's replay engine) reads segments with positional `FileChannel.read` into a reused buffer (`readRecording`, aeron-archive/src/main/java/io/aeron/archive/ReplaySession.java:504-524), patches session/stream ids, optionally verifies per-frame CRCs (:490-502), and ships whole batches with `publication.offerBlock` (:432). No mmap on the hot replay path; one pread + one block-offer per batch.
- Crucially it can **chase a live recording**: the replay is bounded by a `limitPosition` counter (the live recording's rec-pos), and `notExtended()` keeps extending the stop position while the recording grows (ReplaySession.java:368, 538-572). This "bounded live replay" is the primitive under follower catch-up.
- `RecordingReader` is the simpler mmap'd read-only variant (maps a whole segment, aeron-archive/src/main/java/io/aeron/archive/RecordingReader.java:211-214).

#### 1.5 The Catalog — metadata, and crash recovery without metadata syncs

The `Catalog` is one mmap'd file of SBE-encoded recording descriptors with an in-memory id→offset index (aeron-archive/src/main/java/io/aeron/archive/Catalog.java:56-96). Descriptor updates (e.g., `recordingStopped`) checksum the record then force **only per `fileSyncLevel`** (Catalog.java:624-634); an unconditional fsync happens only at close (Catalog.java:1256).

Because stop positions aren't durably updated per write, crash recovery **derives** them: `recoverStopOffset` scans the last segment for the final valid fragment, and if the last fragment straddles a page boundary and fails checksum validation, it **truncates** it as a suspected torn write (Catalog.java:1260-1324; straddle test `fragmentStraddlesPageBoundary`, :1246-1249). Recovery-by-scan replaces durability-by-metadata-sync.

#### 1.6 Snapshots — a recording like any other

`takeSnapshot` (aeron-cluster/src/main/java/io/aeron/cluster/ConsensusModuleAgent.java:3091-3129): the consensus module opens a snapshot **publication**, has the local archive record it (`archive.startRecording(channel, streamId, LOCAL, true)`, :3098), serializes state onto it (zero-alloc `tryClaim`; aeron-cluster/src/main/java/io/aeron/cluster/service/ServiceSnapshotTaker.java:37-69) between `markBegin`/`markEnd` markers stamped with `logPosition` and `leadershipTermId` (aeron-cluster/src/main/java/io/aeron/cluster/service/SnapshotTaker.java:87-119). It then spins until **RecordingPos reaches the publication position** (`awaitRecordingComplete`, :3131-3144), appends one snapshot entry per service to the `RecordingLog`, and forces that index once (`recordingLog.force(ctx.fileSyncLevel())`, :3125). Consistency comes from the protocol, not I/O: the snapshot is taken at a log position all services have ACKed, so *snapshot(P) + log after P* is exact. Each service writes its **own** snapshot recording per `serviceId` (:3115-3123).

Recovery: `RecordingLog` — a small append-only file of leadership-term + snapshot entries (aeron-cluster/src/main/java/io/aeron/cluster/RecordingLog.java:47-95) — yields a recovery plan; the `RecoveryState` counter advertises leadershipTermId/logPosition/snapshot-recording-ids to services (aeron-cluster/src/main/java/io/aeron/cluster/service/RecoveryState.java:30-58); services replay their snapshot recording as an image poll with BEGIN/END marker validation (aeron-cluster/src/main/java/io/aeron/cluster/service/ServiceSnapshotLoader.java:84-142); then the remaining log is replayed **through the same LogAdapter as live traffic** (`LogReplay`, aeron-cluster/src/main/java/io/aeron/cluster/LogReplay.java:39-118; `archive.startReplay` at :57; applied via `replayLogPoll` → `commitPosition.proposeMaxRelease`, ConsensusModuleAgent.java:1801-1823).

#### 1.7 Follower catch-up — a three-rung ladder, one log

From `Election`:
1. **Archive-to-archive replication** for bulk history: `followerLogReplication` (aeron-cluster/src/main/java/io/aeron/cluster/Election.java:891-952) drives `RecordingReplication` → `archive.replicate(srcRecordingId, ...)` from the **leader's archive** into the follower's own log recording (aeron-cluster/src/main/java/io/aeron/cluster/RecordingReplication.java:51-74).
2. **Local bounded replay** to apply what's recorded but unapplied: `followerReplay` replays `[logPosition, min(appendPosition, commitPosition)]` (Election.java:954-1012).
3. **Live-merge catch-up**: the follower sends its catchup endpoint (`followerCatchupInit`, Election.java:1014-1038); the leader starts an **open-ended live replay** of its own log recording to that endpoint with the *same session id as the live log publication* (`archive.startReplay(logRecordingId, logPosition, Long.MAX_VALUE, ...)`, ConsensusModuleAgent.java:1102-1123) — the follower's multi-destination log subscription merges replayed history with the live stream, and the leader stops the replay once the follower catches up (ConsensusModuleAgent.java:1903-1920).

### 2. Three-lens reconciliation

**The D7 headline: Aeron's durability design is Conclave's Branch B by default, with Branch A available as a one-integer configuration on the identical architecture.** In the code: the commit/ack path contains **no fsync at the default `fileSyncLevel=0`** (Archive.java:357, ConsensusModule.java:911) — durability is quorum-in-page-cache; setting level 1 moves `force()` inside the recording block loop **before** the append-position counter advances (RecordingWriter.java:137-140 → RecordingSession.java:239), which *is* fsync-before-ack with structural group commit. Aeron does not choose between A and B — it makes the barrier a policy on a position watermark that the consensus protocol consumes opaquely. That is the strongest possible endorsement of Conclave's pre-registered fork being a **runtime policy, not an architectural fork**.

**Carries (measure-first lens):** block-poll recording off the hot path; durable-position-as-counter; preallocated segments; recovery-by-scan; snapshot-as-recording; replay-through-the-live-apply-path. Every one is a hypothesis the gate must re-earn, but none contradicts a frozen decision.

**GC-tax (D1):** the entire path is allocation-free steady-state Java (reused direct buffers, `tryClaim`, shared-memory counters, block writes) — it's already written "in Rust with Java syntax"; Rust inherits it without translation tax. `FileChannel.force(false/true)` maps exactly to `fdatasync`/`fsync` — the very primitive S0.3 measured.

**D11 (cloud/container-native):** fully compatible — plain pwrite + fdatasync on regular files, no io_uring, no O_DIRECT, no privileges. Two cloud-specific observations the gate must confront: (a) on EBS, fdatasync buys durability *within one AZ's replicated volume*, while quorum-replication across nodes (Branch B) can span AZs — for host-loss failure models, cross-AZ quorum-in-memory is arguably **stronger** than single-volume fsync; (b) guest page cache survives process crash and is lost only on host/kernel failure, so Branch B's real exposure is *correlated host failure of a quorum* — that is the risk statement D7 must price, not "any crash loses data."

**What the gate must prove:** (i) a **page-cache write floor** (pwrite, no barrier) as the Branch-B recording cost — a new floor probe, expect µs-class vs the ~1.5 ms barrier; (ii) Branch A's amortization curve: with the measured ~1.4–1.6 ms p99.9 / ~100 barriers/sec EBS floor, block-amortized barriers cap durable throughput near `barrier_rate × block_size` (~100 MB/s at 1 MiB blocks) while **adding the full ~1.5 ms to ack-path p99.9** — the tail-vs-offered-rate curve must show that plateau; (iii) Branch B's ack tail = quorum network RTT (the L4/L5 floors), with fsync moved entirely off-path.

### 3. Conclave mapping (D7 / L6 / L8) — ranked options

1. **Resolve D7 as a sync-level policy on a durable-position watermark** (Aeron lineage: `fileSyncLevel` + `RecordingPos`). Rust shape: a recorder that block-drains the log ring, pwrites into preallocated segments, optionally fdatasyncs per block, then release-stores a `durable_position: AtomicU64`; consensus quorums over positions and never learns the policy. Drift hypothesis: level 0 adds ~0 to the ack path (recording is off-path); level 1 adds the S0.3 ~1.5 ms barrier to ack, amortized per block. Measurement: one L6 benchmark, two policy settings, tail-vs-offered-rate diffed against the S0.3 floor.
2. **Group commit as structure, not scheduling** (Aeron lineage: `blockPoll` + force-then-publish). No batch timers, no commit queues: whatever accumulated in the ring during the previous fdatasync is the next block. Measurement: observed barriers/sec vs offered rate must converge to the ~100/sec device cap while message throughput keeps scaling.
3. **Preallocated fixed-size segments + recovery-by-scan** (Aeron lineage: `setLength`/rollover + `recoverStopOffset` page-straddle truncation). Avoids per-write metadata syncs (the fdatasync-vs-fsync difference on the floor) and makes crash recovery a bounded scan with checksum-backed torn-write truncation; fsync the *directory* only on segment creation, only in Branch A. Measurement: L8's recovery floor includes the one-segment scan cost.
4. **Snapshot = a recording through the same machinery** (Aeron lineage: `SnapshotTaker`/`RecordingLog`). Serialize state as log-format messages into the same durable writer; index with a tiny append-only term/snapshot file forced once per snapshot; recover as snapshot-load + bounded replay **through the production apply path** (LogReplay's reuse of LogAdapter). Guards determinism by construction — recovery exercises the same code as live.
5. **Catch-up ladder for L8** (Aeron lineage: replicate → bounded replay → live-merge). Bulk history via archive-to-archive copy, local replay to the commit bound, then a live-chasing replay merged into the same subscription (Aeron uses a session-id trick over multi-destination; Conclave needs a D11-safe unicast merge). Recovery gets its own measured floor: the replay read path (pread + block-publish) is the L8 benchmark, distinct from the write floor.

### 4. Top lessons

1. **Aeron does not fsync on the commit path by default — anywhere:** archive data, catalog, cluster recording-log, even Raft vote state all default to `fileSyncLevel=0` (Archive.java:357; ConsensusModule.java:911; NodeStateFile.java:387-393); durability is quorum-replicated page cache — replication-as-durability (Branch B) is the Aeron-blessed default posture.
2. **Branch A vs Branch B is one architecture with one knob**, because the ack unit is a durable-position watermark published only after the (optional) barrier (RecordingWriter.java:137-140 → RecordingSession.java:239) — the consensus protocol consumes positions and never learns the policy.
3. **When the barrier is paid, it is paid per block (≤1 MiB), never per message** (RecordingSession.java:80,236; Archive.java:283), and group commit falls out of the poll-loop structure — turning a ~100-barriers/sec EBS cap into ~100 MB/s of durable log while the latency cost stays a visible, honest ~1.5 ms on the ack tail.
4. **Crash recovery by scan (checksum + page-straddle truncation over preallocated segments) substitutes for per-write metadata durability** (Catalog.java:1246-1324), keeping the floor at fdatasync rather than fsync and the catalog off the hot path.
5. **Snapshots and catch-up are the log, reused:** a snapshot is just another recording taken at an all-services-ACKed position (ConsensusModuleAgent.java:3091-3129), and follower recovery is replicate + replay + live-merge through the same apply path (Election.java:891-1038) — so Conclave's L8 floor is a replay-read benchmark, not new machinery.

---

## Cross-cutting synthesis — the through-lines and where Conclave must diverge

Reading all five subsystems together, four through-lines recur, and three deliberate divergences stand out.

### The four through-lines (copy these)

1. **One coordinate system: the monotonic u64 position.** Every subsystem speaks positions, never offsets — the log appends at a position, the sender transmits to a position, the receiver rebuilds at a position, the archive records to a position, the follower acks a position, commit is a position, apply is bounded by a position, snapshots are taken at a position, catch-up targets a position. Flow control, replication, durability, recovery, and back-pressure all reduce to *comparing two longs*. Conclave should adopt this from L2: everything is a `Position(u64)`.

2. **One synchronization primitive: the release-store watermark read with acquire.** The frame length word, the tail counter, the subscriber position, the publisher limit, the recording position, the commit position — all are single-writer atomic longs published with release and read with acquire. There are no locks and almost no CAS on any hot path (the multi-writer appender's XADD is the lone exception, and it is opt-in). Conclave's `&mut`-enforced single-writer makes this the *default* shape rather than a discipline.

3. **One structural rule: hot paths are single-writer, allocation-free loops; everything rare is exiled to a management duty.** Setup, allocation, loss scanning, flow-control math, timers, membership changes, cleaning — all run on a conductor/management path and communicate to the hot paths only via SPSC command rings, atomic positions, and seqlocks. The hot path does one subtraction (window check) and one deadline compare. This *is* the split-path hypothesis, and Aeron proves it at scale — but Conclave still measures it per layer (D2).

4. **One determinism rule: state changes are log entries; time is a stamped field.** The leader stamps cluster-time into each entry; every replica derives "now" from the log and applies at identical positions; timers fire as appends; sessions are replicated; keep-alives are not. Nothing on the apply path reads a clock or an RNG. Conclave's spine, already solved by the giant.

### The three deliberate divergences (where the giant does not lead)

1. **Transport delivery.** Aeron's kernel-bypass + multicast + dedicated-NIC delivery is exactly what D11 forbids. The *reliability design* (SETUP/SM/NAK, position flow control, log-as-retransmit-buffer) is portable and Aeron even ships the multicast-free variant (MDC unicast fan-out); but the *mechanism* that makes its headline numbers is off-limits. Conclave measures TCP first (the D9 null hypothesis), hand-rolls reliable unicast UDP only if the gate justifies it, and targets standard-Aeron-class, not Premium.

2. **The GC tax.** A large fraction of Aeron's machinery — flyweight-reuse plumbing, `UnsafeBuffer`, object pools, per-thread ByteBuffer duplicates, thread-local scratch — exists solely to avoid JVM allocation. Rust deletes all of it: view structs over `&[u8]` are free, drop is deterministic, ownership is compile-checked. Copy Aeron's *layouts, padding, batching, and ownership*; skip its *reuse plumbing*. Roughly: keep the mechanical sympathy, drop the GC refund.

3. **Enforcement, not just design.** Aeron's single-writer premise is convention + Javadoc the language cannot prove; its worst historical bugs (the term/vote durability subtleties, the wrong-leadershipTermId-in-CommitPosition fix, the vote-safety corner cases the cluster section cites) are exactly the class Rust's type system and Conclave's adversarial loop can pre-empt. Where Aeron relies on discipline, Conclave should rely on the borrow checker and the drift/security gates — that is the rebuild's structural advantage over even the giant.

### The single most important lesson

**The log is not a component of the system; it is the system.** Aeron's power comes from refusing to build separate machinery for IPC, wire format, replication, retransmit, durability, and recovery — all six are views of one memory-mapped, position-indexed, single-writer log. Conclave has already, without having read Aeron, arrived at the same primitive: the S0.4 shared-memory floor *is* the mapped log buffer's speed-of-light, and the design doc named it "the mechanism underlying the eventual log buffer." The ladder from here (L1 framing → L2 log → L4 replication → L6 durability → L8 recovery) is, in Aeron's telling, not six different problems — it is one log, measured six times. Build it that way, and measure each view against the floor beneath it.
