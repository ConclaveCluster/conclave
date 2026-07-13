# A cached-clock deadline: the ANCHOR and the CACHE must never sit in incomparable clock EPOCHS — the closing sample RE-ANCHORS if the window had a dispatched frame

L3.1b shipped Aeron's CachedNanoClock correctly (a COMMAND anchors `last_activity =
cached` and reads NO clock — what keeps the reused `session-tcp-rt` baseline honest)
and still had a CORRECTNESS DEFECT: the cadence installed a FRESH `cached_nanos` every
1024 cycles WITHOUT touching the anchor. After a node freeze longer than the timeout
(SIGSTOP / VM pause / vCPU steal / swap), the drained backlog anchored to the STALE
pre-freeze cache; the duty loop then hit a cadence on a cycle that dispatched nothing,
`cached` leapt by the freeze span, and `cached − last_activity ≥ timeout` CLOSED a
client whose commands the node had served microseconds earlier. `cached − anchor` was
measuring the NODE's unavailability, not the CLIENT's silence.

THE INVARIANT (generalizes to any cached-clock deadline, not just liveness): a cached
reading and a deadline stamped FROM that cached reading are only comparable while they
share an epoch. A resample can silently re-base the epoch, so the resample must
DISCHARGE the stamps taken against the old one:

    fn sample(&mut self, clock) {
        self.cached_nanos = clock.now_nanos();
        self.cycles_since_sample = 0;
        if self.dispatched_since_sample {          // the window HAD a client frame
            self.last_activity_nanos = self.cached_nanos;   // re-anchor to the fresh epoch
            self.dispatched_since_sample = false;
        }
    }

Cost on the measured path: ONE plain `bool` store (`dispatched_since_sample = true` in
the `IngressActivity::Command` arm). No clock read, no syscall, no alloc, no lock/CAS ⇒
the committed baseline is REUSED, and both structural counting-clock oracles (saturated
AND the measured BusySpin ping-pong regime) stay green at ~cycles/1024 reads.

THE DISCRIMINATOR IS A DISPATCHED FRAME (`IngressActivity::Command`/`Keepalive`) — never
RECEIVED BYTES and never "the connection exists". Keying it looser is a DoS: a squatter
dribbling 4 bytes (never a complete frame) would re-anchor forever on the one session
slot. Keying it as "always re-anchor on a sample" is worse than the bug — it never times
out, trading a false eviction for a false RETENTION (a silent squatter is immortal).

The slack is BOUNDED + CONSERVATIVE by construction: the deadline moves from the sample
that OPENED the frame's window to the one that CLOSED it — at most ONE cadence window,
and always LATER, so it can only DELAY a timeout, never fire one early. It is INHERENT
that the duty cannot tell WHERE inside a window a frame fell (it takes no reading between
a frame and the next sample), so "a frame just before a clock leap" and "a frame just
after a freeze" are observationally identical to it. Do NOT hunt for a mechanism to
separate them (an idle-cycle-count proxy is the L3.1b round-1 contention flake); a
manual-clock test that leaps inside an open window must close the window in its SETUP
(a bounded condition-wait on the node's own clock-read count).

A KEEPALIVE's fresh read is already in the fresh epoch, so route it through the same
`sample()` (it clears the pending obligation) and its deadline stays EXACT — no window
of slack is added on the keep-alive path.
