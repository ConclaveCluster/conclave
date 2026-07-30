---
name: an-unverified-row-that-gets-resolved-needs-a-successor-not-a-deletion
description: L5.1 — when the open claim a rule-6 gate points at is RESOLVED mid-slice, the gate needs a NEW open subject, not deletion; and the resolution splits one input row into two mechanism-named rows whose ORDERING must be asserted, or a later author gets the weaker bound by swapping them
metadata:
  type: project
---

A Step-2 derivation test carried an `InputStatus{Measured|Derived|Unverified}` table whose `gated_ns()`
PANICS on an `Unverified` row (rule 6 as a mechanism), plus a tripwire asserting the open row is still open.
Mid-slice the claim was resolved by measurement. **Both mechanisms fired exactly as written — that is the
system working — and the repair is not what it first looks like.**

**Do not delete the rule-6 gate when its subject resolves; give it the NEXT open claim.** A gate with no
live subject is dead code that silently stops guarding; a gate pointed at a resolved row is worse (it is a
false rationale). Here the resolution *created* its own successor: the kernel counters proved TLP and RTO
are different mechanisms, and the fact that they *coincide* (~208 vs ~210 ms) turned out to be a property of
the venue — loopback SRTT is microseconds, so each lands on its own floor. **The coincidence became the new
`Unverified` row.** Write the lifecycle into the docstring so the next author does not read a changed
subject as drift.

**The measurement-integrity payload: one "floor" was really two mechanisms, and a test can enforce that.**

- Carry them as **two `Measured` rows with DIFFERENT names**, never one "retransmit floor", and assert
  `name != name` so no failure message can report one as the other.
- Name the EVENT in every gating clause, and say WHY that event: the bound takes the **RTO** (the timeout
  that governs a repair, and the SLOWER of the two) because the TLP can itself be lost. Deriving against the
  faster mechanism shaves the margin — by ~2 ms on the measured venue and by an unknown amount anywhere
  else.
- **Assert the ordering `RTO >= TLP` inside the bound's own test.** Without it, swapping the two rows is a
  silent relaxation; with it, it is a RED. (Mutation-proved: swapping them red 3 tests.)

**Test-side mutations are a distinct evidence class and must be labelled as one.** Production mutations
prove the tests bite the code; mutating the suite's OWN recorded tables proves a recorded number is guarded
rather than decorative — the same distinction the drift gate's doctored-candidate tooth makes. Two that each
red exactly one test, which is what makes them worth keeping: one digit of a recorded capture
(`407 → 507 ms`) reds only the ×2-ladder authentication; one kernel counter (`4 → 3`) reds only the
conservation identity `TLP(1) + RTO(4) == retransmits(5)`.

**And the identity itself is the lesson about instruments:** timing alone could not attribute a mechanism —
`208 → 210` is consistent with TLP-then-RTO, two RTOs on a jittery timer, or an unrelated timer. THREE
independently sourced quantities closing exactly (two kernel counters incremented by different code paths,
summing to a count taken off the wire) is a different kind of evidence, and it belongs in the suite as an
assertion rather than in prose.

Related: [[gate-on-physics-never-on-the-hypothesis-a-guard-can-delete-the-finding]],
[[anti-option-collapse-for-a-tagged-evidence-enum-needs-same-shape-inputs-with-different-outcomes]],
[[bind-a-test-schedule-to-a-measured-floor-not-to-the-constant-under-test]].
