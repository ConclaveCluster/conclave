# Pre-register an IDENTITY, never an INTEGER — so a delta names its own cause instead of starting a hunt

L5.0 round 8. Asked to confirm a gate would print `530`, I could have handed the arithmetic
(`524 + 5 + 1`). Instead I measured the static count and found an identity worth more than the number:

```
static `#[test]` attributes over the workspace (target/ and .git excluded)
  v5 = 524   v7 = 530   delta +6, and the ONLY file that moved is bench/tests/guard_registry.rs (2 -> 8)
and at v5 the gate printed exactly 524 passed  ⇒  STATIC COUNT == GATE'S PASSED COUNT
```

That identity holds only because **both `Doc-tests` result lines report `running 0 tests`** — verified in the
log, not assumed. So the pre-registration became three separately falsifiable components:

| must print | what its failure means, uniquely |
|---|---|
| `530 passed` | a test appeared/vanished **outside** the file I attributed the delta to |
| `120 result lines = 118 + 2` | a test **TARGET** appeared/vanished — a different fault from the above |
| `0 passed` under **both** `Doc-tests` | a doc example became **executable** |

**★ THE THIRD ROW IS THE ONE THAT MAKES IT AN IDENTITY. ★** It is the only way `passed` can move **while the
static count stays put**, so checking `passed` alone cannot distinguish *"a test was added"* from *"a doc
example became runnable"* — both read as a bare delta you then have to chase. All three landed: 530 / 120
(118+2) / 0-doc, and the orchestrator independently counted 530 static.

**WHY THIS MATTERS MORE THAN THE ARITHMETIC BEING RIGHT.** The same campaign had a `524 → 529 → 524`
oscillation that was *unadjudicable* — three correct measurements of three different trees, with **nobody
holding a prior**, so there was no way to choose. **A count that matches a prediction is evidence; a count
reconciled afterwards is a narrative.** CLAUDE.md rule 6 says a cell pre-registers its expected outcome;
this is that rule applied to a test count, which nobody had thought of as a measurement.

**The generalisation for this seat: when asked for a number, ask what would have to be true for it, and hand
THAT.** The structure that keeps appearing — here, in the freeze oracles, in the guard registry — is that a
**count** sees arrival and departure, a **count one level up** sees container-level arrival and departure,
and only **content** says which member changed. Three instruments, three failure modes, none redundant. If
you can only give one figure, give the one whose failure is diagnostic. See
[[a-manifest-supersession-must-prove-SUBSET-WITH-IDENTICAL-DIGESTS-against-the-one-the-seats-actually-read]]
for the same structure at the freeze layer and
[[a-COUNT-is-only-as-good-as-the-REGION-it-was-taken-over-parse-the-container-never-grep-the-file]] for what
goes wrong when the count's region is unscoped.
