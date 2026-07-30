# Enumerate the DUAL of every liveness predicate — the case it reports as HEALTHY is the one an attacker and an asymmetric partition both produce

**Earned at L5.1 (leadership liveness), FIND-1-1.**

A detector keyed on ***"X arrives"*** is structurally blind to ***"X arrives and nothing advances."*** That blind case is not exotic: it is what a **hostile peer** does deliberately and what an **asymmetric partition** does by accident, and both look identical from the detector's side.

## The instance

L5.1's leader excludes a follower whose **frames have stopped** for `T`. Correct, and deliberately narrow — a live-but-throttled member must stay in the quorum bag, because excluding one at n ≥ 3 is a self-inflicted majority loss.

**The dual — a peer that heartbeats on schedule and never advances — is reported HEALTHY by EVERY leader-side observable:**

| observable | value under the dual |
|---|---|
| `is_closed()` | `false` |
| `is_progress_stalled()` | `false` — re-anchored on every arrival |
| `is_joined()` | `true` |
| `closed_follower_links()` | `0` |
| `quorum_backtracks()` | `0` — the watermark never *regressed*; it stopped *rising* |

**The non-adversarial instance is what sets the severity.** Asymmetric partition: leader→follower broken, follower→leader healthy. The leader's write hits `WouldBlock` ("the cursor holds", returns 0 — no error, no close); the follower's receive is `Idle`; the follower re-sends its stale boundary every `I` **by design**; the leader accepts it (all validations pass), counts the arrival, and re-anchors forever. **TCP cannot see it either — the reverse direction is carrying data fine.**

Cost to hold a quorum seat this way: **24 bytes per `T` ≈ 6 B/s**, nothing malformed, no forged position.

## Why it is a WARNING and not a BLOCKER — and why that distinction is not a dismissal

A stale member can only **lower** the k-th largest position, never raise it, so this **cannot over-commit**: safety holds and it is inside the crash-fault budget. **But "within the fault budget" is a statement about TOLERANCE, not about OBSERVABILITY.** At n = 3 one such peer consumes the entire budget (`f = n − k = 1`) while the operator sees a healthy 3-member cluster, and **nothing anywhere reports degraded redundancy.** The next real failure stalls commit.

## How to apply

1. **For every liveness predicate, write its dual and ask what observable exists for it.** *"What failure does this predicate report as HEALTHY?"* — then check that question against every getter, counter and report field, not just the one the mechanism owns.
2. **A liveness slice that ships EXCLUSION without shipping the DUAL's observable has ratified only the half it can see.** The remedy is almost never to widen the exclusion (that reintroduces the false-positive the design exists to avoid) — it is to **publish an observation handle**: e.g. *arrived-without-advancing windows*, incremented where the re-anchor fires **and** the peer's position is unchanged. **Observation only, never an exclusion trigger.**
3. **Check the counter you would reach for.** Here the registry row itself records that `commit_position()` cannot witness the case and names `quorum_backtracks()` as the observable — and `quorum_backtracks()` **does not move either**, because the watermark never regresses. *The documented alternative observable was also blind.*
4. **Grep for the dual's framing before assuming it is known.** Zero hits across `SPEC.md`, `PLAN.md`, the design docs and all of `src/` is itself the finding: an unwritten consequence is invisible to every later reviewer.
5. **A pre-existing decision covering a NEIGHBOURING class does not cover this one.** D18's re-scope covers *integrity* (a forged ack committing what no majority holds). This is *availability + silent fault-budget exhaustion via fully in-contract traffic* — a different consequence class, and citing the neighbour would have closed the question wrongly.

Links [[an-arrival-observation-read-from-the-local-socket-queue-is-not-an-observation-of-the-peer]]
