# `cmd > f || true` ALWAYS creates `f` — so `[ -f f ]` is not an existence test (L3.C, 2026-07-13)

Bash performs the redirect BEFORE running the command. So:

    kubectl exec ... -- cat /out/X.subject.json > "$OUT/X.subject.json" 2>/dev/null || true
    [ -f "$OUT/X.subject.json" ] && subj=(--subject-facts "$OUT/X.subject.json")

creates a ZERO-BYTE file even when the `cat` fails, `[ -f ]` is ALWAYS true, and an
optional flag is therefore passed on EVERY cell. In L3.C this fed an empty file to
`l3c-verify --subject-facts`, whose `serde_json::from_str("")` errored => REFUSE. The
42 single-container cells (incl. all 12 cadence cells carrying DEBT-7's only number)
would each have been refused with a message about a file that was never meant to exist.
The sibling `[ -f "$OUT/X.json" ] || echo NO ARTIFACT` guard was dead for the same reason.

RULE: after `cmd > f`, test CONTENT not existence — `[ -s f ]`, or better, capture to a
var and only write the file on success. When auditing a shell entry point, trace every
`>` redirect and ask which later `[ -f ]` / `[ -e ]` it silently satisfies.

RELATED (same slice): a `bc`-based float compare (`echo "$cpu >= 2" | bc`) silently yields
"" when bc is absent (not on AL2023/debian-slim by default), so every comparison reads
false and the cpu=2 CONTROL cells got the WRONG pre-registered expectation and were refused
as "naive-cell traps". `set -e` does not fire: the substitution sits inside a conditional.
A fixed 3-value domain does not need bc — use `case`.
