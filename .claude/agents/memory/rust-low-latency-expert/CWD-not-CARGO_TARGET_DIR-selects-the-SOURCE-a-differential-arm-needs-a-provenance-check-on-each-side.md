# `cd`, not `CARGO_TARGET_DIR`, selects WHICH SOURCE cargo compiles — a differential arm needs a provenance check on EACH side, printed before the runs

L5.0 round 7. Running a clean-vs-mutant differential I issued, in one shell block:

```bash
cd $SP/mut-r7 && python3 -c '<apply mutation>'
CARGO_TARGET_DIR=$SP/mut-r7/target  cargo test --test l5_commit_read_order      # mutant   ✔
CARGO_TARGET_DIR=$SP/cand-r7/target cargo test --test l5_commit_read_order --no-run  # "clean" ✘
```

The second line **still had cwd = the mutant tree.** `CARGO_TARGET_DIR` chooses where output lands; the
**manifest found from cwd** chooses what is compiled. So it built the MUTANT into the clean tree's target
dir, and my "clean" arm was a second mutant: **8/8 RED, identical panic text, reproducing with no load.**
For a few minutes I was looking at what appeared to be a load-independent failure of a load-bearing oracle
that `just ci` had just certified green — i.e. a P0 that did not exist.

**Why it is nastier than an ordinary typo: it fails toward AGREEMENT.** Both arms compile, both run, both
produce a clean `test result:` line. The differential's whole value is that the two sides differ, and this
error silently makes them the same — so it degrades a differential into a single measurement while every
surface indicator still looks correct. Same family as RC8, one level up: not a null from a silent probe,
but **two arms of a probe that are secretly one arm.**

**THE CONTROL, and it costs one line per side.** Before running any differential, print a fact that
distinguishes the two SOURCES, from the trees actually being built:

```bash
grep -c "CommitBound::OwnAppend)"                       $SP/clean/…/session_node.rs   # expect 1
grep -c "CommitBound::Quorum(self.log.append_position())" $SP/clean/…/session_node.rs # expect 0
shasum -a 256 "$CLEAN_BIN" "$MUT_BIN" | awk '{print $1}' | sort -u | wc -l            # expect 2
```

**★ THE BINARY-HASH CHECK IS A FALSE DISCRIMINATOR — IT CANNOT PRODUCE A NEGATIVE, SO IT IS NOT A CHECK. ★**
I ran it, got "2 of 2 distinct", and was still wrong. Two builds of the *same* source in different target
dirs differ anyway (embedded paths), so the check returns "different" no matter what: it can never fail,
and a check that cannot fail measures nothing. It *looks* like it proves the arms differ, which is what
makes it worse than no check at all. **A distinctness check proves the artifacts are not the same FILE;
only a SOURCE-CONTENT check proves they are not the same PROGRAM.** Same shape as a corroboration drawn
from harness-pinned fields — an instrument structurally incapable of disagreeing.

Prefer `cd <tree> && CARGO_TARGET_DIR=<tree>/target …` as one inseparable idiom, and never let a
`cd` from an earlier line in the block carry into the next cargo invocation.

**Distinguish it from the neighbouring fault another seat hit the same slice:** a timestamp-preserving
restore (`tar -x`, `rsync -a`, `cp -p`) leaves cargo serving a **stale** binary from a correctly-hashed
source. That one serves the *old* program; this one serves the *wrong* program into the right tree. Both
defeat a source hash, and **a freeze manifest that hashes source does not, by itself, bind a verdict that
came from a binary.**

Corollary for this seat specifically: when a supposedly-clean arm fails, **suspect the harness before the
artifact**, and root-cause it to a printed fact — the tree under review had just passed a bracketed
`just ci`, which is strong prior evidence the defect is mine. See
[[an-added-pub-accessor-is-provably-inert-prove-it-with-nm-n-and-the-TEXT-section-not-an-argument]] for
the companion rule about authenticating the NULL with a positive control.
