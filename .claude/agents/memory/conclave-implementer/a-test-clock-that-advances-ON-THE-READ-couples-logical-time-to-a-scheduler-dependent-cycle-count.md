# A test Clock that advances ON THE READ is not a manual clock — it couples logical time to the node's DUTY-CYCLE COUNT, which is socket-delivery-dependent

Written at L5.0 after shipping the flake and catching it in the same session. The node under test reads its
clock only on a cadence (`CLOCK_REFRESH_CYCLES` = 1024 duty cycles), so a `Clock` impl of the shape

```rust
fn now_nanos(&self) -> u64 { self.nanos.fetch_add(STEP, Ordering::Relaxed) }   // WRONG
```

makes elapsed logical time a function of **how many duty cycles the test drove** — which for any phase that
drives "until a condition" is a function of loopback delivery timing, i.e. of the box. MEASURED: the drain
phase of one arm took 671 cycles instrumented and passed; uninstrumented on the same box it evicted, because
the tail after the last dispatched frame crossed two cadence windows instead of one. The tell is nasty — the
test passed WITH a `println!` added and failed without it, which reads like heisenbug voodoo rather than like
the coupling it is.

THE SHAPE THAT WORKS (and is what every other liveness suite in this repo already uses): logical time is
driven by the TEST, never by the subject.

```rust
fn now_nanos(&self) -> u64 { self.reads.fetch_add(1, ..); self.nanos.load(..) }  // read-COUNTING, not advancing
fn advance(&self, nanos: u64)                                                    // the TEST moves time
```

Then structure the phases by what each is actually proving, and hold time still where it is not the subject:

* the phase under test advances a fixed step **per driven cycle** over an EXACT cycle count ⇒ the span is
  deterministic;
* a "and it still works" phase (a drain, a settle) advances NOTHING ⇒ no deadline can fire, no coupling;
* a "and now it must fire" phase closes the current cadence window first (spin until the read COUNT
  increases — a bounded condition wait on the subject's own observable, never a sleep), then advances past
  the deadline, then drives to the outcome.

TWO ANTI-VACUITY ASSERTIONS, not one. An advancing clock proves nothing on its own when the subject compares
a CACHED reading: assert BOTH that the logical span exceeded N x the timeout AND that the subject SAMPLED its
clock at least k times in that phase. The read count is exact and box-independent (the cadence is a pure
function of cycles driven), so it costs no flake and it also catches a wholly unwired clock. Without the
second assertion "the session stayed open" would hold on a node that evicts eagerly — which is exactly how
the sibling frozen-clock arms were blind to the defect in the first place.
