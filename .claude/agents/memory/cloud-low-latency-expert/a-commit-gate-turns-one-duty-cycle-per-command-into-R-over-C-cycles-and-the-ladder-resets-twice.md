**At the rung where a peer's ack enters the client's round trip, the cost that moves is not only the PARK's
latency. The idle ladder RESETS on reported work, and gating the response on a peer splits ONE command's
work into TWO reporting events separated by a zero-work window — so the ladder's expensive prefix is
traversed once MORE per command, and under a spin regime the whole window is traversed one duty cycle at a
time. Compute it as `R/C`.**

The mechanism (L5.0, quorum commit). At L4 a command completed inside **one** duty cycle — the response was
emitted at the leader's own append position. At L5 the response waits for a follower ack, so every command
spans a zero-work window of one ack RTT, and the leader crosses it one duty cycle at a time, issuing
syscalls each time.

**Write the ratio, and note what CANCELS.** The idle time *between arrivals* cancels — the leader was idle
there before too, and its ladder escalated there too. What does **not** cancel is the extra **ladder reset**:
one command's work is now two work-reporting events (append+stream; then ack→apply→respond) where it used
to be one. So the prefix — Aeron's 10 spins + 20 `sched_yield`s before the first park — is traversed once
more per command: ~30 extra duty cycles, of which 20 are real `sched_yield` syscalls.

**Quantify from the two measured inputs you already have:**
* `R` = ack RTT (a cross-node floor: tens of µs same-AZ).
* `C` = duty-cycle cost (a cadence/coefficient table — and it is runtime-dependent: a sandboxed runtime
  measured **11–24×** the bare-runtime cost).
* Cycles inside the window under a SPIN regime = `R/C`. At `R` ≈ 35–86 µs and `C` ≈ 320 ns that is
  ~109–269 cycles ⇒ **hundreds of extra non-blocking reads per command**, against ~4 total before.
* Under the sandboxed runtime, 30 cycles alone cost **108–457 µs of sentry CPU** — i.e. **the wait machinery
  can cost more CPU per command than the network leg it is waiting for**, and the ladder never even reaches
  a park inside a same-AZ window.

**★ THE TRAP THAT MAKES THIS A MEASUREMENT-DESIGN FINDING, not just a perf note. ★** On a dedicated,
unquota'd measurement box, SPIN is the FASTEST arm — which is why baselines get recorded under it. In a
container it is the MOST EXPENSIVE one: a sandbox taxes syscalls, and a fractional CPU quota converts a
busy path's tail into throttle stalls. So a gated spin-vs-spin diff is not merely **blind** to the product
regime — it is **ANTI-CORRELATED** with it on the axis a container actually meters. A campaign can be
perfectly valid, perfectly diffable, and pointed away from the cost that ships.

**The questions this generalises to, ask them at every rung that adds a wait:**
1. Which quantity does the composition model have **NO TERM** for? (Here: any wait/duty-cycle term at all —
   the model was a pure sum of network floors.)
2. Does a projection in the claim register carry its **REGIME LABEL**? An unlabelled "≈50–70 µs" summed from
   two spin-recorded inputs is an inference travelling as prose.
3. Is the obligation stated in **latency** when the metered axis is **syscalls/CPU per command**?
4. Does the scheduled cell vary the two ends **INDEPENDENTLY**? Two parks in series with different remedies
   cannot be attributed by an arm that moves both together.

**The structural remedy is the same one the park finding points at:** a single `poll(2)`/`epoll_wait` over
`{client fd} ∪ {peer fds}` with a timeout collapses the whole window into ONE blocking syscall, yields the
quota, and wakes on arrival. This finding raises that remedy's value by ~two orders of magnitude on the
metered axis — so the two obligations are one, and one cell answers both.
