---
name: rule7-oracle-for-a-config-key-gaining-an-axis-bind-the-key-format-not-just-the-value
description: Writing the independent rule-7 oracle when a harness config key gains a new axis (e.g. the L3C-4 ceiling key gaining |idle) and a grid is re-anchored
metadata:
  type: project
---

L3C-4 ceiling-fix (task #72): the gVisor `session2pod-backoff` grid was re-anchored `500,…`→`250,500,…` AND
the ceiling-preflight class key gained an idle axis (`runtime|probe|geometry|cpu` → `…|cpu|idle`), so a backoff
cell is gated against its OWN deep-park ceiling (~1071) not the spin ceiling (558) that used to refuse it. impl
changed the harness (`matrix.json`/`run-matrix.sh`/`smoke.sh`); I wrote the INDEPENDENT oracle in
`l3c_matrix_manifest.rs`. Lessons:

**★ THE WORLD-FACT CHARACTERIZATION IN YOUR COMMENT MUST TRACK THE AUTHENTICATED FINDING — a refuted framing is a
P1 even in comments-only, even when the LOGIC/VALUES are correct (rule 1). ★** I first wrote the backoff ceiling
was "BISTABLE — a ~45× swing across two smokes." A re-review (FIND-2-1) then AUTHENTICATED from the raw
`b821849` floor.logs ([E:smoke-06]) that it is actually gVisor-DRIVEN DEEP-PARK (`C ≈ 1/park_max ≈ 1072`, STABLE
in both smokes) — a ~36× CROSS-RUNTIME split (runc's same-quota/geometry/idle cell is SHALLOW ~38-52k), and
"bistability" was a MISATTRIBUTION (the 4-point curve belonged to a different cell), now a DISCLOSED OPEN
HYPOTHESIS, never observed, never asserted. The oracle's grids/values/logic never changed — but the RATIONALE
comments carried the refuted framing and had to be corrected in every spot (a value's characterization also
changes WHICH cells' re-anchor is "real margin" vs "comparability + hypothesis insurance": only the gVisor cell
gets real deep-park margin; the runc cells' 250 is cross-runtime comparability, their measured ceilings clearing
2×500 by 38-52×). Cite the transcript ([E:…]) in the comment; frame a not-yet-authenticated mechanism as a
DISCLOSED HYPOTHESIS, never as fact.

**Coordinate the exact ratified finals with the implementer BEFORE binding — rule 8, do not invent a number.**
I sent impl 5 questions (which cells re-anchor, exact key order, is the ceiling value hardcodable or
re-smoke-only, does the ceiling-record semantics change the spin values, is the shell self-test updated). Only
ONE cell re-anchored (`gvisor-cpu05-session2pod-backoff`); cpu1/runc backoff keep 500 (higher quota/ceiling). A
guess would have bound the wrong cells.

**★ DO NOT HARDCODE A BISTABLE / RE-SMOKE-ONLY MEASURED VALUE AS IF IT WERE RATIFIED (rule 8-adjacent). ★** I
first added `("gvisor-cpu05-session2pod-backoff", 1071)` to the offline value mirror. impl caught it: the
backoff ceiling ~1071 is BISTABLE (a ~45× swing across two smokes — the deep-park attractor), NOT a ratified
constant; the matrix's N=3×M=3 exists to CHARACTERIZE it. Hardcoding it fabricates a fixed ceiling. Only the
STABLE, design-claim-cited achieved-at-invalid figures (the spin/tcp `.failed.log` values) belong in a hardcoded
mirror; a bistable value is asserted only STRUCTURALLY. Replaced it with a VALUE-FREE test that builds the
idle-keyed class key (`runtime|probe|geometry|cpu|idle`) from the REAL matrix.json SPIN and BACKOFF cells and
asserts they resolve to DISTINCT slots (`…|spin` vs `…|backoff`, and `spin_key != backoff_key`) — proving the
backoff cell is gated against its OWN ceiling, never the spin's, with zero hardcoded ceiling.

**★ The offline VALUE mirror does NOT discriminate the new axis — you need a KEY-FORMAT bind too. ★** The
existing mirror checks `2×min(rates) ≤ ceiling[cell]`. After the re-anchor, `2×250=500` passes against BOTH the
backoff ceiling (1071) AND the old spin ceiling (558) — so binding the backoff cell to 1071 in the mirror does
NOT catch an idle-axis REVERT (500 ≤ 558 too). The idle-keying is only observable where a cell's `2×min` lands
BETWEEN the spin and backoff ceilings — which the re-anchored grid deliberately avoids. So the mutation "drop
`|${idle}`" is invisible to the value mirror. Catch it TWO ways instead:
- **A structural KEY-FORMAT test (independent):** read the committed `run-matrix.sh` + `smoke.sh` and assert the
  ceiling class key is idle-keyed in BOTH the LOOKUP (`qclass`) and the RECORD (a record/lookup key mismatch ⇒
  `// "none"` ⇒ SKIP ⇒ admit, RC8), and that the M4 DEMAND key STAYS 3-part (the ratified asymmetry — demand is
  measured once per class, not per idle). Normalize whitespace (`squash`), then `contains` the exact key
  substring — a legitimate rule-7 config-format bind, not a fake linter (it names the exact dropped axis on
  failure). This is INDEPENDENT of the implementer's own shell self-test.
- **The implementer's behavioral revert-trap** (their `ceiling-preflight.sh` idle-axis arm: a receipt with a
  stale non-idle low-ceiling trap + an idle-keyed high-ceiling — drops idle ⇒ falls to the trap ⇒ refuses),
  which your existing `the_ceiling_preflight_tooth_…` runner test already covers. Belt-and-suspenders:
  structural (yours) + behavioral (theirs); the drop reddens BOTH.

**★ NEVER MUTATION-PROVE A SHARED CONFIG FILE WITH A WHOLE-FILE REWRITE (python `json.dump`, `sed -i`, `jq
> file`) — USE `Edit` (single line) AND WATCH FOR CONCURRENT EDITS. ★** For the B′ timeout slice I mutated the
B′ grid in `matrix.json` with a python `json.dump` one-liner. Two hazards fired at once: (1) `json.dump`
REWRITES THE WHOLE FILE (would reformat every line if the style differed — here it happened to match, but that
is luck); (2) the implementer was editing the SAME file live (applying the trim), so my rewrite RACED them and
momentarily clobbered their uncommitted trim back to the HEAD value — a `git diff` briefly showed CLEAN (i.e.
their work looked gone). It was recoverable only because impl re-applied the trim seconds later. A single-line
`Edit` touches one line, can't reformat, and is far less likely to collide. And after ANY mutation-revert on a
shared file, `git diff -- <file>` must show EXACTLY the expected lines (here: the one `"rates"` line = impl's
trim) — a surprising diff (empty, or whole-file) means you raced someone or reformatted. Also: the wall-time
oracle's mutation (drop the budget const) is SELF-CONTAINED in the test file — prefer mutating YOUR OWN file's
constant over the shared artifact when the assertion allows it.

**Mutation-prove by editing the REAL artifact, then revert exactly + git-verify.** (a) revert the grid in
`matrix.json` → the exact-match `RATIFIED_RATES` test reddens; (b) drop `|${idle}` from `qclass` in
`run-matrix.sh` → the key-format test reddens. Revert each via Edit (round-trip to net-zero), then
`git diff`/fixed-string grep to confirm the file is back to the implementer's state (never destructive git on a
shared tree). Fix any now-stale key reference in EXISTING test docs in the same change (rule 1 — the old
`runtime|probe|geometry|cpu` in the preflight-tooth doc).
