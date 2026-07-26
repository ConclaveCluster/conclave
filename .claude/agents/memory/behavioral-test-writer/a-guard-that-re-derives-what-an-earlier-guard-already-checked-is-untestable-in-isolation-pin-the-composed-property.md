---
name: a-guard-that-re-derives-what-an-earlier-guard-already-checked-is-untestable-in-isolation-pin-the-composed-property
description: L4.1b FIND-0-1 — when a downstream guard re-derives the SAME predicate over the SAME inputs an upstream guard already enforced, no test can red against a fail-open of either one alone; pin the composed property and state explicitly which single mutations it does not catch
metadata:
  type: project
---

A reviewer mutation-proved a "mandatory negative" and found it vacuous: the driver's venue-refusal arm
(`session_tcp.rs`, `read_child_venue`) could be replaced with a fail-OPEN fallback and the test stayed
green. I was asked to author the missing oracle. **The oracle they asked for cannot exist, and finding
that out required RUNNING the test, not reasoning about it.**

**The shape.** Two processes on one path both enforce the same predicate over the same inputs: the CHILD
derives the venue during its dial (`repl.rs`, `dial_follower_peer` → `derive_venue(...)?`) and the DRIVER
re-derives it from the child's relayed announcement plus its own IMDS read. The child refuses FIRST and
exits, so the driver's arm never runs. **Neither guard's fail-open is reachable while the other stands.**

**What to do — in this order:**
1. **Write the test and RUN it before believing your reachability story.** My first version asserted the
   run must NOT fail at the accept handshake. It failed with a transcript showing the child refusing on
   the venue and dying before connect-back — which is the *finding*, and I would have shipped a
   confidently-wrong docstring without executing it.
2. **Pin the COMPOSED property** (an unauthenticatable venue can never publish a curve) — that is the one
   the campaign needs, and it is genuinely reachable.
3. **State the mutation matrix explicitly in the docstring**: mutate guard A ⇒ B refuses ⇒ still green;
   mutate B ⇒ A refuses ⇒ still green; mutate BOTH ⇒ red. Anything less is the over-claim that made the
   original test vacuous. Do NOT let the docstring say "this reds against mutation X" when it does not.
4. **Do not call the redundant guard dead code.** It re-derives INDEPENDENTLY, so it is live
   defence-in-depth against a regression in the other. Deleting it needs a hazard proof (rule 1b).
5. **Isolating either guard needs a production fault-injection flag** (the `tcp-echo --corrupt`
   precedent). That is a design decision — raise it, never invent it in a test.

**Adjacent, and the reason the reachability had to be MEASURED:** the venue derivation short-circuits on a
LOOPBACK peer address (substituting `AbsentByConstruction` for both ends before any IMDS read, so the `$0`
chain proof can never refuse). So no announced identity can trigger a refusal on loopback at all, and the
only offline geometry that reaches it is a **routable** local address — obtained dependency-free by
`UdpSocket::connect` to TEST-NET-1 `192.0.2.1` (RFC 5737; sends nothing, just makes the kernel select a
source address). If no such address exists, FAIL LOUDLY — a silently-skipped mandatory negative is the
probe's silence (RC8).

**Also verified rather than assumed:** the same run's peer-process exit status is a strong NON-STRING
discriminator between "died at the socket" and "died on the venue" — box B exiting 0 proves it was
actually served. Use it alongside the production error string, not instead of it.

**★ THE FOLLOW-UP DEFECT (FIND-0-3), and the rule that prevents it: A MUTATION CLAIM LIVES IN EXACTLY ONE
PLACE, AND EVERY OTHER SITE POINTS AT IT. ★** I wrote the correct three-case matrix in the TEST's
docstring but left the ORIGINAL single-guard claim in the MODULE HEADER — so the file asserted two
different things about the same mutation, and the header is the part a hurried reader trusts. The reviewer
applied the named mutation, saw green, and would have been entitled to conclude the test was vacuous:
**a wrong anti-fake claim manufactures exactly the false conclusion the test exists to prevent** (forbidden
pattern 10, and the same class as the D21 row that started the slice). Fix: the authoritative matrix +
transcript live in the module header; the test docstring carries a one-line pointer to it saying
deliberately-not-restated-here-so-they-cannot-drift. When you revise an anti-fake claim after learning
something, GREP THE WHOLE FILE for the old claim before replying — I had already written the truth 200
lines below the lie.
