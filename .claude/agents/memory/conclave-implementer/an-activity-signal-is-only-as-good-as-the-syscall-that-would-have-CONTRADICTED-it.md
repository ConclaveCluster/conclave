# An activity signal is only as good as the syscall that would have CONTRADICTED it — an unfalsifiable "the peer is alive" is worse than the eviction it replaced

L5.0, the sharpest lesson of the slice. Round 1 fixed a real BLOCKER: a back-pressure ABORT was reported as
"nothing arrived", so a node that could not commit evicted the live client whose frame it was holding. The fix
— thread the ABORT as its own activity state and refresh the deadline from it — was correct, verified by
disassembly as free, and **removed the connection's only reclaim path.** While an ABORT pins a frame the node
consumes nothing, so it takes no `read()`; under a stall it produces no response, so `flush_send` takes no
`write()`. **With neither syscall running the peer's FIN/RST is PHYSICALLY UNOBSERVABLE**, so the signal is
unfalsifiable by construction: a hung-up client is indistinguishable from a saturating one, forever. The duty
loop never returns, the process never exits, a supervisor never restarts it, and it burns a core under
`--idle spin`. **Pre-fix: LOUD and RECOVERABLE. Post-fix: SILENT and PERMANENT.**

THE TEST TO APPLY TO ANY LIVENESS/HEALTH SIGNAL YOU ADD: *"in the state where this signal fires, what
observation could contradict it, and does the code actually make that observation?"* If the answer is "none",
you have not built a liveness signal; you have built an assumption with a timer attached. Write the answer
down next to the signal.

THE FIX SHAPE: **the refusal pays for itself — the ABORT path takes the read the rest of the cycle no longer
does.** Placing it on the ABORT return (rather than "every cycle with free tail") adds a syscall ONLY on
cycles already making no progress, so no measured path gains one. And state the RESIDUAL honestly: once the
peer has filled the bounded receive buffer there is no free tail, the read no-ops, and the blindness is back —
which is what makes a bounded no-progress budget non-optional rather than belt-and-braces.

TWO THINGS THAT LET THIS THROUGH A FULL REVIEW ROUND, both worth stealing:

1. **The whole first fix round exercised only a LIVE client.** A fix whose subject is "how we treat a peer"
   needs the peer-GONE arm in the SAME round, not the next one. When you add a retention rule, the reclaim
   arm is part of the fix, not a follow-up.
2. **Mutation-prove the NEW arm too.** Removing the added read must red the reclaim arms and leave the
   retention arms green — that differential is what proves the new arms test the new mechanism rather than
   overlapping the old ones. Measured here: 2 reclaim arms RED, 3 retention arms green.

ALSO — do not let a mutation-matrix ROW inherit a count across a round that adds arms. Row G was written when
the file held two tests and was re-measured at five: it reds four of them, and the fifth stays green for a
GOOD reason (its frame is pinned by a full LOG, which no commit rule can free). Record WHICH TESTS, never how
many; a corrected rationale carrying a stale number is still a false rationale.
