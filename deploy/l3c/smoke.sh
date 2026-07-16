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
# The idle-axis verdicts' `windowed_field` — the ONE definition, shared with the hazard test (no mirror).
. "${HERE}/lib/smoke-verdicts.sh"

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
# SEC-7: the SAME guard `run-matrix.sh` applies — `$IMAGE` is substituted into every manifest by `render()`'s
# `sed s|__IMAGE__|…|`, so a `|`/`&`/`\` would break the replacement. The `@` in the `tag@digest` ref is fine.
case "$IMAGE" in
*[\|\&\\]*) probe_die "IMAGE contains one of \`| & \\\` — it is substituted into every manifest via a
  \`sed s|__IMAGE__|\$IMAGE|\` and those characters would break the replacement." ;;
esac

mkdir -p "$OUT"
EVIDENCE="$HERE/evidence/smoke-$(git -C "$HERE" rev-parse --short HEAD).md"
VERDICTS="$OUT/verdicts.jsonl"   # one {"name":…,"verdict":"PASS"|"FAIL"} per gated check
FINDINGS="$OUT/findings.jsonl"   # DISCLOSED, NEVER GATED (claim 13, claim 14) — see the warning below
MEASURED="$OUT/measured-demands.jsonl"  # M4: one {"class":…,"demand_mc":N} per cpu:max cadence class measured
CEILINGS="$OUT/measured-ceilings.jsonl" # bucket 2: one {"class":…,"ceiling":N} per quota'd sweep class, keyed by
                                        # IDLE (spin & backoff separate); ceiling = ACHIEVED-AT-INVALID (max
                                        # achieved over RUN INVALID), else highest-sustained as a disclosed lower bound
: >"$VERDICTS"
: >"$FINDINGS"
: >"$MEASURED"
: >"$CEILINGS"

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
# to close RC7). So the list below is ONE cell per distinct COVERAGE TUPLE present in `matrix.json`, and
# `bench/tests/l3c_smoke_coverage.rs` asserts it covers EVERY such tuple — a deficient list fails `just test`,
# offline, before a dollar is spent.
#
# ★ FIND-4.7-2: the tuple now CARRIES THE `--idle` AXIS — `(geometry, pod-template, QoS-class, runtime, idle)`.
# The old tuple was BLIND to `idle`, the very axis D16 exists to measure: the smoke exercised ZERO backoff
# cells, so the D13 PARKED-LOOP arm (`--idle backoff`: the node `thread::sleep`s ~50 µs and is NOT woken by an
# arriving frame) first ran on the PAID cluster. The harness pacer does a BLOCKING round-trip on one thread, so
# the lowest offered rate is a HARD RTT CEILING (5000 ops/s = a 200 µs budget); a parked node behind gVisor's
# userspace netstack can blow it, making every rate Unsustainable ⇒ an EMPTY curve ⇒ `valid:false` ⇒ the gate
# REFUSES ⇒ the cell publishes NOTHING — found ~5 h and one cluster in. Carrying `idle` forces one smoke cell
# per distinct idle behaviour, so every backoff (and every `none`) tuple is crossed offline. 23 tuples ⇒ 23
# cells. The nine added below its predecessor are the tcp/`none` and the backoff cells the old tuple folded
# away; `gvisor-cpu05-session2pod-backoff` is the WORST case (tight quota + sentry netstack + parked node) and
# is asserted BY NAME in the oracle.
SMOKE_CELLS="\
runc-cpumax-cadence-spin \
runc-cpu05-cadence-spin \
runc-cpu05-cadence-backoff \
runc-cpumax-tcp \
runc-cpu05-tcp \
runc-cpumax-tcp-pod2pod \
runc-cpu05-tcp-pod2pod \
runc-cpumax-session2pod-spin \
runc-cpu05-session2pod-spin \
runc-cpu05-session2pod-backoff \
runc-cpumax-session1pod-spin \
runc-cpu05-session1pod-spin \
runc-cpu1-session1pod-backoff \
gvisor-cpumax-cadence-spin \
gvisor-cpu05-cadence-spin \
gvisor-cpu05-cadence-backoff \
gvisor-cpumax-tcp \
gvisor-cpu05-tcp \
gvisor-cpumax-tcp-pod2pod \
gvisor-cpu05-tcp-pod2pod \
gvisor-cpumax-session2pod-spin \
gvisor-cpu05-session2pod-spin \
gvisor-cpu05-session2pod-backoff"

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
    idle=$(printf '%s' "$exec_json" | jq -r '.idle')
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

    # ★ BUCKET 2: RECORD THE MEASURED CEILING ★ — for a quota'd SWEEP cell, its class's throughput ceiling C,
    # keyed (runtime|probe|geometry|cpu|IDLE). `run-matrix.sh`'s ceiling tooth REFUSES a ratified grid whose
    # LOWEST anchor exceeds ½C (the M2 empty-curve defect).
    # ★ SEMANTICS = ACHIEVED-AT-INVALID (design § THE gVISOR DEEP-PARK CEILING, fix 2 — the impl had drifted to
    #   highest-SUSTAINED-anchor, which is GRID-QUANTIZED and cannot express the ½ rule: it reported 250 where
    #   the spin's true achieved-at-invalid ceiling was ~558). C = MAX(`achieved_ops_per_sec` over the cell's
    #   RUN INVALID records — the highest rate the class actually pushed before shedding); ELSE (nothing went
    #   invalid ⇒ the class sustained its WHOLE grid) the highest SUSTAINED offered rate as an honest DISCLOSED
    #   LOWER BOUND. `achieved_ops_per_sec=` appears ONLY on `Unsustainable` lines (RUN VALID carries
    #   offered/percentiles, never achieved).
    # ★ THE IDLE AXIS (fix 1): spin and backoff record SEPARATE ceilings — a parked node's deep-park serial
    #   ceiling (~1/park_max ≈ 1071) is a DIFFERENT physical quantity from a spin cell's CPU-bound ceiling, and
    #   lumping them (the old idle-blind key + the backoff exclusion) made the spin ceiling falsely gate the
    #   backoff cell. Backoff is NO LONGER excluded — the tooth gates `2×min ≤ C` (a MECHANISM: does the LOW
    #   anchor produce a point?), NEVER the higher rates (how much a parked node sheds at higher offered rate is
    #   D13's DISCLOSED question — the high anchors are still swept and disclosed, rule 6).
    if [ "$cpu" != "max" ] && [ "$probe" != "cadence" ]; then
        class="${honest_runtime}|${probe}|${geometry}|${cpu}|${idle}"
        # ★ NON-ABORTING extraction (NOTE-2) ★ — every read runs INSIDE an `if`/`&&` condition, where `set -e`
        # (a `grep` no-match, a `jq` parse error) does NOT fire. A cell with no `achieved_ops_per_sec=` line AND
        # no readable artifact simply records NO ceiling (the empty string skips the write below); the cell's own
        # `publish_<cell>` verdict already carries the failure. A top-level `$( … )` would trip pipefail + ABORT.
        ceiling=""
        # The cell's floor STDOUT: `.floor.log` (PUBLISHED — RUN VALID + RUN INVALID) or `.failed.log`
        # (empty-curve — all RUN INVALID). ACHIEVED-AT-INVALID = the MAX `achieved_ops_per_sec` over its
        # `Unsustainable` lines.
        clog=""
        [ -f "$OUT/${key}.floor.log" ] && clog="$OUT/${key}.floor.log"
        [ -z "$clog" ] && [ -f "$OUT/${key}.failed.log" ] && clog="$OUT/${key}.failed.log"
        if [ -n "$clog" ] &&
            ai=$(grep -oE 'achieved_ops_per_sec=[0-9]+' "$clog" | sed 's/.*=//' | sort -n | tail -1) &&
            [ -n "$ai" ]; then
            ceiling="$ai"
        fi
        # FALLBACK (no RUN INVALID ⇒ the whole grid sustained): the highest SUSTAINED offered rate as a
        # DISCLOSED lower bound. `// empty` ⇒ "" if the field is absent; jq in the `&&` condition cannot abort.
        if [ -z "$ceiling" ] && [ "$published" -eq 1 ] && [ -s "$OUT/${key}.json" ] &&
            mt=$(jq -r '.max_throughput_ops_per_sec // empty' "$OUT/${key}.json"); then
            ceiling="$mt"
        fi
        if printf '%s' "$ceiling" | grep -qE '^[1-9][0-9]*$'; then
            printf '{"class":"%s","ceiling":%s}\n' "$class" "$ceiling" >>"$CEILINGS"
            finding "measured_ceiling_${cell}" "${ceiling} ops/s (class ${class})"
        fi
    fi

    # ── FIND-4.7-2 (b) / B′: ★ THE D13 BACKOFF ARM MUST REACH THE CLUSTER WITH A CURVE. ★ GATED (a MECHANISM —
    #    *does the parked-loop arm produce anything at all?* — never the hypothesis of *how much load it takes*).
    #
    # A backoff SESSION cell parks the node (`Backoff`: `thread::sleep` up to park_max = 1 ms, NOT woken by an
    # arriving frame — `idle.rs`) and runs through gVisor's userspace netstack. If (RTT + park residual) exceeds
    # the LOW ANCHOR's inter-send budget, EVERY offered rate is Unsustainable ⇒ the curve is EMPTY ⇒ `valid:false`
    # ⇒ the gate REFUSES ⇒ the cell publishes NOTHING. Merely asserting the gate PUBLISHED is too weak: this reads
    # the artifact's OWN curve (fresh, off the node) and requires a point at the cell's LOW ANCHOR — the min of
    # its effective grid. B′ PRE-APPLIES a derived 500 anchor (a 2 ms budget = park_max 1 ms + ~50 µs Linux timer
    # slack + netstack allowance) to these cells, so the anchor checked here is 500. Gated on the ANCHOR
    # (mechanism), never on the higher rates (that a parked node sheds load at higher offered rate is D13's
    # DISCLOSED question — gating it would delete the refutation, CLAUDE.md rule 6).
    # ★ ESCAPE HATCH (the residual gVisor case). If even 500 does not sustain — the sentry's netstack slack is
    #   worse than the derivation assumed; the `gvisor-cpu05-cadence-backoff` slack cell already in SMOKE_CELLS is
    #   the canary — the operator LOWERS the backoff SESSION cells to a `"250,5000,…"` grid (a 4 ms
    #   budget) in matrix.json and re-smokes. Do NOT pre-apply 250, and do NOT lower the grid GLOBALLY (a sub-1000
    #   rate on every cell adds ~50 s/rate × 315 executions ≈ hours for zero coverage gain).
    # ★ GENERALIZED (bucket 2): EVERY quota'd SWEEP cell must come back with a NON-EMPTY curve at its LOWEST
    #   anchor — not just the backoff-session cell it started as. It now covers the re-anchored cells (tcp at
    #   500, session-spin at 100) as well as the B′ backoff anchor. Still GATED on the ANCHOR only (a MECHANISM
    #   — does the low anchor produce a point at all?), NEVER on the higher rates: that a parked (or quota'd)
    #   node sheds load at a HIGHER offered rate is D13's DISCLOSED question, and gating THAT deletes the
    #   refutation (rule 6). The ceiling recorded above is what re-anchors a class that fails here.
    if [ "$cpu" != "max" ] && [ "$probe" != "cadence" ]; then
        low_anchor=$(cell_rates "$exec_json" | tr ',' '\n' | sort -n | sed -n '1p')
        if kubectl exec -n kube-system "$HF" -- cat "/out/${key}.json" \
            | jq -e --argjson r "$low_anchor" '.curve | any(.offered_ops_per_sec == $r)' >/dev/null; then
            verdict "curve_nonempty_at_low_anchor_${cell}" pass
        else
            printf '  !!! %s: the curve is EMPTY at its low anchor (%s ops/s = a %s µs budget) — the class\n' \
                "$key" "$low_anchor" "$((1000000 / low_anchor))" >&2
            printf '      could not sustain even that, so every offered rate went Unsustainable and the cell\n' >&2
            printf '      measured NOTHING (M2). Re-anchor its `rates` at or below ½ the class ceiling in\n' >&2
            printf '      matrix.json (a backoff SESSION cell → the "250,5000,…" 4 ms grid) and re-smoke — do\n' >&2
            printf '      NOT lower the grid globally.\n' >&2
            verdict "curve_nonempty_at_low_anchor_${cell}" fail
        fi
    fi

    # The mislabelled-bytes differential (M18) below is only meaningful when the HONEST arm PUBLISHED: there
    # must be bytes to re-label, and the differential (honest publishes, lie refused) is undefined otherwise. A
    # non-publishing cell has ALREADY failed its publish verdict; and its `pod-uid` may not exist at all — a
    # sweep that produced an empty curve exits NON-ZERO (`floor` exits 0 iff `artifact.valid`), so `execute_one`
    # never records the UID — and reading it under `set -e` would ABORT the whole smoke, precisely on the D13
    # backoff cells FIND-4.7-2 added to be ALLOWED to fail (so the escape hatch can be applied and re-smoked).
    if [ "$published" -ne 1 ]; then
        continue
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

# ── 5b. ★ B′ / ARCHITECT RULING — THE IDLE-AXIS PHYSICS VERDICTS (RC8 controls, made executable). ★ GATED.
#
# The muddy backoff÷spin LATENCY ratio is REPLACED by two GATED verdicts on the HOST-ATTESTED throttle
# counters — a clean discriminator at ANY quota. (Latency INVERTS under a tight quota: a CFS throttle stall
# hurts MORE than a park-wake, so backoff is FASTER than spin at cpu=0.5; the "backoff slower" direction only
# holds unthrottled. A latency ratio pre-registered ≥5× backoff-slower was a rule-1 slip — unconditioned on the
# quota regime.) The counters are the SUBJECT pod-slice's (the `conclave-node` SUT under quota — `<key>`, not
# the `<key>-peer` driver), from the SAME host-attested, out-of-sandbox source for both arms (a gVisor cell's
# own /proc is the sandbox's alibi). Both verdicts evaluate ONLY when both arms PUBLISHED.
#
# ★ WINDOW-BRACKETED, NOT LIFETIME — and that is a false-pass FIX, not a style call. ★ WRITE THE RATIO: if
# `--idle` were silently stuck on BACKOFF for BOTH arms (one of the two wiring faults verdict 2 exists to
# catch), the "spin" arm's SWEEP throttles ~0 (it actually parked) — but its pod-LIFETIME counters still carry
# the gVisor SENTRY-BOOT throttle burst (the claim-13 confound, BEFORE the window). A lifetime read then makes
# verdict 1 PASS on boot throttle alone, and verdict 2 compare two near-zero ratios with unequal denominators
# (the backoff grid's 500-leg adds ~1000 periods to one) ⇒ the strict `<` becomes a coin flip. A campaign whose
# spin cells ALL silently ran backoff would sail through both gates. So the counters are read as the delta
# `l3c-verify` already brackets to the `.sweep-begin`/`.sweep-end` marks (its D3 read) and DISCLOSES verbatim in
# its `HOST-WINDOW … windowed_delta={periods=…,throttled=…}` note — parsed here, ONE authoritative method (rule
# 1b: never a second, subtly-different re-bracketing of the same counters). Window-bracketed, the mis-wired
# spin arm's in-window delta is ~0 ⇒ verdict 1 FAILS ⇒ the fault dies. (The claim-13 read above deliberately
# wants the BOOT span and is a different purpose — left alone.) The hazard proof is EXECUTABLE and permanent:
# `deploy/l3c/tests/window-bracket-hazard.sh` shows the lifetime read false-passing verdict 1 on this exact
# both-backoff mis-wire while the windowed read (and `windowed_field`'s parse) correctly fail it.
say "5b/7 ★ B′: the idle-axis physics verdicts (windowed throttle counters, GATED) ★"

# Was `publish_<cell>` recorded PASS this run? Reads the verdicts already written — no /dev/null, no swallow.
published_ok() { # <cell>
    [ "$(jq -r --arg n "publish_$1" 'select(.name == $n) | .verdict' "$VERDICTS" | tail -1)" = "PASS" ]
}
# `windowed_field <key> <periods|throttled>` is DEFINED ONCE in `lib/smoke-verdicts.sh` (sourced above) and
# shared with the hazard test — never copied, so a regression cannot pass a mirror. It reads the WINDOW-
# BRACKETED delta from `l3c-verify`'s `HOST-WINDOW … windowed_delta={…}` note (the `windowed_delta` block ONLY,
# never `lifetime_absolute`), failing CLOSED (empty) if the note is absent.
# <backoff-cell> <spin-cell> <differential: yes|no>. Verdict 1 (spin throttles) for BOTH runtimes; verdict 2
# (the strict-direction differential) only for the load-bearing gVisor pair.
idle_axis_verdicts() {
    local bcell="$1" scell="$2" diff="$3" bkey skey bt bp st sp
    if ! published_ok "$bcell" || ! published_ok "$scell"; then
        printf '  idle-axis physics for (%s, %s) SKIPPED — an arm did not publish (its own verdict already\n' \
            "$bcell" "$scell" >&2
        printf '  failed, so the receipt is FAILED regardless).\n' >&2
        return 0
    fi
    bkey=$(execution_key "$(cell_json "$bcell")")
    skey=$(execution_key "$(cell_json "$scell")")
    bt=$(windowed_field "$bkey" throttled)
    bp=$(windowed_field "$bkey" periods)
    st=$(windowed_field "$skey" throttled)
    sp=$(windowed_field "$skey" periods)

    # ── VERDICT 1 — the RC8 POSITIVE control. A full-core busy-spin duty loop under a HALF-core quota MUST
    #    throttle (under runsc harder still — the pod slice meters the sentry too). An unthrottled 0.5-quota
    #    spinner means the quota was not applied, the host counters were not read, or `--idle spin` did not
    #    propagate = an INSTRUMENT fault, refuse the campaign. Rule-6: it forbids no legitimate experiment.
    if [ -n "$st" ] && [ "$st" -gt 0 ]; then
        verdict "spin_throttles_${scell}" pass
    else
        printf '  !!! %s: spin subject-slice IN-WINDOW nr_throttled=%s — a full-core busy-spinner under a\n' \
            "$scell" "${st:-ABSENT}" >&2
        printf '      HALF-core quota MUST throttle IN THE MEASUREMENT WINDOW. Zero in-window ⇒ the quota was not\n' >&2
        printf '      applied, --idle spin did not propagate (the both-backoff mis-wire this bracketing catches),\n' >&2
        printf '      or the windowed note was unreadable = INSTRUMENT FAULT. (Local ref: 1145/1146.)\n' >&2
        verdict "spin_throttles_${scell}" fail
    fi

    # ── VERDICT 2 — the RC8 DIFFERENTIAL control. Backoff throttles a STRICTLY smaller FRACTION of its periods
    #    than spin: `bt/bp < st/sp`, cross-multiplied to stay integer-exact — DIRECTION only, never a magnitude
    #    margin (magnitude is venue-dependent; direction is not). ★ THE GUARANTEE: a PARKED loop below saturation
    #    yields CPU, so its throttled-period fraction sits below a BUSY-SPINNER's — a full-core spinner under a
    #    tight quota throttles nearly EVERY period (fraction ~1.0). That holds at any sub-saturation quota,
    #    INDEPENDENT of B′'s 500 anchor. ★ B′'s 500-leg only WIDENS the margin (~100 s of deeply-idle unthrottled
    #    periods); it is NOT what makes the inequality true, and a future editor must not treat it as load-bearing
    #    to verdict 2's soundness. So a real D13 refutation (backoff throttling at SOME high anchors, its ladder
    #    resetting under load) still PASSES — its fraction stays below spin's ~1.0 (rule-6, the refutation is
    #    preserved). The only violations: the two arms IDENTICAL (the mis-wired backoff-actually-spin fault this
    #    exists to catch), or backoff throttling MORE than a near-every-period throttler (no physics).
    if [ "$diff" = "yes" ]; then
        if [ -n "$bt" ] && [ -n "$bp" ] && [ -n "$st" ] && [ -n "$sp" ] &&
            [ "$bp" -gt 0 ] && [ "$sp" -gt 0 ] && [ "$((bt * sp))" -lt "$((st * bp))" ]; then
            verdict "idle_axis_differential" pass
        else
            printf '  !!! idle_axis_differential FAILED: backoff throttle-fraction (%s/%s) is NOT STRICTLY below\n' \
                "${bt:-ABSENT}" "${bp:-ABSENT}" >&2
            printf '      spin (%s/%s) — same quota, each arm over its own sweep. A pass is the RC8 proof the probe\n' \
                "${st:-ABSENT}" "${sp:-ABSENT}" >&2
            printf '      DISCRIMINATES the idle axis; the only violations are the two arms identical (mis-wired\n' >&2
            printf '      backoff-actually-spin) or no-physics. A legitimate D13 refutation still passes.\n' >&2
            verdict "idle_axis_differential" fail
        fi
    fi
}
idle_axis_verdicts gvisor-cpu05-session2pod-backoff gvisor-cpu05-session2pod-spin yes
idle_axis_verdicts runc-cpu05-session2pod-backoff runc-cpu05-session2pod-spin no

# ── 5c. THE IDLE-AXIS LATENCY CHANNEL — DISCLOSED, NEVER GATED (rule 6). The physics verdicts above are the
#    clean discriminator; the latency numbers are the D13 DELIVERABLE and are disclosed, never asserted. The
#    5000 shared anchor is fine for a disclosed number; the 500 point is backoff-only (B′ forbids a sub-floor
#    anchor on the spin cell, and the oracle enforces it).
say "5c/7 the idle-axis latency channel (DISCLOSED, NOT gated)"
BUDGET_NS=2000000 # the 2 ms round-trip budget the 500 anchor was derived from.
p99_at() {        # <key> <rate> -> p99 ns at that offered rate, or the literal `absent`
    if kubectl exec -n kube-system "$HF" -- test -f "/out/${1}.json"; then
        kubectl exec -n kube-system "$HF" -- cat "/out/${1}.json" \
            | jq -r --argjson r "$2" '(.curve[] | select(.offered_ops_per_sec == $r) | .p99) // "absent"'
    else
        printf 'absent'
    fi
}
BK=$(execution_key "$(cell_json gvisor-cpu05-session2pod-backoff)")
SK=$(execution_key "$(cell_json gvisor-cpu05-session2pod-spin)")
B500=$(p99_at "$BK" 500)
B5K=$(p99_at "$BK" 5000)
S5K=$(p99_at "$SK" 5000)
finding "bprime_backoff_p99_at_500_ns" "$B500 (2 ms budget = ${BUDGET_NS} ns)"
finding "bprime_backoff_p99_at_5000_ns" "$B5K"
finding "bprime_spin_p99_at_5000_ns" "$S5K"
{
    printf '\n## [E:smoke-05] B'"'"' — the idle-axis LATENCY channel (DISCLOSED, never gated)\n\n'
    printf 'gVisor, cpu=0.5, 2-pod session; ONLY the idle strategy differs. p99 in ns (measured this run):\n\n'
    printf '| quantity | value (ns) |\n|---|---|\n'
    printf '| backoff p99 @ 500 (backoff-only deep anchor) | `%s` |\n' "$B500"
    printf '| the 2 ms round-trip budget | `%s` |\n' "$BUDGET_NS"
    printf '| backoff p99 @ 5000 (shared anchor) | `%s` |\n' "$B5K"
    printf '| spin p99 @ 5000 (shared anchor) | `%s` |\n\n' "$S5K"
    printf 'PRE-REGISTERED D13 IDLE-AXIS LATENCY EXPECTATIONS (two regimes; the SIGN FLIP is the D13 result —\n'
    printf 'DISCLOSED, never gated; the gated discriminator is the throttle differential above, not this):\n'
    printf '  * TIGHT QUOTA (cpu=0.5): backoff expected FASTER than spin at every shared anchor — a park-wake\n'
    printf '    (~ms) beats a CFS throttle stall (~tens of ms, the frozen remainder of a 100 ms period). Local\n'
    printf '    runc ref: at 5000 backoff 15.7 ms vs spin 21.5 ms; at 500 (backoff-only) 7.55 ms vs spin 27.3 ms\n'
    printf '    (spin max 51.2 ms ≈ one 50 ms frozen window). On a quiet EKS box the separation should WIDEN.\n'
    printf '    Direction disclosed; magnitude is a RESULT, not an assertion.\n'
    printf '  * UNTHROTTLED (cpu=1/max): direction REVERSES — backoff pays the park/yield-wake and is SLOWER\n'
    printf '    than spin (local 3–8× at p99). Those numbers come from the CAMPAIGN'"'"'s cpu1/cpumax cells, not\n'
    printf '    this smoke.\n'
    printf '  * The quota regime where parking flips from a latency COST to a latency WIN is the D13 DELIVERABLE\n'
    printf '    — the measured justification for the Backoff default (D13/D14) and the "bend" half of D17'"'"'s first\n'
    printf '    direct measurement.\n'
    printf '  * A backoff cell with nonzero nr_throttled at HIGH anchors is a legitimate D13 data point (the\n'
    printf '    ladder resets under load ⇒ spin-equivalent), NEVER a fault.\n\n'
    printf 'DEEP-PARK HYPOTHESIS (★ UNVERIFIED — observe on the quiet cluster, NEVER gate ★): the bounded ladder\n'
    printf 'predicts a backoff cell'"'"'s p99 FALLS from the 500 anchor toward mid rates, by a SUB-MILLISECOND amount\n'
    printf 'bounded above by park_max + venue timer slack (≈1 ms + slack) — resolvable only where ambient tails\n'
    printf 'are ≪ 1 ms. The local $0 run could NOT isolate it: its CO-corrected noise tail GROWS with offered rate\n'
    printf '(a ms-scale host stall backlogs ~stall×rate subsequent samples), and that rising noise term swamped —\n'
    printf 'and locally INVERTED — the falling sub-ms park term. A quiet-venue backoff curve that still RISES from\n'
    printf '500 toward mid rates at sub-ms ambient tails REFUTES the hypothesis; one that FALLS by ≲1 ms confirms\n'
    printf 'it and measures the venue'"'"'s effective park+slack from the LATENCY side — cross-checkable against the\n'
    printf 'cadence-backoff cells'"'"' iterations/s figure (two independent instruments, one physical quantity: the\n'
    printf 'strongest authentication either gets).\n'
} >>"$EVIDENCE"

# ── 5c. ★ BUCKET 4 VENUE ASSERTION (GATED) — the STREAMED gate survives the collector's OWN 128Mi cgroup OOM
#    pressure: the REAL exit-137 failure mode the offline RLIMIT test CANNOT reproduce (`RLIMIT_AS` ⇒ a
#    graceful `ENOMEM` ⇒ exit 1; the PRODUCTION defect was the cgroup OOM-killer's SIGKILL under the
#    collector's 128Mi). Inside the collector pod, DUPLICATE one real host-facts sample into a >128Mi series
#    (well past the ~63 MB that OOM-killed the load-all gate), run the REAL l3c-verify on it, and assert it
#    reaches a NAMED verdict (exit 0/1) and does NOT signal-die (137 SIGKILL / 134 SIGABRT, exit ≥ 128).
#    SIZE-INDEPENDENT of the real cells (post-anchor they sweep short), so bucket 2's shorter sweeps cannot
#    mask a regression. GATED — a signal death here is the load-all defect, and it blocks the matrix.
say "5c/7 ★ bucket 4: l3c-verify survives a >128Mi series in the collector's own 128Mi cgroup ★"
OOM_SEED=$(execution_key "$(cell_json runc-cpumax-tcp)") # a cpu:max cell the collector always observes
oom_out=$(kubectl exec -n kube-system "$HF" -- bash -c '
    set -uo pipefail
    seed="'"$OOM_SEED"'"
    src="/facts/${seed}.jsonl"
    if [ ! -s "$src" ]; then echo "OOM_VENUE=NOSRC"; exit 0; fi
    syn="/out/${seed}.oom-huge.jsonl"
    head -1 "$src" > "$syn"
    uid=$(jq -r ".pod_uid" "$syn")
    cellname=$(jq -r ".cell" "$syn")
    # Grow to > 128Mi (~192 MiB target) by DOUBLING — O(1) memory, no awk escaping. Past the ~63 MB that
    # OOM-killed the load-all gate and past the 128Mi cgroup, so a load-all `read_to_string` cannot allocate.
    while [ "$(wc -c < "$syn")" -lt 201326592 ]; do
        cat "$syn" "$syn" > "${syn}.2" && mv "${syn}.2" "$syn"
    done
    bytes=$(wc -c < "$syn")
    vout="/out/${seed}.oom-venue.verify.txt"
    l3c-verify --cell "/out/${seed}.json" --host-facts "$syn" --window-marks /out \
        --expect-cell "$cellname" --expect-pod-uid "$uid" \
        --label-sandbox runc --label-cpu-limit max --label-idle none --label-expect-throttle no \
        > "$vout" 2>&1
    gate=$?
    # ★ NOT-VACUOUS proof ★ — the gate READ the whole series iff it reached a POST-STREAM verdict (the window
    # bracket / publish decision runs AFTER `stream_series` consumed the file). A PRE-stream `--cell could not
    # be read` exits 1 WITHOUT applying the OOM pressure, which would be a false PASS. A single-timestamp
    # series can never bracket a window, so the honest post-stream outcome is `REFUSE window`.
    marker=PRESTREAM
    if grep -q "REFUSE window" "$vout" || grep -q "PUBLISH cell=" "$vout"; then marker=STREAMED; fi
    rm -f "$syn"
    echo "OOM_VENUE_EXIT=${gate} MARKER=${marker} BYTES=${bytes}"
')
printf '%s\n' "$oom_out"
# PASS iff a NAMED verdict (exit 0 publish / 1 refuse) AND the gate actually STREAMED the >128Mi series (the
# post-stream marker). A signal death (exit ≥ 128 — 137 SIGKILL / 134 SIGABRT) is the load-all OOM defect this
# bucket removed; a PRESTREAM marker (or no exit / NOSRC) means the venue was not exercised — fail-closed.
oom_exit=$(printf '%s' "$oom_out" | sed -n 's/.*OOM_VENUE_EXIT=\([0-9][0-9]*\).*/\1/p')
oom_marker=$(printf '%s' "$oom_out" | sed -n 's/.*MARKER=\([A-Z]*\).*/\1/p')
if [ -n "$oom_exit" ] && { [ "$oom_exit" -eq 0 ] || [ "$oom_exit" -eq 1 ]; } && [ "$oom_marker" = "STREAMED" ]; then
    verdict "streamed_gate_survives_128mi_venue" pass
else
    printf '  !!! the STREAMED gate did NOT survive a >128Mi series inside the 128Mi collector cgroup\n' >&2
    printf '      (exit=%s marker=%s; 137=SIGKILL OOM = the load-all defect BUCKET 4 removed; PRESTREAM = the\n' \
        "${oom_exit:-SIGNAL/NOSRC}" "${oom_marker:-NONE}" >&2
    printf '      gate exited before reading the series, so the venue was not exercised). REGRESSED.\n' >&2
    verdict "streamed_gate_survives_128mi_venue" fail
fi

# ── 5d. ★ CLAIM 10 (DISCLOSED, never gated) — the measured node's allocatable CPU: the rule-8 TRANSCRIPT for
#    the ~3695mc figure the design carried UNBACKED. It resolves whether a cpu=3.5 (3500m Guaranteed) gVisor
#    cell could EVER fit (allocatable − the daemonsets' requests ≥ 3500m?). The `gvisor-cpu3-cadence-spin` cell
#    is DROPPED regardless (illegal under the `no ⇒ demand ≤ ½quota` rule at 1750mc), so this NEVER gates — it
#    only gives the dropped covariate its honest transcript (rule 8: a LIVE read, not an asserted number).
say "5d/7 claim 10: the node's allocatable CPU (DISCLOSED — the dropped cpu3 covariate's rule-8 transcript)"
transcript "smoke-node-allocatable" \
    "the measured node's allocatable + allocated CPU (claim 10 — could a cpu=3.5 gVisor cell fit? DISCLOSED; the cpu3 cell is dropped regardless)" \
    kubectl describe node "$NODE"

# ── 5e. ★ BUCKET 1 F2 (GATED) — the OBSERVED RENDEZVOUS actually FIRED THROUGH THE GOFER on a gVisor cell. ★
#    The rendezvous rests on the sandbox READING a file the HOST appended (`floor --await-observed` polls the
#    collector's `/facts/<key>.jsonl`), and that host-append→gofer-read path is gVisor-SPECIFIC. A silent
#    gofer-read regression would make the await time out (60 s) and the cell NOT publish — but the publish
#    verdict alone would blame the wrong thing. So assert EXPLICITLY that ≥1 gVisor smoke cell's floor log
#    carries the `observed-rendezvous satisfied` line (`floor.rs`, BUCKET 1). GATED. (`execute_one` archives
#    every Succeeded cell's floor STDOUT to `<key>.floor.log` — the only place that line survives the pod.)
say "5e/7 ★ bucket 1: the observed rendezvous fired through the gofer on a gVisor cell ★"
RDV_TOKEN="observed-rendezvous satisfied"
rdv_hit=""
for cell in $SMOKE_CELLS; do
    case "$cell" in gvisor-*) ;; *) continue ;; esac
    k=$(execution_key "$(cell_json "$cell")")
    if [ -f "$OUT/${k}.floor.log" ] && grep -q "$RDV_TOKEN" "$OUT/${k}.floor.log"; then
        rdv_hit="$cell"
        break
    fi
done
if [ -n "$rdv_hit" ]; then
    finding "gvisor_rendezvous_cell" "$rdv_hit — its floor log carries \`$RDV_TOKEN\`"
    verdict "gvisor_rendezvous_fired_through_gofer" pass
else
    printf '  !!! NO gVisor smoke cell floor log carried `%s` — the host-append→gofer-read rendezvous did NOT\n' "$RDV_TOKEN" >&2
    printf '      fire (a silent gofer-read regression: `floor --await-observed` would time out and the gVisor\n' >&2
    printf '      cell would not publish). The BUCKET-1 gVisor path regressed.\n' >&2
    verdict "gvisor_rendezvous_fired_through_gofer" fail
fi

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
    --slurpfile ceilings "$CEILINGS" \
    '($verdicts | map({(.name): .verdict}) | add) as $v
     | {preflight: (if ($v | to_entries | all(.value == "PASS")) then "OK" else "FAILED" end),
        git: $git, image: $image, image_digest: $digest,
        verdicts: $v,
        findings: ($findings | map({(.name): .value}) | add),
        measured_demand: (($measured | map({(.class): .demand_mc}) | add) // {}),
        measured_ceiling: (($ceilings | map({(.class): .ceiling}) | add) // {})}' >"$OUT/preflight-ok.json"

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
