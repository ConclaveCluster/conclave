# A gate validated only against HAND-WRITTEN FIXTURES is not validated — feed it the REAL PRODUCER's output

## The failure (L3.C-1, found by the security seat after 47 of my tests were green)

I wrote a fail-closed authenticity gate's entire test suite — 17 tests, every refusal, every publish arm,
label-flip discriminators, the works. All green. **And the gate was inert in production**, because every
test CONSTRUCTED THE GATE'S INPUT BY HAND, in the shape the gate happened to want. Both ends of the
contract were written by the same hand, so the contract was never actually crossed.

The real producer (a DaemonSet emitting JSON) wrote `{pre, post}` counter samples. The gate expected a
pre-differenced `cpu_stat_delta`. `#[serde(default)]` turned the schema mismatch into a silent `None` —
and the throttle evidence was only consulted on ONE code path, so cells on the OTHER path **published
with zero evidence**. The single most important refusal in the slice **could not fire on real data**.
THREE independent wiring breaks (flag names, label vocabulary, JSON schema) all survived, invisibly.

**No hand-written fixture could ever have shown this, because every one of them was written in the shape
the gate wanted.** The bug lives exactly in the gap between producer and consumer — the one place a
fixture, by construction, cannot be.

## The rules

1. **The load-bearing test is the one that feeds the REAL PRODUCER's output to the consumer.** If the
   producer is a script/YAML/another binary, drive IT and pipe its actual output in. Second-best: derive
   the fixture FROM the producer's source and assert (in the test) that the producer still emits that
   shape — a both-ends lock, so the two cannot drift apart in silence.
2. **Assert the CONSUMER fails closed on input it cannot fully parse.** `#[serde(default)]` /
   `unwrap_or_default()` on a security-relevant field is fail-OPEN with a comment: a missing fact becomes
   an empty fact, and an empty fact becomes "no evidence required". An UNPARSEABLE fact must be refused
   exactly like an ABSENT one. This single tooth would have caught all three breaks at once.
3. **When a check consults a fact on only SOME code paths, test EVERY path.** Here the spin path read the
   delta (and refused); the backoff path did not (and published). A suite with only the spin arm is green
   and proves nothing — the fifth "passes for the wrong reason" in one slice.
4. **A producer may say MORE than its consumer reads** (extra keys must not trip the parse) but never
   LESS. Test both directions.
5. **Bind the facts to the subject.** The collector wrote `cell`/`container_id`; the gate read neither. On
   a re-run — and there are always re-runs — the gate would authenticate run 2's numbers against run 1's
   environment and could not tell. **A STALE fact defeats "an absent fact is a mismatch."** Pin an
   `--expect-cell`-style binding.

## The sibling trap: a safety check that eats the experiment

Same slice: the naive-cell trap refused ANY spin cell that recorded zero throttling. But the `cpu=2.0`
cell **is the unthrottled CONTROL** — added deliberately so it would NOT throttle, because it is the only
thing separating VENUE cost from QUOTA cost. The gate killed the control that made the matrix
interpretable. FIX, and it makes the gate STRONGER because it is symmetric: have the cell PRE-REGISTER its
expectation (`--label-expect-throttle yes|no`) and refuse a CONTRADICTION in EITHER direction —
`expect=yes` + no throttling (the trap), **and `expect=no` + throttling observed (a CONTAMINATED control,
which is not a control at all)**. When you write a guard, ask which legitimate experiment it forbids.

Related: [[structural-impossibility-beats-every-runtime-cross-check]],
[[cli-flag-failclosed-test-needs-a-positive-control-or-it-passes-at-head]].
