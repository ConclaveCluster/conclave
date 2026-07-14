# A ratified operator parameter must live in the plan-artifact, be READ by the runner, and be asserted by an oracle held against the DESIGN

L3.C-3 R2 (2026-07-13). Three review findings were the SAME shape (rule 7 / RC7): a ratified operator-facing
parameter that lived only in prose or was hard-coded in the runner separately from the plan, checked by nothing.

- **`SMOKE_CELLS`** (P1-5) was a hand-written string covering 4 of 14 `(geometry, pod-template, QoS, runtime)`
  tuples — "RC7 inside the file written to close RC7", and every P0 hid in the omitted tuples. Fix: DERIVE the
  required tuple set from `matrix.json` in Rust (`l3c_smoke_coverage.rs`), and assert the hand-listed
  `SMOKE_CELLS` COVERS every tuple. The list can stay a static string (the oracle offline-reads it by
  joining `\`-continued shell lines) — what makes it honest is the oracle computing the rule from the DESIGN,
  not reading the list back to itself.
- **`DRIVER_CPU`** (FIND-2-4) was a shell constant in `run-matrix.sh`, invisible to any oracle. Fix: move it
  to `matrix.json` (`driver_cpu`), have the runner READ it (`jq -r '.driver_cpu' "$MATRIX"`), and assert it in
  the manifest oracle (≥2× the pacer demand + schedulable). A value the plan ratifies and the code duplicates
  is two facts until an oracle checks them against each other.
- **Guard list** (M3) lived as prose in the design; committed as `guard-registry.json` `{test,hazard}` rows,
  asserted to exist as `#[test]` AND to cover the design's ratified list — deleting a guard now needs deleting
  a row a reviewer sees.

The invariant: **plan-file (ratified source) → runner READS it → oracle asserts it against the design.** All
three legs, or the parameter is unbound. `deny_unknown_fields` on the oracle's manifest/registry structs means
adding a field to the JSON REQUIRES adding it to the struct — a free tripwire that the two halves stay in sync.

Corollary (M4 / measured-fact gates): when a ratified constant (a demand model) is BLIND to a real term (the
gVisor sentry tax), the fix is a MEASURED gate — the smoke measures the real value, records it in the receipt,
and the runner refuses if the declared value understates it by >20%. Such a gate may LEGITIMATELY refuse the
campaign on real data (that IS the finding); it stays offline-green because it only runs on the live `--run`
path, never in `--list-cells`.
