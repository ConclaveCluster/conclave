# A peer-liveness timeout's binding term is ONE window — the SENDER's — not two

**Earned at L5.1. The design's `T` derivation used `2 x window` with the reason "sender and detector are
independently phased, so the observed gap runs to two windows." The term is right to KEEP and the reason
over-states the hazard: the second window is SLACK, and naming it as slack is the honest form.**

## The derivation, worked from the mechanism

The exclusion decision is `close_progress_window`: at any window close where `arrivals` moved, re-anchor.
The leader consumes frames every duty cycle, so:

> If the last re-anchoring close is at `c1` and the follower beats every `F`, the next beat lands at
> `<= c1 + F` and is credited at the first close after it. **Exclusion therefore requires `F ~>= T` ALONE.**

**A LONGER detector window contains MORE arrivals and produces MORE re-anchors — it moves the mechanism in
the SAFE direction.** So "do the two windows stretch independently?" does not bind: only one of them is in
the binding path.

## How to apply

1. **For any timeout derived from two cadences, ask which one is actually in the binding path.** Trace the
   decision function, not the narrative. Usually one term binds and the other is slack.
2. **Keep the conservative term; correct its REASON.** An over-provisioned timeout is safe; a wrong reason
   is not, because the next author will "optimise" against it or will trust it in a case where it does not
   hold. **Do not loosen a timeout on a review-round argument** — the direction of that edit is wrong even
   when the argument is right.
3. **Name slack as slack.** `2 x window` carrying ~1.1-1.3 s of unearned margin is a fact worth recording,
   because it is the budget a later rung can spend deliberately rather than discover accidentally.
