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
# The gate runs for real: it builds and invokes `drift-gate` on the committed S0.1
# ring baseline (a real `floor --probe ring` run, not a test fixture). With no
# `--baseline` it takes the NoBaseline path and exits 0 — a legitimate "nothing to
# diff yet" pass that still proves the committed baseline loads and is valid, NOT a
# skipped check (deleting the D4 comparisons still fails the drift tests). When a
# prior-layer baseline exists to diff against, add `--baseline <path>` here.
ci: test
    cargo run --quiet -p conclave-bench --bin drift-gate -- \
        --candidate bench/baselines/inproc-ring-rt.json

# Record ONE authoritative floor measurement on an ephemeral, pinned ARM Graviton
# box (SPEC §8 D10): the dev laptop's tail is not reproducible, so authoritative
# baselines/drift runs happen on a tuned Graviton spun on-demand, given a full-size
# warmup sweep (same --n), measured, and destroyed after the run. See
# scripts/measure-cloud.sh (guaranteed teardown).
measure-cloud out probe="ring" n="1000000":
    ./scripts/measure-cloud.sh --out {{out}} --probe {{probe}} --n {{n}}

# Record the COMMITTED authoritative baseline (SPEC §8 D10, median-of-N): N independent
# ephemeral c7g.xlarge boxes — each with its own full-size warmup + guaranteed teardown —
# measured in PARALLEL (wall-clock ~= one boot, not N boots), then reduced to the per-rate
# median-p99.9 point by `assemble-baseline`. Default N=10 (the drift review's median-of-10).
record-baseline out="bench/baselines/inproc-ring-rt.json" n="10" samples="1000000":
    #!/usr/bin/env bash
    set -euo pipefail
    workdir="$(mktemp -d -t conclave-baseline.XXXXXX)"
    trap 'rm -rf "$workdir"' EXIT INT TERM
    echo ">> pre-building the static floor once (shared by all {{n}} runs)"
    cargo zigbuild --release --target aarch64-unknown-linux-musl -p conclave-bench --bin floor >/dev/null
    echo ">> launching {{n}} independent ephemeral runs in parallel -> $workdir"
    pids=()
    for i in $(seq 1 {{n}}); do
      ./scripts/measure-cloud.sh --out "$workdir/run-$i.json" --probe ring --n {{samples}} \
        --run "median-src-$i" > "$workdir/run-$i.log" 2>&1 &
      pids+=("$!")
    done
    fail=0
    for i in "${!pids[@]}"; do
      if ! wait "${pids[$i]}"; then
        echo "!! run $((i + 1)) failed — log:" >&2; cat "$workdir/run-$((i + 1)).log" >&2; fail=1
      fi
    done
    [ "$fail" = 0 ] || { echo "one or more measurement runs failed — NOT assembling a baseline" >&2; exit 1; }
    echo ">> assembling median-of-{{n}} baseline -> {{out}}"
    cargo run --quiet -p conclave-bench --bin assemble-baseline -- --out {{out}} "$workdir"/run-*.json
