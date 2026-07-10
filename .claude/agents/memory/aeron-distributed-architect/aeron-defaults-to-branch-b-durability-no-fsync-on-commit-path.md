Aeron (v1.53, `../aeron/`) DEFAULTS to `fileSyncLevel=0` — NO fsync on the commit/ack
path, ANYWHERE: archive data (`Archive.java:357`), catalog (`Archive.java:368-376`),
cluster recording-log (`RecordingLog.java:604-617`), and even the Raft vote state /
candidateTermId (`NodeStateFile.java:387-393`; cluster default `ConsensusModule.java:905-911`).
Durability at the default is quorum-replicated page cache, not disk barriers — the javadoc
is explicit: "normal file writes which may mean some data loss in the event of a power
failure" (`Archive.java:352`).

This is the strongest code-grounded endorsement of Conclave's Branch B
(replication-as-durability) as the default posture, and it reveals the deeper truth:
Branch A (fsync-before-ack) vs Branch B is ONE architecture with ONE knob, because the
ack unit is a durable-POSITION watermark (`RecordingPos`; force-then-publish
`RecordingWriter.java:137-140` → `RecordingSession.java:239`) the consensus protocol
consumes opaquely. Moving the fsync barrier changes only what "recorded" means; nothing
else learns the policy. When the barrier IS paid (level 1) it is paid per polled block
(<=1 MiB), NEVER per message (`Archive.java:283`) — group commit is structural.

How to apply at D7/L6: resolve durability as a sync-level policy on a
`durable_position: AtomicU64` watermark, not an architectural fork. Measure a
page-cache-write floor (Branch B recording cost, expect us-class) against the S0.3
fdatasync-EBS ~1.5 ms floor (Branch A), and price Branch B's real risk as CORRELATED HOST
FAILURE OF A QUORUM, not "any crash loses data" (guest page cache survives process crash;
cross-AZ quorum-in-memory can be stronger than single-volume fsync). Full detail:
`AERON_REFERENCE.md` -> "The Archive & Durability". Competitive-reference caveat: Aeron's
published 43us/158us AWS tails are kernel-bypass Premium; the D11 fair target is
standard-Aeron-class.
