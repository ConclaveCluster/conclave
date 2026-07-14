#!/usr/bin/env bash
# L3.C — THE SMOKE TEST. **MANDATORY EXIT CRITERION before any matrix run.** (CLAUDE.md rule 3.)
#
# ═══════════════════════════════════════════════════════════════════════════════════════════════════════
# FF5 — THE RECURSION CLOSER. **The smoke is the INSTRUMENT'S OWN GATE.**
#
# The L3.C review board found ~35 defects in a slice that was `just ci` GREEN with 47 passing tests — and then
# ~28 more in the fix for the first 35. Its meta-finding, reached independently by three seats:
#
#     **NOTHING HAD EVER BEEN RUN THE WAY PRODUCTION RUNS IT.**
#
# The manifests were never executed. The gate's tests hand-built its input. The collector's output was
# hand-built to match. The two halves were tested against each other's MIRROR and never against the SEAM.
#
# ★ AND THE PREVIOUS SMOKE — the mandatory exit criterion itself — WAS FAIL-OPEN. ★ It read
# `.cpu_stat_delta.nr_throttled`, a path the schema had renamed; `jq` returned the STRING "null";
# `[ "null" -gt 0 ]` is a bash integer error; **`set -e` DOES NOT FIRE INSIDE AN `if` CONDITION**; the else
# branch ran; and it printed **"❌ M9 IS LIVE"** — the design verdict that 27 cells rest on — MANUFACTURED OUT
# OF A SCHEMA MISMATCH.
#
# So, in this file:
#   * **EVERY evidence read is `jq -e '… // error("ABSENT: …")'`.** A missing path DIES. `absent` != `null`
#     != `0`, and a default is how a hole becomes a finding.
#   * **A VERDICT IS AN ASSERTION, NOT A PRINTOUT.** Every gated check exits non-zero on failure.
#   * **It runs the MATRIX'S OWN CODE on the MATRIX'S OWN CELLS** (it SOURCES `run-matrix.sh` and calls
#     `execute_one`). A smoke with its own copy of the pipeline validates the copy.
#
# WHAT IT PROVES, before a single dollar of matrix time is spent:
#   1. FF2 — THE DIFFERENTIAL CONTROL. The identity probe returns DIFFERENT answers on both arms of a
#      known-different pair, IN THE SAME RUN: runc ⇒ `runc`, gVisor ⇒ `runsc`. (The `comm`-grep probe returned
#      "runc" for BOTH and passed every single-arm fixture ever written for it. gVisor's sentry sets its host
#      `comm` to literally `exe`. No fixture can catch that; this kills it in one second.)
#   2. ALL FOUR GEOMETRIES, end to end: the REAL collector's REAL bytes reach the REAL gate, which must
#      PUBLISH on the honest label and REFUSE THE SAME BYTES MISLABELLED.
#   3. ★ CLAIM 13, MEASURED INSTEAD OF ARGUED ★ — the gVisor sentry's boot CPU. DISCLOSED, NEVER GATED.
#   4. CLAIM 14 — the sentry's PLATFORM, READ from the live sandbox, never asserted from documentation.
#
# It emits `preflight-ok.json` (git SHA + image + image digest + every verdict), and **`run-matrix.sh` REFUSES
# TO START without it**, matching HEAD and $IMAGE.
#
# Cost: one c7g.xlarge + one EKS control plane for ~30 minutes. ~$0.50. Destroyed at the end.
# ═══════════════════════════════════════════════════════════════════════════════════════════════════════
set -euo pipefail

HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"

# FF1 — the positive control is part of the probe (CLAUDE.md rule 8).
. "${HERE}/lib/probe.sh"

CLUSTER="${CLUSTER:-conclave-l3c-smoke}"
REGION="${REGION:-us-east-1}"
OUT="${OUT:-$HERE/smoke-results}"

# A SHORT sweep for the two-pod cells: the smoke proves the PIPELINE, not the tail. DEBT-4's per-rate budget
# (`min(n, max(50k, rate×30))`) still applies, so this is ~50 s of sweep per cell instead of ~2 minutes.
# EXPORTED BEFORE `run-matrix.sh` is sourced — it reads them at source time.
export RATES="${RATES:-5000,10000}"
export SAMPLES="${SAMPLES:-200000}"
export CADENCE_SECS="${CADENCE_SECS:-20}"
export OUT

# ★ THE MATRIX'S OWN CODE. Sourcing gives us `enumerate_executions`, `execute_one`, `render_*` — the exact
# functions the campaign runs. It does NOT run the matrix (`run-matrix.sh` guards `main` on BASH_SOURCE).
. "${HERE}/run-matrix.sh"

require_tool kubectl jq git eksctl sed
IMAGE="${IMAGE:?set IMAGE to the ECR ref}"

mkdir -p "$OUT"
EVIDENCE="$HERE/evidence/smoke-$(git -C "$HERE" rev-parse --short HEAD).md"
VERDICTS="$OUT/verdicts.jsonl"   # one {"name":…,"verdict":"PASS"|"FAIL"} per gated check
FINDINGS="$OUT/findings.jsonl"   # DISCLOSED, NEVER GATED (claim 13, claim 14) — see the warning below
MEASURED="$OUT/measured-demands.jsonl"  # M4: one {"class":…,"demand_mc":N} per cpu:max cadence class measured
: >"$VERDICTS"
: >"$FINDINGS"
: >"$MEASURED"

say() { printf '\n\033[1m=== %s\033[0m\n' "$*"; }

# A GATED verdict. `run-matrix.sh` refuses to start unless every one of these is PASS.
#
# It RECORDS and does not abort, deliberately: a smoke that dies on the first failing geometry tells you about
# ONE defect per cluster, and this cluster costs 15 minutes to create. The assertion is made ONCE, at the end,
# over all of them — the receipt is written as FAILED and `run-matrix.sh` refuses to start. A verdict is still
# an ASSERTION (the script exits non-zero), just not a fail-fast one.
verdict() { # <name> <pass|fail>
    printf '{"name":"%s","verdict":"%s"}\n' "$1" "$(printf '%s' "$2" | tr '[:lower:]' '[:upper:]')" >>"$VERDICTS"
    if [ "$2" != "pass" ]; then
        printf '  !!! VERDICT FAIL: %s\n' "$1" >&2
    else
        printf '  VERDICT PASS: %s\n' "$1"
    fi
}

# ★★ A FINDING IS **NOT** A VERDICT. ★★  (CLAUDE.md rule 6: gate on PHYSICS, never on the HYPOTHESIS.)
# Claim 13 (does the sentry's boot exhaust a 0.5 quota?) is THE EXPERIMENT. If it came back "no" and this file
# GATED on it, the smoke would fail and the campaign would be blocked BY ITS OWN REFUTATION — the single most
# valuable result an experiment can produce, thrown away as a fault. Findings are RECORDED and DISCLOSED.
finding() { # <name> <value>
    printf '{"name":"%s","value":%s}\n' "$1" "$(printf '%s' "$2" | jq -R .)" >>"$FINDINGS"
    printf '  FINDING (disclosed, NOT gated): %-28s %s\n' "$1" "$2"
}

# Append a raw transcript block to the FF3 evidence file: the exact command, its EXIT STATUS, its raw output.
transcript() { # <id> <title> <command…>
    local id="$1" title="$2"
    shift 2
    local output status
    set +e
    output=$("$@" 2>&1)
    status=$?
    set -e
    {
        printf '\n## [E:%s] %s\n\n```\n$ %s\n%s\n```\n**exit %s.**\n' \
            "$id" "$title" "$*" "$output" "$status"
    } >>"$EVIDENCE"
    printf '%s\n' "$output"
    return "$status"
}

# ── 1. A ONE-NODE cluster. Same instance type / AMI / kubelet / containerd as the real matrix — a smoke in a
#       different venue tests a different thing.
say "1/7  creating the one-node smoke cluster (c7g.xlarge, AL2023) — ~15 min"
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
    # NO TAINT, unlike `cluster.yaml`. There the taint keeps coredns off the three MEASURED boxes — it can,
    # because a separate `system` nodegroup exists to hold them. This cluster has ONE node: taint it and
    # coredns has nowhere to go. The cells do not need DNS (every rendezvous is a pod IP, by design — D7: no
    # Service, no DNS), but a cluster whose kube-system is Pending is a cluster fighting its own smoke test.
    # The pods' tolerations are harmless against a node that carries no taint.
EOF
eksctl create cluster -f "$OUT/smoke-cluster.yaml"

{
    printf '# Evidence — the L3.C smoke (FF3 transcripts)\n\n'
    printf '**Venue:** EKS `%s`, %s, one c7g.xlarge / AL2023. Cluster destroyed after the run (D10).\n' \
        "$CLUSTER" "$REGION"
    printf '**git:** `%s`  **image:** `%s`\n\n' "$(git -C "$HERE" rev-parse HEAD)" "$IMAGE"
    printf 'Every block below records THE EXACT COMMAND, ITS EXIT STATUS, and ITS RAW OUTPUT — written BY the\n'
    printf 'probe, at the moment it ran. A claim of ABSENCE carries its positive control. (FF3 / CLAUDE.md rule 8.)\n'
} >"$EVIDENCE"

# ── 2. gVisor + the collector. If either is broken we find out for $0.50, not for the price of the matrix.
say "2/7  installing gVisor (runsc) + the host-facts collector"
# ★ SEQUENCE THE APPLIES (P1-4). ★ The collector reads `runsc --version` once at startup and REFUSES a gVisor
# cell whose `runtime_version` is LookupFailed. The installer's rollout must COMPLETE before the collector is
# applied, or the collector can start before `cp runsc` lands and latch a permanent refusal on this node.
kubectl apply -f "$HERE/gvisor-installer.yaml"
kubectl -n kube-system rollout status ds/gvisor-installer --timeout=10m
render "$HERE/hostfacts-collector.yaml" "IMAGE=$IMAGE" | kubectl apply -f -
kubectl -n kube-system rollout status ds/l3c-hostfacts --timeout=5m

NODE=$(kubectl get nodes -l conclave/role=measured -o jsonpath='{.items[0].metadata.name}')
[ -n "$NODE" ] || probe_die "no measured node"
HF=$(collector_on "$NODE")
[ -n "$HF" ] || probe_die "no l3c-hostfacts pod on $NODE"

# The collector's OWN positive control (FF1) must have passed, or it would not be Running at all — it dies
# before producing one byte if hostPID or the host cgroupfs is missing. PROVE it, do not assume it: a
# collector that somehow started blind would report every cell as having no cgroup.
say "2b/7 the INSTRUMENT authenticates itself (FF1 — the positive control is part of the probe)"
transcript "smoke-01" "the collector's host-authentication preamble, re-run against the live node" \
    kubectl exec -n kube-system "$HF" -- bash /usr/local/lib/l3c/probe.sh authenticate-host /host/sys/fs/cgroup
verdict "instrument_authenticates_host" pass

# The GATE must exist where we will run it. A bare `l3c-verify` that is not there exits 127, the `if` takes the
# else branch, and EVERY cell prints "REFUSED" — a missing binary masquerading as the gate.
kubectl exec -n kube-system "$HF" -- l3c-verify --help >/dev/null
verdict "gate_binary_runnable_on_node" pass

# ── 3. ★ CLAIM 13 — THE SENTRY'S BOOT TAX, MEASURED. ★  DISCLOSED, NEVER GATED.
#
# A pod at cpu=0.5 whose ONLY command is `sleep 30`. It has NO duty loop, so **every CFS period it throttles
# is 100 % SANDBOX BOOT, by construction.** Run it under BOTH runtimes and `E_gvisor − E_runc` IS the sentry's
# boot tax — measured, not argued. This is the experiment the R1 design should have run instead of asserting
# the number: it claimed "the sentry's boot exceeds 50 ms of CPU in a 100 ms period, so every gVisor cell at
# cpu=0.5 throttles at boot" from a literature-shaped argument, and flagged it UNVERIFIED.
#
# It costs ~60 s. It decides HOW LARGE the R1 error was — and D3's window bracketing is required by claim 4
# ALONE (pod creation is not measurement start), whatever this returns.
say "3/7  ★ CLAIM 13: the sentry's BOOT CPU (sleep-only cells, cpu=0.5, both runtimes) ★"
boot_cell() { # <name> <runtime-line>
    local name="$1" rline="$2"
    render "$HERE/pod-single.yaml" \
        "CELL=$name" "RUNTIME_LINE=$rline" "NODE=$NODE" \
        "CPU_REQUEST=0.5" "CPU_LIMIT_LINE=cpu: \"0.5\"" \
        "IMAGE=$IMAGE" "COMMAND=sleep 30" | kubectl apply -f -
    # Poll (P2-9/12): a boot cell that Fails aborts in ~2 s instead of burning the 10-minute timeout.
    [ "$(wait_pod_phase "l3c-${name}" 600 Succeeded)" = "Succeeded" ] \
        || probe_die "the boot cell l3c-${name} did not Succeed — claim 13 cannot be measured"
}
boot_cell bootprobe-runc ""
kubectl delete pod l3c-bootprobe-runc --wait=true
boot_cell bootprobe-gvisor "runtimeClassName: gvisor"
kubectl delete pod l3c-bootprobe-gvisor --wait=true

# ★ THE SCHEMA CONTRACT — READ OFF THE REAL PRODUCER, NOT GUESSED. ★
# `Fact<T>` is **ADJACENTLY TAGGED**: `{"state":"present","value":<T>}` (it must be — an internally-tagged
# newtype variant cannot carry a primitive, and serde refuses `Fact<u32>` at runtime). So the counters live at
# `.pod_cgroup.value.cpu_stat.<c>`, NOT at `.pod_cgroup.cpu_stat.<c>`.
#
# I had it wrong, and executing the real collector against a synthetic host tree is what caught it — which is
# EXACTLY the defect that made the last smoke print a fabricated M9 verdict (a jq path the schema had renamed).
# Every read below is `jq -e … // error(…)`: a moved path DIES LOUDLY and never returns a default, because a
# default is how a hole becomes a finding. `absent` != `null` != `0` — and a real `0` is a VALUE here (jq's
# `//` only fires on null/false), which is what lets an honest unthrottled control still publish.
# ★ READ THE 20 Hz SERIES, NOT A LIFETIME COUNTER (P1-6). ★ A lifetime counter cannot say WHEN the pod
# throttled. The sleep-30 cell burns boot PLUS ~30 s of steady-state sentry/gofer background CPU, so we bracket
# the counter's delta over TWO spans SEPARATELY, from the first PRESENT sample:
#   * BOOT      = [t0 .. t0 + BOOT_WINDOW_SECS]   — the one-time sandbox-boot tax.
#   * STEADY    = [t0 + BOOT_WINDOW_SECS .. end]  — the CONTINUOUS sentry/gofer tax while the pod merely sleeps.
# If STEADY throttling is > 0 the sentry throttles a 0.5 quota AFTER boot too — and that is INSIDE every gVisor
# cell's measurement window, where D3's bracketing does NOT remove it. That is a BIGGER finding than claim 13,
# and it is DISCLOSED plainly, never gated (gating claim 13 would delete the refutation — CLAUDE.md rule 6).
BOOT_WINDOW_SECS="${BOOT_WINDOW_SECS:-2}"
boot_series() { # <cell> <counter> -> {"boot":N,"steady":N,"end":N}: the counter's delta over each span
    kubectl exec -n kube-system "$HF" -- cat "/facts/${1}.jsonl" \
        | jq -e -c -s --arg c "$2" --argjson boot "$BOOT_WINDOW_SECS" '
             map(select(.pod_cgroup.state == "present"))
             | if length < 2 then error("ABSENT: <2 PRESENT pod-cgroup samples for \($c) — cannot bracket boot vs steady-state (the collector never saw this pod, or its slice was never found)") else . end
             | (.[0].sampled_at_unix_ns) as $ns0
             | (.[0].pod_cgroup.value.cpu_stat[$c] // error("ABSENT: .pod_cgroup.value.cpu_stat.\($c)")) as $v0
             | ([ .[] | select((.sampled_at_unix_ns - $ns0) >= ($boot * 1000000000)) ][0] // .[-1]) as $sb
             | {boot: ($sb.pod_cgroup.value.cpu_stat[$c] - $v0),
                steady: (.[-1].pod_cgroup.value.cpu_stat[$c] - $sb.pod_cgroup.value.cpu_stat[$c]),
                end: (.[-1].pod_cgroup.value.cpu_stat[$c] - $v0)}'
}
span_of() { printf '%s' "$1" | jq -e ".$2"; }  # extract a numeric span from a boot_series object

RUNC_THR=$(boot_series bootprobe-runc nr_throttled)
GVISOR_THR=$(boot_series bootprobe-gvisor nr_throttled)
RUNC_USE=$(boot_series bootprobe-runc usage_usec)
GVISOR_USE=$(boot_series bootprobe-gvisor usage_usec)

RUNC_BOOT_THR=$(span_of "$RUNC_THR" boot)
RUNC_END_THR=$(span_of "$RUNC_THR" end)
GVISOR_BOOT_THR=$(span_of "$GVISOR_THR" boot)
GVISOR_STEADY_THR=$(span_of "$GVISOR_THR" steady)
GVISOR_END_THR=$(span_of "$GVISOR_THR" end)
RUNC_END_USE=$(span_of "$RUNC_USE" end)
GVISOR_END_USE=$(span_of "$GVISOR_USE" end)
BOOT_TAX_USEC=$((GVISOR_END_USE - RUNC_END_USE))

{
    printf '\n## [E:smoke-02] ★ CLAIM 13 — the gVisor sentry'"'"'s CPU, measured BY PHASE ★\n\n'
    printf 'A pod at cpu=0.5 whose only command is `sleep 30`. NO duty loop ⇒ every throttled CFS period is\n'
    printf '100%% sandbox overhead, BY CONSTRUCTION. Read from the HOST'"'"'s pod-slice SERIES (20 Hz), bracketed\n'
    printf 'into a BOOT span (first %s s) and a STEADY span (the rest of the pod'"'"'s life).\n\n' "$BOOT_WINDOW_SECS"
    printf '| arm | throttled@boot | throttled@steady | throttled@end | usage_usec@end (E) |\n|---|---|---|---|---|\n'
    printf '| runc | %s | — | %s | %s |\n' "$RUNC_BOOT_THR" "$RUNC_END_THR" "$RUNC_END_USE"
    printf '| gVisor | %s | %s | %s | %s |\n\n' "$GVISOR_BOOT_THR" "$GVISOR_STEADY_THR" "$GVISOR_END_THR" "$GVISOR_END_USE"
    printf '**E_gvisor − E_runc = %s µs of CPU** — the sentry'"'"'s total tax over the pod'"'"'s life.\n' "$BOOT_TAX_USEC"
    printf 'The STEADY column is the one that matters: throttling there is INSIDE every gVisor cell'"'"'s window and\n'
    printf 'D3 does NOT remove it.\n'
} >>"$EVIDENCE"

if [ "$GVISOR_STEADY_THR" -gt 0 ]; then
    finding "claim13_sentry_throttle_is_steady_state" "★ BIGGER THAN CLAIM 13 ★ gVisor throttled ${GVISOR_STEADY_THR} periods AFTER boot (boot: ${GVISOR_BOOT_THR}). STEADY-STATE sentry/gofer CPU is INSIDE every gVisor cell's measurement window, and D3 does NOT remove it — a per-cell confound to disclose, not a boot artifact bracketing removes."
elif [ "$GVISOR_BOOT_THR" -gt 0 ]; then
    finding "claim13_sentry_boot" "CONFIRMED (boot-only): gVisor throttled ${GVISOR_BOOT_THR} periods during boot and 0 after (runc boot: ${RUNC_BOOT_THR}). D3's window bracketing starts AFTER boot, so it removes this — mandatory, not merely prudent."
else
    finding "claim13_sentry_boot" "REFUTED: gVisor did NOT throttle a 0.5 quota at boot OR steady-state (runc boot: ${RUNC_BOOT_THR}). R1's magnitude was overstated; D3 is still forced by claim 4 alone (pod creation is not measurement start)."
fi
finding "claim13_gvisor_throttle_boot_periods" "$GVISOR_BOOT_THR"
finding "claim13_gvisor_throttle_steadystate_periods" "$GVISOR_STEADY_THR"
finding "claim13_boot_tax_usec" "$BOOT_TAX_USEC"

# ── 4. ★ FF2 — THE DIFFERENTIAL CONTROL. ★  GATED: this one is MECHANISM, not hypothesis.
#
# A probe that ASSIGNS A LABEL is trusted only if, in the same run, it returns DIFFERENT answers on both arms
# of a known-different pair. The `comm`-grep probe returned "runc" for BOTH arms — gVisor's sentry sets its
# host `comm` to literally `exe` — and it passed every single-arm fixture ever written for it.
say "4/7  ★ FF2: does the identity probe DISCRIMINATE the two runtimes, in the same run? ★"
identity_of() { # <cell> -> the collector's sandbox verdict, from the HOST kernel's /proc/<pid>/exe
    kubectl exec -n kube-system "$HF" -- cat "/facts/${1}.jsonl" \
        | jq -e -r -s 'if length == 0 then error("ABSENT: no samples — the collector never saw this pod") else . end
             | last | .sandbox // error("ABSENT: .sandbox")'
}
ID_RUNC=$(identity_of bootprobe-runc)
ID_GVISOR=$(identity_of bootprobe-gvisor)
printf '  runc pod   ⇒ sandbox=%s\n  gVisor pod ⇒ sandbox=%s\n' "$ID_RUNC" "$ID_GVISOR"
{
    printf '\n## [E:smoke-03] ★ FF2 — THE DIFFERENTIAL CONTROL for the sandbox-identity probe ★\n\n'
    printf 'Same probe, same run, both arms of a known-different pair:\n\n'
    printf '| pod | collector'"'"'s `sandbox` (from the host kernel'"'"'s /proc/<pid>/exe) |\n|---|---|\n'
    printf '| l3c-bootprobe-runc | `%s` |\n| l3c-bootprobe-gvisor | `%s` |\n\n' "$ID_RUNC" "$ID_GVISOR"
    printf 'A probe that answers the same on both arms DISCRIMINATES NOTHING — and the `comm` probe answered\n'
    printf '`runc` for both.\n'
} >>"$EVIDENCE"
if [ "$ID_RUNC" = "runc" ] && [ "$ID_GVISOR" = "runsc" ]; then
    verdict "ff2_identity_discriminates" pass
else
    verdict "ff2_identity_discriminates" fail
fi

# ── 4b. CLAIM 14 — the sentry's PLATFORM, READ from the live sandbox. DISCLOSED, NEVER GATED.
# The installer used to ASSERT "Graviton has no nested virt ⇒ runsc uses systrap" from documentation and call
# it "a fact to record". Nothing read it. Here it is read — and if the collector does not record it, the
# transcript says SO, in those words, instead of a default silently standing in for a measurement.
# The three states are THREE DIFFERENT FACTS and are recorded as such: `present` ⇒ the value the sentry's own
# cmdline carried (e.g. `systrap`, or the literal `unspecified` when runsc took its default and named no
# `--platform` flag); `absent-by-construction` ⇒ this pod is not sandboxed at all (the runc arm); and
# `lookup-failed` ⇒ THE COLLECTOR could not read it, which is not the same thing and must never look like one.
platform_of() { # <cell>
    kubectl exec -n kube-system "$HF" -- cat "/facts/${1}.jsonl" \
        | jq -e -r -s 'last | .sandbox_platform // error("ABSENT: .sandbox_platform")
             | if .state == "present" then .value else "\(.state): \(.value.why // .value.detail)" end'
}
PLATFORM=$(platform_of bootprobe-gvisor)
PLATFORM_RUNC=$(platform_of bootprobe-runc)
finding "claim14_sandbox_platform" "$PLATFORM"
finding "claim14_sandbox_platform_runc_arm" "$PLATFORM_RUNC"
{
    printf '\n## [E:smoke-04] CLAIM 14 — the sentry'"'"'s platform, READ (never asserted)\n\n'
    printf '| arm | `sandbox_platform` (from the host kernel'"'"'s /proc/<pid>/cmdline) |\n|---|---|\n'
    printf '| gVisor | `%s` |\n' "$PLATFORM"
    printf '| runc (differential arm) | `%s` |\n\n' "$PLATFORM_RUNC"
    printf 'DISCLOSED, NEVER GATED: no cell is refused on its platform. The point is only that this value came\n'
    printf 'from the LIVE SANDBOX, not from a manual. The installer used to ASSERT "Graviton has no nested virt\n'
    printf '⇒ runsc uses systrap" and call it "a fact to record" — and NOTHING READ IT. A provenance field\n'
    printf 'asserted from documentation is a fabricated provenance field (D3).\n'
} >>"$EVIDENCE"

# ── 5. ★ THE FOUR GEOMETRIES, END TO END, THROUGH THE MATRIX'S OWN CODE. ★
#
# `execute_one` is the campaign's function, called on REAL cells from THE RATIFIED MATRIX (replica 1, run 1).
# It renders the real manifests, runs the real pods, fetches the real bytes, and runs the REAL GATE on the
# node. If it publishes, the entire chain works. This is the seam three review seats found broken.
say "5/7  the FOUR GEOMETRIES, end to end (the seam that was never crossed)"
cell_json() { # <cell-name> -> that cell's replica-1, run-1 execution
    enumerate_executions | jq -e -c --arg cell "$1" \
        'select(.cell == $cell and .replica == 1 and .run == 1)' \
        | jq -e -s 'if length != 1 then error("ABSENT: \(length) matches — the smoke cell must be IN the ratified matrix") else .[0] end'
}
# ★ SMOKE_CELLS IS DERIVED FROM A COVERAGE RULE, NOT HAND-PICKED (P1-5). ★
# The last smoke was a hand-written list of two geometries × two runtimes, all cpu=0.5/Guaranteed — a coverage
# CLAIM that never exercised Burstable (`cpu: max`, the P0-1 finder path), the single-pod session template, or
# the inverted-role `tcp-pod2pod` geometry, and every P0/P1 hid in the omitted tuples (RC7, in the file written
# to close RC7). So the list below is ONE cell per distinct `(geometry, pod-template, QoS-class, runtime)`
# tuple present in `matrix.json`, and `bench/tests/l3c_smoke_coverage.rs` asserts it covers EVERY such tuple —
# a deficient list fails `just test`, offline, before a dollar is spent. 14 tuples ⇒ 14 cells.
SMOKE_CELLS="\
runc-cpumax-cadence-spin \
runc-cpu05-cadence-spin \
runc-cpumax-tcp-pod2pod \
runc-cpu05-tcp-pod2pod \
runc-cpumax-session2pod-spin \
runc-cpu05-session2pod-spin \
runc-cpumax-session1pod-spin \
runc-cpu05-session1pod-spin \
gvisor-cpumax-cadence-spin \
gvisor-cpu05-cadence-spin \
gvisor-cpumax-tcp-pod2pod \
gvisor-cpu05-tcp-pod2pod \
gvisor-cpumax-session2pod-spin \
gvisor-cpu05-session2pod-spin"

# M4: the measured pod-slice demand (usage_usec/wall) of a cpu:max cadence cell — millicores over its PRESENT
# sample series. This is the term FIND-2-8 says D9's demand model omits (a gVisor slice includes the sentry).
measured_demand_mc() { # <key> -> integer millicores
    kubectl exec -n kube-system "$HF" -- cat "/facts/${1}.jsonl" \
        | jq -e -s '
             map(select(.pod_cgroup.state == "present"))
             | if length < 2 then error("ABSENT: <2 PRESENT samples — cannot measure demand") else . end
             | (.[-1].pod_cgroup.value.cpu_stat.usage_usec - .[0].pod_cgroup.value.cpu_stat.usage_usec) as $du
             | (.[-1].sampled_at_unix_ns - .[0].sampled_at_unix_ns) as $dt_ns
             | if $dt_ns <= 0 then error("ZERO-WALL: the sampled series spans no time") else . end
             | (($du * 1000000) / $dt_ns) | floor'
}

for cell in $SMOKE_CELLS; do
    exec_json=$(cell_json "$cell")
    key=$(execution_key "$exec_json")
    cpu=$(printf '%s' "$exec_json" | jq -r '.cpu')
    probe=$(printf '%s' "$exec_json" | jq -r '.probe')
    geometry=$(printf '%s' "$exec_json" | jq -r '.geometry')
    honest_runtime=$(printf '%s' "$exec_json" | jq -r '.runtime')
    say "5/7  cell ${key}"
    published=0
    if execute_one "$exec_json" "$NODE"; then
        verdict "publish_${cell}" pass
        published=1
    else
        verdict "publish_${cell}" fail
    fi

    # M4: DEMAND IS A MEASURED FACT (closes FIND-2-8). For a cpu:max cadence cell, record the pod-slice's
    # measured demand of its (runtime, probe, geometry) class. `run-matrix.sh` REFUSES to start if any ratified
    # `demand_millicores` is >20% below its class's measured demand — the sentry tax made a gating fact.
    if [ "$published" -eq 1 ] && [ "$cpu" = "max" ] && [ "$probe" = "cadence" ]; then
        dmc=$(measured_demand_mc "$key")
        class="${honest_runtime}|${probe}|${geometry}"
        printf '{"class":"%s","demand_mc":%s}\n' "$class" "$dmc" >>"$MEASURED"
        finding "measured_demand_${cell}" "${dmc} mc (class ${class}) — declared $(printf '%s' "$exec_json" | jq -r '.demand_millicores') mc"
    fi

    # ★ AND THE SAME BYTES, MISLABELLED, MUST BE REFUSED. ★
    #
    # Not a different document — THE SAME FILES, THE SAME POD UID, and the SAME honest instrument/subject facts,
    # with **EXACTLY ONE THING CHANGED**: the sandbox label. Everything else stays honest, and that is not a
    # detail — it is the whole test. If the mislabelled arm dropped a flag the honest arm carried (a wrong UID,
    # a missing `--subject-facts`/`--instrument-facts`), the gate would refuse it for THAT instead of the
    # sandbox, this check would pass, and we would have "proved" a sandbox check that does not exist. WRITE THE
    # RATIO: a refusal is only evidence about the term you actually varied.
    lie=$([ "$honest_runtime" = "runc" ] && printf 'gvisor' || printf 'runc')
    honest_uid=$(cat "$OUT/${key}.pod-uid")
    mislabel_extra=()
    if [ "$probe" = "session" ] &&
        kubectl exec -n kube-system "$HF" -- test -s "/out/${key}.subject.json"; then
        mislabel_extra+=(--subject-facts "/out/${key}.subject.json")
    fi
    if [ "$geometry" = "two-pod" ]; then
        mislabel_extra+=(--instrument-facts "/facts/${key}-peer.jsonl")
    fi
    if kubectl exec -n kube-system "$HF" -- l3c-verify \
        --cell "/out/${key}.json" --host-facts "/facts/${key}.jsonl" \
        --window-marks /out --expect-cell "$key" \
        --expect-pod-uid "$honest_uid" \
        --label-sandbox "$lie" \
        --label-cpu-limit "$cpu" \
        --label-idle "$(printf '%s' "$exec_json" | jq -r '.idle')" \
        --label-expect-throttle "$(printf '%s' "$exec_json" | jq -r '.expect_throttle')" \
        ${mislabel_extra[@]+"${mislabel_extra[@]}"} \
        >"$OUT/${key}.mislabelled.txt" 2>&1; then
        printf '  !!! THE GATE PUBLISHED A MISLABELLED CELL (a %s cell claimed as %s, same bytes, same UID).\n' \
            "$honest_runtime" "$lie" >&2
        printf '      See %s — this is the M18 defect, live.\n' "$OUT/${key}.mislabelled.txt" >&2
        verdict "refuse_mislabelled_${cell}" fail
    else
        verdict "refuse_mislabelled_${cell}" pass
    fi
done

# ── 6. THE RECEIPT. `run-matrix.sh` refuses to start without it, matching the IMAGE DIGEST (not the mutable
#      tag, and NOT HEAD — the "COMMIT the evidence" step below moves HEAD, so a HEAD-equality gate would
#      deadlock. The digest is the immutable binding; see run-matrix.sh's `require_preflight`, P2-8).
say "6/7  PREFLIGHT-OK"
IMAGE_DIGEST=$(kubectl get pods -n kube-system -l name=l3c-hostfacts \
    -o jsonpath='{.items[0].status.containerStatuses[0].imageID}')
# `preflight` is DERIVED from the verdicts, never asserted: a receipt that says OK while carrying a FAIL is a
# lie the next reader would trust. (The FINDINGS are NOT consulted — gating on claim 13 would delete the
# refutation, which is the single most valuable result this campaign can produce. CLAUDE.md rule 6.)
# `measured_demand` (M4) IS carried and IS gated by run-matrix.sh: it is PHYSICS (a measured pod-slice demand),
# not a hypothesis, so a matrix cell that under-declares its class's demand by >20% refuses to launch.
jq -n \
    --arg git "$(git -C "$HERE" rev-parse HEAD)" \
    --arg image "$IMAGE" \
    --arg digest "$IMAGE_DIGEST" \
    --slurpfile verdicts "$VERDICTS" \
    --slurpfile findings "$FINDINGS" \
    --slurpfile measured "$MEASURED" \
    '($verdicts | map({(.name): .verdict}) | add) as $v
     | {preflight: (if ($v | to_entries | all(.value == "PASS")) then "OK" else "FAILED" end),
        git: $git, image: $image, image_digest: $digest,
        verdicts: $v,
        findings: ($findings | map({(.name): .value}) | add),
        measured_demand: (($measured | map({(.class): .demand_mc}) | add) // {})}' >"$OUT/preflight-ok.json"

jq -e '.preflight == "OK"' "$OUT/preflight-ok.json" >/dev/null \
    || probe_die "a gated verdict FAILED — the receipt says preflight=FAILED and \`run-matrix.sh\` will REFUSE
  TO START, which is correct. Read $OUT/preflight-ok.json and $OUT/*.verify.txt.
  (The cluster is NOT destroyed: the evidence is on it. Destroy it yourself when you are done:
     eksctl delete cluster -f $OUT/smoke-cluster.yaml --disable-nodegroup-eviction)"

printf '\nPREFLIGHT-OK  git=%s  image=%s\n' "$(git -C "$HERE" rev-parse HEAD)" "$IMAGE"
jq -r '.verdicts | to_entries[] | "  \(.value)  \(.key)"' "$OUT/preflight-ok.json"
printf '\nFINDINGS (disclosed, NOT gated):\n'
jq -r '.findings | to_entries[] | "  \(.key): \(.value)"' "$OUT/preflight-ok.json"
printf '\nFF3 evidence transcript written to: %s\n' "$EVIDENCE"

# ── 7. Destroy. Ephemeral by contract (D10).
say "7/7  destroying the smoke cluster"
eksctl delete cluster -f "$OUT/smoke-cluster.yaml" --disable-nodegroup-eviction

say "SMOKE COMPLETE — artifacts in $OUT"
printf 'COMMIT %s (FF3: a fact enters the repo as probe + transcript + positive control).\n' "$EVIDENCE"
