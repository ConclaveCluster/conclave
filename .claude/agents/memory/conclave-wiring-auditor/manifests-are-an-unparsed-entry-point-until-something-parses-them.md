# A deploy manifest is an UNVERIFIED entry point (L3.C-1, 2026-07-13)

When the "production entry point" is a shell script + k8s manifests invoking our binaries
(not Rust calling Rust), the compiler checks NOTHING. `just ci` was fully green while
`deploy/l3c/run-matrix.sh` invoked `l3c-verify --candidate/--label-runtime/--label-cpu` —
three flags that DO NOT EXIST (the parser takes --cell/--label-sandbox/--label-cpu-limit).
Every cell of a 54-cell EKS matrix would have died on `unexpected argument`. Nothing in the
repo referenced `deploy/` — grep proved zero test/justfile references.

METHOD (do this every time a slice ships manifests/scripts):
1. Read the argv PARSER, not the doc-comment usage string — they drift independently.
   (Here the usage string was RIGHT and the script was wrong; either can be the liar.)
2. Actually RUN the binary with the script's exact flags. `cargo build --bin X` then invoke.
   One command turns "looks right" into proof.
3. Check the SHELL semantics, not just the flags: `set -u` + a `render()` that expands
   ${IDLE_ARG} unconditionally aborts on the first loop that never sets it. Reproduce in a
   scratch bash file — do not reason about it.
4. Enumerate the VALUE domains too. Passing `--label-idle none` parses as a flag but the
   binary only accepts spin|backoff => every ring/framed/tcp cell refused.
5. Check every binary the script calls is REACHABLE (on PATH / built). A bare `l3c-verify`
   inside an `if` returns 127 => the else-branch reads as an authenticity REFUSAL. A missing
   binary must not be indistinguishable from the gate doing its job.
6. CONTAINER START ORDER is a wiring fact. A pod whose container A `--connect`s to a port
   container B binds, with no retry in A and `restartPolicy: Never`, always loses the race.
   Asymmetric patience (driver waits 30s, node waits 0) is the tell.
