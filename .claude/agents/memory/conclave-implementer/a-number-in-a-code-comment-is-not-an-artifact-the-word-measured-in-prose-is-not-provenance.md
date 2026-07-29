# A number written in a CODE COMMENT is not an artifact — the word "measured" in prose is not provenance

L5.0, a D3 / SPEC §5 forbidden-pattern-8 violation I committed and did not notice for three rounds. I needed
a per-duty-cycle cost to derive a budget constant from. I took **"~282 ns"** from an adjacent docstring in a
file I was editing, where it appeared as *"against a ~282 ns idle cycle"*, and wrote it into three of my own
files as **"the measured ~282 ns idle cycle"** — promoting a bare figure to a measured one by restating it
with the word "measured" attached.

`git log -S"~282 ns" --all` returns nothing: it originated in that session. A reviewer histogrammed the
committed corpus (`deploy/l3c/evidence/d16-floorlogs/`, ENVELOPE §1d): `runc-cpumax` spin is 318–338 ns,
`runc-cpu05` 627–645 wall, gVisor 3518–3682 at `cpu:max` and 14956–15677 at `cpu:0.5`. **No 282
exists.** The only 282s in the whole evidence tree are `inproc-ring-rt` MIN ROUND-TRIP values — a different
quantity entirely, which is almost certainly where it came from originally.

THE RULE: **before a number enters a justification, open the artifact.** Not the doc that cites the artifact —
the artifact. A figure is admissible when you can name the corpus, the field, and the selection; "it is
written in the repo" is not provenance, and neither is the fact that whoever wrote it seemed to know. The
tell I ignored: I could not have said which file, which field, or which run the 282 came from, and I did not
notice that I could not.

WHAT DOING IT PROPERLY COSTS: one command. `grep -ho "cycle_cost_ns=[0-9]*" *.floortxt | sort -n | uniq -c`
over the committed corpus gave the histogram in seconds, and the correct figure (320 ns, modal) turned out to
be one the repo ALREADY relied on in a ratified canary derivation — so the corroboration was sitting there
the whole time.

THREE THINGS THAT MAKE THE CORRECTION DURABLE RATHER THAN COSMETIC:

1. **Re-measure; do not accept the replacement either.** I was handed "320 ns, 314–338 unquota'd" and my own
   histogram said 318–338 for the unquota'd set (the 314–323 values are in the QUOTA'D set, which is
   bimodal). Same conclusion, more precise citation — and the same rule that caught the original.
2. **State the DIRECTION of the residual error.** The corpus measures a cadence-IDLE cycle; the thing being
   budgeted is a stalled-ABORT cycle, which does strictly more work. So the derived span is a **LOWER
   BOUND, not an estimate**, and saying so is worth more than the digits. A figure whose error direction is
   unstated invites being read as exact.
3. **Sweep the DERIVED values too.** Retracting "282" is not enough: everything computed from it moves
   (28 s → 32 s, 38 s → 42 s, 177 cycles → 156, a 3700x ratio → 3250x). Grep the derived figures, not just
   the retracted one — the citation is the easy half.

Why it mattered here beyond tidiness: in this repo the same denominator carries a ratified margin
(DEBT-7's 320/223 = 1.43x, which at 282 reads 1.26x). A fabricated denominator does not stay in the docstring
you wrote it in.
