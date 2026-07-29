# A mutation subject OUTSIDE the mechanism's scope makes every arm a null — and "the mechanism didn't fire" is indistinguishable from "the mechanism is broken"

L5.0, the scanner blocker. I built a five-arm validation for the guard-registry scanner, picked the subject
guard by `grep`-ing for a plausible-looking test name, and ran it. **Every arm failed, including the
instrument control.**

The fix was fine. **The subject was not a registered guard.** The mechanism under test
(`every_registered_guard_still_exists_as_a_test`) only inspects tests named in
`deploy/l3c/guard-registry.json`; I had been mutating a `#[test]` it does not watch. Nothing was measured —
five arms, one control, a baseline, and **not one of them touched the mechanism's input.**

## WHY THIS IS ITS OWN FAILURE MODE

It is the sibling of the absorbing control, one step earlier in the chain:

| failure | the subject… | the null means |
|---|---|---|
| **absorbing control** | is watched, but CANNOT fail the probe | "it passed" — reads as a working system |
| **out-of-scope subject** | is not watched AT ALL | "it didn't fire" — reads as a broken system |

Both produce a null that is byte-identical to a real result, and **the direction of the misreading is
opposite**: an absorbing control makes you trust a mechanism that is blind; an out-of-scope subject makes you
distrust a mechanism that works. I was one step from concluding my own fix did not work.

## WHAT SAVED IT, AND IT WAS NOT CARE

The orchestrator required an **instrument positive control** for an unrelated reason — a copied `target/`
bakes `env!("CARGO_MANIFEST_DIR")`, so a scanner in a scratch arena can silently read the ORIGINAL tree. I
built that control (rename the subject away ⇒ must report DELETED), it failed, and **it caught a completely
different aiming error than the one it was written for.** A positive control is not a check on one
hypothesis; it is a check on whether the apparatus is connected to anything.

## THE PROCEDURE

1. **Before mutating, prove the subject is IN the mechanism's input set** — read the registry/config/allowlist
   the mechanism actually consumes, do not infer scope from a name that looks the part. One `in` check.
2. **Every mutation campaign carries an instrument control that must PRODUCE A POSITIVE** before any arm's
   result is believed — a mutation you are certain the mechanism catches. If the control does not fire, no
   arm below it means anything.
3. **A control written for hazard A routinely catches hazard B.** Do not skip it because the specific risk it
   was written for feels handled; its value is that it authenticates the whole apparatus.
4. **Sanity-check WHICH artifact a number came from.** I quoted an `ignored` count from the *registry* test
   binary as evidence about a subject living in a *different* binary. Re-measure the fact where the fact
   lives.

Links [[a-control-must-be-the-body-that-FAILS-the-probe-an-ABSORBING-subject-and-a-dead-harness-give-the-same-null]] ·
[[a-source-scanner-matches-LOGICAL-constructs-not-physical-lines-and-its-fixtures-must-be-FORMATTER-generated]] ·
[[rc8-applies-to-your-own-investigation-shell-a-positive-control-before-any-null-or-identical-result]]
