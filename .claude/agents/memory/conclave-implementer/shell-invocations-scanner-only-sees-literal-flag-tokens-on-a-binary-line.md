# The rule-2 `shell_invocations.rs` guardrail only validates a flag that is a LITERAL token on a binary's line

`bench/tests/shell_invocations.rs` (rule 2, `just guardrails`) is a STATIC tokenizer, not a shell. For a flag
to be executed against a binary's real parser it must appear as a literal `--flag` token on a *logical line*
that ALSO contains the binary name token (after `as_binary` prefix-normalizes `'floor` / `command="tcp-echo` /
`./floor`). A flag hidden inside a shell VARIABLE that is expanded on the binary line is NOT extracted — the
scanner's documented, deliberate hole (unresolved `$VAR` expansion is fragile to resolve). It joins
backslash-continued lines, drops `#`-comment tails, and checks `--flag=value` as `--flag`.

**Consequence when wiring a new flag into a `deploy/**`/`scripts/`/`justfile` invocation:** put at least ONE
occurrence of the flag as a LITERAL token in the `printf 'binary … --flag %s …'` format string, or the
guardrail silently gives it zero coverage and a typo'd flag reaches the paid cluster. A REPEATABLE flag whose
2nd+ occurrences ride in a variable is fine — the flag NAME is validated once, and the value is data.

**How it was used (L3C-4 BUCKET 1):** `floor` gained repeatable `--await-observed <facts-file>`. In
`run-matrix.sh floor_command`, the FIRST `--await-observed %s` is a literal token in every probe's `printf`
(so the scanner runs it against floor's parser); the optional two-pod peer file rides in a `$peer_await`
variable (` --await-observed /facts/<key>-peer.jsonl`, or empty for single-pod). Verified: `just test` ran
`shell_invocations` green AND `floor --await-observed __dummy__` is `recognized` (not `unexpected argument`).

**Why:** a false sense of "the guardrail covers my flag" is worse than knowing it does not — the whole point
of rule 2 is that a nonexistent flag dies offline, not on a paid EKS run. See
[[a-ratified-operator-parameter-must-live-in-the-plan-file-be-read-by-the-runner-and-asserted-by-an-oracle-held-against-the-design]].
