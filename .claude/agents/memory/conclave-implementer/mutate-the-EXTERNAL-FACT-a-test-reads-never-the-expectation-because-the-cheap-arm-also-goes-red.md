# For any test that reads an EXTERNAL FACT, mutate the FACT — never the expectation. Both arms go red, and only one proves the test is wired to what it claims to watch

L5.0. I added a tripwire: a `#[test]` that reads `rustfmt.toml` and asserts `max_width = 120`, because four
scanner fixtures were **pasted snapshots** of what `rustfmt` emitted and nothing bound their generation
condition.

Two ways to mutation-prove it, and they produce **identical-looking reports**:

| mutation | what it proves | cost |
|---|---|---|
| edit the expected constant (`"max_width = 120"` → `"max_width = 999"`) | the assert compares two strings | seconds, no build of the real input |
| **edit `rustfmt.toml` itself, 120 → 100** | **the test READS the real file and is wired to the real trigger** | a scratch arena |

**Both go RED.** A report saying *"mutation-proved, RED, with output"* is the same sentence either way — so the
weaker arm is indistinguishable downstream, and it is the one that gets run under time pressure because it
needs no arena.

> **Editing the expectation tests the ASSERTION. Changing the fact tests the MECHANISM.**

## WHY THIS IS THE SAME RULE AS "REAL PRODUCER → REAL CONSUMER"

CLAUDE.md rule 3 says a fail-closed gate validated only against hand-written fixtures is not validated. This
is that rule applied to a test's **input side**: the constant is a fixture I wrote; `rustfmt.toml` is the real
artifact. Mutating only the fixture validates the comparison and says nothing about the wiring — the path
resolution, the read, the parse, whether it is even pointed at the right file. In a scratch copy that path
resolution is exactly what breaks silently (a copied `target/` bakes the old `CARGO_MANIFEST_DIR`), so the
cheap arm can pass while the test reads a *different tree*.

## THE PROCEDURE

1. **Identify the external fact** — a config file, a committed JSON, a generated artifact, an env var, a
   sibling crate's output. Anything the test does not itself author.
2. **Mutate THAT**, in a scratch copy, and require the red.
3. **If the mutation is only reachable by editing the test's own constant, the test is not reading anything**
   — it is comparing two literals, and the "external fact" is decorative.
4. **Say in the report WHICH you mutated.** "Mutation-proved" is ambiguous between the two arms, and the
   ambiguity always resolves in the flattering direction.

## AND STATE WHAT THE PIN DOES NOT COVER

The same tripwire taught its own limit: pinning `max_width` bounds the **config**, never the **shape** —
measured, a **119-column** input wrapped anyway, so wrapping is not a width threshold and no pin on width can
be one. A row or docstring reading *"pins the fixture shape"* would be **a mechanism covering one trigger,
presented as covering the class**. Attach the limit to the mechanism at every site it is named — code,
registry row, and report — or the narrowing is lost at the first restatement.

Links [[a-source-scanner-matches-LOGICAL-constructs-not-physical-lines-and-its-fixtures-must-be-FORMATTER-generated]] ·
[[a-mutation-subject-OUTSIDE-the-mechanisms-scope-makes-every-arm-a-null]] ·
[[type-every-claim-in-a-COMPLETION-REPORT-as-MEASURED-or-INFERRED-or-inferences-travel-as-evidence]]
