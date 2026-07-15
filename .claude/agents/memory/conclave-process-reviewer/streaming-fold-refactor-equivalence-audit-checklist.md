# Auditing a load-all → single-pass-fold refactor for behavioral equivalence (L3.C-4 BUCKET 4)

**Step-4 seat.** When a gate/consumer is refactored from `read_to_string`+`Vec<T>` to a streaming
`BufReader::lines()` fold (for O(1) memory), the ONLY thing that may change is WHAT IS RETAINED — never the
ANSWER, never the READ-to-EOF, never the byte-level messages. Audit these five, each with the wrong impl it kills:

1. **Extrema tie-break DIRECTION.** A fold replacing `filter().max_by_key()` / `min_by_key()` must match Rust's
   documented tie semantics EXACTLY: `max_by_key` returns the LAST of equal keys ⇒ the fold's replace guard is
   `>=` (replace on equal); `min_by_key` returns the FIRST ⇒ the guard is strict `<` (do NOT replace on equal).
   A flip changes the selected bracket on a real series. In L3.C-4: `before` (max ts≤begin) used `>=`, `after`
   (min ts≥end) used `<` — correct. The behavioral test uses DISTINCT-timestamp decoys tuned so a wrong pick
   yields a zero windowed delta ⇒ REFUSE; it does NOT exercise the EQUAL-ts tie (a nanosecond collision at a
   bracket boundary is practically unreachable), so confirm the tie by CODE INSPECTION, not by the test.
2. **Reads to EOF.** The fold must not early-exit once the brackets are found — bind/pod-uid/cell-binding
   refusals need every line. Verify the loop has no `break` and folds first-offender + a bounded distinct set
   over ALL lines; a parse error still aborts at the bad line (same as load-all). Guarded by a "violation deep
   past both brackets still refuses" test.
3. **Byte-identical fail-closed messages.** The parse-error line number must stay `index + 1` (1-based over
   `.lines().enumerate()` — `str::lines()` and `BufRead::lines()` enumerate identically, incl. blank/`\r\n`),
   and every refusal's text must be preserved (the fold formats messages from the retained sample, not a
   summary). The existing gate tests are the byte-guard; run the FULL crate suite (280/0), not just the new file.
4. **Bounded-set caps can't miss the check they bound.** A `DISTINCT_UID_CAP=8` bounding the mixer's message
   never suppresses the refusal (`len() > 1` trips on the 2nd uid; cap≥2). Caps only truncate the MESSAGE on
   pathological inputs no real cell produces — disclosed, verdict unchanged.
5. **Single-source is compiler-forced for REJECT, whitelist for ACCEPT.** When a shared status enum
   (`pre_bracket_status -> PreBracketStatus`) is consulted by both the gate (exhaustive `match`) and the
   waiter (`is_bracket_eligible = matches!(...)`): a new REJECT variant is compiler-forced into the gate's
   match AND auto-rejected by the waiter's `matches!` (defaults false) — genuinely single-sourced. A new
   ACCEPT variant would NOT auto-join the waiter's `matches!` whitelist — a residual surface, but far smaller
   than two copies, and the real-gate biconditional test (A2) catches honest-sample drift. A dimension that
   is label/cell-identity-AWARE in the gate but label-INDEPENDENT in the waiter (the container check) legitimately
   CANNOT be one function; leave it byte-identical, single-source only the label-independent decision, and
   rely on A2 — the divergence is confined to operator-mislabel edges where the gate is STRICTER (fail-safe).
