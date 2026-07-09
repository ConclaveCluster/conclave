Coordinated-omission (CO) proof for an open-loop, intended-time-scheduled harness:
pick rate R and sample count n so ONE injected stall D backlogs MORE than 1% of the
samples. backlog ≈ D / period, period = 1e9/R. If backlog > 0.01*n, then under
correct CO (latency = now - intended_send_time) the p99 is large (~D), while a NAIVE
actual-dispatch measurement (now_after - now_before) marks only the single stalled
sample large so its p99 stays ~microseconds. p99 (a recorded tail-only field) thus
cleanly separates a correct CO impl from a naive one — you do NOT need p50/mean.
Worked example: R=20_000 Hz (50µs period), n=1000, stall the first round_trip 30ms
(thread::sleep, which is the MEASURED probe work, not a synchronization sleep) =>
backlog ≈ 600 (60% of n) => CO p99 ≈ 29ms; assert p99 >= 5ms. No env gate needed:
the threshold is a jitter-MONOTONE lower bound driven by the injected stall (host
preemption only inflates the debt, never deflates it), so it cannot flake low.
