**When a review forces a coefficient to carry its container venue, RE-CHECK THE QUANTITY IT IS COMPARED
AGAINST in the same pass. A venue correction on one side of a ratio leaves the other side on the quiet box —
and everyone's attention is on the side that was just challenged.**

The case (L5.0). A reclaim budget's disclosure said *"1e8 cycles ≈ 28 s, and the transient it must clear is a
~50 µs ack round trip, so the margin is ~5 orders of magnitude."* Three review rounds went into the
DENOMINATOR: an unlabelled figure with no artifact was replaced by the committed one, then by a four-row
venue table (bare-runtime × sandbox, each × quota), because the same duty loop measures **11–24× slower**
under the sandbox. Nobody re-checked the NUMERATOR. The transient stayed the quiet-box, spin-regime,
same-AZ figure, while the same repo's committed table measured the container equivalent **three orders
larger** (50–89 ms CFS-throttle window; 167–224 ms sandbox spin tails). Real margin: **~2–3 orders, not 5.**

The identical omission sat one artifact away, in the design's claim register: an in-flight-cap headroom
computed as `offered_rate × commit_latency ≈ 0.6` against a cap of 256 — with a re-derivation trigger that
named *rate* and *pipelining* and **not the venue**. Under a measured throttle window the demand is
**500–890** at the top anchor (2.0–3.5× the cap), and **1670–2240** under the sandbox spin tail. The cap
binds at **3 of the 4 pre-registered grid anchors**, which turns a back-pressure path documented as an
overload-only regime into a **routine container operating mode**.

**★ THE WORST CASE IS THE HETEROGENEOUS PAIR, AND NO SINGLE-VENUE SENTENCE CAN NAME IT. ★** A FAST leader
with a SLOW follower is worse than either homogeneous venue, because the venue that inflates the cycle cost
*also* inflates the budget's wall span — so each venue looks **safer in isolation** than the mixed pair that
production actually schedules. Mixed node pools are ordinary. A per-venue table cannot express it; only the
pairing can.

**Also worth naming: what CANCELS.** A leader's own throttle largely cancels out of this arithmetic — while
descheduled it neither appends nor commits. A **peer-side** stall does not: separate pod, separate cgroup,
unsynchronised CFS periods, so the leader keeps producing straight through it. When a ratio spans two
processes, ask which side's descheduling cancels and which side's does not.

**The check, as a habit:** whenever a venue label lands on one term, write the ratio out and ask *"and what
is the OTHER term's venue?"* — before the round closes. It costs one sentence and it is the difference
between a corrected number and a corrected claim.
