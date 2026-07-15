# When a fix makes the producer VERIFY the gate's exact bracket on RUNTIME mtimes: straddle the window, pin the postcondition, and prove "existence ≠ sufficiency" with forward skew

## The situation (L3C-4 BEGIN-RENDEZVOUS cross-clock race)

The first rendezvous fix had `floor` block until an eligible sample EXISTED, then stamp `.sweep-begin`. But the
gate's pre-window bracket is the LAST sample ≤ the mark's coarse **filesystem mtime**, and the collector's
`sampled_at` (CLOCK_REALTIME) can be µs–ms AFTER that mtime — so the gate bracketed the PREVIOUS, ineligible
sample and refused a cell that had "passed" the existence-await. The ratified fix: `floor` VERIFIES the gate's
exact bracket (select last ≤ begin via the SHARED fold, check eligible), re-stamping begin until it settles.

## What this does to your fixtures — three consequences

1. **STRADDLE the live window; a static timestamp cannot.** The begin/end marks are now stamped at RUNTIME
   `NOW` (and begin is re-stamped), so a "proceeds" fixture needs an eligible **before-bracket ≤ begin (a
   PAST timestamp)** AND an eligible **after-bracket ≥ end (a FUTURE timestamp)** — the collector's real
   continuous-stream shape. Future-dating everything (the old trick for "≥ any runtime mtime") now FAILS the
   begin verify (nothing ≤ begin); past-dating everything fails the end verify. My `write_facts` writes the
   sequence at `now−10s + i·50ms` and appends the final sample once more at a far-future instant. The
   fail-closed fixtures stay one-sided: ineligible-only ⇒ begin fails; all-past-dated ⇒ end fails.

2. **The regression pin is a POSTCONDITION = the gate's precondition.** After the producer proceeds, assert
   the SHARED `fold_before_bracket` over the FINAL file at the FINAL begin mtime returns an eligible sample —
   i.e. the file is left in a state the gate will admit. This is stronger than "the producer proceeded": it
   proves the loop's exit condition IS the gate's precondition, on the gate's own reads.

3. **Prove "existence ≠ sufficiency" with an ABSOLUTE far-future skew — NOT a `now + Δ` one.** A file whose
   ONLY eligible sample is FAR-future EXISTS but can never be ≤ begin ⇒ the producer FAILS CLOSED (deterministic,
   no sleep, RED against the old existence-await). ★ BUT DO NOT anchor the skew to `now_ns() + 5s` captured at
   FIXTURE-WRITE. ★ The producer's begin mtime is stamped when the producer STARTS — which, under the concurrent
   suite, is delayed SECONDS past the fixture write by the cross-binary `floor_serial` spawn queue. The producer
   then RE-STAMPS begin toward wall-clock-now across its timeout, so once `queue_wait + timeout ≥ Δ` it CATCHES
   the `now+Δ` sample and PROCEEDS — a suite-only flake (isolation passes; only the queue contention triggers
   it: 3/6 under load, 0 solo). An ABSOLUTE instant years ahead (`WINDOW_BEGIN_NS`) cannot be caught by any
   startup delay. **General rule: a FUTURE-dated fixture timestamp that a re-stamping runtime mtime must never
   reach has to be ABSOLUTE-far-future, because a `now+Δ` captured before a serialized spawn is eroded by the
   queue wait. (PAST-dated timestamps are immune — a later start only makes them MORE safely ≤ begin.)**

## Two rules that kept these honest

* **CALL the shared selection, never re-inline `max_by_key`.** #1's core pin folds with the SAME
  `fold_before_bracket` the producer's verify and the gate both call — otherwise you're testing your own
  arithmetic, not the gate's precondition (rule 3). A thin `before_bracket(samples, begin)` helper that folds
  with it is fine; a hand-rolled `filter().max_by_key()` is not.
* **The mutation-proof may already be in the suite.** When you adjust a "proceeds" fixture and can't re-run the
  now-replaced old producer, the fail-closed sibling (ineligible-only) IS the mutation of the proceeds fixture
  (same shape minus the eligible sample). If it fail-closes, the eligible bracket is load-bearing — the
  adjustment didn't create a vacuous pass. State that instead of claiming a run you can't do.

Related: [[shared-predicate-equals-existing-gate-proven-by-real-gate-biconditional-over-curated-samples]],
[[prove-a-poller-picks-up-an-event-that-arrives-mid-wait-via-a-started-polling-seam]].
