---
name: mutation-proof-a-test-helper-with-synthetic-exitstatus-and-doctored-artifact
description: How to prove a shared test-assertion helper's clauses BITE (are not vacuous) without a flaky live producer run
metadata:
  type: reference
---

When a shared assertion helper (e.g. `assert_sweep_pipeline`, which every `floor_*_probe.rs` calls) carries
load-bearing clauses, the eight probe files that call it CANNOT prove the clauses have teeth: they only ever
feed VALID producer output, so a clause that was commented out or made unconditional would still pass every one
of them. You need a **test-of-the-test** (`bench/tests/floor_sweep_contract.rs`) that feeds a DOCTORED input
violating one invariant and asserts the helper PANICS at exactly that clause.

**This is the one legitimate exception to measurement-integrity rule 3** ("feed the REAL producer to the REAL
consumer; hand-written fixtures validate nothing"). Rule 3 binds the load-bearing producer↔consumer GATE — here
the eight probe files. A correct producer never violates its own invariants, so proving a clause bites REQUIRES
a hand-built violating input. State this carve-out in the file's doc so a reviewer does not read it as a rule-3
breach.

**Make it FULLY DETERMINISTIC — no live producer spawn.** A first cut seeded the fixture from a real
`floor --probe ring` run (for a real `ExitStatus`/schema/tail); under 16 spinners even ring's most-robust
rate-10 point can clip, so the SEED itself flaked. A test-of-the-test must never flake. Build everything in
code:
- **`ExitStatus`** via `#![cfg(unix)] use std::os::unix::process::ExitStatusExt; ExitStatus::from_raw(0)` for
  success and `from_raw(256)` (WEXITSTATUS=1) for failure. `std::process::Output { status, stdout, stderr }`
  has PUBLIC fields, so `Output { status, stdout: s.into(), stderr: vec![] }` needs no real process. `cfg(unix)`
  is fine — dev (darwin) and CI/D10 (linux) are both unix.
- **The artifact** by constructing `RunArtifact`/`CurvePoint`/`Provenance` directly (all fields public;
  `env_facts`/`instrument_env_facts` are `None`). `drift::load` does NOT validate `schema_version`, so any u32
  (use `1`) round-trips. Write it with `serde_json::to_string` (a `[dependencies]` crate, reachable from
  integration tests).
- **The stdout** built from the SAME curve points via a `run_valid_line(metric, &point)` formatter, so the
  bijection AGREES by construction — the mutations then isolate ONE clause each.

**One mutation per clause; doctor BOTH sides for a doubly-guarded field.** `catch_unwind` with the default
panic hook silenced (`panic::take_hook`/`set_hook(Box::new(|_|{}))`), downcast the payload to `String`/`&str`,
and assert the message contains the clause's tag. The set that isolates `assert_sweep_pipeline`:
`valid=false` + real success status → EXIT-IFF (forward); `from_raw(256)` + valid artifact → EXIT-IFF (reverse,
proves the biconditional bites BOTH ways); doctor `curve[0].p99_9` → BIJECTION; `curve.reverse()` → CURVE
ascending; **`curve[0].n=999` AND the matching stdout `n=` token** → DEBT-4 budget (the n field is
double-guarded — doctoring the artifact alone trips the bijection first, so doctor the stdout token too so the
bijection agrees and only the budget clause can fire); `max_throughput=<wrong>` → CURVE max; `curve.clear()`
with `valid=true` → clause-4 IDENTITY; and `assert_ac7_unsustainable(stdout, metric, a_valid_rate, …)` must
panic because that rate is RUN VALID, not RUN INVALID. A CONTROL (undoctored) call must PASS first.
