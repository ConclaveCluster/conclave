**A GATE-FED FIXTURE'S SERIALIZATION LOCK MUST BE ACQUIRED *BEFORE* ITS PRE-WINDOW POLL — OR THE LOCK-WAIT
IS CHARGED TO THE GATE'S BRACKET SLACK. The fix is the LOCK ORDERING, not a shorter sweep.**

`l3c-verify` refuses a cell whose bracket slack exceeds `SLACK_CAP_PERIODS = 100` CFS periods (10 s):
`slack_periods = (slack_before_ns + slack_after_ns) / period_ns`, where `slack_before = window.begin −
(last host-facts sample before it)`. The seam fixture polled the host (`collect()`) and THEN, inside
`floor()`, took the cross-binary `common::floor_serial()` guard PER SPAWN — so **every second of lock
QUEUE landed between the pre-window poll and the `floor` child's begin-mark, i.e. inside `slack_before`.**
Under a parallel `just test` the queue reached 25 s (276 periods) ⇒ REFUSE; the seam failed 11/12. My
FIRST fix (shrink the sweep to `--n 5 --rates 10`) was a WORKAROUND of a defect I had already named — it
reduced the floor-RUNTIME term but left the QUEUE term, and a reviewer bounced it.

**ROOT-CAUSE FIX: hold ONE `floor_serial()` guard for the fixture's whole life, acquired in `new()` BEFORE
any poll.** Then the lock wait is outside every bracket, `slack_before` brackets the WINDOW (O(ms)), and it
is independent of cell count, sweep length, sibling spawn cost, and stale-lock steals. Measured: the window
test went from 102 periods (seat) to **3 periods** under 12 spinners, 0/12; and a deliberately-planted 60 s
stale lock (STALE_AFTER=30 s, 3× the cap) no longer reaches the bracket because the steal happens at the
first acquire, before the first poll — 3/3 pass.

Load-bearing sub-lessons:
* **A fixture that BRACKETS a measurement must own the serializer across the WHOLE `poll → floor → poll`
  sequence, not per spawn.** Any lock taken between the pre-poll and the marked window is charged to the
  cell's slack. Grep for `collect(); …; floor_serial(); floor()` orderings.
* **Nesting ⇒ make `floor_serial()` REENTRANT per-thread** (thread-local depth; file lock taken at 0→1,
  released at 1→0). Two seam tests build a second fixture while the first is alive; without reentrancy the
  nested acquire deadlocks on this process's own file lock until the 30 s stale reclaim. Reentrancy is
  backward-compatible: a per-spawn caller still sees 0→1→0.
* **Two floors between ONE poll pair ⇒ the SECOND floor's whole runtime lands in the FIRST cell's
  `slack_after`.** So even post-hoist, keep windows short as MARGIN (small `n`: the sustain slack
  `(0.0204·n+1)/R` has ratio `0.0204 + 1/n` to the window, maximised at small `n` — a 200 ms window at
  `--n 5 --rates 25` still carries 44 ms of sustain slack). Short window is now a margin knob, not the fix.
* **A "safety" change (longer sweep) that makes a test fail MORE is telling you it coupled to something you
  did not model.** Read the gate's refusal text — it named the cap, the number, and the reason.

**THE HOIST ALONE WAS NOT SUFFICIENT — `slack_before` has THREE contributors, and the queue was only one.**
`slack_before = begin_ns − last_pre_window_poll` contains everything between that poll and the child's
`.sweep-begin`: (a) the lock QUEUE (fixed by the hoist), (b) the child's ENTIRE `exec`→`main`→`.sweep-begin`
latency, and — because two floors sat between one shared bracket — (c) the OTHER cell's whole floor run
landed in the FIRST cell's `slack_after`. All three:
* **(b) COLD EXEC dominates on a slow box.** A drift seat measured `slack_before = 9.76 s` (97 periods)
  ISOLATED, empty queue — the FIRST `exec` of a freshly-linked debug binary pays dyld symbol resolution +
  macOS codesign validation. It is BEFORE `main`, so no mark placement removes it. **Fix: warm the binary
  ONCE per process** (a throwaway `floor` spawn via `std::sync::Once`) before the first bracketed spawn.
* **(c) SHARED BRACKET.** `poll; floor A; floor B; poll` charges B's whole run to A's `slack_after` (a cloud
  seat measured 38 s). **Fix: poll IMMEDIATELY after each cell's floor** (individual brackets), keeping the
  outer EARLY/LATE polls so the bracket-SELECTION semantics survive. Watch series-length: tests that index
  `series[..n]` must still see the same prefix (keep the pre-window pair first).
* **★ "STAMP THE MARK LATER" IS BACKWARDS. ★** A reviewer proposed stamping `.sweep-begin` later to push
  startup "out of the window." But `slack_before = begin − poll`, so a LATER `begin` INCREASES it (verified
  at `l3c-verify.rs:609`). The window's left edge is not what the cap measures; the slack is. Reducing slack
  means an EARLIER mark or a faster/warmed startup, never a later mark.
Result of all three: the window test went 102 periods → **0.0 before / 0.1 after** (main brackets), worst
1.7/2.1 across the whole file, 0/12 under 12 spinners. MEASURE the periods directly (parse the gate's
`HOST-WINDOW slack_before_ns=`); a green test is NOT the acceptance criterion — a slow/cold box can still
breach while a fast box passes.
