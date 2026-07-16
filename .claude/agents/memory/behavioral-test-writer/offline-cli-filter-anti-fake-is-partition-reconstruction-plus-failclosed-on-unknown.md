---
name: offline-cli-filter-anti-fake-is-partition-reconstruction-plus-failclosed-on-unknown
description: Testing a shell-script subset filter (e.g. run-matrix.sh --only-cell) offline against the real producer, and binding a shell-reimplemented Rust constant behaviorally
metadata:
  type: project
---

L3C-4 reviewer closes (FIND-1/FIND-2). Two reusable patterns + one shared-file mutation-safety rule.

**★ THE ANTI-FAKE FOR A SUBSET FILTER IS PARTITION RECONSTRUCTION, NOT A SPOT CHECK. ★** `run-matrix.sh
--only-cell <name>` (a targeted re-run) filters the `--list-cells` enumeration to one cell. A stub filter that
IGNORES the name passes a naive "the named cell appears" check — it appears, alongside all 306 rows. Three
assertions together make it unfakeable, run OFFLINE against the REAL script (`bash run-matrix.sh --list-cells
--only-cell X`, `.env_remove("IMAGE")`, no cluster):
- (a) EXACT COUNT: each cell filtered emits EXACTLY `replicas×runs` (read from the manifest, not hardcoded 9),
  all `.cell==name`. A no-op stub emits 306 ⇒ red; a collapsed N×M fan-out emits <9 ⇒ red.
- (b) FAIL-CLOSED ON UNKNOWN: a name in NO cell must EXIT NON-ZERO and stderr `contains("matches no cell")`. A
  filter that fails OPEN (enumerates zero, exit 0) is the M2 empty-run defect — a paid re-run measures nothing
  while looking like success. A typo must be a STOP.
- (c) PARTITION RECONSTRUCTION: the union of EVERY single-cell filter, as a sorted multiset of FULL execution
  keys, must equal the unfiltered enumeration byte-for-byte. This is the load-bearing one — it proves the
  filter drops nothing, duplicates nothing, and mutates nothing; a filter that pinned one cell or leaked a
  neighbour breaks it. (I confirmed the real surface first per rule 2: 34 cells × 3 × 3 = 306; a valid name → 9,
  order-independent; bogus → exit 1 "matches no cell in the ratified matrix".)
Home: the sibling that already owns the enumeration harness (`l3c_matrix_manifest.rs`, which has `enumerated()`
/`Execution`/`manifest()`), NOT `shell_invocations.rs` (that is Rust-BINARY-flag scope). Refactor the existing
`enumerated()` to share a `list_cells_raw(Option<&str>)` + `parse_executions` so success- and fail-paths reuse
one invocation (behavior-preserving — the existing equality test must still pass).

**★ BIND A SHELL-REIMPLEMENTED RUST CONSTANT BEHAVIORALLY VIA THE PUB FUNCTION, NOT BY PARSING THE CONST'S
SOURCE. ★** The wall-time tooth recomputes `n(r)` in bash (`sample_floor=50000 max_measure_seconds=30`,
`run-matrix.sh:856`) as copies of PRIVATE harness consts `SAMPLE_FLOOR`/`MAX_MEASURE_SECONDS`. The consts
aren't `pub`, so I derived them from the pub `samples_for_rate` that USES them: `samples_for_rate(1, u64::MAX)`
= SAMPLE_FLOOR; `samples_for_rate(100000, u64::MAX)/100000` = MAX_MEASURE_SECONDS. Then parse the shell literal
and `assert_eq!`. This is STRONGER than parsing both source texts (the reviewer's "parse both") — it binds the
shell copy to the ACTUAL function the runtime uses, so a change to the Rust FORMULA the shell didn't mirror
also reds, not only a change to the const literal. Parse the shell literal with a tiny `name=<digits>` scanner
(a `$name` reference has no `=` after; a `name=$var` form has no digit after `=`) that asserts EXACTLY one
numeric assignment. Related: [[float-mirror-of-an-integer-production-tooth-must-prove-its-divergence-direction]].

**★ MUTATION-PROVING ON A SHARED FILE THAT CARRIES ANOTHER AGENT'S UNCOMMITTED WORK: BACK UP + DIFF-VERIFY, NEVER
GIT-REVERT. ★** Both mutations landed on `run-matrix.sh`, which held impl's uncommitted tooth work (+105/-5 vs
HEAD). `git checkout/restore` would revert to HEAD and SILENTLY DESTROY impl's work (the forbidden
destructive-git trap — uncommitted has no reflog). So: `cp` the current uncommitted file to scratchpad; mutate
via SINGLE-LINE `Edit`; run the ONE test to confirm it reds; `Edit`-revert; then `diff scratchpad/orig file` to
confirm byte-identical to the PRE-MUTATION UNCOMMITTED state (not HEAD). Net change from me = zero, verified,
and I sent the file's owner a heads-up. Extends
[[rule7-oracle-for-a-config-key-gaining-an-axis-bind-the-key-format-not-just-the-value]] (whole-file-rewrite
rule) with the uncommitted-work nuance. Mutations that bit: FIND-1 jq `select(… or true)` ⇒ 306≠9; FIND-2
`sample_floor=50000→50001` ⇒ 50001≠50000.
