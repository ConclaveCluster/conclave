**An ANTI-FAKE paragraph that says "a node doing X would break this test" is a CLAIM, not an argument.
Mutate the contract it names and run it. Twice over, both arms — because the sentence can be false while
the conclusion it defends is true, and only the measurement tells you which half to fix.**

The case (L5.0 round 6). A cycle-exact oracle anchored on `append_position() >= k * FRAME_BYTES`. Its
ANTI-FAKE paragraph defended the anchor as derived-not-fitted, and closed with: *"A node consuming two
frames in a cycle would run AHEAD of the anchor and break the final equality."*

Measured by making `service_cycle` call `ingress_poll` twice:
* clean node + two-frames-per-cycle ⇒ **5/5 GREEN**. The sentence is **FALSE** — nothing breaks.
* mutant + two-frames-per-cycle ⇒ **5/5 RED**. The CONCLUSION the sentence defends (the anchor is not
  brittle to the ingress ration) is **TRUE**, by a stronger mechanism than the one claimed: under
  read-before-ingress the newest appended command's response is one cycle behind at ANY frames-per-cycle,
  so a `>=` anchor catches it regardless.

**Why both arms are required.** Running only the clean arm produces "the docstring is wrong" and invites a
reviewer to demand a redesign of a sound oracle. Running only the mutant arm produces "it still reds, fine"
and leaves the false sentence in place. The pair produces the actual finding, which is small and precise:
**keep the check, replace the reason.** Under rule 1 a false rationale is worse than no check, and this is
the cheapest possible instance of it — one sentence, no code change.

**The general move:** every "a node that did X would fail here" is a one-variable mutation you can run in
minutes. The ones worth running are the ones defending a SOLE-COVER guard, because that is where a wrong
robustness story is load-bearing.

Related: [[when-a-fix-is-REBUILT-re-run-the-original-reproduction-against-the-SHIPPED-formulation]],
[[a-which-tests-red-row-must-be-re-derived-as-a-SET-never-diffed-against-the-old-list]].
