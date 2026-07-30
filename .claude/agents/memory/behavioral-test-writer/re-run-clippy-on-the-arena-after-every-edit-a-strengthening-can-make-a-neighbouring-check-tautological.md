---
name: re-run-clippy-on-the-arena-after-every-edit-a-strengthening-can-make-a-neighbouring-check-tautological
description: L5.1 — adding an ordering guard `RTO >= TLP` silently made a two-conjunct dominance assertion tautological two lines away; clippy found both the rule-1 defect and a compile-time strengthening, and neither is visible while the Step-2 files are compile-RED
metadata:
  type: project
---

**A compile-RED Step-2 file is UNLINTABLE, so the reference arena is the only place its lints exist.** Run
`cargo clippy --all-targets -- -D warnings` in the arena **after every edit**, not once at the start. Running
it once and then reworking an AC is how two real defects reached the gate at L5.1.

**★ THE FINDING: one correct strengthening produced a stronger guard AND a weaker check, two lines apart. ★**

Adding `RTO_FLOOR >= TLP_FLOOR` — a good guard, stopping a future author deriving a bound against the faster
of two mechanisms — made a neighbouring assertion tautological:

```rust
assert!(cadence > RTO_FLOOR && cadence > TLP_FLOOR);   // right conjunct can NEVER fail independently
```

Because `RTO >= TLP`, the left conjunct IMPLIES the right. It reads as two checks and is one check plus a
tautology: rule 1's *"whatever cancels is what the check is blind to."* **Nothing was wrong when either
piece was written** — the defect is second-order, created by the fix. So the habit is not "review new
assertions" but **"re-lint the neighbourhood after strengthening anything."**

**The repair is a CHAIN, not a restructure.** There is no version where both conjuncts bind independently,
and chasing one would mean deleting the ordering guarantee to buy the appearance of a second check. Delete
the redundant conjunct and write the chain at the site:

```
cadence > RTO      runtime
RTO     >= TLP     COMPILE TIME
⇒ cadence > TLP
```

**★ AND TAKE `assertions_on_constants` AS A STRENGTHENING, NEVER A SUPPRESSION. ★** When both operands are
`const`, a file-level `const _: () = assert!(…)` beside the constants makes a swapped pair **fail to
BUILD** — `error[E0080]: evaluation panicked: <your own message>` — instead of failing only when someone
runs that test. Measured: the mutation that swapped the two rows went from *"3 arms red at runtime"* to
*"the tree does not compile"*. Restate the mutation matrix afterwards; a guard that got stronger moves a
recorded count just as surely as one that got weaker.

**★ WRITE A PURE-CONSTANT ORDERING AS A CONST ASSERTION FROM THE START. ★** Within the same session I fixed
this lint and then, adding a *new* guard an hour later, wrote the runtime form again — clippy caught the
identical shape twice. Two instances says the lint is doing work the habit is not. The rule that actually
holds: **if both operands of an ordering are `const`, it is a `const _: () = assert!(…)` at item level,
never an `assert!` in a test body.** The runtime form is correct only when a value passes through a non-const
call (e.g. a rule-6 `gated_ns()` gate) — and there the runtime form is the *point*, not a fallback.

**Corollary for the surface you demand.** Making a production type generic (`FollowerNode<C: Clock>`) forces
type-parameter propagation into UNRELATED existing tests. Two lines, zero assertions, harmless — but if a
reviewer has just said a particular oracle is "untouched", go and diff it, confirm the assertion count is
unchanged (`git diff | grep -c 'assert|panic'`), and tell them before they meet it in review.

Related: [[mutation-prove-a-step2-suite-against-a-throwaway-reference-crate-before-step-3-exists]],
[[a-guard-that-re-derives-what-an-earlier-guard-already-checked-is-untestable-in-isolation-pin-the-composed-property]],
[[a-mutation-proof-headline-must-carry-its-denominator-and-crate-scope]].
