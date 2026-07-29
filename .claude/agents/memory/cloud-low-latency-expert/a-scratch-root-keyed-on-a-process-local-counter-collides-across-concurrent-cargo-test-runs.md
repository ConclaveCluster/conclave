**A test scratch root keyed on a PROCESS-LOCAL counter, under the package-shared `CARGO_TARGET_TMPDIR`,
collides across CONCURRENT `cargo test` PROCESSES — which is the normal condition during parallel-agent
review. The obvious `process::id()` fix can break a digit-free-path assertion; encode the pid in the same
alphabet the existing tag generator uses.**

The case (found at L5.0 while three reviewer agents each ran `cargo test --all` on one checkout). A shared
helper built its root as `CARGO_TARGET_TMPDIR/<prefix>-{tag}`, where `tag` came from an `AtomicU32` that
restarts at `a` in **every binary and every process** — and both the constructor and `Drop` called
`remove_dir_all` on it. `CARGO_TARGET_TMPDIR` is `<repo>/target/tmp`, shared package-wide. Three concurrent
processes each allocating `a…j` land on the same directories and delete each other's fixtures mid-write.
Its docstring claimed "unique per test"; the invariant actually required is **unique per INVOCATION**.

**Two symptoms, one cause — and the second one misleads:**
* a directory vanishing between `create_dir_all` and a write (`NotFound` / `InvalidInput`);
* a spawned child that polls for a file burning its FULL deadline because the file was deleted underneath
  it — which reads exactly like a slow box and sends you chasing LOAD.

**Triage order: SCHEDULE first, LOAD second.** `--test-threads=1` is the one-command discriminator, but be
careful what it discriminates: a shared-mutable-resource defect passes isolated **exactly like** a
starvation flake. Passing isolated does not mean "environmental" — it means "schedule-dependent", and those
are different hypotheses. Ask what the resource is KEYED ON before blaming the machine.

**The trap in the obvious fix:** appending `process::id()` inserts DIGITS into the path, and a sibling test
may assert that a specific numeric string never appears in the gate's printed refusal paths (a
"absent is not zero" style assertion). Encode the pid in the same digit-free base-26 alphabet the tag
generator already uses.

**Scope the sweep by mechanism, not by file.** Fixing the one helper you found is not enough: grep every
scratch root in the package for one keyed on a constant, on fixture data, or on a process-local counter.
At L5.0 there were three distinct sites with three different keying mistakes, and each was found only after
the previous "fix" was believed complete.

**Related but DIFFERENT class, do not conflate:** a test that spawns a child with a short accept/IO deadline
*before* acquiring a cross-binary serial lock whose queue wait is far longer. The peer's deadline then has
to cover the queue wait, and under contention the child exits before the test is scheduled. Fix by
ORDERING (acquire, then spawn), never by raising the child's timeout — that only widens the window it can
lose in.
