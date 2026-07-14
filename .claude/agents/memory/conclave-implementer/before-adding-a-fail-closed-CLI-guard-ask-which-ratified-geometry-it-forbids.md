# Before adding a fail-closed CLI guard, ask WHICH RATIFIED INVOCATION IT FORBIDS — then go read the caller

CLAUDE.md rule 6 ("gate on physics, never on the hypothesis") is usually applied to a MEASUREMENT gate. It
applies just as hard to a **fail-closed CLI guard**, and there the failure is faster and more expensive: the
guard runs before any work, so it kills the cell at start-up, in the cluster, after it is paid for.

The case (L3.C-3). In the two-pod session cell, `floor` is the DRIVER (generous cgroup) and `conclave-node` is
the quota'd SUBJECT. I reasoned: the gate authenticates the SUBJECT's counters, so the SUBJECT must stamp the
measurement window; a window stamped by the driver would be the instrument's, not the subject's; and if BOTH
stamped they would race on the same file. So I added `floor --listen + --mark-window ⇒ REFUSE`.

**Every step of that is plausible and the conclusion is wrong.** I then read the runner (owned by another
implementer) and found it passes `--mark-window` to `floor` in exactly that mode — and they were right:

* The mark is a **host-observed timestamp on a shared hostPath**. Whichever pod touches the file, the HOST
  kernel sets the mtime — so the driver's marks are exactly as trustworthy as the subject's. "Whose process
  wrote it" was never the question; "whose clock set the mtime" was, and the answer is neither of them.
* The driver's window is the **SWEEP's** window, and it is the TIGHTER one. The subject's own window runs from
  its `connect` to EOF, which includes the time it sat there BUSY-SPINNING while the driver was still
  constructing and warming up — and under a tight quota **that idle spin THROTTLES**. A subject-stamped window
  would fold pre-measurement throttling into the cell's evidence and inflate the exact number the naive-cell
  trap reads.

My guard would have refused all 12 two-pod session cells. Two transferable rules:

1. **Ask "which legitimate invocation does this guard forbid?" and then GO AND READ THE CALLER** — the
   manifest, the runner, the other implementer's file. A guard is a claim about how the system is driven, and
   that claim is checkable in thirty seconds against the thing that drives it.
2. **The race you are guarding against may already be prevented by construction elsewhere.** ("--mark-window
   goes to EXACTLY ONE process per execution" was already written, in the runner, by the person who owned it.)
   A guard that re-prevents a prevented problem while forbidding a ratified one is a net loss.

Corollary: a flag you built because a design doc listed it, which the ratified runner then deliberately does
NOT pass, is **phantom-wired**. Say so in the report; do not let it pass as "wired because it has a test".
