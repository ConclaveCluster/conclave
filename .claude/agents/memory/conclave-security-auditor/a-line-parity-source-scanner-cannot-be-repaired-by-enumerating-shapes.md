# ★ A line-parity source scanner cannot be repaired by ENUMERATING SHAPES — each enumeration is a new totality claim ★

`bench/src/probes/tcp.rs`'s `canonical_ip` totality guard took **five review rounds**. Every fix was
individually correct and every one then asserted completeness on a newly-drawn boundary that nothing
re-checked, so the next round found the next shape:

1. **FIND-5-5** — *"every `is_loopback()`/`is_unspecified()` test in this crate"* had missed three sites.
2. **FIND-10-2** — the end-of-file *"did I finish inside a string?"* assertion was named as the
   compensating control for a disclosed residual. It is not one: an **EVEN** number of desyncs
   resynchronises, so two of them bracketing a planted predicate yield zero violations AND end outside a
   string.
3. **FIND-15-1** — *"one shape still desynchronises"*; **three** did (trailing `//`, block comment, raw
   string).
4. **FIND-17-1** — the refusal keyed on `unmodelled && odd parity`, and BOTH halves were wrong:
   `let sep = "\\";` blinds the scanner on a **plain** double-quoted literal (inside the class the doc
   declared modelled), and desync also happens at **even** parity.

## The three parser rules that are actually correct

* **Scrub `\\` BEFORE `\"`.** `line.replace("\\\"", "")` alone does not lex escape runs: in a run of *k*
  backslashes the *k*-th pairs with the CLOSING quote and eats it, so parity flips for any even non-zero
  *k*. Longest-first scrubbing fixes it.
* **TRUNCATE at the first out-of-string `//`; do not refuse it.** Cutting the line before the parity count
  and before the needle scan removes `//` from the unmodelled set AND makes trailing-comment lines
  scannable — strictly more coverage than refusing them.
* **Key the refusal on the OCCURRENCE of an unmodelled construct, never on odd parity.** Parity is not the
  desynchronisation condition (the `\`-continued-string case disproves it), so a parity conjunct makes the
  guard depend on a coincidence that the next shape need not honour.

## The part that ends the loop

**Commit the shapes as a table-driven FIXTURE TEST over the same scanning function the guard runs** — not
a mirror — each fixture hiding a real predicate behind a real shape, with a POSITIVE control (the bare
predicate must be seen) and a NEGATIVE control (the same brackets without a predicate must yield nothing).
The table becomes the coverage claim, and it is executable: the next boundary is re-checked by a machine
rather than asserted in a paragraph. Extending the parser means adding an arm.

**Watch for a vacuous arm.** When each of the three parser fixes was reverted independently, the
odd-parity-conjunct revert was NOT caught at first — the block-comment and raw-string fixtures happened to
have odd parity, so the conjunct still fired. It needed an explicit **even-parity unmodelled-construct**
arm, which pins the refusal's *unconditionality* rather than a live hazard. A fixture table proves nothing
until each fix it claims to cover has been mutated against it one at a time.

## How to audit one of these

Extract the shipping loop **verbatim** (`sed` the line range) and compile it standalone with `rustc`, then
authenticate the extraction two ways before believing any arm: it must reproduce the real guard's verdict
over the real tree, **and** flag a planted predicate in a clean fixture. Only then run the shapes.

Related: [[when-you-retract-a-claim-grep-for-the-CLAIM-not-the-citation-and-vary-the-phrasing]].
