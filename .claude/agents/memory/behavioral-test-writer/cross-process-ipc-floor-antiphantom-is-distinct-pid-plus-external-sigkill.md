A cross-PROCESS shared-memory IPC floor (shm-ipc-rt, S0.4 — mmap MAP_SHARED region, a
real `shm-echo` CHILD process echoes a u64 token) needs anti-phantom teeth the ring
(cross-THREAD) and UDP (cross-socket) crossing tests do NOT provide, because the cheap
fake is an in-process ECHO THREAD that satisfies the region protocol without any second
process. Two axes, driven through `measure_rate` (assert on the engine verdict, not raw
round_trip):
  1. VALUE crosses the region — a corrupting CHILD is DETECTED. The transform lives in a
     SEPARATE process, so it is NOT a `fn(u64)->u64` seam (can't pass a closure across a
     process boundary): the seam is a dedicated constructor `ShmProbe::with_corrupt_echo()`
     that spawns `shm-echo --corrupt` (echoes token+1). Driver identity-verifies,
     transform-UNAWARE ⇒ every sample mismatches ⇒ Invalid(LostSample). Mirrors ring/UDP.
  2. The echo is a REAL separate PROCESS (the thread-fake killer): (a) `ShmProbe::child_pid()`
     (OS pid, u32) must differ from `std::process::id()` — a thread fake has only the
     driver's own pid or a fabricated constant; (b) SIGKILL that pid via
     `Command::new("kill").args(["-9", &pid])` (external, the probe does not cooperate),
     then `measure_rate` ⇒ Invalid(LostSample) because the dead peer freezes the echoed
     cell and every round_trip spins to its bounded deadline. A cooperative `kill_child()`
     METHOD is WEAKER — a thread emulates it with a stop flag; the OS kill-by-reported-pid
     REQUIRES that pid to name the process whose death stops the echo. SAFETY: assert
     `child_pid() != own_pid` BEFORE issuing the kill so a fake that returns the driver's
     pid can never SIGKILL the test runner (guard is unconditional, independent of the
     distinct-pid test running first). No death-poll needed: SIGKILL is uncatchable, so
     after the kill Command returns the child's user code is stopped; measure_rate returns
     Invalid on the FIRST erroring sample and the dead peer guarantees ≥1.
CRITICAL DISTINCTION from the fdatasync durability floor: a shared-memory floor does NOT
get the `!tmpfs` committed-baseline tooth. tmpfs IS the correct, honest backing for a
shm floor (it IS memory; the probe never fsyncs, claims no durability), so on the D10
AL2023 box `/tmp`=tmpfs is right. The shm committed-baseline test mirrors the RING/UDP
one (linux+aarch64 conjunction + no-DEV-SCAFFOLD, drift-gate NoBaseline accept), NOT the
fdatasync one whose tmpfs = a fabricated-RAM-number hazard. AC7 e2e coverage: the grid's
unsustainable high band (design mandates it bracket the ceiling) makes `floor --probe shm`
print ≥1 `RUN INVALID reason=Unsustainable` for the metric — assert it in the e2e stdout
(the floor binary can't be driven valid:false directly). FILE SPLIT (repo idiom): all
probe-direct tests (identity, corrupt-child, distinct-pid, kill-child) go in
`shm_crossing.rs` (imports probes::shm, compile-RED until Step 3); all binary-e2e +
committed-baseline go in `floor_shm_probe.rs` (imports only drift + the two binaries,
COMPILES today, committed-baseline behaviorally-RED until the D10 recording). Do NOT
co-locate the probe-level cross-process proofs in the floor_*_probe file — it would force
a probes:: import and lose that compile-today property. DRIFT ORACLE: peer floor ⇒
NoBaseline (see [[peer-floor-drift-oracle-is-nobaseline-not-a-d4-test]]).
