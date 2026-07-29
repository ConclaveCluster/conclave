# An added `pub fn` on the crate that owns the measured path is provably inert — settle it with `nm -n` + a `__TEXT` hash, never with a layout argument

L5.0 round 6. A `pub fn append_position(&self) -> Position` was added to `SessionNode` — the type whose
`service_cycle` IS the committed `session-tcp-rt` measured path — to give a cycle-exact oracle a NODE-SIDE
anchor. The orchestrator's reasoning ("accessor over a plain `u64`, adds no field, so no re-layout") is
correct but is an ARGUMENT, and the hazard it was checked against (DEBT-23) is a real one that bit at
L4.1b. The three-command settlement:

```bash
nm -n old > a; nm -n new > b; diff a b                 # symbol set AND addresses
otool -s __TEXT __text <bin> | tail -n +3 | shasum -a 256   # the executable bytes
objdump -d --disassemble-symbols=<mangled> <bin>       # the one function, addresses intact
```

Result: **0 differing lines across 1236 address-bearing symbols; `__TEXT,__text` byte-identical
(`7488503f…` both); `SessionNode::service_cycle` at the same address `0x1000036b4`, byte-identical, same
symbol hash.** Only 95 bytes of the whole file differ — LC_UUID plus the embedded build-path strings.
`nm | grep append_position` finds **nothing**: an inherent method on a generic struct is only
monomorphized where it is CALLED, and no production caller exists, so it is not in the shipping binary at
all.

**The hazard the layout argument does not cover, and the reason to run `nm -n` rather than plain `nm`:**
adding a function can shift the ADDRESS of the hot one, changing its cache-line alignment — a real
mechanical-sympathy effect that no "methods aren't fields" reasoning touches. Diff addresses, not just
names. Here it did not move.

**★ THE MAGNITUDE, MEASURED at round 7 — one instruction shifted 2134 `nm -n` symbol lines. ★** That is the
independent confirmation the hazard is real, and it came out of the positive control rather than the
subject. Whenever a claim rests on "this addition is inert", the address axis is not a footnote.

## Round-7 sequel — the accessor REACHED PRODUCTION and the answer is INLINED, not present

`LeaderNode::append_position` and `recompute_commit` were re-pointed from `self.session.log().append_position()`
to `self.session.append_position()`, so the symbol proved absent above now had real callers. Re-derived:
`__TEXT` digest **unchanged** (`7488503f…` across three rounds), `nm -n` **0 differing lines**,
`service_cycle` still at `0x1000036b4`, **`append_position` still has no symbol.** The mechanism, which is
the durable part: both call forms bottom out in **the same single field load at the same offset** —
`ldr x21, [x0, #0xd8]`, the very load `service_cycle` uses. A forwarding accessor over one field is a
source-level refactor with no codegen surface at all.

**★ AND THE CONTROL THAT AUTHENTICATED THE NULL FAILED FIRST — record this, it is worth more than the proof. ★**
My first control mutated the exact call site with `.wrapping_add(0).max(0)` and produced the **same** digest:
on a `u64` both are provable no-ops, so LLVM erased the control itself. **A no-op control is
indistinguishable from a working control on a subject that did not change, and it fails in the direction
that CONFIRMS what you already believed** — two nulls stacked, published as an authenticated one. The
re-run used `.wrapping_add(24)`, one instruction that cannot be folded. **Rule: a codegen control must emit
an instruction you can point to in the disassembly. Verify the control CHANGED THE ARTIFACT before reading
the subject's null.**

**Distinguish this from DEBT-23, which is the case that DOES bite:** that one added a FIELD

**Distinguish this from DEBT-23, which is the case that DOES bite:** that one added a FIELD
(`child_stdout`) to `SessionTcpProbe`, re-laying out the struct whose `round_trip` is the measured path.
Field ⇒ layout ⇒ real. Method ⇒ no layout, and codegen provable in seconds. When asked "does this touch the
measured path", say which of the two shapes it is, then show the bytes.

**Two review angles worth carrying:** a `pub` accessor whose only reader is an integration test is NOT
FP-11 speculative generality — `tests/` is an external crate, so `pub` is the minimum visibility that
compiles, and the item IS read now. And it is not FP-9 phantom wiring — it is a real accessor over a real
field with no `cfg(test)`. See
[[l5.0-commitbound-and-backpressured-are-csel-cinc-net-plus-one-instruction]] for the ledger this
comparison extends.
