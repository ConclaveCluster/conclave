#!/usr/bin/env bash
# L3.C — THE SMOKE TEST. **MANDATORY EXIT CRITERION before any matrix run.** (CLAUDE.md rule 3.)
#
# ═══════════════════════════════════════════════════════════════════════════════════════════════════════
# WHY THIS EXISTS. The L3.C review board found ~35 defects in a slice that was `just ci` GREEN with 47
# passing tests. Its meta-finding, reached independently by three seats:
#
#     **NOTHING HAD EVER BEEN RUN THE WAY PRODUCTION RUNS IT.**
#
# The manifests were never executed. The gate's tests hand-built its input. The collector's output was
# hand-built to match. The two halves were tested against each other's MIRROR and never against the SEAM.
# Five separate P0s each zeroed the whole 54-cell run on their own — flags that don't exist, a `set -u`
# crash on cell #1, a collector selector matching nothing, artifacts unreachable from a completed pod, a
# node container that dies before the driver binds.
#
# **ONE INSTANCE-HOUR RUNNING ONE CELL END-TO-END WOULD HAVE CAUGHT ALL OF THEM.** This is that hour.
# ═══════════════════════════════════════════════════════════════════════════════════════════════════════
#
# IT ALSO SETTLES M9 — THE DESIGN FORK THAT DECIDES WHETHER 27 CELLS EXIST.
#
# Three reviewers concluded from the literature that **gVisor cannot enforce per-container CPU limits**:
# runsc supports POD-level limits only and launches every container's processes into the pause container's
# subgroup (gvisor FAQ: *"gVisor cannot currently enforce resource limits between competing processes within
# the same sandbox"*; google/gvisor#190, #8047, #9580 — the last is cgroup-v2+systemd, which is EKS AL2023
# exactly). If true, the two-container M1 fix DOES NOT EXIST under gVisor, and the backoff arms would have
# PUBLISHED SILENTLY WRONG numbers.
#
# **Do not redesign on a literature search.** This settles it on OUR containerd, OUR runsc, OUR kernel:
#   Run ONE gVisor pod, cpu=0.5, spin for 20 s, and read the **HOST's** cpu.stat for that container.
#     * `nr_throttled > 0`  ⇒ the quota BIT. M9 is NOT live here. The two-container design stands.
#     * `nr_throttled == 0` ⇒ **the quota never bound a spinning loop. M9 IS LIVE.** The gVisor session cells
#                             must become TWO PODS (driver pod runc/generous; node pod gVisor/quota'd; connect
#                             by pod IP) — which is also MORE product-faithful (D5's edge is any-pod TCP) and
#                             doubles as the ratified `tcp-pod2pod-rt` cell.
#
# Cost: one c7g.xlarge + one EKS control plane, for as long as this takes. ~$0.25. Destroyed at the end.
set -euo pipefail

HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
CLUSTER="${CLUSTER:-conclave-l3c-smoke}"
REGION="${REGION:-us-east-1}"
IMAGE="${IMAGE:?set IMAGE to the ECR ref}"
OUT="${OUT:-$HERE/smoke-results}"
# P1-4: resolve the gate BEFORE spending a dollar. A missing binary exits 127, the `if` falls through, and the
# script would print "A refusal here is the gate WORKING" — telling the operator a missing binary is the gate.
L3C_VERIFY="${L3C_VERIFY:-$(command -v l3c-verify || echo "$HERE/../../target/release/l3c-verify")}"
[ -x "$L3C_VERIFY" ] || { echo "FATAL: l3c-verify not found (set L3C_VERIFY, or \`cargo build --release\`)"; exit 1; }

mkdir -p "$OUT"

say() { printf '\n\033[1m=== %s\033[0m\n' "$*"; }

# ── 1. A ONE-NODE cluster. Same instance type/AMI/kubelet/containerd as the real matrix — because a smoke
#       test in a different venue tests a different thing.
say "1/6  creating the one-node smoke cluster (c7g.xlarge, AL2023) — ~15 min"
cat >"$OUT/smoke-cluster.yaml" <<EOF
apiVersion: eksctl.io/v1alpha5
kind: ClusterConfig
metadata: { name: ${CLUSTER}, region: ${REGION}, version: "1.31" }
managedNodeGroups:
  - name: measured
    instanceType: c7g.xlarge     # SAME as the frozen D10 ruler. A CPU swap would confound everything.
    amiFamily: AmazonLinux2023
    desiredCapacity: 1
    minSize: 1
    maxSize: 1
    volumeSize: 40
    labels: { conclave/role: measured }
EOF
eksctl create cluster -f "$OUT/smoke-cluster.yaml"

# ── 2. gVisor. If the installer is broken we find out for $0.25, not for the price of the matrix.
say "2/6  installing gVisor (runsc) + the host-facts collector"
kubectl apply -f "$HERE/gvisor-installer.yaml"
kubectl apply -f "$HERE/hostfacts-collector.yaml"
kubectl -n kube-system rollout status ds/gvisor-installer --timeout=10m
kubectl -n kube-system rollout status ds/l3c-hostfacts   --timeout=5m

# The installer restarts containerd. Give the node a moment to settle, then PROVE the handler registered —
# never assume. (`RuntimeClass handler runsc not found` is how this fails if we don't check.)
sleep 20
NODE=$(kubectl get nodes -l conclave/role=measured -o jsonpath='{.items[0].metadata.name}')
HF=$(kubectl get pods -n kube-system -l name=l3c-hostfacts -o jsonpath='{.items[0].metadata.name}')
say "2b/6 VERIFYING containerd actually knows about runsc (the M6 chain rests on this)"
kubectl exec -n kube-system "$HF" -- sh -c \
  '/host/usr/bin/crictl --runtime-endpoint unix:///run/containerd/containerd.sock info' \
  | grep -q runsc && echo "  OK: containerd has the runsc handler" || {
    echo "  !!! runsc handler NOT registered — the gVisor installer did not work. STOP."; exit 1; }

# ── 3. The two cells. Cadence only: no pacer, so it is the CLEAN probe at any quota (M20), and it is the one
#       DEBT-7 actually needs. cpu=0.5, spin ⇒ a single BusySpin duty loop demanding ~1.0 CPU against a 0.5
#       quota. It MUST throttle. If a gVisor cell does not, M9 is live.
run_cell() { # name runtimeclass
  local cell="$1" rc="$2"
  say "3/6  cell ${cell}"
  sed -e "s|__CELL__|${cell}|g" -e "s|__RUNTIME__|${rc}|g" -e "s|__NODE_CPU__|0.5|g" \
      -e "s|__PROBE__|cadence|g" -e "s|__IDLE__|spin|g" -e "s|__IDLE_ARG__|--idle spin|g" \
      -e "s|__PROBE_ARGS__|--duration 20|g" -e "s|__IMAGE__|${IMAGE}|g" \
      -e "s|__LOG_CAPACITY__|67108864|g" -e "s|__RATES__||g" \
      "$HERE/pod-single.yaml" | kubectl apply -f - >/dev/null
  kubectl wait --for=jsonpath='{.status.phase}'=Succeeded "pod/l3c-${cell}" --timeout=10m \
    || { echo "  !!! ${cell} did not Succeed:"; kubectl logs "pod/l3c-${cell}" --all-containers --tail=40; return 1; }
  # P0-6: the artifact is on a hostPath, read via the (always-Running) collector — `kubectl cp` CANNOT reach
  # a completed pod.
  kubectl exec -n kube-system "$HF" -- cat "/out/${cell}.json"      > "$OUT/${cell}.json"
  kubectl exec -n kube-system "$HF" -- cat "/facts/${cell}.json"    > "$OUT/${cell}.hostfacts.json"
}
run_cell smoke-runc   ""
run_cell smoke-gvisor "runtimeClassName: gvisor"

# ── 4. ★ THE M9 VERDICT ★  Read the HOST's throttling counters. A spinning loop under a 0.5 quota MUST
#       throttle. If the gVisor cell shows zero, the quota never bound it.
say "4/6  ★ THE M9 VERDICT ★"
for cell in smoke-runc smoke-gvisor; do
  t=$(jq -r '.cpu_stat_delta.nr_throttled' "$OUT/${cell}.hostfacts.json")
  p=$(jq -r '.cpu_stat_delta.nr_periods'   "$OUT/${cell}.hostfacts.json")
  q=$(jq -r '.cpu_max'                     "$OUT/${cell}.hostfacts.json")
  h=$(jq -r '.runtime_handler'             "$OUT/${cell}.hostfacts.json")
  printf '  %-14s handler=%-22s host cpu.max=%-18s periods=%-5s THROTTLED=%s\n' "$cell" "$h" "$q" "$p" "$t"
done
GT=$(jq -r '.cpu_stat_delta.nr_throttled' "$OUT/smoke-gvisor.hostfacts.json")
echo
if [ "${GT:-0}" -gt 0 ]; then
  echo "  ✅ M9 NOT LIVE: the gVisor quota BIT a spinning loop (${GT} throttled periods)."
  echo "     Per-container limits ARE enforced here. The two-container design STANDS."
else
  echo "  ❌ M9 IS LIVE: a spinning loop under a 0.5-CPU quota was throttled ZERO times."
  echo "     The quota never bound it — per-container limits are NOT enforced under runsc."
  echo "     ⇒ the gVisor session cells MUST become TWO PODS (driver runc/generous, node gVisor/quota'd,"
  echo "       connected by pod IP). That is also more product-faithful and gives us the pod2pod cell."
  echo "     ⇒ AND: the backoff arms would have PUBLISHED SILENTLY WRONG numbers. This is why we tested."
fi

# ── 5. The gate, end to end, on the REAL producer's output. This is the seam that three seats found broken.
say "5/6  the GATE on the real collector output (the seam that was never crossed)"
for cell in smoke-runc smoke-gvisor; do
  sb=runc; [ "$cell" = smoke-gvisor ] && sb=gvisor
  # A spinning loop under a 0.5 quota is a PRESSURE cell: throttling is the EXPECTED result.
  if "$L3C_VERIFY" --cell "$OUT/${cell}.json" --host-facts "$OUT/${cell}.hostfacts.json" \
                --expect-cell "$cell" --label-sandbox "$sb" --label-cpu-limit 0.5 \
                --label-idle spin --label-expect-throttle yes 2>&1 | tee "$OUT/${cell}.verify.txt"; then
    echo "  PUBLISH ${cell}"
  else
    echo "  !!! REFUSED ${cell} — read $OUT/${cell}.verify.txt. A refusal here is the gate WORKING."
  fi
done

# ── 6. Destroy. Ephemeral by contract (D10).
say "6/6  destroying the smoke cluster"
eksctl delete cluster -f "$OUT/smoke-cluster.yaml" --disable-nodegroup-eviction

say "SMOKE COMPLETE — artifacts in $OUT"
echo "The M9 verdict above decides whether the gVisor session cells need the two-pod redesign."
