---
name: anti-option-collapse-for-a-tagged-evidence-enum-needs-same-shape-inputs-with-different-outcomes
description: How to write a rule-5 test that PROVES an evidence field cannot be an Option<T> (must be a Present|AbsentByConstruction|LookupFailed tagged enum), and the wrong construction that an Option can still pass
metadata:
  type: reference
---

CLAUDE.md rule 5: an evidence field must be a tagged enum NAMING its states (`Present | AbsentByConstruction |
LookupFailed`), NEVER an `Option<T>`, because `#[serde(default)]` on an `Option` is a no-op and a `None`
collapses "the fact is legitimately absent" with "the lookup failed". When the design asks you to PROVE the
implementer used the enum and not an `Option`, the test must be **jointly unsatisfiable by any function of a
collapsed `None`.**

**★ THE TRAP: "absent-by-construction vs lookup-failed" is NOT proven by a whole-value-absent vs
one-field-failed pair. ★** My first instinct on L4.0 was: feed a fully-AbsentByConstruction venue (loopback,
all 4 IMDS fields absent) ⇒ expect `Ok(loopback)`, and feed a base with exactly ONE field `LookupFailed` ⇒
expect `Err(refuse)`. **An `Option<String>` model PASSES both** — because `(None,None,None,None)` and
`(None,Some,Some,Some)` are DIFFERENT tuples under `Option`, so an Option impl can legally say "all-None ⇒
loopback, any-single-None ⇒ refuse". Counting `None`s distinguishes them. The test has no teeth against the
collapse it names.

**★ THE FIX: same Option-shape, different required outcome. ★** Feed a **fully-`AbsentByConstruction`** end
(⇒ `Ok(loopback)`) and a **fully-`LookupFailed`** end (⇒ `Err(refuse)`). Under `Option<String>` BOTH present
as the identical `(None, None)` for that end — byte for byte the same input — so NO `Option`-based function can
return `Ok` for one and `Err` for the other. The two assertions are jointly unsatisfiable unless the states are
genuinely distinct values. That is the load-bearing rule-5 test. (Pair it with the SEPARATE "a `LookupFailed`
in any of the N field positions refuses" family, which kills a stub that IGNORES a field — that family does not
need the same-shape property, and it does not by itself kill the Option collapse. You need BOTH.)

Corollary for the DIFFERENTIAL/label-infidelity control (RC8): to prove a derivation reads+compares field X,
feed two inputs that differ ONLY in X and require DIFFERENT labels (e.g. crossnode vs crossaz differ only in
the AZ field). A derivation that ignores X returns the same label for both and reds. And to prove the label
keys on a DIFFERENCE not a memorised value, use two unrelated pairs that both must yield the same label.
Assert EXACT string literals + pairwise-distinctness so a stub returning one constant fails before any arm.
Home: a sibling integration test under `bench/tests/` (e.g. `l4_crossnode_venue.rs`), matching how
`tcp_metric_for` is tested in `l3c_pod2pod_geometry.rs`. Related: [[peer-floor-drift-oracle-is-nobaseline-not-a-d4-test]].
