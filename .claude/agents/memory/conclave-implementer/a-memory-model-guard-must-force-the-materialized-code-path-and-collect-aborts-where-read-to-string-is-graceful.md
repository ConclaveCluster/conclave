# A memory-model guard must FORCE the materialized code path — and `.collect()` ABORTS where `read_to_string` is graceful

L3.C-4, drafting the "floor streams the rendezvous series under RLIMIT" guard (the executable proof that floor
never materializes the ~297 MiB `${key}.jsonl`). Two findings that a naive guard gets wrong, both proven by
running the real linux floor under `RLIMIT_AS` in a container:

**1. THE FIXTURE MUST EXERCISE THE PATH THAT WAS MATERIALIZED — not just "a big file."** floor's await is
TWO phases: phase-1 `scan_for_eligible` (a separate streaming `.any()`) and phase-2
`fold_series`/`select_before_eligible` (the fn that got materialized). On an INELIGIBLE-ONLY big file, phase-1
short-circuits and fails closed BEFORE phase-2 ever runs — so a materialize-mutated floor SURVIVES an
ineligible-only 228 MiB file at a 64 MiB cap. A guard built on that fixture is FALSELY GREEN against the exact
regression it exists to catch. The fixture must contain an ELIGIBLE sample so phase-1 passes and phase-2 runs
on the big series (e.g. race bulk @past + one eligible @≤begin as the before-bracket + one eligible @≥end).
**General rule: a guard's fixture must drive execution INTO the specific code the guard protects; verify that
with a mutation, because a short-circuit upstream silently spares the mutated code.**

**2. THE FAILURE MODE DEPENDS ON THE ALLOCATION PATH — `.collect::<Vec>()` ABORTS (SIGABRT), `read_to_string`
is graceful.** Under `RLIMIT_AS`, a large `Vec` growth (`.collect()`) hits `handle_alloc_error` ⇒ **SIGABRT
(exit 134, "memory allocation of N bytes failed", `ExitStatus::code() == None`)**. `read_to_string` returns a
graceful `Err(OutOfMemory)` (exit 1) — which is why bucket-4's GATE guard discriminates publish-vs-refuse
(the gate uses `read_to_string`) while floor's guard discriminates **signal-vs-code** (floor's materialize was
`.collect()`). So the assertion is `status.code().is_some()` + the satisfied line present — TRUE for a normal
exit 0/1, FALSE only on a killing signal. This is **probe-flake-IMMUNE** (it does not require exit 0, so it
doesn't inherit the DEBT-13 scaffold-sustainability flake) and it reddens on the abort. NEVER assert
`success()` / `!success()` — both a benign probe exit-1 and a SIGABRT are "not success", so that assertion is
blind (the bucket-4 rule-3b trap).

Venue: `RLIMIT_AS` via `Command::pre_exec` + `libc::setrlimit`, mirroring
`l3c_verify_streaming::streaming_gate_publishes_a_series_larger_than_a_tight_address_space_cap` — it RUNS in
`just test`; a docker `--memory` cell does not, so it can't be the permanent guard. Measured cap: floor's
streaming baseline AS <64 MiB, materialized Vec >300 MiB, so a 128 MiB cap has ~2× margin both sides.

RC8 aside: my first sweep had `2>/dev/null` on the `ulimit -v` line; both floor versions looked identical, and
the silence nearly sold a wrong conclusion. Removing it + a cap positive-control (`ulimit -v` echoes
`unlimited`→`131072`) exposed that the cap WAS set — the real cause was finding 1 (phase-1 short-circuit).
Refines [[rlimit-as-is-graceful-enomem-not-the-cgroup-oom-sigkill]]; see also
[[rule-3b-free-container-reproduction-build-in-a-throwaway-rust-image-real-fixtures-container-clock-controlled-skew]].
