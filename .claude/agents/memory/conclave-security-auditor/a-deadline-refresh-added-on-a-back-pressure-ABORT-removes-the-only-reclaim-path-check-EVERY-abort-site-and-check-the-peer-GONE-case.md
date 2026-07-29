# A liveness-deadline refresh added on a back-pressure ABORT closes the false-eviction hole and SILENTLY REMOVES THE ONLY RECLAIM PATH. Audit EVERY abort site separately (transient vs TERMINAL), and always test the peer-IS-GONE case, not just the peer-is-alive one

L5.0 (2026-07-27). Round 1 found a BLOCKER: a stalled majority evicted the leader's own LIVE client
(commit stalls ⇒ pending FIFO never drains ⇒ ingress ABORT/redelivers ⇒ the ABORT reported
`IngressActivity::None` ⇒ the idle timeout fired). The fix gave the ABORT its own
`IngressActivity::BackPressured` discriminant that re-anchors the deadline exactly as a dispatched
`Command` does. Structurally the fix is CORRECT and fail-closed: `BackPressured` is produced ONLY after
a COMPLETE, header-valid, session-bound, seq-monotonic, decodable frame on an AUTHENTICATED connection,
so the three D15 squatter defences (silent session / silent pre-auth squatter / partial-frame dribbler)
all still yield `None` and still time out, with their oracles untouched.

★ WHAT IT MISSED, AND THE REUSABLE REVIEW STEP. ★ The idle timeout was the connection's ONLY reclaim
mechanism, because while an ABORT pins a complete frame the node is STRUCTURALLY BLIND to the peer:
 * ingress refills its receive buffer only when `classify()` is `NeedMore` — it already holds a complete
   frame, so `read()` is never called and a client FIN/EOF is never seen;
 * egress writes only when its send buffer is non-empty — under a stall no response is produced, so no
   `EPIPE`/`ECONNRESET` is ever seen.
Remove the timeout from that state and the connection becomes unreclaimable by ANY mechanism. MEASURED
with positive controls (a throwaway crate outside the repo, path-dep on the product crate — never edit
the tree to prove a hole): control = the loop returns in 68 µs / 500 ns on the client's FIN; subject =
still running after 3–4 s, forever.

TWO INSTANTIATIONS THE FIX'S OWN DEBT ROW GOT WRONG — both are the generalizable checks:
1. **AUDIT EVERY ABORT SITE, NOT "THE ABORT PATH".** There were two: the transient in-flight-FIFO cap
   (clears when commit advances ⇒ the refresh is right) and `log.append() == Err(LogFull)`, which the
   log's own doc calls TERMINAL (the log never wraps; truncation is L8). A terminal condition given a
   transient signal refreshes the deadline FOREVER. It is also reached by a client that DRAINS EVERY
   RESPONSE — refuting the recorded precondition ("stops BOTH sending and reading").
2. **TEST THE PEER-IS-GONE CASE.** The whole fix round tested a LIVE client. With the peer GONE the
   same pin makes the node an immortal zombie: never evicts, never exits, so a container supervisor
   never restarts it and it can never serve again. Under a PERMANENT commit stall — a PEER-caused
   condition, the exact D17 rolling-restart/spot-preemption scenario — a client that merely disconnects
   triggers it, which refutes "self-inflicted, bounded by construction".

CHECKLIST for any "treat refusal X as activity" relaxation:
 (a) enumerate EVERY site returning the new variant; for each, ask CAN THIS CONDITION EVER CLEAR?
 (b) name the reclaim path that survives the relaxation — if the answer is "the timeout", the
     relaxation deleted it (rule 1b: a mechanism removed needs a hazard proof);
 (c) drive the peer-GONE arm with a positive control, not only the peer-alive arm;
 (d) re-derive the DEBT/docstring precondition against the code, per site — a precondition true of one
     site travels as if it were true of the path.
See [[a-per-frame-liveness-deadline-refresh-must-ride-the-validated-success-variant-not-frame-receipt]]
and [[a-cached-clock-re-anchor-that-relaxes-an-idle-eviction-is-fail-closed-iff-its-flag-rides-validated-success-and-discharges-in-one-sample-chokepoint]]
— those two ask "can an UNAUTHENTICATED peer reach the flag?" (here: no). This one is the missing third
question: "once the flag is reachable, what still reclaims the resource?"
