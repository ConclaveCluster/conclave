When a re-review finding is a DOCSTRING-CONTRADICTION (two docstrings disagree on which of two
co-equal oracles is "the load-bearing proof"), the doc-only fix is only GENUINELY_FIXED if BOTH
halves are checked to now AGREE — a fix that flips file A but leaves file B stale just relocates the
contradiction. Verify with a CASE-INSENSITIVE grep (`grep -rniE "load.?bearing"`) across the whole
tests/ tree + the ENVELOPE + PLAN, because the corrected phrasing may be UPPERCASE ("LOAD-BEARING")
and a case-sensitive grep silently misses it (L3.1b-fix R3: `liveness_stale_anchor.rs:20,364` used
"LOAD-BEARING" — invisible to a `grep "load-bearing"`). Also distinguish "the load-bearing PROOF"
(the claim under review) from incidental "the load-bearing INVARIANT/property" phrasings, which are
not contradictions. And when an ENVELOPE wording fix RE-DESCRIBES a test ("Cell-clock ping-pong" →
"saturated single-thread command loop"), open the test and confirm the NEW words match the code (the
L3.1b deterministic oracle is a straight `for … { on_cycle(Command) }` loop, NOT a ping-pong — the new
wording was the accurate one). A doc-only round still deserves: `just check` clean + every affected
test suite GREEN + a grep confirming no assertion/budget/`#[ignore]` moved (MAX_CLOCK_READS_PINGPONG
stayed = PINGPONG_COMMANDS/2 = 2000, all asserts strict) — cheap, and it is the zero-tolerance exit.
