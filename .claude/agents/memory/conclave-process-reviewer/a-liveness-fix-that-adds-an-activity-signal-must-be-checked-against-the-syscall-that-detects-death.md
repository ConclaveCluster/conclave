**When a round-1 BLOCKER is fixed by ADDING an activity signal to a liveness duty, the re-review must ask
what STOPS BEING OBSERVED — not just whether the new signal is over-broad.**

The case (L5.0). A commit gate made a stalled leader evict the live client it was throttling. The fix gave
the back-pressure ABORT its own `IngressActivity::BackPressured` discriminant, so that ABORT re-anchors the
session deadline instead of reading as silence.

**Every reviewer, including me, first checked the OBVIOUS direction: can a squatter manufacture the new
variant?** No — it requires a complete, header-valid, authenticated, session-bound, seq-validated,
decodable frame. All three squatter oracles stayed green and their docstrings were correctly updated. That
direction was genuinely clean, and checking it felt like completing the review.

**The hole was in the other direction.** `ingress_poll` refills its receive buffer ONLY when it does not
already hold a complete frame (`if matches!(self.classify(), NeedMore) { self.fill_recv(); }`). While an
ABORT frame is pinned, `classify()` returns `Ready` every cycle, so there is **no `read()` at all** — and
with apply stalled and the send buffer empty there is no `write()` either. **Zero syscalls on that socket
means the peer's FIN/RST is physically unobservable.** Before the fix the idle timeout reclaimed such a
connection; after it, the refreshed deadline means nothing ever does. The node holds its serving slot for a
peer that no longer exists, and the duty loop never returns.

**THE GENERALIZATION: an activity signal is only as good as the syscall that would have CONTRADICTED it.**
For any new "the peer is alive" signal, trace which syscall on that peer's fd still executes on the cycle
that emits the signal. If the answer is "none", the signal is **unfalsifiable** and the node cannot
distinguish a wedged peer from a dead one. Ask it as a question about *refutation*, not about *scope*.

**Method — what made this a fact rather than an argument.** Build the counterfactual OUTSIDE the tree
(`tar -cf - --exclude=target --exclude=.git . | (cd $SCRATCH && tar -xf -)`), run the probe against the
reviewed semantics, then apply the **ONE-VARIABLE reverse mutation** (both ABORT paths back to
`IngressActivity::None`) and run it again. `FAILED → ok` is a differential control that attributes the
regression to the fix and to nothing else. The same scratch tree also let me re-measure a mutation-matrix
row a doc asserted ("both `l5_bend_not_break` tests" → measured **3 of 3**, because the fix round added a
third arm after the matrix was written) and confirm a round-1 fix's new oracle really reds where its
docstring claims (at duty cycle 2).

**Reviewing read-only does not mean reviewing by READING — it means the mutations happen somewhere else.**

Related: [[to-attribute-a-failure-on-a-shared-tree-build-the-counterfactual-OUTSIDE-it-never-mutate-it]],
[[counting-clock-oracle-verify-the-machinery-is-deleted-not-relocated]].
