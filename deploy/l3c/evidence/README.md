# `deploy/l3c/evidence/` — the FF3 evidence transcripts

**Workflow Step 0.5 (FACT INTAKE) / CLAUDE.md rule 8 (RC8).**

> **A null result from a probe that has never produced a positive is not a fact — it is the probe's silence.**

No claim about the **world** (a kernel/runtime/platform behaviour; the absence of a file, tool, or cgroup) may
enter a durable artifact — a design, a plan, a code comment, `M9-EVIDENCE.md` — without a transcript here
recording:

1. **the exact command**,
2. **its EXIT STATUS** (an exit of `127` is not a measurement), and
3. **its raw stdout/stderr**.

**A claim of ABSENCE additionally requires a POSITIVE CONTROL** — the same command, in the same context, finding
something we KNOW exists. **A claim that ASSIGNS A LABEL additionally requires a DIFFERENTIAL CONTROL** — the
same probe returning *different* answers on both arms of a known-different pair.

Durable docs cite a transcript by id: `[E:m9-03]`. An absence claim cites `[E-ABSENT:m9-03]` and MUST have a
companion `[E-CONTROL:m9-03]`.

**`2>/dev/null` and `|| true` are FORBIDDEN on any command whose output becomes evidence.** They are what turned
an exit-127 into three false verdicts.

---

## Why this directory exists (the two claims that would not have survived it)

Both were written into `M9-EVIDENCE.md` as premises, and both are now retracted there:

| retracted claim | how it was "established" | what FF3 would have shown |
|---|---|---|
| *"`crictl` does not exist on the AL2023 node"* | `find /host/usr /host/opt /host/bin -name "crictl*"` → empty | **`exit=127`** — `find` is not in `amazonlinux:2023`. And **no positive control was ever run.** |
| *"`exe=/app/floor`"* (the runc arm's identity) | **nothing.** It was never measured — only `comm` was printed for the runc pod. | **no transcript at all.** The Dockerfile installs to `/usr/local/bin/`; `/app/` does not exist. |

The second was already **load-bearing in the identity rule** before the board caught it.

**A RETRACTION HERE IS A TRIPPED WIRE, NOT A CORRECTION.** It means an unauthenticated instrument produced a
premise. Stop and go find the others.
