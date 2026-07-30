# Making a shipped type generic propagates `E0107` into every call site that NAMES it — including REGISTERED must-survive guards; a DEFAULT type parameter costs them zero lines

L5.1 needed an injected clock on `FollowerNode`, so the type became `FollowerNode<C: Clock>`. Every
`FollowerNode::new(..)` call site kept compiling (method resolution finds `impl FollowerNode<SystemClock>`),
but every site naming the type in TYPE position — a helper signature, a return type — broke with
`E0107: missing generics`. One of them was inside an L4.1 test that is a **registered must-survive guard**.

**Annotating those sites is the churny fork.** Editing a registered guard to accommodate new code is the
shape this project treats as a finding *even when the edit is only a type annotation*, because a reviewer
meeting a modified guard in the diff has to adjudicate it before they can read anything else.

```rust
pub struct FollowerNode<C: Clock = SystemClock> { … }
```

A default applies in TYPE position, so `&mut FollowerNode` keeps resolving and the guard is byte-identical
to HEAD. It is NOT speculative generality — it PRESERVES an existing surface rather than anticipating a
future one — and the production default (`SystemClock`) is exactly the type that belongs there.

Two details:
- **Reach for the default BEFORE annotating**, not after. Undoing annotations is safe with `Edit`, but if
  the tree has been staged you must also re-stage the restored path or the index still carries the
  modification: `git diff` looked clean while `git diff --cached` did not.
- **Check whether the propagation touched a guard at all** — `deploy/l3c/guard-registry.json` is grep-able
  by test name, and it is cheaper to check than to argue.

Seen at L5.1 (2026-07-29). Related: [[registering-a-guard-that-lives-outside-bench-tests-requires-widening-the-registry-scanner]],
[[a-required-fix-that-collides-with-a-must-survive-test-fixture-correct-the-stale-fixture-data]].
