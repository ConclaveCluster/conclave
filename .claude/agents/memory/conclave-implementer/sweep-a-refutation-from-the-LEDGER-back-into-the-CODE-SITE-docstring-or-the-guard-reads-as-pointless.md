# When a slice REFUTES its own early claim, sweep the refutation from the LEDGER back into the CODE-SITE docstring — the ledger is read after the fact, the docstring before the deletion

L5.0 refuted many of its own opening claims by measurement, recorded every refutation faithfully in the
ledger (`PLAN.md` / a DEBT row), and left the **original rationale standing at the code site**. Four review
seats independently found instances. It is rule 1b's hazard in its exact shape:

> **The ledger is where the team looks AFTER the fact. The docstring is where the next maintainer looks
> BEFORE deleting a guard.** A struck claim in the ledger plus an unstruck one at the code site is a guard
> whose stated purpose is false — with a fully green suite.

The worked instance: an enum variant's docstring said the wedge it introduced needed *"a client that sends
more than the in-flight window and then stops both sending and reading"*, that its *"blast radius is bounded
by construction"*, that *"the idle timeout no longer reclaims"*, and that the progress timeout *"becomes
load-bearing at L9"*. All four were refuted **inside the same slice** — the second ABORT site is reached by a
client that drained everything, the shape can be PEER-caused, one connection per node with no accept loop
means the wedge holds the WHOLE NODE, and the reclaim path was rebuilt two rungs earlier than L9. A
maintainer believing that block would read both new guards as protecting nothing, and deleting either
restores a BLOCKER.

**THE CHEAP ORACLE: a refutation that lands in one docstring and not its twin makes the two CONTRADICT.**
Live pair found this way — `liveness.rs` said *"a wedged connection is reclaimed in ~42 s"* while
`connection.rs` said *"the idle timeout reclaimed such a connection; now it does not"*: same crate, same
state, opposite facts. So **grep for contradicting pairs across the claim, not for the sentence**:

```
grep -rn "now it does not\|never reclaim\|reclaimed in\|bounded BY CONSTRUCTION\|unreachable today" <src>
```

then read each hit against what the ledger now says. Two minutes, and it finds the class rather than the
instance.

THE CONVENTION THAT MAKES THE SWEEP CHEAP AND AUDITABLE: **strike in place.** `~~the old claim~~ **REFUTED —
what is true, and the measurement**` at the ORIGINAL site. Not a correcting paragraph further down (that
leaves a document asserting and retracting the same thing, and a reader who stops at the first is
misinformed), and not a silent deletion (that loses the fact that a plausible rationale was wrong, which is
the thing worth knowing).

Corollary that keeps biting: **the registry lowers the severity of this and does not close it.** A registry
row pins a test NAME and a HAZARD; it does not pin the RATIONALE at the code site. A maintainer who believes
a stale docstring reads the registry row as the stale thing.
