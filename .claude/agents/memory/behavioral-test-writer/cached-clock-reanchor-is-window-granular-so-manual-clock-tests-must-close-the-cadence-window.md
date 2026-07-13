A cached-clock liveness duty (Aeron CachedNanoClock: the real clock sampled only on an N-cycle cadence)
takes NO clock reading between a dispatched client frame and the next cadence sample. So every frame
inside one cadence window is INDISTINGUISHABLE IN TIME from every other frame in that window — the duty
must treat a frame's deadline conservatively (it may be as late as the window's closing sample). Two
consequences, both learned the hard way at the L3.1b stale-anchor fix:

1) ANY correct fix for the stale-anchor false eviction (re-anchor the deadline onto the fresh reading
   when a frame was dispatched in the window since the previous sample) is WINDOW-GRANULAR. "A frame
   dispatched just BEFORE a big clock leap" and "a frame dispatched just AFTER a node freeze" are
   OBSERVATIONALLY IDENTICAL to the node. Do not hunt for a mechanism that separates them — there isn't
   one (a cycle-count proxy is the L3.1b round-1 CPU-contention flake; a delta threshold is a magic
   number and fails the same tests anyway). The slack is the design's contracted "at most one cadence
   window", and a window that CONTAINS a freeze is a long window.

2) THEREFORE any manual-clock liveness test that dispatches a frame (a `SESSION_CONNECT` is one —
   it is an `IngressActivity::Command`) and then LEAPS the logical clock inside that same window is
   racing the node's cadence, and goes FLAKY under CPU contention the moment such a fix lands (the node
   doesn't complete its ~1024-cycle sample before the test's leap ⇒ the fix legitimately re-anchors the
   deadline onto the leapt value ⇒ the session outlives the timeout the test asserts). This is a SETUP
   defect, not an assertion defect: fix it with a CADENCE-WINDOW BARRIER — wait on the injected clock's
   own READ COUNT (make the ManualClock count reads; `await_sample()` spins bounded on
   `reads >= before + 2`), never a sleep, never a weakened assertion.
   Await TWO reads, not one: the first observed read may be the cadence sample of the very cycle that
   dispatched the frame, which runs BEFORE that cycle records the frame's activity; only the second is
   guaranteed to fall in a later cycle and actually close the window.

The same barrier is what makes a FREEZE test honest: simulate the freeze by holding the node inside the
injected clock's `now_nanos()` (a faithful SIGSTOP: no duty cycle runs, so the client's frames pile up in
the TCP buffer, and the read must return the value sampled BEFORE the gate so the node resumes with a
STALE cache). Hold on the SECOND clock read after arming the gate, never the first — the first closes the
window that may still contain a just-dispatched frame, so the FROZEN window is provably empty of
dispatched frames and the negative tests decide the fix's real discriminator instead of that ambiguity.

Verify satisfiability before handing back: copy the repo to a scratch sandbox, apply the design's
suggested mechanism THERE (never the repo), and run the FULL suite under `cargo test --all` parallel load
repeatedly. That is what surfaced (2) — two EXISTING tests flaked under load with the fix while all the
new tests passed. A Step-2 suite that turns the existing suite flaky after Step 3 is how an implementer
gets pushed into a sham fix.
