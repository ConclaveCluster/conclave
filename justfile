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

# THE BULLSHIT GUARDRAILS (CLAUDE.md §"The bullshit guardrails"). The executable half of
# the measurement-integrity rules — the ones that fire by themselves instead of being
# remembered. Repo-wide, fast, and a subset of `just test` (so `ci` already covers them);
# this recipe is the one-command "find my bullshit" for use mid-work, before a full run.
#   * evidence_transcripts — every [E:] citation resolves; every absence claim has a
#     positive control; every transcript records its command + exit; no swallowed stderr
#     on an evidence line (rule 8 / FF3).
#   * shell_invocations   — every flag a committed script (justfile, scripts/, deploy/)
#     passes a project binary is EXECUTED against the real parser (rule 2).
#   * guard_registry      — every must-survive test named in the guard registry still
#     exists (rule 1b: deleting a safeguard shows up as a deleted row).
#   * l3c_smoke_windowed_field — the smoke's shared `windowed_field` reads the WINDOW-
#     BRACKETED throttle delta, not the pod-lifetime one (executes the hazard proof; a
#     regression to `lifetime_absolute` re-opens the both-backoff false-pass — rule 1b/3).
guardrails:
    cargo test --test evidence_transcripts --test shell_invocations --test guard_registry --test l3c_smoke_windowed_field

# end-of-slice (pre-commit ONLY): tests + the drift gate.
# The gate runs for real: it builds and invokes `drift-gate` on each committed floor
# baseline (a real `floor --probe <p>` run, not a test fixture). The ring (S0.1, AC2),
# the UDP-loopback (S0.2, AC3), the durable page-cache write (S0.3, AC4), the same-host
# shared-memory IPC round-trip (S0.4, AC5), the client↔node TCP-loopback transport
# (L3.0, §8 D5 = TCP) and BOTH L4.0 cross-node wire floors — `tcp-crossnode-rt` (same-AZ,
# GATING) and `tcp-crossaz-rt` (DISCLOSED) — are PEER floors: distinct metrics with no
# drift relationship (the ring is not a layer "below" UDP, storage is not "below" a
# socket, shared memory is not "below" any of them, and no TCP floor is "below" another;
# the real drift verdict for each belongs to the layer above it). The COUNT is deliberately
# not stated here — it was "five" while the recipe ran seven, from L4.0 until this pass —
# so read the recipe below as the list. Each is diffed on its own, with
# no `--baseline`, taking the NoBaseline path and exiting 0. That is a legitimate "nothing
# to diff yet" pass that still proves each committed baseline loads and is a valid
# candidate, NOT a skipped check (deleting the D4 comparisons still fails the drift
# tests). When a prior-layer baseline exists to diff a real candidate against, add
# `--baseline <path>` to that layer's invocation.
#
# L1 CROSS-LAYER (framed layer, SPEC §12 L1, D4/D12): the framed-ring-rt floor is NOT a peer
# floor — it is the product layer ABOVE the ring, so it is diffed with `--prior-layer <ring>`
# (NOT the NoBaseline path). This is the FIRST REAL drift verdict the gate renders: `diff_cross_layer`
# applies D4 (p99.9 <= 2x / throughput >= 80% vs the prior layer) GATING and discloses the D12
# cumulative factor vs the composed L0 floor. The committed `framed-ring-rt.json` (D10 two-stage
# recording, FIND-1-9-fixed) passes WithinBudget: 500k 0.92x / 1M 1.23x / 2M 0.94x / throughput 100%.
# The session-1 pre-fix breach (1M 2.11x, before the cached-consumer-index + CachePadded fix) is
# preserved at `framed-ring-rt.L1-session1-prefind19-breach.json` for D3 traceability.
#
# L2 CROSS-LAYER + D12 GATING (log/apply layer, SPEC §12 L2, D4/D12): the `log-apply-rt` floor is the
# product layer ABOVE the framed ring, so it is diffed with `--prior-layer <framed>` (D4 GATING) AND
# — the FIRST D12-GATING verdict — `--composed-floor <ring>` (the D12 cumulative envelope vs the
# composed L0 floor: p99/p99.9 <= 3x, throughput >= 1/2). drift-gate exits non-zero iff EITHER breaches.
# The committed `log-apply-rt.json` is a D10 two-stage N=7xM=3 BusySpin recording (`just record-baseline
# log`); it passes WithinBudget on both axes (D4 p99.9 0.81-1.15x framed / throughput 100%; D12 p99
# 1.03-1.38x, p99.9 0.75-1.11x vs the ring floor / throughput 100%). Re-record via that recipe.
#
# L3.1a RECOMPOSED-PRIOR (thin-client command layer, SPEC §12 L3.1a, §8 D5, D4/D12): the `session-tcp-rt`
# layer is TCP-dominated (~14 us), so a raw diff against the sub-us software floor would gate on the
# socket's HARDWARE floor (D5). It is instead diffed against the RECOMPOSED PRIOR: the transport tail
# (`tcp-loopback-rt`) composed with the software floor (`log-apply-rt`) under D4, and with the ring floor
# (`inproc-ring-rt`) under D12 (both GATING). drift-gate exits non-zero iff EITHER breaches. The committed
# `session-tcp-rt.json` is a D10 two-stage N=7xM=3 BusySpin recording (`just record-baseline session`).
ci: test
    cargo run --quiet -p conclave-bench --bin drift-gate -- \
        --candidate bench/baselines/inproc-ring-rt.json
    cargo run --quiet -p conclave-bench --bin drift-gate -- \
        --candidate bench/baselines/udp-loopback-rt.json
    cargo run --quiet -p conclave-bench --bin drift-gate -- \
        --candidate bench/baselines/fdatasync-page-write.json
    cargo run --quiet -p conclave-bench --bin drift-gate -- \
        --candidate bench/baselines/shm-ipc-rt.json
    cargo run --quiet -p conclave-bench --bin drift-gate -- \
        --candidate bench/baselines/tcp-loopback-rt.json
    cargo run --quiet -p conclave-bench --bin drift-gate -- \
        --candidate bench/baselines/tcp-crossnode-rt.json
    cargo run --quiet -p conclave-bench --bin drift-gate -- \
        --candidate bench/baselines/tcp-crossaz-rt.json
    cargo run --quiet -p conclave-bench --bin drift-gate -- \
        --prior-layer bench/baselines/inproc-ring-rt.json \
        --candidate bench/baselines/framed-ring-rt.json
    cargo run --quiet -p conclave-bench --bin drift-gate -- \
        --prior-layer bench/baselines/framed-ring-rt.json \
        --composed-floor bench/baselines/inproc-ring-rt.json \
        --candidate bench/baselines/log-apply-rt.json
    cargo run --quiet -p conclave-bench --bin drift-gate -- \
        --recomposed-transport bench/baselines/tcp-loopback-rt.json \
        --recomposed-software bench/baselines/log-apply-rt.json \
        --recomposed-floor bench/baselines/inproc-ring-rt.json \
        --candidate bench/baselines/session-tcp-rt.json
    cargo run --quiet -p conclave-bench --bin drift-gate -- \
        --prior-layer bench/baselines/tcp-crossnode-rt.json \
        --candidate bench/baselines/repl-ack-rt.json
    cargo run --quiet -p conclave-bench --bin drift-gate -- \
        --prior-layer bench/baselines/session-tcp-rt.json \
        --candidate bench/baselines/session-tcp-repl-rt.json

# Record ONE authoritative floor measurement on an ephemeral, pinned ARM Graviton
# box (SPEC §8 D10): the dev laptop's tail is not reproducible, so authoritative
# baselines/drift runs happen on a tuned Graviton spun on-demand, given a full-size
# warmup sweep (same --n), measured, and destroyed after the run. See
# scripts/measure-cloud.sh (guaranteed teardown).
measure-cloud out probe="ring" n="1000000":
    ./scripts/measure-cloud.sh --out {{out}} --probe {{probe}} --n {{n}}

# Record the COMMITTED authoritative baseline for ONE floor probe (SPEC §8 D10, spec v1.3
# TWO-STAGE median-of-medians): N independent ephemeral c7g.xlarge boxes — each with its
# own full-size warmup + guaranteed teardown — measured in PARALLEL (wall-clock ~= one
# boot, not N boots), each box recording M back-to-back runs. `assemble-baseline --box`
# then reduces each box's M runs to a per-box median (stage 1) and the N per-box medians
# to the committed median-of-medians (stage 2). Defaults N=7 boxes × M=3 runs.
#
# PER-RATE SAMPLE BUDGET (DEBT-4): `harness::samples_for_rate` caps each rate's n at
# `min($samples, max(50_000, rate*30))` — so on a `$samples=1e6` recording the low anchors
# CAP (shm 2k→60k, udp 10k→300k; every other committed rate stays at 1e6). Two obligations
# when RE-RECORDING a capping probe (udp/shm), NOT for ring/fdatasync:
#   (1) confirm the capped-n low anchor still reproduces within D10 v1.5's 2× (asserted, not
#       yet measured at reduced n; if not, raise §8 to lift SAMPLE_FLOOR / lower the 30s cap
#       for that anchor — ties to the "D10 amendment rate must decay" tripwire);
#   (2) PRESERVE the load-bearing extreme: udp 10k p99.999 ≈4.03 ms is what SPEC §11's
#       "no sub-ms p99.999 promise" + D12 cite — exempt 10k from the cap (raise its n) or
#       re-affirm the excursion from the preserved n=1e6 artifact. See harness.rs samples_for_rate.
#
# `probe` selects the floor and `out` MUST be that floor's baseline path — a mismatch is
# refused by the clobber guard below rather than silently overwriting a DIFFERENT floor's
# committed baseline (each floor is a distinct metric — SPEC §8 D10). Arguments are
# POSITIONAL (just 1.55 has no `probe=udp` keyword args: that whole token is read as the
# probe NAME and the guard rejects it), so record each floor with:
#   ring  floor (AC2):  just record-baseline           # defaults: probe=ring, ring path
#   framed layer (L1):  just record-baseline framed bench/baselines/framed-ring-rt.json
#   log   layer (L2):  just record-baseline log bench/baselines/log-apply-rt.json   # BusySpin (default --idle spin)
#   TCP   floor (L3.0): just record-baseline tcp bench/baselines/tcp-loopback-rt.json
#   session (L3.1a):   just record-baseline session bench/baselines/session-tcp-rt.json   # BusySpin (ships conclave-node)
#   UDP   floor (AC3):  just record-baseline udp bench/baselines/udp-loopback-rt.json
#   fsync floor (AC4):  just record-baseline fdatasync bench/baselines/fdatasync-page-write.json
#   shm   floor (AC5):  just record-baseline shm bench/baselines/shm-ipc-rt.json
record-baseline $probe="ring" $out="bench/baselines/inproc-ring-rt.json" $n="7" $samples="1000000" $m="3":
    #!/usr/bin/env bash
    set -euo pipefail
    # Injection-safe shape validation (defense-in-depth): the recipe parameters are declared
    # `$`-prefixed, so just EXPORTS each as an environment VARIABLE and the body reads `$probe`
    # / `$out` / `$n` / `$samples` / `$m` — shell-variable expansions, which bash performs
    # NON-RECURSIVELY (a `$(…)` embedded in a value stays literal and never executes). This is
    # the same injection-safe frontier scripts/measure-cloud.sh validates its `$N`/`$PROBE` at,
    # so the regex allowlists below genuinely gate the value rather than re-parsing textually
    # spliced source. No current exploit (operator-supplied, no trust boundary); this keeps the
    # discipline uniform.
    [[ "$n" =~ ^[1-9][0-9]*$ ]] || { echo "record-baseline: n (boxes) must be a positive integer; got n=$n" >&2; exit 2; }
    [[ "$samples" =~ ^[1-9][0-9]*$ ]] || { echo "record-baseline: samples must be a positive integer; got samples=$samples" >&2; exit 2; }
    [[ "$m" =~ ^[1-9][0-9]*$ ]] || { echo "record-baseline: m (runs/box) must be a positive integer; got m=$m" >&2; exit 2; }
    [[ "$out" =~ ^[A-Za-z0-9._/-]+$ ]] || { echo "record-baseline: --out has an unexpected shape; got out=$out" >&2; exit 2; }
    # M>=2 guard: the amended D10 v1.3 two-stage method needs M>=2 runs/box (M=1 is the
    # superseded pre-v1.3 N×1 method). With M=1, `measure-cloud --runs 1` writes `--out` as a
    # FILE, not the DIRECTORY this recipe globs (`$workdir/box-$i/*.json`) — so an operator
    # `m=1` override would fail later with a cryptic load error. Reject it here (M is
    # known-numeric from the check above, so `-ge` is safe).
    [ "$m" -ge 2 ] || { echo "record-baseline: m must be >= 2 (D10 v1.3 two-stage needs M>=2 runs/box); got m=$m" >&2; exit 2; }
    # Clobber guard: pin each probe to its own baseline-path stem so a probe/out mismatch
    # (or a mis-typed `probe=udp` keyword token) fails LOUDLY instead of silently
    # overwriting another floor's committed baseline.
    case "$probe" in
      ring)      metric_stem="inproc-ring-rt" ;;
      framed)    metric_stem="framed-ring-rt" ;;
      log)       metric_stem="log-apply-rt" ;;
      tcp)       metric_stem="tcp-loopback-rt" ;;
      session)   metric_stem="session-tcp-rt" ;;
      udp)       metric_stem="udp-loopback-rt" ;;
      fdatasync) metric_stem="fdatasync-page-write" ;;
      shm)       metric_stem="shm-ipc-rt" ;;
      *) echo "record-baseline: unknown probe $probe (ring|framed|log|tcp|session|udp|fdatasync|shm)" >&2; exit 2 ;;
    esac
    case "$out" in
      *"$metric_stem"*) : ;;
      *) echo "record-baseline: --probe $probe must write a *$metric_stem* path; got out=$out — refusing to clobber a different floor's baseline" >&2; exit 2 ;;
    esac
    workdir="$(mktemp -d -t conclave-baseline.XXXXXX)"
    trap 'rm -rf "$workdir"' EXIT INT TERM
    echo ">> pre-building the static floor once (shared by all $n $probe boxes)"
    cargo zigbuild --release --target aarch64-unknown-linux-musl -p conclave-bench --bin floor >/dev/null
    # The shm floor spawns a separate `shm-echo` peer PROCESS; pre-build it too (once), so the
    # N parallel measure-cloud.sh invocations that ship it hit a warm cache. Additive — every
    # other probe is byte-identical (this block is skipped).
    if [ "$probe" = shm ]; then
      echo ">> pre-building the static shm-echo once (the shm floor's echo peer process)"
      cargo zigbuild --release --target aarch64-unknown-linux-musl -p conclave-bench --bin shm-echo >/dev/null
    fi
    # The tcp floor likewise spawns a separate `tcp-echo` peer PROCESS; pre-build it once (same
    # rationale). Additive — every other probe is byte-identical (this block is skipped).
    if [ "$probe" = tcp ]; then
      echo ">> pre-building the static tcp-echo once (the tcp floor's echo peer process)"
      cargo zigbuild --release --target aarch64-unknown-linux-musl -p conclave-bench --bin tcp-echo >/dev/null
    fi
    # The session floor (L3.1a) spawns a separate `conclave-node` peer PROCESS (the real SessionNode);
    # pre-build it once (same rationale). Additive — every other probe is byte-identical (skipped).
    if [ "$probe" = session ]; then
      echo ">> pre-building the static conclave-node once (the session floor's node peer process)"
      cargo zigbuild --release --target aarch64-unknown-linux-musl -p conclave-bench --bin conclave-node >/dev/null
    fi
    echo ">> launching $n independent ephemeral $probe boxes x $m runs each in parallel -> $workdir"
    pids=()
    for i in $(seq 1 "$n"); do
      ./scripts/measure-cloud.sh --out "$workdir/box-$i" --probe "$probe" --n "$samples" --runs "$m" \
        --run "median-src-$i" > "$workdir/box-$i.log" 2>&1 &
      pids+=("$!")
    done
    fail=0
    for i in "${!pids[@]}"; do
      if ! wait "${pids[$i]}"; then
        echo "!! box $((i + 1)) failed — log:" >&2; cat "$workdir/box-$((i + 1)).log" >&2; fail=1
      fi
    done
    [ "$fail" = 0 ] || { echo "one or more measurement boxes failed — NOT assembling a baseline" >&2; exit 1; }
    echo ">> assembling two-stage median-of-medians ($n boxes x $m runs) baseline -> $out"
    # One --box group per box (each box's M artifacts), so assemble-baseline runs both
    # stages: per-box median (stage 1) then the median across the N per-box medians (stage 2).
    box_args=()
    for i in $(seq 1 "$n"); do
      box_args+=(--box "$workdir/box-$i"/*.json)
    done
    cargo run --quiet -p conclave-bench --bin assemble-baseline -- --out "$out" "${box_args[@]}"
