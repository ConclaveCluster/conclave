# A NON-DETERMINISTIC entry in a mutation matrix reads as correct or as wrong depending on which sample you drew — record the RATE and the MECHANISM, never a bare list membership

L5.0, the fifth correction of one matrix row, and the only one that was not staleness. A reviewer re-measured
a row-G entry, got **4/4 green**, and moved to DELETE it as structurally insensitive. My own earlier
re-measure had seen it RED and recorded it as a plain member. **Both were single-sample readings of a flaky
outcome.** Nine consecutive runs under the mutation: **8 RED, 1 green.**

The mechanism (worth knowing because it generalises): the test drives `run()` to CLIENT EOF on a thread and
asserts on the commit WATERMARK. The mutation makes the leader answer without waiting for an ack, so the
client gets its responses and hangs up *before the follower's ack necessarily lands* — whether the watermark
was raised at all by loop exit is a **race the mutation itself creates.** The sensitivity is real; the oracle
is not reliable.

WHY THIS IS WORSE THAN A STALE ENTRY: a stale entry is wrong every time and someone eventually notices. **A
flaky entry validates whichever conclusion the reader arrived with.** Delete it on a green sample and the
next person who sees a red sample adds it back — the row oscillates forever, each edit looking like diligent
re-measurement. Neither "delete" nor "keep" is right; the artifact has to say *which kind of entry it is*.

WHAT TO RECORD: the entry, marked NON-DETERMINISTIC, with **the measured rate (n runs, k red), the
mechanism, and an explicit instruction that a single run proves nothing in either direction.** That is the
only form a future reader cannot misread, and it costs three sentences.

THE MEASUREMENT RULE THAT WOULD HAVE CAUGHT IT FIRST TIME: **when a mutation-matrix entry is threaded, spawns
a process, or asserts on a value another thread advances, run it ≥5 times before recording it.** Determinism
is a property you check, not one you assume from a single green or red.

AND THE COMPANION RULE, from the same round: **a re-measurement produces a SET, and the set must REPLACE the
list — never be diffed against it.** Additions get noticed; SURVIVORS do not. A row that is a strict superset
of the truth looks identical to a correct row from the inside, which is exactly how a wrong entry survived
four honest re-measurements. Compare element-wise in BOTH directions.

Postscript, because it is the same failure in miniature: the paragraph announcing that the row's COUNT had
been removed cited a count while doing so — and the cited count was wrong, because it included this flaky
entry. **A declaration is not a mechanism.** After writing "no counts", grep the file for digits.
