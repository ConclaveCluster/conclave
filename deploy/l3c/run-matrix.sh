#!/usr/bin/env bash
# L3.C (SPEC §8 D16) — run the characterization matrix, authenticate every cell, then destroy the cluster.
#
# DISCLOSED, NON-GATING. The D10 pinned Graviton stays the FROZEN ruler: `just ci` gains no line and no
# committed baseline is re-recorded. Nothing here can move a gated number.
#
# THE CO-EQUAL ORACLE IS ENVIRONMENT AUTHENTICITY (the S0.3 lesson generalised):
#   *A cell that cannot prove it ran under a quota, and actually throttled, is not evidence — it is a label.*
# So every artifact is fed to `l3c-verify` with BOTH fact sources (in-pod AND host-side), and a cell that
# fails is NOT published. **A refusal is the gate WORKING. Do not route around it.**
set -euo pipefail

HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
OUT="${OUT:-$HERE/results}"
IMAGE="${IMAGE:?set IMAGE to the ECR ref}"

# The node's log must hold the whole sweep: 3 rates x 200k samples x 24 B = 14.4 MB. The 8 MiB DEFAULT
# WEDGES it (`Log::append` -> LogFull -> ClientConnection treats it as ABORT/redeliver -> the frame is never
# answered, and the driver simply stops getting responses). In LISTEN mode `floor` has no child to size, so
# sizing it is the manifest's job. 64 MiB, comfortably clear, inside the 1Gi memory limit.
LOG_CAPACITY="${LOG_CAPACITY:-67108864}"

# M2: LOW anchors. The committed 500k-2M grid is UNSUSTAINABLE under a 0.5-CPU quota — every point would be
# RUN INVALID and the curve would come back EMPTY. At these rates work << quota, so idle-burn is the only
# discriminating variable, which is what the D13 hypothesis actually needs.
# P2-E: the committed `session-tcp-rt` baseline records max_throughput = 50k on a FULL D10 core, so at
# cpu=0.5 BOTH the 50k and 100k anchors may be unsustainable — leaving a ONE-POINT curve at 10k and voiding
# the "low anchors where work << quota" rationale M2 was raised to establish. A 5k anchor guarantees every
# 0.5-CPU cell at least two sustainable points.
RATES="${RATES:-5000,10000,50000,100000}"
# P1-B (Step-4.5 + Step-4.7): `--n` is a CEILING over DEBT-4's `max(50k, rate*30)` rule. At --n 200000 the
# 100k anchor got min(200k, 3M) = 200k samples = a **2.0-SECOND window** — and the CFS period is 100 ms, so the
# p99.9 would rest on ~20 INDEPENDENT STALL EVENTS. The estimator's effective n is ~20, not 200k: it will not
# reproduce run-to-run, and D10's median-of-medians cannot rescue an estimator that is unstable WITHIN a run.
# 3,000,000 gives EVERY anchor exactly a 30-second window (~300 stall events) and cannot inflate the low rates,
# because the ceiling is `rate*30`. Cost: 90 s of sweep per cell.
SAMPLES="${SAMPLES:-3000000}"
CADENCE_SECS="${CADENCE_SECS:-20}"

# P1-4: resolve the gate ONCE, before any cluster spend. A bare `l3c-verify` that is not on PATH exits 127,
# the `if` takes the else branch, and EVERY cell prints "REFUSED" — a missing binary masquerading as the gate.
L3C_VERIFY="${L3C_VERIFY:-$(command -v l3c-verify || echo "$HERE/../../target/release/l3c-verify")}"
[ -x "$L3C_VERIFY" ] || { echo "FATAL: l3c-verify not found (set L3C_VERIFY, or \`cargo build --release\`)"; exit 1; }

# P2: the DaemonSets are not optional — without the collector there are NO host facts and every cell is refused
# AFTER the full run is paid for. Assert them BEFORE the loop, never assume.
kubectl -n kube-system rollout status ds/l3c-hostfacts --timeout=5m
kubectl -n kube-system rollout status ds/gvisor-installer --timeout=10m

mkdir -p "$OUT"

# --- the gate -------------------------------------------------------------------------------------------
verify_cell() { # cell runtime cpu idle
  local cell="$1" runtime="$2" cpu="$3" idle="$4" node hf a ok=0
  node=$(kubectl get "pod/l3c-${cell}" -o jsonpath='{.spec.nodeName}')
  hf=$(kubectl get pods -n kube-system -l name=l3c-hostfacts \
        -o jsonpath="{.items[?(@.spec.nodeName=='${node}')].metadata.name}")
  # HOST-side facts (trap M6). The sandbox cannot be trusted to describe its own cgroup — for a gVisor cell
  # the in-pod capture is the sandbox reporting its OWN ALIBI, including the throttling counters that are the
  # naive-cell trap's only evidence. Absent => the gate REFUSES, which is the correct outcome.
  kubectl cp "kube-system/${hf}:/facts/${cell}.json" "$OUT/${cell}.hostfacts.json" >/dev/null 2>&1 || true

  for a in "$OUT/${cell}.json"; do
    [ -s "$a" ] || { echo "  !!! ${cell}: NO ARTIFACT (or empty) — not published"; return 1; }
    # Flag names are `l3c-verify`'s, verified against the binary's own usage string — NOT guessed.
    # (The first draft passed --candidate/--label-runtime/--label-cpu, none of which exist: every cell would
    # have died on an argument error and the whole 54-cell run would have published NOTHING.)
    # `--label-cpu-limit` takes `max|N.N`; the matrix's CPU values are already in that form.
    # THE PRE-REGISTRATION (CLAUDE.md rule 6): gate on PHYSICS, never on the HYPOTHESIS.
    #   spin / none  + a TIGHT quota  => `yes`  — a busy-spin loop (or the driver's PACER, for a `none` cell)
    #                                             wants a whole core, so a tight quota MUST throttle it.
    #   spin / none  + a GENEROUS quota => `no`  — one thread cannot exhaust 2+ CPUs. The unthrottled CONTROL.
    #   backoff      + a TIGHT quota  => `open` — THIS IS D13'S QUESTION. A parked loop that throttles anyway
    #                                             is D13 REFUTED: the most valuable result this campaign can
    #                                             bring home. Gating it would delete the refutation as a fault.
    #   backoff      + a GENEROUS quota => `no`  — a parked loop cannot exhaust 2+ CPUs. Physics again.
    # NO `bc` (P1-3): it is absent on AL2023 and debian-slim, and an empty substitution inside a conditional
    # does NOT trip `set -e` — it would silently mis-register every control cell.
    local expect generous=no
    case "$cpu" in 2|2.0|3|3.0) generous=yes ;; esac
    if [ "$generous" = yes ]; then
      expect=no                                     # one thread cannot exhaust 2+ CPUs. PHYSICS.
    elif [ "$idle" = "backoff" ]; then
      expect=open      # D13'S QUESTION: a parked loop that throttles anyway is D13 REFUTED. Disclose, never gate.
    else
      expect=yes       # a spin cell (or a `none` cell, whose busy-spinning PACER burns the CPU instead) under
    fi                 # a tight quota MUST throttle. PHYSICS.
    # --subject-facts: for a TWO-container cell the artifact's emitter is the DRIVER, which cannot see the
    # subject's cgroup. The SUBJECT writes its own via `conclave-node --env-out`. Absent => the gate REFUSES
    # (it will not authenticate a cell against the wrong container's facts).
    local subj=()
    # `-s` (NON-EMPTY), never `-f`: a two-container cell writes this via `conclave-node --env-out`; a
    # single-container cell never does, and the failed `cat` below still LEAVES A ZERO-BYTE FILE behind.
    [ -s "$OUT/${cell}.subject.json" ] && subj=(--subject-facts "$OUT/${cell}.subject.json")
    if "$L3C_VERIFY" --cell "$a" --host-facts "$OUT/${cell}.hostfacts.json" \
                  --expect-cell "$cell" \
                  --label-sandbox "$runtime" --label-cpu-limit "$cpu" --label-idle "$idle" \
                  --label-expect-throttle "$expect" "${subj[@]}" \
                  >>"$OUT/${cell}.verify.txt" 2>&1; then
      echo "  PUBLISH ${cell}"
    else
      echo "  !!! REFUSED ${cell} — NOT published (see $OUT/${cell}.verify.txt)"; ok=1
    fi
  done
  return $ok
}

run_pod() { # cell manifest runtime cpu idle
  local cell="$1" manifest="$2" runtime="$3" cpu="$4" idle="$5"
  kubectl delete pod "l3c-${cell}" --ignore-not-found --wait=true >/dev/null 2>&1 || true
  kubectl apply -f "$manifest" >/dev/null
  if ! kubectl wait --for=jsonpath='{.status.phase}'=Succeeded "pod/l3c-${cell}" --timeout=25m; then
    echo "  !!! ${cell}: pod did not Succeed — NOT published. Logs:"
    kubectl logs "pod/l3c-${cell}" --all-containers --tail=40 || true
    return 1
  fi
  # P0-6: read the artifacts off the hostPath VIA THE COLLECTOR (a DaemonSet, permanently Running).
  # `kubectl cp` is exec+tar and CANNOT exec into a pod whose containers have all terminated.
  local node hf
  node=$(kubectl get "pod/l3c-${cell}" -o jsonpath='{.spec.nodeName}')
  hf=$(kubectl get pods -n kube-system -l name=l3c-hostfacts \
        -o jsonpath="{.items[?(@.spec.nodeName=='${node}')].metadata.name}")
  # Write to a temp and only KEEP it if non-empty — a shell redirect creates the target BEFORE the command
  # runs, so `cat missing > f || true` leaves a zero-byte `f` that every downstream `[ -f ]` then trusts.
  for f in "${cell}.json" "${cell}.subject.json"; do
    if kubectl exec -n kube-system "$hf" -- cat "/out/${f}" >"$OUT/${f}.tmp" 2>/dev/null && [ -s "$OUT/${f}.tmp" ]; then
      mv "$OUT/${f}.tmp" "$OUT/${f}"
    else
      rm -f "$OUT/${f}.tmp" "$OUT/${f}"
    fi
  done
  verify_cell "$cell" "$runtime" "$cpu" "$idle"
}

render() { # template + substitutions on stdin -> stdout
  sed -e "s|__CELL__|${CELL}|g" -e "s|__RUNTIME__|${RC}|g" -e "s|__NODE_CPU__|${CPU}|g" \
      -e "s|__PROBE__|${PROBE}|g" -e "s|__IDLE__|${IDLE}|g" -e "s|__IDLE_ARG__|${IDLE_ARG}|g" \
      -e "s|__PROBE_ARGS__|${PROBE_ARGS}|g" -e "s|__RATES__|${RATES}|g" \
      -e "s|__IMAGE__|${IMAGE}|g" -e "s|__LOG_CAPACITY__|${LOG_CAPACITY}|g" "$1"
}

failed=()
for RUNTIME in runc gvisor; do
  RC=""; [ "$RUNTIME" = "gvisor" ] && RC="runtimeClassName: gvisor"
  for CPU in 2 1 0.5; do

    # ---- session: the ONLY two-container cell, and the CLEAN instrument -----------------------------
    # M1: the quota is on `conclave-node` ALONE; the busy-spinning driver sits in its own generous cgroup and
    # therefore cannot throttle the subject. This is the PRIMARY D13 instrument and carries hypothesis (b)'s
    # clean syscall-bound evidence. `--idle` is varied because a cell that cannot vary it cannot test D13 at
    # all — hypothesis (c) would be silently untestable WHILE APPEARING COVERED.
    for IDLE in spin backoff; do
      # P0-1: `set -u` + render()'s unconditional ${IDLE_ARG}/${PROBE_ARGS} expansion killed the script on
      # cell #1. pod-session.yaml has no such placeholders, but the EXPANSION still happens. Set them empty.
      PROBE=session; CELL="${RUNTIME}-cpu${CPU}-session-${IDLE}"
      IDLE_ARG=""; PROBE_ARGS=""
      echo "=== ${CELL} (2-container: quota on conclave-node ONLY) ==="
      render "$HERE/pod-session.yaml" >"$OUT/${CELL}.pod.yaml"
      run_pod "$CELL" "$OUT/${CELL}.pod.yaml" "$RUNTIME" "$CPU" "$IDLE" || failed+=("$CELL")
    done

    # ---- cadence: DEBT-7's cycle_cost. Its OWN cell, and CLEAN (no pacer => nothing competes) --------
    # Depends only on (runtime, cpu, idle) — NOT on the probe — so it is 12 cells, not 60. Piggybacking it in
    # another cell's container would both waste 48 runs AND time the duty loop in a cgroup that just ran a
    # sweep. This is the number DEBT-7's entire ~1.63x margin rests on; it gets a cgroup of its own.
    for IDLE in spin backoff; do
      PROBE=cadence; CELL="${RUNTIME}-cpu${CPU}-cadence-${IDLE}"
      IDLE_ARG="--idle ${IDLE}"; PROBE_ARGS="--duration ${CADENCE_SECS}"
      echo "=== ${CELL} (1-container, CLEAN: no pacer) ==="
      render "$HERE/pod-single.yaml" >"$OUT/${CELL}.pod.yaml"
      run_pod "$CELL" "$OUT/${CELL}.pod.yaml" "$RUNTIME" "$CPU" "$IDLE" || failed+=("$CELL")
    done

    # ---- log: the ZERO-SYSCALL control for hypothesis (b), idle varied. DISCLOSED single-container. ---
    # If `log` inflates under gVisor too, the cost is Sentry/Go-runtime, NOT the netstack => (b) as stated is
    # REFUTED. Single-container, so the pacer shares this cgroup: a DISCLOSED delta cell, not the primary.
    for IDLE in spin backoff; do
      PROBE=log; CELL="${RUNTIME}-cpu${CPU}-log-${IDLE}"
      IDLE_ARG="--idle ${IDLE}"; PROBE_ARGS="--rates ${RATES} --n ${SAMPLES}"
      echo "=== ${CELL} (1-container, DISCLOSED: pacer shares this cgroup) ==="
      render "$HERE/pod-single.yaml" >"$OUT/${CELL}.pod.yaml"
      run_pod "$CELL" "$OUT/${CELL}.pod.yaml" "$RUNTIME" "$CPU" "$IDLE" || failed+=("$CELL")
    done

    # ---- ring / framed / tcp: no duty loop => no `--idle` to vary (it would be 2x the cells for one) ---
    # LABEL NOTE (corrected — an earlier draft passed `spin` here and was WRONG):
    # `--label-idle` USED to drive the naive-cell trap, so "does this cgroup busy-spin?" was the question and
    # `spin` was arguably honest. **That is no longer true.** `--label-expect-throttle <yes|no|open>` now carries
    # EVERY throttle semantic, so `--label-idle` is pure DESCRIPTIVE PROVENANCE: it names **the NODE's duty-loop
    # strategy** in the published record.
    # These probes have **NO NODE and NO DUTY LOOP.** The thing that spins is the harness PACER — a different
    # subject entirely. Labelling them `spin` would ASSERT A DUTY LOOP BUSY-SPUN WHERE NONE EXISTS: a false
    # label on 18 of 54 cells, contradicted by the measurement — the exact class of thing this gate exists to
    # refuse. `none` is the only accurate value.
    # `--label-expect-throttle` stays `yes` under a tight quota, and correctly so: the PACER does spin the
    # cgroup, so the quota MUST bite and the naive-cell trap applies in full. The throttle expectation is about
    # WHAT BURNS CPU IN THE CGROUP; the idle label is about WHAT THE NODE DOES. They are different questions,
    # and separating them is what made `none` necessary rather than speculative.
    for PROBE in ring framed tcp; do
      IDLE=none; CELL="${RUNTIME}-cpu${CPU}-${PROBE}"
      IDLE_ARG=""; PROBE_ARGS="--rates ${RATES} --n ${SAMPLES}"
      [ "$PROBE" = "tcp" ] && PROBE_ARGS="${PROBE_ARGS} --read-timeout 30"
      echo "=== ${CELL} (1-container) ==="
      render "$HERE/pod-single.yaml" >"$OUT/${CELL}.pod.yaml"
      run_pod "$CELL" "$OUT/${CELL}.pod.yaml" "$RUNTIME" "$CPU" "$IDLE" || failed+=("$CELL")
    done

  done
done

echo
echo "==================== L3.C MATRIX COMPLETE ===================="
echo "artifacts: $OUT"
if [ ${#failed[@]} -gt 0 ]; then
  echo
  echo "REFUSED / FAILED cells (${#failed[@]}) — NOT evidence, NOT published:"
  printf '  - %s\n' "${failed[@]}"
  echo
  echo "A refusal is the gate WORKING. Fix the cell or record why it cannot run — do NOT route around it."
fi
echo
echo "NOW DESTROY THE CLUSTER:"
echo "  eksctl delete cluster -f $HERE/cluster.yaml --disable-nodegroup-eviction"
