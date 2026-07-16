---
name: a-cross-node-floor-grid-is-measured-first-and-drops-the-near-ceiling-knee
description: A single-in-flight ping-pong floor's offered-rate grid must be measured per venue (ceiling = 1/RTT), and a near-ceiling point where the tail inflates is DROPPED from the committed baseline per D10 v1.5 — the floor is the flat un-contended band, not the saturation onset.
metadata:
  type: project
---

At L4.0 the committed `floor --probe tcp` grid `[10k,50k,400k,800k]` is LOOPBACK-tuned (~10 µs RTT,
ceiling ~100k rt/s). On a real cross-node wire the single-in-flight ping-pong ceiling is **`1/RTT`**:
same-AZ CPG (~35 µs) ⇒ ~28k rt/s, cross-AZ (~350 µs) ⇒ ~2850 rt/s. So the loopback rates are
UNSUSTAINABLE cross-node — an overlong CO-corrected sweep that self-destructs AND yields no AC7-valid
point. **Fix (the D10 grid-validation, made a two-pass launcher discipline):** PASS 1 a cheap short-`--n`
smoke measures the ceiling per venue; PASS 2 the N×M campaign sweeps a PRUNED grid the smoke chose. Do
NOT hardcode the rates — the smoke MEASURES them (`--rates` REQUIRED, no default).

**The near-ceiling KNEE is a drop, not a floor point.** The same-AZ campaign at 20k rt/s (~70% of the
~28k ceiling) showed p99 49 µs → 167 µs and p99.9 69 µs → 345 µs vs the flat 1k–10k band — classic
`ρ/(1−ρ)` queueing inflation as offered-rate approaches saturation. Its across-pair variance was high
(box-median p99.9 ~200–700 µs), so the committed value would not reproduce within D10 v1.5's 2× — the
udp-100k / fdatasync-500 DROP condition. I re-recorded on `[1000,3000,6000,10000]` (all ≤ ~35% of
ceiling): flat p99/p99.9 (~48–53 / ~68–86 µs), a clean floor. **The knee tells you where the ceiling is
(disclose it); it is NOT the floor the layer stands on.** (The operator caught the 20k jump — a big
tail step at the top rate is the saturation signal, not noise.)

Corollary: cross-AZ (~350 µs) showed NO knee even at 70% of ceiling — a large physical RTT swamps the
tens-of-µs queueing that inflated the 35 µs same-AZ base. So "drop the 70%-of-ceiling point" is really
"drop the point where the TAIL inflates," which depends on the base RTT.
