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
