# A COUNT is only as good as the REGION it was taken over — parse the syntactic container, never grep the whole file

L5.0 rounds 7–8, **my own error, published twice.** I reported the `DESIGN_RATIFIED_MUST_SURVIVE` list as
`35 → 37` and later `37 → 42/43`. The real entry counts were `35 → 35 → 40 → 41`. The regex was fine; it
was **unscoped**:

```bash
grep -cE '^\s*"[a-z0-9_]+",\s*$' bench/tests/guard_registry.rs      # 43 — the whole FILE
```

Two of those 43 lines live in a *different* const 300 lines away (`ENFORCEMENT_ARMS`, deliberately separate
because a row for arm (a) would be checked BY arm (a) — self-referential). So every count I published
carried a silent `+2`, and the *conclusion* I drew from the fake delta — "the guard-of-guards now guards
itself" — happened to be TRUE for a different reason (a new const appeared), which is exactly why nobody
caught it: **a correct conclusion resting on a wrong mechanism reads as confirmation.**

**THE FIX — parse the container, strip comments, count entries:**

```python
m = re.search(r'NAME[^=]*=\s*&?\[', src); s = m.end(); d, i = 1, s
while d:                                   # bracket-match to the closing ]
    d += (src[i] == '[') - (src[i] == ']'); i += 1
body = src[s:i-1]
code = "\n".join(re.sub(r'//.*$', '', l) for l in body.splitlines())   # ← comments FIRST
entries = re.findall(r'"([^"]*)"', code)
```

**Strip comments before extracting, or you inherit the opposite error:** my first corrected attempt got
**48**, because doc-comments inside the array quote phrases like `"held by a MAJORITY"`. 43 (too few
constraints) and 48 (too many) are both wrong; **41** is the entry count, and the cross-check that proves it
is `set(entries) == set(registry_json)` **in both directions**.

**Then check the hypothesis you were handed.** The orchestrator offered *"the list wraps"* as the
explanation for 41-vs-43. It does not: longest entry **97 chars**, zero lines carrying two entries, nothing
wrappable at `max_width = 120`. **Measure the proposed cause before adopting it** — a plausible explanation
for a real discrepancy will end the investigation at the wrong place.

## The campaign shape this belongs to, now with an instance from every seat

| defect | unit used | unit needed |
|---|---|---|
| `grep cycle_cost_ns` matching inside `cpu_cycle_cost_ns` | the **token** | the **field** |
| `preamble_attrs` walking physical lines | the **line** | the **logical attribute** |
| orchestrator counting quoted-string **lines** | the **line** | the **entry** |
| **mine: counting over the whole FILE** | the **file** | the **container** |
| freeze oracles O1/O2 carrying their carve-out in prose | the **repo** | the **declared scope** |

**One rule covers all five: PUT THE SCOPE IN THE EXTRACTION, not in your head or the prose around it.** An
unscoped instrument silently answers a *different question* than the one asked, and it answers it
confidently. See
[[a-manifest-supersession-must-prove-SUBSET-WITH-IDENTICAL-DIGESTS-against-the-one-the-seats-actually-read]]
for the same rule applied to freeze verification, and
[[a-correction-added-as-a-new-paragraph-leaves-the-wrong-sentence-live-grep-the-RETRACTED-claim]] for
sweeping by claim rather than by string.
