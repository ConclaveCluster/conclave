# An oracle covers only the SURFACE it reads and the RELATION it asserts — so N checks on one surface is ONE measurement repeated, and a relation check is blind to both-wrong-together

L5.0, the freeze-oracle set. Two failures of the same kind, found minutes apart, and neither was a broken
mechanism.

## 1. N INSTRUMENTS ON ONE SURFACE ARE NOT N CHECKS

The freeze had four oracles and felt triangulated. **Three of them (tracked-diff digest, tracked count, stray
untracked) all read the WORKTREE.** They are one surface sampled three times. The fourth — *does the INDEX
match the worktree?* — was the only one on a different axis, and it is the one that fired: **all seven
reviewed files sat at PRE-BATCH bytes in the index, so a bare `git commit` would have shipped the version
nobody reviewed, with the other three green.**

> **Agreement among instruments that share a surface is not corroboration.** It is the pinned-field rule
> ([[a-venue-correction-on-one-side-of-a-ratio-leaves-the-other-side-on-the-quiet-box]] and the
> instrument-vs-inputs register) raised from a *field* to an *instrument set*.

Every oracle defect found that round — mis-scoped, inverted, compensable, unscoped-on-arrival — was a defect
*within* the worktree surface. **The one that mattered was the axis nobody was measuring at all.** Strengthening
the three would not have found it; adding a different axis did.

**Operationally:** before trusting a set of green checks, list the SURFACE each one reads. If they collapse to
one, you have one measurement and a false sense of redundancy. Ask what surface is unwatched — commit path,
index, published artifact, the consumer's copy — rather than how to harden what you already sample.

## 2. A RELATION CHECK CANNOT SEE BOTH-WRONG-TOGETHER

The index oracle asserts `index == worktree`. **That proves they AGREE. It does not prove WHICH bytes they
agree on.** A tree where nothing was staged *and* nothing was edited is green and wrong, indistinguishably
from one that is green and right. It detects **divergence**, and is structurally blind to **common-mode
error**.

The complement is a **VALUE** check, and it must be run by whoever knows what the content should be:
`git show :path | grep <each specific fix>` — the row that was added, the function that was introduced, the
name that was registered. That is what separates *"staged"* from *"staged with the work in it"*, and only the
author of the change can write the list.

**Generalises past git:** any `A == B` assertion — a mirror, a round-trip, a checksum pair, "config matches
deployed" — has this hole. Pair every relation check with at least one value check, and state in the
mechanism which of the two it is.

## 3. THE PATTERN BEHIND BOTH — AND IT IS THE ROUND'S REAL RESULT

**Most of what looked like broken mechanisms were CORRECT mechanisms with OVER-BROAD DESCRIPTIONS.** Three
artifacts in one round had their *scope narrowed* rather than their *content changed*: a `max_width` tripwire
described as pinning fixture shape (it pins the config), the index oracle described as proving the commit is
right (it proves two copies agree), and the claim register described as catching unbacked claims (it catches
claims you *recognise* as claims).

**Do not weaken the mechanism — stop describing it as coverage of a class.** A mechanism that covers one
trigger, displayed as if it covered the set, is the composition hazard; the fix is one honest sentence at
every site the mechanism is named, because the over-claim propagates into every copy of it
([[fix-the-CLASS-not-the-quoted-sentence-and-a-correction-must-DELETE-the-wrong-claim-not-sit-next-to-it]]).

Links [[type-every-claim-in-a-COMPLETION-REPORT-as-MEASURED-or-INFERRED-or-inferences-travel-as-evidence]] ·
[[mutate-the-EXTERNAL-FACT-a-test-reads-never-the-expectation-because-the-cheap-arm-also-goes-red]] ·
[[a-frozen-tree-is-certified-by-the-tracked-diff-DIGEST-never-by-a-porcelain-line-count]]
