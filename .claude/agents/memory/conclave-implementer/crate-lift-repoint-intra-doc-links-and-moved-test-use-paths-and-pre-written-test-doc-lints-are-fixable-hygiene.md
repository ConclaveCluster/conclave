# Lifting a module into a new crate: re-point every `crate::X` intra-doc link + the moved tests' `use` paths; and a pre-written test's doc-comment clippy lint is fixable infra hygiene (never a test-weakening)

When a slice creates a runtime crate by lifting a module (L2 lifted L1 `bench/src/framing.rs` into
`conclave-core`, extracting the shared FORMAT into a new `frame.rs` both the ring and log consume):

- **Extract the format, keep the realization.** `frame.rs` = the pub constants
  (`FRAME_VERSION`/`TYP_*`/`FRAME_HEADER_LEN`/`FRAME_ALIGNMENT`) + `pub(crate)` offsets/`align_up` +
  slice header codec. The ring keeps its raw-ptr/atomic code (behavior-preserving move — its unit
  tests move with it and must still pass), the log uses the slice codec — "both consume `frame`",
  one format. Nothing external imported the old `conclave_bench::framing::FRAME_VERSION` (all consumers
  used literals), so DON'T re-export them from the moved `framing` — verify with `grep` first.
- **Intra-doc links break silently across the crate boundary.** `[`crate::probes::shm`]` /
  `[`crate::framing`]` in the lifted module point at bench paths that no longer exist in the new
  crate. Clippy `--all-targets -D warnings` does NOT catch broken intra-doc links (that's a rustdoc
  lint), so they slip the gate but the process reviewer flags docstring divergence. De-link to plain
  backticks (`conclave-bench`'s `probes::shm`) or re-point to a valid cross-crate link
  (`[`conclave_core::framing`]`). The bench consumer (`framed.rs`) re-points BOTH its `use` and its
  `[`crate::framing`]` doc link to `conclave_core::framing`.
- **`git mv` the moved test, then re-point its `use` + doc mentions** (`conclave_bench::framing` →
  `conclave_core::framing`). The behavior-preserving move is proven by the moved tests still passing.

- **A pre-written test that fails clippy on a DOC-COMMENT lint** (here `doc_lazy_continuation`: a
  new-paragraph summary after a numbered list read as an unindented continuation) is fixable
  test-infrastructure hygiene, NOT test-weakening — add a blank `///` paragraph break, touching ZERO
  assertion/const/message/logic. `just check` runs `clippy --all-targets -D warnings` (lints tests
  too), so the gate is red until it's clean. Make the change MINIMAL and flag it explicitly in the
  report so a re-reviewer sees it is not tampering. Seen at L2 (2026-07-11).
