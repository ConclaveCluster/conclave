In the greenfield `bench/` crate, a CLI data-emitter binary (e.g. `floor`) prints its
machine-readable output lines (`RUN VALID metric=… p99_9=…`, `SUMMARY …`) via
`println!` to stdout, and the behavioral tests capture stdout to cross-check them
against the written JSON artifact. That is the program's DATA output, not diagnostic
logging — the "use tracing, never println!" rule targets logs, so println! for stdout
data is correct here and does NOT warrant pulling in a tracing dependency (YAGNI). The
harness engine returns the ready-to-print lines as `Vec<String>` from `run_probe`; the
binary just prints them verbatim, keeping the line format testable through the pure
engine seam (harness_engine.rs asserts the exact `RUN INVALID reason=Unsustainable`
text without spawning a process). Seen at S0.1.
