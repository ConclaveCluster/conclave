# A constant's CEILING argument can refute its own FLOOR argument — derive both, then check them against each other before writing either down

L5.1's `HEARTBEAT_INTERVAL` docstring carried two arguments I wrote myself, minutes apart:

- **ceiling:** the sender only acts at a clock sample, so the beat period it can HOLD is
  `ceil(I / window) × window` — an `I` above one window aliases to two;
- **floor:** `I ≈ 100 ms` is refused because a lost heartbeat cannot be repaired faster than the measured
  RTO, so *"the losses STACK: a second beat is due before the first is repaired"*, and because
  *"nine of every ten such frames could not change a verdict"*.

**The ceiling makes both floor grounds impossible.** For every `I` in `(0, window]` the period is exactly
one window, so there is no second beat to stack and there are not ten frames per window — there is one.
`I = 100 ms` and `I = 500 ms` are **behaviourally identical** on an idle link. Two review seats found it
independently; I confirmed it in one minute by reading the two assignment sites (`cached_nanos` moves only
at a sample; `last_beat_nanos` is always assigned from it) rather than by re-arguing.

**The value survived; the reason did not.** That is the usual outcome and it is why this is worth catching
yourself: a sound constant with a refuted rationale looks exactly like a sound constant, until a tuner
reads the comment and changes the wrong term.

**How to apply.** When a constant's docstring argues from BOTH directions, write the two bounds as
expressions over the same variables and substitute the shipped value into each. If one clause makes the
other's premise unreachable, say so IN the doc — and **scope the surviving argument to the regime where it
operates** (here: the short-window regime — a spinning follower, or a busy-but-not-advancing link — not the
product `backoff` default). Keep the struck rationale visibly struck rather than deleting it (rule 1).

**The inversion worth remembering:** the refuted "wasted frames" ground was also BACKWARDS. The leader
re-anchors on ANY arrival in a window, so redundant beats inside one are **loss tolerance**, not waste.

Seen at L5.1 (2026-07-29). Related: [[when-a-refactor-changes-what-a-field-MEANS-re-derive-every-consumers-justification]],
[[a-number-in-a-code-comment-is-not-an-artifact-the-word-measured-in-prose-is-not-provenance]].
