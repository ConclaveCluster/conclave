# ★ A retraction trail that cites `git diff … -- <file>` WITH A DIGIT is a rule-2 invocation whose output can decay inside the round that writes it ★

L4.1b round 19 corrected a false *"that launcher is NOT touched"* claim and, to make the correction
auditable, wrote the diff shape into the trail: *"`git diff HEAD -- scripts/measure-cloud.sh` is 11
insertions, 1 deletion."* By the end of **the same round** it returned **27 insertions, 1 deletion** — the
round had added a ~16-line cost derivation to that very file. The qualitative half stayed true; only the
count rotted.

**When auditing a retraction, RUN the cited command.** A retraction trail is written precisely because a
claim went stale, so it is the last place a fresh stale claim should be planted — and a count is the most
perishable thing that can go in one. Prefer:

* a QUALITATIVE bound that survives edits — *"comment plus two `ssh` options; the measured invocation and
  its flags are untouched"*;
* plus the COMMAND, so a reader re-derives rather than trusts — *"verify with `git diff HEAD -- <file>`"*.

Never a hand-maintained count across rounds: that is the defect, not the number. (The sibling lesson is
already recorded for the test-writer seat as *a transcript pasted into a docstring is a claim that
decays — record the derivation, not the digits*; this is the same rule reaching governance prose.)

## Separately: a source scanner's SELF-EXEMPTION is a distinct defect surface from its shape model

The same guard's five-round shape loop (see
[[a-line-parity-source-scanner-cannot-be-repaired-by-enumerating-shapes]]) was closed by a fixture table.
A **sixth** defect then turned up somewhere the table did not look: the predicate that exempts the
helper's own call sites tested the **raw line** rather than the **truncated code**, so a `canonical_ip`
mention anywhere on a line — including inside the trailing comment the truncation had already discarded,
or inside a string — silently suppressed the scan for that whole line.

**Check the exemption against the same code-scoped predicate the needle and refusal scans use.** They are
different surfaces: the shape model asks *"can the parser see this line?"*, the exemption asks *"should it
look?"* — and a table built for the first will not exercise the second.

**Watch for a vacuous fixture when you pin it.** The obvious arm — a bracketing line carrying the mention,
wrapped around a planted predicate — PASSES with the exemption broken, because the planted middle line is
reported however the brackets are treated. The case only bites when the predicate and the mention share
ONE line. Mutate the exemption back to the raw form and confirm the new assertion reds; if it does not,
the fixture is testing the wrong thing.

And when fixing it: state the residual (a line mixing a genuine call with a bare predicate is missed by
both forms — inherent to line granularity) as a **known limit**, never as a new completeness claim.
