# RC8 applies to YOUR OWN investigation shell — a positive control before believing any null / identical result

L3.C-4, while empirically validating the floor RLIMIT guard. RC8 ("a null from a probe that never produced a
positive is the probe's silence") binds not just the artifact under test but **the ad-hoc operator shell you
use to establish the facts that become premises** — including a throwaway `docker run … sh` sweep during an
investigation.

What happened: my first `RLIMIT_AS` cap sweep ran `sh -c "ulimit -v $KB 2>/dev/null; exec floor …"`. The
`2>/dev/null` was on the `ulimit` line "to keep the output clean." Streaming floor AND a materialize-mutated
floor came out IDENTICAL (both fail-closed at every cap) — and I nearly concluded *"materialize doesn't OOM
under RLIMIT_AS"*, a WRONG DESIGN conclusion (the directional RC8 failure: silence reads as "the thing isn't
happening"). The `2>/dev/null` had hidden whether `ulimit -v` even succeeded, so I could not tell an
unenforced cap from a cap that didn't discriminate.

The fix that surfaced the truth was a **POSITIVE CONTROL on the instrument itself**: remove the silence, and
`echo "cap=$(ulimit -v)"` — it printed `unlimited` → `131072`, PROVING the cap WAS set. That redirected me from
the wrong conclusion to the real cause (floor's phase-1 short-circuit meant the materialized phase-2 never ran).

**The rule (generalized):** before believing a NULL or an IDENTICAL-across-arms result from any shell you
wrote, run a positive control that the instrument can see a KNOWN-present effect in the same context; and
`2>/dev/null` / `|| true` are FORBIDDEN on any command whose output becomes a premise — even in disposable
investigation shell, not only in committed evidence. A differential (two arms that MUST differ) plus that
positive control is what turns "they came out the same" from a conclusion into a question. Same discipline the
committed evidence lint enforces (`evidence_transcripts.rs`), applied to the operator. See
[[a-detector-sourced-from-the-thing-it-detects-is-not-a-detector]] and
[[a-memory-model-guard-must-force-the-materialized-code-path-and-collect-aborts-where-read-to-string-is-graceful]].
