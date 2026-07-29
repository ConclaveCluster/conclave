# A correction landed as a NEW paragraph leaves the WRONG sentence live — re-review by grepping the RETRACTED claim, never the fix

L5.0 round 5. My round-4 finding was that the D16 cadence gloss ("18 executions", "the quota'd cells split
bimodally at 314–323 and 627–645") was the artifact of an unanchored `grep cycle_cost_ns=` matching inside
`cpu_cycle_cost_ns=` (see
[[d16-corpus-cycle_cost_ns-and-cpu_cycle_cost_ns-are-two-FIELDS-not-a-bimodal-set]]). The fix ADDED a
paragraph explaining the mechanism and CORRECTED the table row — and did not touch the two sentences that
stated the wrong thing. The result at round 5:

* `conclave-core/src/liveness.rs:171-172` — *"the **18** unquota'd runc `cadence-spin` executions … the
  quota'd cells split **bimodally** at 314–323 and 627–645"* — still live, **25 lines above** the new
  paragraph at `:194-203` that says *"Those same **nine** records … (An earlier draft of this note read the
  set as 'bimodal at 314–323 and 627–645') … corrected here rather than carried."* One docstring, both
  claims, the retraction naming the live text as "an earlier draft".
* `conclave-core/src/replication.rs:266-268` — the SAME "18 unquota'd" count, in a sentence whose whole job
  is to correct a DIFFERENT wrong figure ("an earlier draft said ~282 ns"). A correction authenticated by
  the unauthenticated instrument.

**THE RE-REVIEW METHOD THAT FINDS THIS, and the one that misses it.** Reading the fix (a diff, or the new
paragraph) confirms the fix. It cannot show you the un-deleted premise, because the premise is not in the
diff. `grep` the **retracted string** repo-wide — `grep -rn "18 unquota\|bimodal"` took two seconds and
returned both sites plus every doc that had been swept. A disposition of *"the mechanism is written out"* is
about the EXPLANATION; the finding was about the CLAIM.

**Generalisation for any D3 relabelling sweep: enumerate the FIGURES, not the string.** The same round
relabelled a `1291×` observation as *"an UNARCHIVED in-process observation, MAGNITUDE ONLY"* at four sites
and left, in the same file ~470 lines away, `replication.rs:263-268`'s `469×` / `~277 µs` / `~1.04 ms` /
`~3 ns per walked frame` with no D3 label and no artifact (no `deploy/l5/evidence/` exists) — sibling
numbers, same ad-hoc provenance, same slice. A sweep keyed on the *number that was found wrong* cannot see
the numbers next to it that were never checked. Ask instead: **which figures in this slice have no run
artifact?** and label every one.

**Durable agent-memory files are part of the sweep.** Three (`conclave-implementer/…work-count-is-FORWARD-
PROGRESS…`, and two `conclave-security-auditor/…`) still carried `859 → 1,109,315 cycles/s — 1291×` under a
bold **"MEASURED, with a positive control"** heading after the code had retracted exactly that label. They
are committed to the repo and read at task start as PREMISES, and `bench/tests/evidence_transcripts.rs`
does NOT bind them (it binds `deploy/**/*.md` + the four root governance docs). CLAUDE.md rule 8's *"a
retraction in a durable evidence doc is a TRIPPED WIRE — stop and find the others"* means the memory dirs
too.
