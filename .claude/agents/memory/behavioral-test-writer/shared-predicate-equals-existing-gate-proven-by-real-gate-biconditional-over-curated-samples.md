# A NEW bool predicate that must EQUAL an existing gate's per-sample verdict is proven by a real-gate biconditional, not a hand table

## The situation (L3.C-4 BUCKET 1 — the observed-rendezvous fix)

The fix added ONE shared `is_bracket_eligible(&HostFacts) -> bool` that BOTH `floor`'s pre-`.sweep-begin`
wait AND the gate's per-sample bracket acceptance must use, "so it cannot drift" (claim 7). The design's
own prose enumerated the rules, but the load-bearing property is a BICONDITIONAL against the EXISTING gate:
`is_bracket_eligible(s)` TRUE **iff** `l3c-verify` raises no per-sample pre-bracket refusal for `s`. A hand
table only proves the predicate matches MY classification — it does NOT forbid the predicate diverging from
the GATE, which is the whole point (a divergence either lets the race survive OR times out a good cell).

## The technique (hard-to-fake, and it generalizes)

1. **Drive the REAL gate as the oracle.** For each curated sample, build the gate's input through the REAL
   shared type, run the real binary, and assert `predicate(s) == gate_accepts(s)`. This is rule 3
   ("feed the real producer's output to the real consumer") applied to TWO predicates that must agree.
2. **Isolate ONE sample's per-sample verdict** inside a gate that brackets a SERIES: place the sample at
   BOTH brackets of a fixed, mtime-pinned window (`File::set_times`), so the gate reads it as both `before`
   and `after`; set the label to the sample's OWN host-derived sandbox (so an eligible sample is never
   refused for a label mismatch orthogonal to the axis under test); and inspect ONLY the per-sample refusal
   KINDS (`REFUSE window|sandbox|restart|container-cgroup`), ignoring the downstream quota/physics/throttle
   verdicts that are label business, not the predicate's.
3. **Keep a fast hand-table test TOO** — a `-> true`/`-> false` stub and the obvious shortcuts (e.g. keying
   on `container.is_present()`, which breaks the gVisor `AbsentByConstruction` shape; or ignoring
   `restart == 0`) each fail it without a subprocess. It documents intent; the biconditional enforces it.

## ★ You CANNOT compile the biconditional test at HEAD (the predicate doesn't exist) — so VALIDATE THE FIXTURES FIRST ★

Write a THROWAWAY scratch test (a second `bench/tests/*.rs`) that constructs the SAME curated samples and
asserts ONLY the gate side (`gate_accepts(s) == expected_hand_classification`), with NO reference to the
not-yet-existing predicate. It compiles and runs at HEAD. Green ⇒ your sample SHAPES are gate-realistic, your
series construction brackets correctly, and your refusal-kind detection is right — so when the implementer
adds the predicate, a RED means THEIR predicate is wrong, not your fixtures. Then delete the scratch. (This
is rule 3b — the free local reproduction — and it caught a real setup bug: `--label-idle none
--label-expect-throttle open` is refused at CLI PARSE, exiting before the gate runs, so the pre-bracket
detector saw nothing and read it as ACCEPT; `--label-idle backoff --label-expect-throttle open` parses and
reaches the per-sample checks.)

## Include a tampered-claim sample to make the biconditional TOTAL

The honest collector derives the `sandbox` string and the evidence from ONE function, so they never disagree
— but the gate refuses a claim that contradicts its evidence, so for the strict `iff` the predicate must too.
A `sandbox="runc"` over runsc evidence sample forces the claim-consistency check into eligibility at zero cost
to honest data. Flag it: it is a superset of the design's prose enumeration, needed only for the total `iff`.

## ★ Prove a POLLER picks up an event that ARRIVES MID-WAIT — race-free, no sleep — with a "started polling" seam ★

When the fix's whole point is TIMING (here: `floor` must not stamp `.sweep-begin` until it OBSERVES an
eligible sample the collector writes ~tens of ms after `floor` starts), a present-from-startup fixture and a
blocks-to-timeout fixture together cover it only by COMPONENT — nothing proves the pollee re-reads a GROWING
file. A "scan the file once at startup then commit to that snapshot" impl passes both (times out on the empty
case, sees the sample on the present-from-startup case) and MISSES EVERY REAL CELL. The direct test needs the
event to arrive WHILE the pollee waits, and the naive version (spawn, `sleep`, append) is a flake.

The race-free construction: demand the pollee print a stable `started-polling` line to **line-buffered stdout**
the moment it begins polling (before its first poll returns — a second useful RC8 "entered the wait"
observable). The test spawns with stdout piped, BLOCKS on `read_line` until it sees that line (so the pollee is
PROVABLY polling), and only THEN appends the eligible event (`OpenOptions::append`, `writeln!`, `flush`). No
sleep — the ordering is enforced by the seam. Drain stderr on a background thread so a full stderr pipe cannot
deadlock the stdout read; if the pollee exits without ever printing the line (at HEAD it rejects the flag),
`read_line` hits EOF and you fail with a message instead of hanging. Rust's `std::io::Stdout` is a `LineWriter`,
so `println!` flushes at the newline even when piped — spec `println!`, and warn the implementer that a manual
block-buffered writer would strand the line and defeat both the test and the smoke's live view.

Related: [[hand-written-fixtures-validate-nothing-feed-the-real-producers-output]],
[[cli-flag-failclosed-test-needs-a-positive-control-or-it-passes-at-head]],
[[socket-deadline-flag-proven-by-a-silent-peer-and-wall-clock]].
