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
ci: test
    @echo "[ci] drift gate is wired in F7 — until a baseline exists there is nothing to diff."
