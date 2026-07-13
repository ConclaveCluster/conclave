# "Client-free" ≠ "socket-free": do not delete the syscall you are trying to measure

L3.C-1's cadence probe (DEBT-7's `cycle_cost` under a CFS quota) was specced as "run the node duty loop
IDLE — no client, no sockets, single thread". The no-CLIENT half is right and load-bearing (a
busy-spinning paced client inside the quota'd cgroup contends with the very loop being timed — M1
recurring inside the fix for M1). The no-SOCKET half is WRONG, and I pushed back:

* `SessionNode::new` takes a `TcpStream`. A socket-free probe cannot run the REAL duty loop at all — it
  must re-implement one, which measures a bench loop instead of the product's duty cycle (a
  component-in-isolation phantom).
* The real duty cycle's `ingress_poll` does a NON-BLOCKING `read()` EVERY iteration (`WouldBlock` on an
  idle connection). That syscall IS part of `cycle_cost` — and it is exactly what gVisor's userspace
  netstack inflates (the hypothesis the campaign is testing). A socket-free probe would UNDERSTATE
  `cycle_cost` in the one venue the number is being collected for.

THE FIX: keep an IDLE socket (loopback self-connect in one thread: bind :0 → connect → accept; no child,
no peer traffic), drop the CLIENT. **The harm in M1 is CPU CONTENTION, not the existence of an fd.**

## CONFIRMED EMPIRICALLY — and this is the general lesson worth more than the specific one

The built probe measured `cycle_cost` = **355–357 ns**. The Step-4.5 drift seat had independently derived
**~363 ns** for the same box by a COMPLETELY different method (solving a two-window linear system across
the liveness oracle's clock reads: `399.9·r_i + 120.2·r_w = reads_A` / `399.8·r_i + 50.6·r_w = reads_B`).
Two unrelated instruments, built by different agents from different observables, agreeing within ~2%.
The socketless design would have read **~15 ns** — an order of magnitude off, and that agreement would
have been impossible.

GENERALIZE: **when an instrument's output can be derived a second way, do it — cross-validation by an
independent method is the strongest anti-fake available for an instrument itself.** A behavioral test can
prove a probe is WIRED; only an independent derivation can prove it is timing the RIGHT THING. Cheap
sources of a second derivation: an existing test that measures a related quantity, an analytic model, or
a physical bound. If the two disagree by an order of magnitude, the probe is measuring a different loop
than you think — which is exactly the failure a socket-free probe would have shipped, silently, with a
perfectly plausible number.

So the anti-contention pin must be stated as a PROPERTY, not a mechanism ("opens no socket" is a
mechanism, and the wrong one):
  * NO CHILD PROCESS — `pgrep -P <pid>` is empty while it runs.
  * AT MOST ~1 CPU — `cpu_time / wall <= 1.3` (a paced client THREAD doubles it to ~2×; pgrep would
    never see that, kernel-accounted CPU always does).
  * AT LEAST ~0.5 CPU under spin — proves the loop is really running, not a stub returning a number.
The bounds together bracket "exactly one runnable thread", which is the whole contract.

TWO TRAPS the same probe hides:
1. `CLOCK_REFRESH_CYCLES` is PRIVATE (`conclave-core/src/liveness.rs`). The probe derives
   `duty_cycles = clock_reads × CLOCK_REFRESH_CYCLES` (exact, because a client-free run dispatches no
   frame ⇒ the cadence sample is the ONLY clock read). If the bench hard-codes 1024 and the product
   constant is ever retuned, every published `cycle_cost` is silently wrong by that factor forever.
   Make the constant `pub` and require the ARTIFACT TO DISCLOSE the value it used.
2. `SessionLiveness` seeds its anchor at the clock baseline and `DEFAULT_SESSION_TIMEOUT` is 10 s — and
   the probe's connection is silent BY DESIGN. So an un-overridden probe's own liveness duty CLOSES its
   connection at 10 s and `run()` returns: a `--duration 20` cell silently measures 10 s. The probe must
   `with_timeout(» duration)`. Test it with `--duration 12` (the cheapest crossing of the default).

Bonus: the injected `Clock` is a PUBLIC trait and `SessionNode` is generic over it, so the bench can
inject a clock that BOTH counts reads AND flips the `stop` AtomicBool at the deadline — `run()` checks
`stop` every cycle. That gives a bounded run with NO timer thread. The counting-clock trick works
outside the test harness.

Related: [[idle-strategy-flag-is-only-provable-by-kernel-accounted-cpu-time]].
