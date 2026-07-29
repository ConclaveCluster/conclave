# Run every mutation arm in a SCRATCH COPY, never the shared tree — and anchor a cycle-exact oracle on a NODE-side fact, never on a delivered byte

Two rules from the same L5.0 episode. The first is process, the second is design, and the episode only ends
when both are applied.

## 1. MUTATION ARMS RUN OUTSIDE THE TREE

A mutation-proof opens a window in which the shared tree contains a deliberate defect. If anything reads the
tree in that window — a freeze, a gate, another agent, a review snapshot — it reads the defect as if it were
the work. That happened: an orchestrator froze and gated mid-arm, the build died on
`error: variant OwnAppend is never constructed`, and the mutation was briefly indistinguishable from
carelessness.

```
tar --exclude=./target --exclude=./.git -cf - . | (cd "$SCRATCH" && tar -xf -)
```

Mutate there, run there, delete it. The tree never holds a mutant, so a freeze cannot catch one in flight and
your source mtimes stop looking like edits. **If you must mutate the tree, say so before you start and
confirm when it is reverted** — "I am stopping" is a claim about intent; quiescence is a fact someone else
needs stated.

Note what caught it: **clippy's dead-code lint, not the oracle.** The mutant went dead only because that
variant had exactly one construction site. Had it been referenced anywhere else, the build would have passed
and only the behavioural test would have red. That is luck, not defence in depth.

## 2. A CYCLE-EXACT ORACLE MUST ANCHOR ON A NODE-SIDE FACT

The oracle asked *"does the cycle that APPENDS a command also ANSWER it?"* — a one-cycle question. Two
successive repairs failed because every anchor available to the test had a socket in it:

* anchor on "the client sent it" — `write` returning `Ok(n)` does not mean the peer's next `read` sees the
  bytes, so the first counted cycle could consume nothing and offset the whole schedule (false FAILURE);
* anchor on "the client saw the handshake reply" — `drain()` is one non-blocking read taken right after the
  node's write, so the reply frequently arrives after it, the sync loop runs one extra cycle, **and that
  cycle consumes the first command** (false PASS — measured 1 RED in 3).

The false PASS is the worse one and it is the one that reads as a fix. It survived because the mutant then
runs one-response-per-cycle for the whole schedule and its final cycle — appending nothing but still
applying the last command — makes the deficit up exactly.

**The fix was to expose the node's own `append_position()` and anchor on that.** "Has this node appended
command k" is a fact with no delivery in it; only the ANSWER is then waited for, and that wait is sound
because the node is stopped (a response it did not write cannot arrive; one it did write will). Anchoring
every command rather than just the first made the oracle strictly stronger than the original.

**On the "test-only surface" objection**: it evaporated when the symmetry was checked — the sibling
composition root already exposed exactly that accessor publicly, and only crate-privacy stopped the test
from asking the same question of this one. **Before rejecting an accessor as test-only, look for the same
quantity already public on a peer type**; completing a symmetry is not speculative generality, and an
accessor over a `u64` touches neither the measured path nor the layout.

## THE HABIT UNDER BOTH

**Re-run an arm you have already reported as done.** The false PASS was found only because the arm was run a
second time when a reviewer refused to take it on faith — and then ≥10 times, because 3 runs is exactly what
let 1-of-3 hide. A mutation arm that is not deterministic is not a result.
