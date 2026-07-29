# A branch TARGET can BE the merged store — strip addresses from a disassembly and you will file a phantom "the reset was optimized away"

At L5.0 round 3 I read `SessionNode::service_cycle` (aarch64 release) with a `sed` that stripped
addresses, and concluded that `StalledAbortBudget::observe`'s `self.stalled_cycles = 0` reset store had
been **eliminated** on the non-stalled path — a would-be P0 miscompile/correctness finding. It had not.
LLVM had **merged both arms into ONE store at the join point**, and the join point was the branch target:

```
100003844: mov  x8, #0x0            ; the RESET value, computed BEFORE the branch
100003848: mov  x22, x25
10000384c: cmp  w25, #0x3           ; ingress == BackPressured?
100003850: b.ne 0x10000387c         ; no  -> jump straight to the STORE
100003854: cmp  w21, #0x1           ; apply progressed?
100003858: b.eq 0x10000387c         ; yes -> jump straight to the STORE
10000385c: ldr  x8, [x19, #0x1a0]   ; else: saturating_add + budget compare
...
10000387c: str  x8, [x19, #0x1a0]   ; <-- THE BRANCH TARGET *IS* THE STORE
```

With addresses stripped, `b.ne <sym+0x1c8>` looks like it skips everything down to the next visible
block, and `grep`ping the field offset shows one `ldr` + one `str` both *apparently* inside the taken
arm. **Rule: for any "the store/branch/call is missing" claim, re-disassemble WITHOUT stripping
addresses and resolve the branch target before writing the finding.** `objdump -d
--disassemble-symbols=<mangled>` keeps them; the address-stripped form is fine for *counting* (call
targets, atomics, clock reads) and unsafe for *control flow*.

Corollary that is worth remembering on its own: a value computed before a compare (`mov x8,#0`) is often
the OTHER arm's operand, not dead code — its consumer is past the join.

## The round-3 structural verdict this method produced (kept: it is the reusable shape)

Counting via `nm` + `bl`-target histogram over the two binaries is the cheap, sound half:

* `bl now_nanos` — **2 sites in both HEAD and the candidate** (the 1024 cadence + the Keepalive arm) ⇒
  no clock read added, without reading a single branch.
* `bl fill_recv` — **1 → 2**; the new site's guard (`cmp w25,#3; b.ne`) proves the syscall lands only
  when `dispatch_command` returned `BackPressured`, i.e. only on a cycle that made no progress.
* zero `ldxr/stxr/casal/dmb`, zero `RawVec` grow calls reachable on the client path.
* `ingress_poll` stopped being an out-of-line symbol (inlined into `service_cycle`), which *removed* a
  call + prologue/epilogue — an inlining change can mask several added ALU ops in a naive size diff, so
  diff SYMBOL SETS first (`nm | grep`), not instruction counts.

See [[l5.0-commitbound-and-backpressured-are-csel-cinc-net-plus-one-instruction]] for the L5.0 baseline
of this same comparison, and the standing method note there: build the counterfactual OUTSIDE the tree
(`git archive HEAD` / `rsync -a --exclude target` + a python patch), never by mutating the shared tree.
