**A refutation that lands in the LEDGER must also land in the shipped DOCSTRING that motivated the control.
`PLAN`/`DEBT-N` is where the team looks AFTER the fact; the code-site docstring is where the next maintainer
looks BEFORE deleting the guard. A struck claim in the ledger and an unstruck one at the code site is rule
1b's mechanism-deletion hazard WITH A FULLY GREEN SUITE.**

The case (L5.0 round 5). Four rounds of adversarial review refuted, by measurement, most of the rationale
originally written for the `IngressActivity::BackPressured` back-pressure control. Every refutation was
recorded faithfully in `PLAN.md` DEBT-26 — struck text kept, positive controls cited, the wrong rung named.
**None of it reached `connection.rs`.** The shipped docstring still stated four things the same slice had
disproved:

| the docstring said | the slice measured |
|---|---|
| "★ THE ONE CASE ★ … a client that stops BOTH sending and reading" | the `LogFull` site is reached by a client that **drained every response** and never exceeded the window — and a **second, PEER-caused** shape exists (a follower that JOINs and never acks + a client that disconnects) |
| "blast radius bounded BY CONSTRUCTION … holds only its own" | **backwards** — one connection per node and NO accept loop mean the wedge holds the **ENTIRE NODE**. Control: healthy peer ⇒ loop returns in 500 ns; subject ⇒ still running after 4.0 s |
| "the idle timeout reclaimed such a connection; **now it does not**" | superseded by the slice's OWN fix — `StalledAbortBudget` returns `None` past the budget, the deadline governs again |
| "a progress timeout … becomes load-bearing at L9" | "**LIVE AT L5.0 WITH ONE SESSION** … the original framing sent the obligation to the wrong rung" |

**Why this is a SECURITY finding and not a tidiness one.** The docstring is the canonical statement of what
the control COSTS. A maintainer who believes it learns that the wedge needs a client that stopped reading
(⇒ the `LogFull` and peer-caused guards look redundant), that the blast radius is bounded by construction
(⇒ the node-wide zombie looks impossible), and that the idle timeout no longer reclaims (⇒ the budget looks
like a mechanism guarding nothing). **Deleting any of them restores the BLOCKER.** Maintenance integrity IS
the exploit path — rule 1b: *a guard whose stated purpose is false is the guard that gets deleted.*

**A guard registry does NOT close this.** It pins **test names and hazards**, never the rationale at the
code site — and a maintainer who believes the false docstring reads the registry row as **stale** rather
than re-deriving it. Registry membership lowers severity; it does not discharge the finding.

★ **THE CHEAPEST ORACLE FOR THIS CLASS: THE CONTRADICTING TWIN.** ★ When a refutation lands in one docstring
and not its sibling, the two **contradict each other about the same state**, and a contradiction is
greppable in a way a stale-but-self-consistent doc never is. Live instance: `liveness.rs:156` — *"a wedged
connection under `--idle spin` is reclaimed in ~42 s"*; `connection.rs:122` — *"now it does not."* Same
crate, same state, opposite facts, both shipped, suite green. **So after every fix round, grep the code site
that STATES the rationale — not only the ledger row that RECORDS the refutation — and look specifically for
pairs that can be made to disagree.**

**The cross-seat pattern that makes this durable, observed the same round:** all four review seats
independently found *the same class at different sites* — drift ("the round-4 remedy was applied to the
sentence quoted to me, not to the class"), cloud (a field-infidelity correction landing in paragraph 2 while
paragraph 1 still asserted the false reading), security (this), process. **When a slice refutes its own
early claims by measurement, the refutations concentrate in the ledger and evaporate before reaching the
code.** Treat "we recorded it in DEBT-N" as HALF a fix, and make the docstring sweep an explicit step.

Links [[a-work-budget-swapped-in-for-a-time-budget-is-only-rate-stable-if-no-untrusted-party-can-inject-work-into-the-same-loop]]
and [[a-work-count-tied-to-a-per-link-cursor-is-only-equivalent-to-budget-reset-at-the-n-where-the-kth-largest-IS-that-link]] —
both are refutations THIS row's failure mode would have stranded in the ledger.
