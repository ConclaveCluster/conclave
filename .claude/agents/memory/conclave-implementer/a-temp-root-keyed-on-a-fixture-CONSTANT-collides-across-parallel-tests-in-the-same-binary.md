**A per-test temp directory keyed on a name that comes from the FIXTURE DATA rather than from the test
collides across tests in the same binary — libtest runs them on parallel threads, so one test's
`remove_dir_all` wipes another's directory mid-write. Triage a flake by finding what the temp root is keyed
on BEFORE blaming load.**

The signature, and why it misleads. Two different symptoms from one cause:
* `write the facts file: Os { code: 2, kind: NotFound }` — the directory vanished between `create_dir_all`
  and the write;
* a spawned child that polls a file timing out on its full deadline (here `floor --await-observed`, 30 s) —
  the file it was polling was deleted underneath it, so the run also gets ~3x SLOWER, which reads exactly
  like machine load and sends you chasing the wrong thing.

The case (found while triaging `bench/tests/l3c_await_observed.rs` during L5.0, in code the slice never
touched). Two helpers build their scratch root from the SAMPLE's cell name:

```rust
let root = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!("l3c-await-gate-{}", sample.cell));
let _ = std::fs::remove_dir_all(&root);
std::fs::create_dir_all(&marks).expect("marks dir");
```

Inside ONE test that is fine — the loop reuses the root serially. But the curated fixture reuses cell names
across cases (`"runc-cpumax-tcp"` several times; `"instr-peer"` for EVERY instrument case), and **four
different `#[test]` functions iterate those same fixtures concurrently**. Same cell name ⇒ same root ⇒ one
test's `remove_dir_all` deletes the directory another is writing into. The `AwaitFixture` in the same file
does it correctly — it takes a per-call `tag` — which is what makes the bug invisible on a skim.

Four transferable rules:

1. **A scratch path must be keyed on something unique to the TEST INVOCATION** (a per-call tag, the test
   fn name, a counter, a pid), never on a value read out of shared fixture data. "The cell name is unique"
   is a property of the fixture, not of the schedule.
2. **Triage order for a flake: schedule first, load second.** `--test-threads=1` is the one-command
   discriminator — 17/17 in 24 s serial vs 5-7 failures in 103 s parallel said "shared mutable resource",
   not "slow box". Only after that does load become a candidate.
3. **"Never assume pre-existing" has a cheap non-destructive check: `git archive HEAD | tar -x -C <tmp>`.**
   It gives a pristine tree without `git stash` (forbidden on shared uncommitted work) and without a
   worktree (needs permission). Build and run the suspect binary there. Note the LIMIT: a green pristine
   run does not clear you if the failure is load-dependent — you also need the same binary green in your
   own tree, which is what actually settles it.
4. **A flake that stops reproducing is still a blocker; report it with the ROOT CAUSE, not with
   "environmental".** Two reproductions in a five-minute window plus a mechanism beats ten green runs. But
   do NOT fix it inside an unrelated slice: surgical scope. Hand over the file, the keying, the colliding
   names and the one-line fix, and let the orchestrator place it.
