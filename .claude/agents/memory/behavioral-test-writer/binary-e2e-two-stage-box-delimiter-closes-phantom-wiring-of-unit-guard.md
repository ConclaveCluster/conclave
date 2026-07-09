A pure-unit composition guard ("reducer applied twice") does NOT prove the SHIPPING binary
runs two stages — that gap is closed by a BINARY/e2e test driving the real process via
`Command::new(env!("CARGO_BIN_EXE_<bin>"))` and asserting only on exit status + the `--out`
artifact loaded through the public `drift::load`. When the design routes the second stage
through a new CLI delimiter (`--box` group), REUSE the unit guard's exact fixture values
(same `cp`/`raw_run`/seven-box p99.9 rig) so median-of-medians (4000 @LOW) and flat pooled
median (2900 @LOW) carry over verbatim — a reader sees the unit property and the binary
wiring agree, and the same 4000-vs-2900 gap is the teeth. THREE tests: (1) happy path —
grouped `--box`×7 exits 0 and `--out` p99.9 == the two-stage 4000/14000; (2) anti-fake —
invoke the SAME 21 files grouped AND flat, assert grouped==4000, flat==2900, grouped!=flat
(a no-op `--box` that flat-folds regardless emits 2900 for both and fails); (3) negative
fail-closed — trailing empty `--box`, and a run BEFORE the first `--box`, each exit non-zero.
NEGATIVE-TEST TEETH TRICK: make the malformed-form input files VALID and rate-compatible, so
a LENIENT binary that ignores the parse rule and assembles them anyway would exit 0 and trip
`!success` — only a genuinely fail-closed binary passes. VERIFIED RED on day 1: today's
binary reads `--box` as a positional path ("failed to read artifact --box"), so both positive
tests fail (not vacuously green); the negative test passes today for the missing-file reason
but its real teeth engage only once `--box` exists. Build args as `Vec<String>` then map to
`Vec<&str>` for the `&[&str]` invoker; namespace temp tags per-test (`{prefix}-b{b}r{r}`) so
parallel tests in one pid never share files. DRIFT ORACLE: baseline-assembly tooling is
off-hot-path (drift.rs "the gate is not a measured layer"), so NO tail-percentile budget to
assert — say so honestly, do not fabricate one.
