# L3.C R2 — the D13 backoff cell's park-ceiling, the sub-floor anchor, and window-bracketing the gVisor sentry-boot throttle (verified GENUINELY_FIXED, 2026-07-14)

Two durable cloud-tail lessons from the L3.C campaign's last pre-paid review (Step-4.7 R2):

1. **A PARKED (backoff/D13) NODE BEHIND gVISOR'S USERSPACE NETSTACK HAS A HARD RTT FLOOR — anchor the sweep
   BELOW the park fixed point or the curve comes back EMPTY.** The harness pacer does a BLOCKING round-trip on
   one thread, so the lowest offered rate is a hard RTT ceiling (5000 ops/s = a 200 us inter-send budget). A
   `Backoff` node `thread::sleep`s up to `park_max = 1 ms` and is NOT woken by an arriving frame (`idle.rs`), so
   its effective round-trip is park_max + timer slack + netstack. Behind gVisor's sentry netstack that blows a
   200 us budget ⇒ EVERY offered rate Unsustainable ⇒ empty curve ⇒ `valid:false` ⇒ the gate REFUSES ⇒ the
   cell publishes NOTHING and the D13 latency answer is LOST. FIX (B'): give the 5 backoff SESSION cells a
   DERIVED sub-floor anchor `500` (a 2 ms budget = park_max 1 ms + ~50 us Linux timer slack + netstack), which
   sits BELOW the fixed point so the sweep sustains and produces a real curve. The anchor rides matrix.json's
   per-cell `rates`; NEVER put a sub-5000 rate on a spin/none cell (no parked node ⇒ nonsense + wasted matrix
   cost) and NEVER put 500000 on a quota'd cell (Unsustainable under a <=1 CPU quota — the M2 defect). Both
   converses are offline-LOCKED in `bench/tests/l3c_matrix_manifest.rs` (500000 ⇒ cpu==max; rate<5000 ⇒
   backoff/open). The WORST case (tightest quota + gVisor + two-pod CNI hop = `gvisor-cpu05-session2pod-backoff`)
   is gated non-empty@500 in the smoke and pinned BY NAME in `l3c_smoke_coverage.rs`, so an empty-curve blocker
   is caught at the $0.50 smoke and CANNOT reach the paid 315-cell matrix. Escape hatch to `250` (a 4 ms budget)
   is documented, allowed by the oracle, NOT pre-applied.

2. **WINDOW-BRACKET the throttle counters to the sweep marks, or the gVisor sentry-BOOT throttle burst
   false-passes an idle-axis wiring fault.** The smoke's RC8 controls — verdict 1 (a 0.5-quota spinner MUST
   throttle) + verdict 2 (backoff throttles a STRICTLY smaller period-fraction than spin) — read the SUBJECT
   node pod-slice's counters WINDOW-BRACKETED to `.sweep-begin`/`.sweep-end` (l3c-verify's `disclose_window`
   note: `windowed_delta={periods=..,throttled=..}`, printed on BOTH publish and refuse paths), NEVER the pod
   LIFETIME. Why load-bearing: if `--idle` is silently stuck on backoff for BOTH arms, the "spin" arm actually
   parked (throttles ~0 in-window) but its LIFETIME counters still carry the sentry-boot throttle burst (BEFORE
   the window). A lifetime read false-passes verdict 1 on boot alone. The bracket subtracts a pre-window sample
   (`delta = after_pod - before_pod`) so the boot burst CANCELS. Verdicts gate DIRECTION only (never a
   venue-dependent magnitude), so the gVisor sentry inflating throttle on BOTH arms WIDENS the differential and
   cannot false-block. Permanent RED proof: `deploy/l3c/tests/window-bracket-hazard.sh`.

D11 posture at R2: subject/driver/session pods stay `seccompProfile: RuntimeDefault` + unprivileged (USER
10001); privilege confined to the collector INSTRUMENT DaemonSet (D11 constrains the product, not the rig).
Base images pinned by digest (SEC-3); apt helpers honestly disclosed-unpinned (measurement image only).
Cargo.toml/lock untouched. Related: [[l3c-d16-collector-burstable-leaf-glob-teardown-latch-and-m4-live-demand-safety]],
[[l2-d13-idle-strategy-cloud-verdict-and-pure-std-node]], [[first-standard-d11-cloud-native]].
