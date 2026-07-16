# On a non-authoritative venue, assert RELATIONS, never outcomes — the exit-IFF pattern

L3.C-4 (2026-07-15). The floor-probe test family asserted `output.status.success()` on real rate-paced
sweeps — a THROUGHPUT fact about the dev box smuggled into `cargo test`, on the venue D10 explicitly says
is not authoritative. It flaked suite-wide (a single delayed op at a tiny-n low rate clips an exact-count
sustain check: fdatasync achieved 24 of offered 25 on a CLEAN box). Serializing the tests cannot fix it —
single-stall clipping survives a fully serial run; the assertion is wrong in principle, not under-provisioned.

The honest form keeps every contract and drops every venue dependency, by asserting RELATIONS between the
process's own outputs:
- exit IFF: `status.success() == artifact.valid` (floor derives the code from validity — floor.rs:13);
- stdout↔artifact BIJECTION: each rate exactly once as RUN VALID/INVALID; VALID set == curve rates,
  INVALID set == recorded invalid rates — agnostic to which side any rate landed;
- curve invariants on whatever points exist (ordering, max_throughput==last, D3 tail fields, n budget);
- `valid == !curve.is_empty()` as an identity;
- the one deliberately-unsustainable anchor must be unsustainable by PHYSICS on any box (≥1e9 in-process,
  ≥1e8 syscall/wire), never by dev-box luck — rule 6 in the throughput direction.
Package as ONE shared helper so the coupling cannot creep back (structural, not exhortation).

This is CLAUDE.md rule 6 transplanted to offline tests: assert the MECHANISM (well-formed, self-consistent
artifacts, the exit contract), never the venue-dependent OUTCOME (which rates sustained). A "hardened"
template that merely lowers the anchor rates but keeps the absolute assertion (floor_shm_probe.rs:142,241)
has reduced the flake, not removed the category.

## The SELF-DIFF extension (drift-gate roundtrip, same slice)

A live-sweep roundtrip into the drift-gate is DOUBLY load-coupled: sustain (valid:false is refused,
`DriftVerdict::InvalidCandidate`, drift.rs:607) AND verdict direction (a starved box's p99.9 can breach 2×
against ANY fixed comparand — fixture, committed baseline, or a second same-box run). Both dissolve by
branching on the artifact's OWN validity and, on the valid branch, feeding the SAME artifact as baseline
AND candidate: identical curves ⇒ every ratio exactly 1× ⇒ WithinBudget deterministically on any box;
invalid branch ⇒ the typed InvalidCandidate refusal, also deterministic. Total function, no third case,
100% flake-free by construction, and the real producer's bytes traverse the real consumer on every run
(rule 3 preserved without a hand-written fixture on the seam).

The general split: the ROUNDTRIP test owns the SEAM (parse/compare/format/exit on real bytes — self-diff
suffices); the FIXTURE tests own the THRESHOLD logic (non-trivial ratios breaching budgets — load-invariant
committed artifacts). Requiring a sustained run in a seam test is incidental coupling, the same genus as
bare `status.success()`.

## The executable-derivation guard (DEBT-7 closure, 2026-07-16)

A guard constant deferred "until the data arrives" closes in one of two shapes: a new value, or a
RATIFIED-UNCHANGED with the measured derivation written down. DEBT-7 was the second: the D16 container data
showed the fastest legitimate box (320 ns cycle_cost) sits 1.43× above the guard's derived false-FAIL line
(223 ns), and tightening to 1.6× was rejected on SLOW-RTT COVERAGE (1.8× admits RTT ≤ 80 µs vs 60 µs at 1.6×;
the D16 data measures gVisor min TCP RTT at 46 µs vs runc 10 µs, so the tighter cap risks permanent
skip in the container venue). CORRECTED: my original rejection cited the loaded-T_A 562-656 ms range —
dev-box jitter data the ledger's own FIND-DEBT6-R2-001 had RETRACTED as failing the D10 bar; I quoted
it from a TRUNCATED read of the ledger row whose cut-off continuation contained the retraction. Lesson:
never cite a figure from a truncated read of its own source row — the part you did not read may retract
the part you did. The durable mechanism: a unit test that RECOMPUTES the hazard line FROM the guard's own
constants (worst_skew = cap − (cap + paced·K)/(1+K); line = worst_skew/(1024×ceiling)) and asserts the
canary threshold and the measured-fastest-box sit above it in order — so no constant can ever drift out
from under its own margin analysis. Plus a runtime canary: if the box under test measures below the
validated envelope, SKIP with a named reason (fail-safe; a deterministic sibling still binds the
invariant). "We deferred, measured, and ratified" beats both "we guessed" and "we deferred and forgot."

## Skip conditions must be computed from quantities the guarded defect cannot move (DEBT-7 canary fork)

A canary that derived the box's cycle_cost from WINDOW reads would self-skip under the very per-command
clock-read defect the oracle screens for (the defect inflates reads ⇒ deflates apparent cost ⇒ 94 ns <
the 250 ns threshold ⇒ skip) — a guard hiding its own quarry, and the guard file's own ":do not re-derive
this from reads" warning named the anti-pattern. The fix: calibrate over a COMMAND-FREE idle settle,
where the defect class generates nothing — and that calibration is also MORE ACCURATE, because the
false-FAIL residual accrues at the idle cadence rate (skew time is idle-spin time). General rule: any
skip/eligibility condition added to an oracle must be derived from quantities that are invariant under
every defect the oracle exists to catch; and the preserved invariant becomes a mutation-proof (inject the
defect, assert no-skip AND still-fails). Each guard's calibration blindness residue gets one honest
docstring line naming which sibling covers it.
