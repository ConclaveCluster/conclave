# To reproduce a scheduling race, INJECT ITS EFFECT — never try to WIN it. And WHERE you inject is the whole experiment.

L5.0. A test failed once on a loaded box and then resisted **~24 reproduction attempts** (isolated ×5, 12 CPU
spinners on 10 cores ×8, concurrent loopback-heavy suites ×10, a full green gate). Every one was an attempt
to make the race *happen again*. A null from that instrument is the probe's silence (rule 8), and the team
was one step from shipping a hypothesised mechanism as the root cause.

**It reproduced deterministically, first try, by injecting the race's EFFECT instead.** The hypothesis was
"the schedule's first counted cycle ran before the kernel made the preloaded bytes readable, so it consumed
nothing and everything after was off by one." So: drive the first counted cycle against an **empty socket**,
then write the preload. That is a one-variable differential and it produced the observed transcript verbatim
— same message, same `0 of 1`, same full-deadline burn, on a **correct** node.

★ **WHERE YOU INJECT IS THE EXPERIMENT, AND MY FIRST ATTEMPT PROVED NOTHING.** ★ I first injected three
blind cycles *before* the loop. It passed — because the loop still began with readable bytes. The delay has
to land **inside the counted window**, at the exact boundary the hypothesis names. A "failed" injection that
was aimed one line off looks identical to a refuted hypothesis, and I nearly recorded it as one.

THE PROCEDURE:

1. **Write the mechanism down as a prediction** that names the boundary and the observable ("cycle 1
   consumes nothing ⇒ cycle 2 reports `0 of 1`").
2. **Inject at that boundary**, not near it. Reorder a write, delay a preload, hold a lock — whatever makes
   the predicted state occur by construction.
3. **Run BOTH arms** — defective shape + injection ⇒ must FAIL with the observed signature; repaired shape +
   the SAME injection ⇒ must PASS. One arm is an anecdote.
4. **Record the injection in the test file**, so the next person reproduces the mechanism in a second rather
   than re-running the load lottery.

WHY IT MATTERS BEYOND FLAKES: an injected effect turns "we could not make it happen" into "we made it happen
on demand and the fix stops it." Those are different epistemic objects. The first cannot justify a fix or
refute one; the second does both. And it converts a race into a *regression test you can keep* — the
differential above is repeatable forever, whereas the load lottery is not repeatable at all.

The companion rule, from the same defect: **`write` returning `Ok(n)` does not mean the peer's next `read`
will see the bytes.** Any test that scripts one end of a socket and then drives a FIXED number of cycles on
the other has this bug. The fix is a bounded ITERATION wait on the observable the setup is supposed to
produce — never a sleep, never a wider deadline, never more cycles (each is the same bug with a bigger
constant). And judge sibling tests by **assertion DIRECTION**, not by pattern match: a test whose assertion
is `allocations == 0` is immune, because a late delivery makes the node do *less* work and zero of less is
still zero.
