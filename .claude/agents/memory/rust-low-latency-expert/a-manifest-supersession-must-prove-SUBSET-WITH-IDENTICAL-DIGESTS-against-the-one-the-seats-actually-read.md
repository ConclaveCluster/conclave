# A frozen-manifest supersession must PROVE subset-with-identical-digests against the manifest the seats actually read — and verify the BUILD TREE against it before any binary-level claim

L5.0 rounds 6–7 ran over an orchestrator-published freeze manifest (per-file SHA-256 + a tracked-diff
digest), and the manifest was **re-scoped mid-round while four seats were reviewing**. A supersession has
exactly one hazard: **a seat's verdict silently describing different bytes than the ones it reviewed.**
Counts and a fresh digest do not exclude it — a corrected manifest can drop, add, *or change* rows and
still be internally consistent.

**The check that does exclude it, and it is three lines:**

```python
old = load(manifest_the_seat_verified_at_round_start)     # path -> digest
new = load(superseding_manifest)
assert not [p for p in new if p not in old]               # nothing ADDED to the surface
assert not [p for p in new if old[p] != new[p]]           # no digest CHANGED
# and characterise what was dropped, don't just count it:
print(sorted(set(old) - set(new)))                        # here: 40 rows, all .claude/agents/memory/
```

Result at L5.0: 52 scoped rows ⊂ 92 verified rows, **none added, none changed**, 40 dropped all
out-of-scope by policy ⇒ **review surface ⊇ corrected surface, byte-for-byte**, so no conclusion is
orphaned. The standard the orchestrator adopted from it: *any manifest supersession must show
subset-with-identical-digests against the one the seats actually read.*

## ★ AND A SOURCE MANIFEST DOES NOT BIND A BINARY-LEVEL VERDICT — VERIFY THE BUILD TREE ITSELF ★

This seat's product is a claim about *machine code* (`__TEXT` digests, `nm -n` addresses). The manifest
hashes *source*. The gap is real and I closed it by running the manifest against **the scratch tree the
binary was built from**, not against the repo:

```bash
cd $SCRATCH_BUILD_TREE && shasum -a 256 -c <manifest>     # 52 OK / 0 FAILED, THEN read the binary
```

Without that step the proof traces to "a copy I took at some point". With it, the disassembly traces to the
frozen bytes. This matters more after any harness slip — see
[[CWD-not-CARGO_TARGET_DIR-selects-the-SOURCE-a-differential-arm-needs-a-provenance-check-on-each-side]]
for the two ways a correct source hash still certifies the wrong binary (mtime-preserving restore ⇒ stale;
stray `cd` ⇒ wrong program in the right tree).

## ★ THE LIMIT NO DIGEST ORACLE CAN REACH: THE COHERENCE WINDOW ★

A freeze manifest, and every oracle built on it, states **point-in-time facts about FILES**. It cannot state
a fact about **two consumption times of one test**. Where a test **COMPILES** one input and **READS**
another at runtime, those halves can come from different instants **while both files sit at frozen digests
the whole time** — hashing each proves each is correct, never that they were correct *together* when the
binary ran.

`bench/tests/guard_registry.rs` is exactly that shape in this repo: the `.rs` is compiled, and
`deploy/l3c/guard-registry.json` is read at run time by that same test. At L5.0 round 8 both files were
edited at 09:02 and a seat's `just test` completed at 09:04 — **the binary that ran may predate the data it
read.** It declined to certify its own green on that ground, which is right: a stale verdict is wrong, an
**incoherent** one is worse, because no single artifact is wrong and nothing points at it.

**This is a CATEGORY limit, not a scoping error** — unlike the four count/content/skew gaps below, no
additional oracle over files fixes it. What does: quiesce, then **build and run in one uninterrupted window
you own**, and cite the build time and the run time next to the verdict. For this seat specifically it is
why every binary-level claim gets re-derived in a private arena rather than read off a shared `just ci`.

## Attributing a process during contention: `cwd`, not the command line

When several agents share a box, *"is this cargo mine?"* is an authorship question, and the campaign's
authorship failures all came from inferring it (a filename prefix, a `pgrep -f` pattern that matched its own
shell). **`lsof -a -p <pid> -d cwd` is a kernel-held fact the process did not choose.** Pair it with a
positive control on your own side — enumerate your arenas and check every live `cargo`/`rustc` `cwd` against
them, so *"none of these is mine"* is a differential and not a denial. It also answers the question that
actually matters during contention: only processes whose `cwd` is the **same tree** share the target lock;
ones in separate scratch trees cost CPU and I/O only.

## The oracle-scope defect worth recognising on sight

Two of the three freeze oracles were computed over **all** tracked files while the protocol carved out
`.claude/agents/memory/`; the carve-out lived in the *prose*, not in the *command*. A sanctioned `git add`
of crew memory then moved both oracles. **Diagnose it by restricting the oracle to the declared population
and checking whether it reproduces** — `git diff HEAD -- <the manifest's own paths>` reproduced the expected
digest exactly, and the full diff was a **strict superset** (823 extra lines, **0** lines missing), which is
directional containment rather than mere inequality of counts.

**Why it is a defect and not an inconvenience:** a benign staging and a real source edit produce the SAME
signal, under a protocol that says *any mismatch ⇒ stop*. So the instrument that would catch a real change
is the one an operator learns to discount. **Put the scope in the COMMAND, not the prose around it** — that
is the difference between a mechanism and an exhortation.
