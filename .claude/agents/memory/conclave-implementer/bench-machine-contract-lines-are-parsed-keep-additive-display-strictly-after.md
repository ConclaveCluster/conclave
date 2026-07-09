The bench binaries emit a PARSED machine contract on stdout — `floor`'s `RUN VALID` /
`RUN INVALID` / `SUMMARY` lines (probe tests parse `p99_9` / `offered_ops_per_sec` as
u64), `assemble-baseline`'s `ASSEMBLED` / `BOX-SPREAD` / `SPREAD` lines, and the
`RunArtifact` JSON the drift gate consumes. Any human/operator display must be STRICTLY
ADDITIVE: print it AFTER those lines and touch nothing in the machine-line print loop,
the SUMMARY/ASSEMBLED println, or `write_artifact` — then the contract is byte-identical
by construction (verify with `git diff` showing only inserts). Share the rendering via a
pure `bench/src/fmt.rs` helper (`fmt_ns` + `render_curve_table -> Vec<String>`, mirroring
the harness engine's line seam) so `floor` and `assemble-baseline` render consistently
and the format is unit-tested at the seam. For the microsecond unit use the `\u{00B5}`
ESCAPE (MICRO SIGN), never a pasted literal — the pre-written test pins U+00B5 and rejects
the visually identical Greek mu U+03BC. Do the f64 scaling division (`ns as f64 / 1000.0`)
so the function is total for `u64::MAX` (no narrowing/index panic). Seen at S0.x fmt-units.
