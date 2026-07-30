---
name: a-repaired-clause-can-acquire-a-new-unasserted-premise-gate-the-premise-too
description: L5.1 L51-W1 — fixing a bound by deriving it from a richer model imports the model's ASSUMPTIONS as new unasserted premises; and a ceiling takes the SHORTEST measured value where a floor takes the LONGEST, which looks inconsistent and is not
metadata:
  type: project
---

A rule-7 bound was repaired by deriving it properly: `T >= 2 × window + 3 × RTO`, where the `2 ×` comes from
*"a follower notices `I` only at ITS cadence sample and the detector evaluates at ITS OWN, independently
phased."* Good derivation. **It is true only while `I ≤ one window`, and nothing asserted that.**

At `I = 1.5 s` (window 1.32 s) the follower's beat ALIASES to two windows, the healthy idle gap becomes
THREE, and `3 × 1.32 + 0.645 = 4.605 s` exceeds the shipped `T = 4 s` — healthy peers falsely excluded,
**with the repaired `T` clause still green because it never knew.** Measured: the mutant passed the whole
suite, 27/27, *before and after* the repair.

**★ WHEN YOU REPLACE A CRUDE BOUND WITH A DERIVED ONE, ENUMERATE WHAT THE DERIVATION ASSUMES AND GATE EACH
ASSUMPTION. ★** A richer model is a better bound *and a larger attack surface of premises*: the crude
`cadence + RTO` assumed almost nothing; `2 × window` assumes a beat fits in a window. The repair does not
merely fix the defect, it moves it — this was the third instance of the same shape in one slice, and the only
one that arrived **through a fix rather than despite one**.

**★ A CEILING TAKES THE SHORTEST MEASURED VALUE WHERE A FLOOR TAKES THE LONGEST. ★** This reads as an
inconsistency in review and is the opposite: both take the value that makes the constraint TIGHTEST.

| bound | takes | why |
|---|---|---|
| floor under `T` | the **LONGEST** window (1.32 s) | must survive the slowest venue; under-stating evicts a healthy member |
| ceiling over `I` | the **SHORTEST** window (985 ms) | a SHORT window is what makes a given `I` alias; using the longest admits an `I` that aliases everywhere faster |

Write that symmetry down at the site, or the next reader "fixes" one of them to match the other.

**The confirming measurement to demand of yourself: the mutant must red the new clause AND ONLY the new
clause.** `26 GREEN / 1 RED` is the result that says the clause is aimed; a mutant that reds five arms has
told you the constant is load-bearing somewhere, which you already knew.

Related: [[a-disclosed-weak-clause-is-still-a-rule-7-gap-bind-the-dominant-term-at-its-worst-measured-value]],
[[re-run-clippy-on-the-arena-after-every-edit-a-strengthening-can-make-a-neighbouring-check-tautological]],
[[bind-a-test-schedule-to-a-measured-floor-not-to-the-constant-under-test]].
