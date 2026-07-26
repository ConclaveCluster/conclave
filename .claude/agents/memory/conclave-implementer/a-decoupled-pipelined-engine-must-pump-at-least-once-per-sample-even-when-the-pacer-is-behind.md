# A decoupled `offer`/`poll_completions` engine must pump at least ONCE per sample — the spin gap alone is not enough

The natural shape of a pipelined open-loop engine is *"busy-spin to `intended_i`, calling
`poll_completions()` in the gap, then `offer()`"*. That is CORRECT only while the pacer is ahead of
schedule. The moment the offer path falls behind (which is exactly the beyond-ceiling regime D17 exists to
observe), `Instant::now() >= intended` on entry, the gap loop body never runs, and **the SUT's duties stop
being driven entirely** — the leader never streams, the follower never acks, and everything piles up until
the end-of-rate drain. The tail then measures the drain, not the pipeline.

Fix: make the pump a `loop { poll; absorb; if now >= intended { break } }` — at least one poll per sample,
unconditionally (Aeron INVOKER `ThreadingMode`: the caller pumps the duty).

Three other properties of the same engine, each pinned by a Step-2 test at L4.1b:

* **Key each sample on the frame END boundary.** `Log::append` returns the frame's START; an ack carries
  the APPLIED END. Keying on the return value completes every sample one frame early and, at the drain,
  greens a LOST TAIL FRAME under the very zero-loss oracle the slice exists to build. Use the post-append
  `append_position()`.
* **Size the pending FIFO to the rate's full sample count.** Blocking on a full FIFO is coordinated
  omission; dropping is a lost sample; either publishes an instrument-caused verdict as the layer's
  (CLAUDE.md rule 4). `|FIFO| <= n` by construction ⇒ the cap is unreachable.
* **Two INDEPENDENT drain deadlines.** A progress-RE-ARMED stall deadline (5 s of zero frontier movement)
  under an absolute per-rate cap (60 s). Re-arming matters: an absolute stall deadline invalidates exactly
  the slow beyond-ceiling drain D17 wants observed. Either expiring with samples pending ⇒
  `RUN INVALID reason=LostSample`, never a truncated curve (truncation deletes the slowest in-flight
  samples — the CO tail).

Build it BESIDE `harness`, reusing its verdict vocabulary / artifact schema / `samples_for_rate` /
machine lines, and change neither `measure_rate` nor `run_probe`: every committed baseline was recorded
through those and must stay byte-identically reproducible. Sharing the private helpers costs only a
`pub(crate)` on `sustain_verdict`/`point_from`/`valid_line`/`invalid_line`/`intended_offset_ns` + the
histogram consts.
