# Conclave — get-out-the-way gate ladder (SPEC §3).
# "Green" is defined ONLY by these recipes. Overhead is a defect: a passing
# functional gate that regresses the drift budget is NOT green (F7 wires that in).

# Default: list recipes.
default:
    @just --list

# frequent (fast gate; a dev crutch, NOT a commit gate): format + lint.
check:
    cargo fmt --all -- --check
    cargo clippy --all-targets -- -D warnings

# between-rounds (integration gate): check + the full test suite.
test: check
    cargo test --all

# end-of-slice (pre-commit ONLY): tests + the drift gate.
# The gate runs for real: it builds and invokes `drift-gate` on a committed
# artifact. Pre-S0 no baseline is recorded, so the gate takes the NoBaseline
# path and exits 0 — a legitimate "nothing to diff" pass, NOT a skipped check
# (deleting the D4 comparisons still fails the drift tests). From S0, add
# `--baseline <committed baseline>` here to enforce the D4 budget.
ci: test
    cargo run --quiet -p conclave-bench --bin drift-gate -- \
        --candidate bench/tests/fixtures/baseline.json
