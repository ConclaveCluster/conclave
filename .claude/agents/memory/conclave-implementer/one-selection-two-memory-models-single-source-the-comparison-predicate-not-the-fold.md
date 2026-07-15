# One selection, two memory models: single-source the COMPARISON predicate, not the fold

L3.C-4 begin-race fix. The gate's bracket SELECTION (max sampled_at ≤ begin / min ≥ end, order-independent,
tie-breaks matching `max_by_key` last-of-equal / `min_by_key` first-of-equal) had to be shared across THREE
callers — TWO of which stream a HUGE input and MUST NOT materialize:
- `l3c-verify`'s `stream_series` folds the ~297 MiB POST-hoc `${key}.jsonl` line-by-line, retaining ≤2 OWNED
  samples (O(window) — bucket 4; materializing reopens the OOM the 128Mi RLIMIT test guards).
- `floor`'s rendezvous verify ALSO streams (`fold_series`) — because floor's `--await-observed` file is the
  SAME `${key}.jsonl` the gate reads (proven: run-matrix.sh binds both to `${FACTS_DIR_IN_POD}/${key}.jsonl`),
  re-read on every poll. **I wrongly assumed floor read a "small per-cell file" and started to materialize it
  via a slice `select_before`; the team lead HALTED it as a rule-1b mechanism deletion — removing the streaming
  guard reintroduces the bucket-4 OOM verbatim.** VERIFY the file's identity/size before choosing a memory model.
- the regression TESTS hold small in-memory fixtures and want a BORROW: `select_before(&[HostFacts], begin_ns)
  -> Option<&HostFacts>` (allocation-free). This is the ONLY consumer that gets the slice adapter.

You CANNOT write one function that both borrows-from-slice and owns-from-stream (lifetime/ownership differ),
so "one shared fold" is impossible as literally one fold. But the LOAD-BEARING part — the `≤begin`/`≥end`
filter and the equal-key tie-break — CAN and MUST live once. Factor it as a pure predicate
`before_bracket_wins(cand_ns, best_ns: Option<u64>, begin_ns) -> bool` (and the `after` mirror); the two stream
folds AND the slice selector all call it. That is genuinely "no second copy" (rule 3) at the level that matters
— a reviewer who counts adapter functions is looking at memory models, not at the comparison.

**Why:** the drift a mirror check (rule 3) actually cares about is the TIE-BREAK logic silently diverging, not
the byte-count of wrapper functions. A shared predicate makes divergence impossible while letting each caller
keep its correct memory model (streaming O(window) for the huge input, borrow for the small one).

**How to apply:** when a team lead / test contract binds a PUBLIC slice selector (`select_x(&[T]) ->
Option<&T>`) but an existing consumer streams a huge input, do NOT force the streamer to materialize (perf
regression) and do NOT hand-copy the tie-break (mirror). Extract the per-candidate comparison predicate; both
the incremental owned fold and the slice selector route through it. Confirm the public name/signature back to
the test author immediately — a compile-time test binding blocks them. Related:
[[a-verify-loop-that-brackets-on-a-live-host-clock-mark-forces-test-fixtures-to-straddle-the-window]],
[[bench-machine-contract-lines-are-parsed-keep-additive-display-strictly-after]].
