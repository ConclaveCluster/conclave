# A fix that "closes the channel PROVABLY rather than by degree" usually closes it only at the ARITY you tested — say which one

L5.0, and the companion to
[[work-count-is-FORWARD-PROGRESS-not-a-frame-handled-or-a-peer-owns-your-duty-cycle-rate]] — read them
together; that one states the fix, this one states its arity. I fixed a peer-owns-the-cycle-rate defect (`ack_poll` reporting work for an accepted ack that advanced
nothing) and wrote, in the docstring, that it *"closes the channel provably rather than by degree: to
manufacture work a peer must ADVANCE the frontier, and advancing it is real replication progress that resets
the stall budget anyway."* **Unqualified — and false at n >= 3.**

The arithmetic: `commit` is the k-th largest of the offered positions. At n=2 (k=2) the watermark IS the one
follower's frontier, so "advanced its cursor" and "advanced commit" are the same event and the claim holds.
At n>=3 a **laggard ratcheting strictly BELOW the watermark** advances its own cursor, reports work on every
ack, and moves `commit` not at all — peer-chosen work with zero progress, the identical channel one level up
(observed at ~1 order of magnitude, supply-limited rather than rate-limited, both links open, nothing
malformed — an unarchived in-process dev-box observation, magnitude only; D3).

**A "provably closed" claim is a claim about a QUANTIFIER, and the quantifier is almost always the arity of
the configuration you had in front of you.** I had n=2 rigs and n=2 measurements, so I proved an n=2 property
and wrote an unbounded sentence. The strongest word in the sentence ("provably") is exactly what makes it
dangerous: a reader at L5.3 composing n=3 has no reason to re-derive it.

THE INVARIANT THAT SHOULD HAVE BEEN WRITTEN INSTEAD, and it generalises past this fix: **work must follow a
change in the quantity the consumer's DENOMINATOR depends on — here `commit` — never one participant's local
cursor.** State the invariant, then note where the two coincide; do not state the coincidence as the rule.
When they coincide only at one arity, say the arity in the same sentence.

THREE HABITS FROM THIS:

1. **Scan any "provably/cannot/never" claim for an implicit `n`.** If the rig that produced it had one peer,
   one session, one link, one partition — write that in. `at a configured n=2` is four words.
2. **A degenerate configuration makes two distinct quantities look like one.** At n=2, `commit`,
   `follower_durable` and "the frontier" are interchangeable; at n=3 they are three things. Whenever a fix's
   argument names a quantity that is *aliased* by the test configuration, the argument is untested.
3. **Not-composable-today is a fine reason to defer the CODE and a bad reason to defer the SENTENCE.** The
   n>=3 shape is not reachable in production at this rung (one production root, and the leader dials, so
   there is no inbound peer port), so no code was owed. The false generalisation was owed immediately —
   documentation is where a forward hazard actually lives until the code catches up.
