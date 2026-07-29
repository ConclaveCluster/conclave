**Threading a new per-cycle bound into an existing composed duty cycle: pass an ENUM naming the bound's
SOURCE, not the bare value. The load-bearing difference between the callers is usually WHEN the value is
read, and a plain-value parameter forces that read OUT of the callee — which costs a duty cycle.**

The trap. A design doc will say, reasonably: *"`service_cycle(commit_limit)`; the standalone caller passes
its own `append_position()` so the old behavior is byte-identical."* Taken literally that is
self-contradictory. Inside the shipped cycle the bound was read AFTER ingress:

```rust
let ingress = connection.ingress_poll(&mut log, &auth);   // may APPEND
let limit = log.append_position();                        // read AFTER the append
log.poll_apply(&mut state, &mut writer, limit);           // so it applies THIS cycle
```

Move the read to the call site and it necessarily happens BEFORE ingress, so a command appended this cycle
is not within `limit` and waits a whole duty cycle to apply. That is not "byte-identical": it puts one
extra duty-cycle iteration — a non-blocking socket poll, an idle apply, an idle egress — inside every
command's round trip on the measured client edge. **Its MAGNITUDE is unmeasured, and no figure may be
claimed for it (D3);** what is certain is the direction, and overhead is a defect rather than a tradeoff.
Nothing in `just ci` would catch it either — a preservation oracle diffs committed FILES, it does not
re-run the benchmark, so the regression would ride in green until the next paid campaign.

The two bad escapes, and why:
* **`Position::MAX` as "unbounded" + a `min(limit, append_position)` clamp.** The clamp exists only to
  serve the sentinel (for the real caller the watermark is provably `<= append_position` already), and
  without the clamp `poll_apply(MAX)` walks past the append cursor into the pre-zeroed region, reads
  `len <= 0`, and HALTS the apply cursor on a `DecodeError`. A sentinel one line away from a fail-closed
  halt.
* **Duplicating the cycle body** into a zero-arg and an N-arg variant. Two copies of the determinism-
  critical path is worse than either.

The fix: a two-variant `pub(crate)` enum that names WHERE the frontier comes from, matched INSIDE the
callee so each variant keeps its own read site.

```rust
pub(crate) enum CommitBound { OwnAppend, Quorum(Position) }
// …
let limit = match commit {
    CommitBound::OwnAppend => self.log.append_position(),   // after ingress — unchanged behavior
    CommitBound::Quorum(position) => position,              // computed by the caller
};
```

Not speculative generality: both variants are constructed by production callers on the day it lands.

Two transferable rules:

1. **Before adding a parameter, ask what the callee currently reads and WHEN.** If a read moves across a
   mutation in the same function, the parameter changed behavior even when the values agree.
2. **Prove the caller-side read order is immaterial for the NEW caller, in writing.** Here: with `k >= 2`
   the leader's own append cursor is always the MAXIMUM of the offered positions (a follower can never be
   ahead of it), and raising a maximum cannot change the k-th largest for `k >= 2` — so the leader's
   estimate is invariant to whether ingress ran first. Without that derivation you are guessing, and the
   guess is the kind rule 1 exists to catch.

Same shape applies to ORDERING a new duty inside a cycle: when two orders each cost exactly one cycle,
somewhere different, pick the one that leaves an ALREADY-COMMITTED measurement's geometry untouched and say
so in the doc comment.
