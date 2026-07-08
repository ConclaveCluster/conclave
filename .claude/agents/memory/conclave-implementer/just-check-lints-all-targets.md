In the greenfield conclave repo, `just check` runs `cargo clippy --all-targets -D warnings`,
which DOES lint test and example files (the old-repo note "just check covers libs/bins only"
is STALE). Consequence: pre-written test files must be clippy-clean too. A doc comment whose
line starts with `>` (e.g. `/// >2x baseline`) trips `clippy::doc_lazy_continuation` (markdown
reads it as a blockquote). Fix is documentation-only — escape as `\>` (clippy's own suggestion),
which changes zero test behavior/assertions — and report it as a found+fixed defect. Seen at F7.
