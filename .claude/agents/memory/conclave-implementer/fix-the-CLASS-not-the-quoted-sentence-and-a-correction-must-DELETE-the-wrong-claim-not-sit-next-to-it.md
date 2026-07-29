# Fix the CLASS, not the quoted sentence — and a correction must DELETE the wrong claim, never sit 23 lines below it

Two failure modes from L5.0's review rounds, both of which made my dispositions *read* as complete while the
defect survived. They compound: the first leaves siblings, the second leaves the original.

**1. A REMEDY APPLIED TO THE QUOTED LINE IS NOT A REMEDY.** Reviewers send exact quotes (`file.rs:137`,
verbatim sentence). Fixing exactly those and reporting done is how a class survives review after review. Two
worked examples from one slice:
* A relabel of fabricated throughput figures was applied by grepping for the literal string `1291` — so five
  sites of **identical provenance** (`469×`, `~277 µs`, `~1.04 ms`, `~3 ns/frame`) survived, one of them
  ~470 lines from a site I had just labelled.
* An unanchored-grep error was corrected in one docstring while a second docstring **used the same defective
  measurement as the authority for a different correction.**

**The habit: when a finding names a line, ask "what is the CLASS?" and sweep by PATTERN.** For figures:
`grep -nE '[0-9][0-9,_.]* ?(µs|ms|ns|/s|×|x)'` over the lines the DIFF ADDS (`git diff -U0 | grep '^+'`),
then triage every hit. Never grep for the specific numbers you were handed — that reproduces the exact
mistake. And scope the sweep to what the slice INTRODUCED, or you drown in pre-existing prose.

**2. ADDING A CORRECTING PARAGRAPH LEAVES THE WRONG SENTENCE LIVE.** I "corrected" a bad provenance claim by
appending a paragraph that explained the error — leaving a docstring that ASSERTED "18 executions, bimodal"
at one line and RETRACTED it 23 lines later. Both true-looking, both present, and a reader who stops at the
first one is misinformed by a document that believes it has been fixed. **Delete the wrong sentence. Put the
correct claim where the wrong one stood.** Keep a retraction only where the FALSE value itself is
load-bearing history (a struck register row, a superseded metric id) — and then mark it struck, inline, not
as a rebuttal further down.

**The verification discipline that catches both, and that I should ask for rather than wait to be given:**
state the fix as a COMMAND with an expected result, not as a sentence. *"`grep -rn 'bimodal' <dirs>` ⇒ zero
hits"* is checkable by anyone in one second; *"corrected the bimodality claim"* is not. When a reviewer sends
one, run it — and if it returns an unrelated pre-existing hit, say so explicitly rather than quietly
widening or narrowing the command until it looks clean.

**Corollary, learned the same round: the D3 label binds a MEMORY FILE too.** I labelled the shipped
docstrings and left the raw figures in my own agent-memory notes. A memory file is *precisely* where an
unsourced number gets quoted into a future slice as if it were measured — which is exactly how `~282 ns`
reached three production docstrings in the first place.
