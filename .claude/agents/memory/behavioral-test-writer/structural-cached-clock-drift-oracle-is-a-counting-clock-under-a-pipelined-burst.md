When a slice adds work to a duty loop but REUSES a committed tail-latency baseline (no new D10
recording — e.g. L3.1b's cached-clock liveness reusing `session-tcp-rt`), the co-equal Step-2 drift
oracle is STRUCTURAL, not a new benchmark: prove the added work is O(idle-gaps), NOT O(commands), so
there is no per-command syscall/clock-read/alloc on the measured path and the reused baseline stays
honest. Assert it, do not print it — it is co-equal with the behavioral tests.

THE PATTERN (Aeron CachedNanoClock): inject a `CountingClock` impl'ing the PUBLIC `Clock` trait that
COUNTS every `now_nanos()` and returns a FIXED value below the timeout (so the node never closes
mid-burst). The read count (shared via `Arc<AtomicU64>`, exposed as `read_count()`) is a WIRE-EXTERNAL
observable of the node's syscall behavior — NOT an internal field. Drive a SATURATED pipelined burst
with the split writer-thread/reader-thread rig (reuse the back-pressure test's shape): a writer blasts
~50k commands back-to-back so the node's ingress is saturated (total_work>0 nearly every cycle = the
BUSY cadence, where a correct cached-clock samples the real clock only once per CLOCK_REFRESH_CYCLES),
while a reader drains the responses.

TWO robustness keys, both learned:
 * SNAPSHOT the count BETWEEN the first and last response (`reads_at_first` set when seq==1 arrives,
   `reads_at_last` after the loop). This brackets a window the node is provably BUSY and EXCLUDES the
   unbounded pre-burst / post-burst idle sampling (an idle BusySpin node samples the clock every cycle,
   which would blow up an absolute count).
 * Inject `IdleStrategy::backoff()` (NOT BusySpin) for this test: on any micro-starve within the burst,
   backoff parks after ~30 cheap spins instead of spinning the count up — bounding idle-cadence
   contamination to a handful of reads. BusySpin would let a µs starve add thousands of idle samples.

Threshold: `reads_during_burst < BURST/4`. A correct impl accrues ≈ BURST/CLOCK_REFRESH_CYCLES (≈49 at
1024) + bounded idle; a NAIVE per-command (or per-cycle-with-work) clock read accrues ≥ BURST — 4× over
the ceiling — and FAILS. The ~49-expected-vs-12500-ceiling gap is why it is hard yet non-flaky. Keep the
value entangled: still assert every command is answered exactly once with the order-sensitive running
sum, so the low read count can't be bought by dropping work; and assert read_count>=1 so a totally
unwired clock (phantom) is caught too.
