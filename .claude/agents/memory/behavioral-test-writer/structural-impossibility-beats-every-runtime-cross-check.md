# Prefer a STRUCTURAL IMPOSSIBILITY to a runtime cross-check — and know what a cross-check can never prove

## The lesson (it outranks every anti-fake technique in this directory)

**An instrument CONSTRUCTED FROM the product's own type cannot measure a different thing.** Build the
probe out of the production type so that "measuring the wrong thing" is not a bug you must DETECT but a
program that cannot be WRITTEN.

L3.C-1's cadence probe measures the node's `cycle_cost`. The guarantee that it times the PRODUCT's duty
loop is not a test at all — it is that **`SessionNode::new` cannot be constructed without a `TcpStream`.**
The probe builds the product's type and calls the product's `run()`. A socketless probe would have had to
RE-IMPLEMENT a duty loop, and would then be measuring bench code. The type system forbids the error.
No check to forget, no threshold to tune, no reviewer to miss it. Every runtime witness is second-best.

Corollary for probe design: when a slice says "measure X of the product", ask FIRST whether the probe can
be made to *contain* the production type. If yes, most anti-fake machinery becomes unnecessary. If no
(you had to re-implement), that re-implementation IS the finding — raise it before writing a single test.

## The trap on the other side: a cross-check that CANNOT prove what you want it to

L3.C-1 added a second witness for `cycle_cost`: wall-derived (`wall_ns / iterations`, the probe's own
clock) vs kernel-derived (`usage_usec × 1000 / iterations`, the host cgroup's accounting). It was proposed
twice as the thing that would catch a "right about the wrong loop" error. It cannot, and the reason is
one line of algebra:

    kernel_derived / wall_derived  ==  (usage_usec × 1000) / wall_ns      ← `iterations` CANCELS

So comparing two derivations that share a denominator is EXACTLY a statement about the numerators, and
NOTHING else. It can never speak about the denominator (the iteration count) or about which loop ran.
Both proposed claims died on that identity:
* wrong loop — a socketless spin loop honestly burns every ns of wall as CPU; the kernel agrees at
  ~15 ns/iteration, the identity closes perfectly, and both witnesses concur about a loop that is not the
  product's. **Timing the wrong thing is arithmetically honest, so no accounting check catches it.**
* fabricated iteration count — inflate `iterations` and BOTH derived costs fall by the same factor.

GENERAL RULE: **before believing a cross-check, write down the ratio of the two quantities and see what
cancels.** Whatever cancels is what the check is blind to. A cross-check constrains only the terms that
survive. Doing this twice caught two false rationales in one slice — and a false rationale is worse than
no check, because the team then TRUSTS a number nothing is guarding.

What the witness DOES catch (the surviving terms — all about time accounting): a LYING/VIRTUALIZED WALL
CLOCK (the probe's `Instant` is sandbox-provided, `usage_usec` is host-provided — the M6 alibi problem
recurring in the TIME dimension); UNACCOUNTED TIME (`wall − cpu − throttled ≈ 0` must hold for a SPIN
cell — steal, preemption, or a gVisor Sentry burning CPU on our behalf); and D13 as a kernel-accounted
fact (`backoff ⇒ cpu ≪ wall`).

ASYMMETRY WORTH REMEMBERING: a conservation law that holds for one configuration may be meaningless in
another. `wall − cpu − throttled ≈ 0` is a SPIN property (voluntary park is zero by definition); a BACKOFF
cell's residual is dominated by the intended park and is large and correct. A test demanding closure would
fire on every backoff cell and get "fixed" by weakening it.

Related: [[client-free-does-not-mean-socket-free-when-the-syscall-is-part-of-the-cost]],
[[cli-flag-failclosed-test-needs-a-positive-control-or-it-passes-at-head]].
