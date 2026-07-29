**When sweeping for a class, key on the expression that PRODUCES the value — never on the token, the
constant, the variable name, or the printed spelling. THE PRODUCER IS THE ONE THING A CLASS CANNOT SPELL
TWO WAYS.**

Method: find the producing expression, **walk FORWARD** to every field it writes, and only then read the
assertion / citation / docstring that quotes it. Keying anywhere downstream is keying on an accident of how
someone chose to write it.

## The rule earned itself in BOTH directions, in one campaign

| direction | key used | failure |
|---|---|---|
| **union** | the TOKEN `cycle_cost_ns` | matched inside `cpu_cycle_cost_ns` too ⇒ **two producers merged into one apparent bimodal distribution**, 18 values from 9 files. A fabricated distribution shape. |
| **split** | the SPELLING of a bound | `grep '0\.5 \* wall'` → only `l3c_cadence_probe.rs:520`; `grep 'SPIN_MIN_CPU_RATIO'` → only `:809`/`:865`. **NEITHER FINDS BOTH.** Same bound, same 0.5, same fixed 3 s window, same subject — one written as a bare literal, one as a named const. |

Keying on the **producer** fixes both: in the first it separates two upstreams immediately; in the second
(`started.elapsed()` after `while … < SAMPLE_AT { sleep(POLL) }`) it unites two downstream spellings at once.
**One rule, both directions.**

★ **THE FORWARD HAZARD THAT MAKES THE SPLIT CASE WORSE THAN IT LOOKS.** ★ A **named constant feels like a
canonical handle on a value**, so the next maintainer widening a deferral greps `SPIN_MIN_CPU_RATIO`, finds
one site, and concludes the class is covered. The naming that was supposed to make the bound greppable is
precisely what hides its twin. A bare literal at least *looks* unsearchable.

## The companion check, at the point of citation

**Read the assertion's FORMAT STRING, not its output.** In one message two fields can have opposite
epistemic status, and the format string says which before you have any data:

- `{wall:.2}` ← `started.elapsed()` after a fixed `SAMPLE_AT` / `POLL` loop ⇒ **INSTRUMENT-PINNED**. Written
  by the harness's constants. Pinned to ~3.05–3.10 forever. **It cannot disagree, so it can neither confirm
  nor refute anything.**
- `{spin_cpu:.2}` ← a `cpu_seconds(pid)` kernel read ⇒ **EVENT-WRITTEN**. It can disagree.

Two seats independently hit the same failure and both reported *"0.96 CPU-seconds over 3.08 wall-seconds"*.
The orchestrator was one edit from writing **"observed twice, independently"** into the DEBT ledger on the
strength of those matching strings — **the two fields structurally incapable of disagreeing.** The only
field carrying independence was the **load average** (7.14 vs 5.33/44.10). This is rule-8 field infidelity
inverted: rule 8 fabricates an ABSENCE, this fabricates a **PRESENCE**, and the second is more dangerous in
an evidence doc because *"observed twice independently"* is the phrase that stops the next reader checking.

## Two things that make a sweep's NULL a result rather than silence

1. **The sweep carries its own positive control: it must FIND the known instance** without being told about
   it. If it does not, its empty result is the sweep's silence.
2. **Report the nulls WITH their reasons**, so a clean surface is distinguishable from an unexamined one.
   The most valuable null here was *"the repo already encoded this distinction once"* — a probe-level test
   existed to catch exactly this class and was **never carried across to the assertion messages that quote
   it**. That reframed the whole finding from a discovery into a **carry-across**, which is this project's
   signature failure: a rule applied in one place and not its twin.

Links [[an-iteration-bound-and-a-duration-bound-behave-OPPOSITELY-under-a-quota-ask-WHICH-KIND-before-the-magnitude]]
(same round, same seat: ask which KIND before the magnitude) and
[[a-field-infidelity-correction-must-be-swept-by-claim-not-by-quoted-sentence-and-not-by-regex]] — that one
says the unit is the CLAIM rather than the sentence or the regex; **this is how you actually key a sweep on
a claim: through its producer.**
