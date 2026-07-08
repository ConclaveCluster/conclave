To test a not-yet-built binary's exit codes WITHOUT a TODO on the path: in an
integration test (`tests/*.rs`) use `Command::new(env!("CARGO_BIN_EXE_<binname>"))`.
Cargo defines `CARGO_BIN_EXE_<binname>` (dashes preserved, e.g.
`CARGO_BIN_EXE_drift-gate`) at compile time the moment the `[[bin]]` target exists;
before that it is a compile error — which is the correct RED state, not a TODO. The
assertion `assert!(!out.status.success())` on the process result is a first-class
outside-observable and needs no TODO. Combine stdout+stderr before asserting on the
printed report so token checks are robust to which stream the binary uses.
