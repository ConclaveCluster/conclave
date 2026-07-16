#!/usr/bin/env bash
# L3.C (SPEC §8 D16) — run the RATIFIED characterization matrix, authenticate every cell, then destroy the
# cluster.
#
# DISCLOSED, NON-GATING. The D10 pinned Graviton stays the FROZEN ruler: `just ci` gains no line and no
# committed baseline is re-recorded. Nothing here can move a gated number.
#
# THE CO-EQUAL ORACLE IS ENVIRONMENT AUTHENTICITY (the S0.3 lesson generalised):
#   *A cell that cannot prove it ran under a quota, and actually throttled, is not evidence — it is a label.*
# Every artifact is fed to `l3c-verify` with the HOST-SIDE facts, and a cell that fails is NOT published.
# **A refusal is the gate WORKING. Do not route around it.**
#
# ═══════════════════════════════════════════════════════════════════════════════════════════════════════
# ★ THE ONE STRUCTURAL RULE THIS FILE EXISTS TO OBEY (D8 / CLAUDE.md rule 7 / RC7) ★
#
#   THERE IS EXACTLY ONE CELL ENUMERATION: `enumerate_executions`. `--list-cells` PRINTS it; the EXECUTION
#   LOOP ITERATES THE SAME FUNCTION; `--render-manifests` renders THE SAME FUNCTION'S output.
#
# RC7 was live through two review rounds in exactly this shape: a runner that ran N=1 where PLAN ratified
# N=3×M=3, with a dead `case 3` branch that READ AS COVERAGE. A `--list-cells` that printed the ratified
# matrix while the loop below ran something else would re-commit that defect INSIDE THE FIX FOR IT, and no
# offline test could catch it. The oracle (`bench/tests/l3c_matrix_manifest.rs`) compares this enumeration to
# `matrix.json`; it is worth something ONLY because the loop cannot diverge from the thing being compared.
# **If you find yourself writing a second list, stop.**
# ═══════════════════════════════════════════════════════════════════════════════════════════════════════
#
# GEOMETRY → MANIFEST. Three templates, each with ONE job:
#   pod-single.yaml   THE SUBJECT, one container: the cell's quota, the runtime under test. Used by every
#                     single-pod probe AND by the subject of both two-pod geometries.
#   pod-driver.yaml   THE OTHER POD of a two-pod cell: always runc, always Guaranteed at an EXPLICIT limit.
#                     (An unquota'd driver becomes BURSTABLE — its cgroup moves to kubepods-burstable.slice
#                     and the instrument-integrity evidence moves with it.)
#   pod-session.yaml  THE runc SINGLE-POD GEOMETRY CONTROL: driver + node, two containers, ONE pod. M9 kills
#                     this geometry under gVisor ONLY. Under runc the per-container cgroups are real, and
#                     this cell is what turns `(2-pod) − (1-pod)` into THE CNI HOP instead of an
#                     unattributable confound (D7).
#
# WHO LISTENS IN A TWO-POD CELL — READ FROM THE BINARIES, NOT GUESSED. In BOTH geometries the PEER pod is the
# LISTENER and is created FIRST; the SUBJECT connects OUT to it (each listener binds its OWN pod IP via the
# downward API, never 0.0.0.0):
#   * `session` two-pod — the PEER/DRIVER pod runs `floor --probe session --listen --listen-addr $(POD_IP)`
#     (it is the pacer, and it marks the window); the SUBJECT pod runs `conclave-node --connect <peer-ip>:7777`.
#   * `tcp-pod2pod`     — the PEER pod runs `tcp-echo --listen $(POD_IP):7777` (the echo); the SUBJECT pod runs
#     `floor --probe tcp --peer <peer-ip>:7777` — floor IS the measured process, so it connects OUT.
#   ⇒ In BOTH: create the PEER first, read its `.status.podIP`, then render the SUBJECT against it.
set -euo pipefail

HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"

# ★ FF1 — THE POSITIVE CONTROL IS PART OF THE PROBE (CLAUDE.md rule 8). Sourced, not decorative: every
# premise this script establishes (a tool exists, a pod is there, a file is non-empty) is authenticated
# BEFORE its silence is read as a fact. `find` exited 127 once and cost this slice a redesign.
. "${HERE}/lib/probe.sh"

OUT="${OUT:-$HERE/results}"
MATRIX="${MATRIX:-$HERE/matrix.json}"
# FF5 — the smoke is the MANDATORY EXIT CRITERION, and this runner REFUSES TO START without its receipt.
PREFLIGHT="${PREFLIGHT:-$HERE/smoke-results/preflight-ok.json}"

# The node's log must hold the whole sweep: 4 rates × up to 3 M samples × 24 B. The 8 MiB DEFAULT WEDGES it
# (`Log::append` → LogFull → the frame is never answered and the driver simply stops getting responses).
LOG_CAPACITY="${LOG_CAPACITY:-67108864}"

# M2 / P2-E: LOW anchors. The committed 500k–2M grid is UNSUSTAINABLE under a 0.5-CPU quota — every point
# would be RUN INVALID and the curve would come back EMPTY.
# ★ MEASURED, not assumed (the free local reproduction, `docker --cpus=0.5`, linux/arm64 — CLAUDE.md rule
#   3b): a session cell at cpu=0.5 sustains 5 000 / 10 000 / 50 000 and goes Unsustainable at 100 000
#   (achieved 73 903 ops/s). Three valid points; p99 = 54 ms, min = 2.4 µs — the tail is entirely CFS-stall.
#   The 100k anchor STAYS: it is sustainable at the generous tiers, and `run_probe` RECORDS an invalid rate
#   rather than hiding it.
RATES="${RATES:-5000,10000,50000,100000}"
# P1-B: `--n` is a CEILING over DEBT-4's `max(50k, rate×30)` rule, so every anchor gets a ~30-SECOND window
# (≈300 independent CFS stall events at a 100 ms period) instead of a 2-second one where the p99.9 would rest
# on ~20 of them. Cost: ~2 minutes of sweep per cell.
SAMPLES="${SAMPLES:-3000000}"
CADENCE_SECS="${CADENCE_SECS:-20}"

# The per-pod sweep deadline: `wait_pod_phase … Succeeded` caps a floor pod at this many seconds. It is BOTH
# the real cap enforced in `run_replica` AND the budget the wall-time preflight tooth projects against, so the
# two cannot drift (a hard-coded 750 beside a hard-coded 1500 is exactly the kind of coupling that rots).
POD_DEADLINE_SECONDS="${POD_DEADLINE_SECONDS:-1500}"

# The hostPath directories every pod on the node shares (and where the gate runs).
OUT_DIR_IN_POD="/out"
FACTS_DIR_IN_POD="/facts"
# The two-pod peer/driver's CPU. GENEROUS ON PURPOSE and EXPLICIT: its busy-spinning pacer must never compete
# with the subject (CLAUDE.md rule 4), and it must stay Guaranteed (see pod-driver.yaml).
#
# FIND-2-4: it is 2× the ~1000 mc pacer demand — rule 4 needs 2×, not 1.5×, for a "will not throttle" claim.
# It is a RATIFIED parameter, so it lives in `matrix.json` (`driver_cpu`) and is asserted by the manifest
# oracle (`bench/tests/l3c_matrix_manifest.rs`): the runner READS it here, so the plan and the code cannot
# diverge (CLAUDE.md rule 7). Schedulable: the largest co-scheduled subject is cpu=1 ⇒ 1000+2000 = 3000 ≤
# ~3695 mc allocatable on a c7g.xlarge.
DRIVER_CPU="${DRIVER_CPU:-$(jq -r '.driver_cpu' "$MATRIX")}"
# The port every two-pod cell rendezvouses on.
PEER_PORT=7777

# A targeted re-run restricts THE ONE ENUMERATION to a single ratified cell (empty ⇒ the whole matrix). Set
# by `--only-cell <name>` in `main`, read ONLY by `enumerate_executions` so the list-cells / render / run
# paths cannot diverge on which cells they touch (the RC7 one-enumeration rule).
ONLY_CELL=""

usage() {
    cat >&2 <<'USAGE'
usage: run-matrix.sh [--list-cells | --render-manifests <dir> | --run] [--only-cell <name>]

  --list-cells            ONE JSON object per PLANNED EXECUTION (cell × replica × run) on stdout, exit 0.
                          No cluster, no $IMAGE, no kubectl — a pure enumeration cannot need any of them,
                          and if it did, the plan could not be checked BEFORE the money is spent.
  --render-manifests DIR  render every planned execution's manifests into DIR. No cluster, no kubectl.
  --run                   run the matrix (needs $IMAGE, a cluster, and the smoke's PREFLIGHT-OK receipt).
  --only-cell <name>      restrict the enumeration to the ONE ratified cell <name> (a targeted re-run — still
                          N replicas × M runs of THAT cell). Composes with any mode; REFUSES a name that
                          matches no cell in the matrix. Default (absent): the whole matrix.
USAGE
}

# ═══════════════════════════════════════════════════════════════════════════════════════════════════════
# ★ THE ONE ENUMERATION ★  Everything below iterates THIS. There is no other list.
# ═══════════════════════════════════════════════════════════════════════════════════════════════════════
enumerate_executions() {
    require_tool jq
    [ -f "$MATRIX" ] || probe_die "the RATIFIED matrix $MATRIX is missing — there is nothing to run, and a
  runner that invents its own cell list is precisely the defect (RC7) this file exists to make impossible."
    # `--only-cell` (a targeted re-run) restricts the enumeration to ONE ratified cell; an empty `$ONLY_CELL`
    # selects EVERY cell — byte-identical to the unfiltered enumeration (`$only == ""` short-circuits the
    # select). The N-replica × M-run fan-out is UNCHANGED: a single-cell re-run still emits nine executions.
    local emitted
    emitted=$(jq -c --arg only "$ONLY_CELL" '
        .replicas as $replicas
        | .runs as $runs
        | .cells[] as $cell
        | select($only == "" or $cell.cell == $only)
        | range(1; $replicas + 1) as $replica
        | range(1; $runs + 1) as $run
        | $cell + {replica: $replica, run: $run}
    ' "$MATRIX")
    # A `--only-cell` name that matches NOTHING would enumerate zero executions and measure nothing — the M2
    # empty-run defect one level up. REFUSE it (a typo, never a silent no-op). An empty filter that legitimately
    # produced no rows would mean an empty matrix, which every other path already treats as nothing to do.
    if [ -n "$ONLY_CELL" ] && [ -z "$emitted" ]; then
        probe_die "--only-cell \`$ONLY_CELL\` matches no cell in the ratified matrix $MATRIX. A targeted re-run
  against a name that is not in the matrix would enumerate ZERO executions and measure nothing. The ratified
  cells are:
$(jq -r '.cells[].cell' "$MATRIX" | sed 's/^/    /')
  Fix the name — do not invent a cell."
    fi
    [ -n "$emitted" ] && printf '%s\n' "$emitted"
    return 0
}

field() { # <exec-json> <field>
    printf '%s' "$1" | jq -r ".$2"
}

# The execution KEY: unique per (cell, replica, run). It names the pod, the artifact, the facts file, the
# window marks, `--run` AND `--expect-cell` — all of them, deliberately:
#   * `floor --mark-window` names its marks by the `--run` id, and `l3c-verify --window-marks` finds them by
#     `--expect-cell`. Those two MUST be the same string or the gate finds no bracket and REFUSES.
#   * D6 / the N=3×M=3 HARD PREREQ: nine same-named pods per cell against one cell-keyed facts file is a
#     silent run-mixer. Keying every artifact by the EXECUTION makes a cross-run bracket impossible.
execution_key() { # <exec-json>
    printf '%s' "$1" | jq -r '"\(.cell)-n\(.replica)-r\(.run)"'
}

# `cpu` label → milli-cores, mirroring `conclave_bench::env::label_millicpu` (which is the authority: the
# ratified-parameter oracle parses the same strings with it). Needed here only to SPLIT a single-pod session
# cell's pod quota across its two containers — the pod slice's `cpu.max` is the SUM of the container limits.
to_millicores() { # <cpu-label>
    if [ "$1" = "max" ]; then
        printf 'max'
        return
    fi
    local whole="${1%%.*}" frac=""
    case "$1" in *.*) frac="${1#*.}" ;; esac
    frac="${frac}000"
    frac="${frac:0:3}"
    printf '%d' "$((whole * 1000 + 10#$frac))"
}

# FIND-4.7-3: the offered-rate grid a cell sweeps — its OWN `rates` when the ratified matrix gives it one,
# else the global `$RATES`. Defined in ONE place so `floor_command` and the smoke's low-anchor assertion
# (`smoke.sh`) cannot disagree about what a cell sweeps.
#
# WHY A PER-CELL GRID EXISTS: the 4 `cpu: max` ring/log cells have NO rate in common with their committed D10
# baselines (the campaign grid is 5000–100000; `inproc-ring-rt` is [500k…8M], `log-apply-rt` is [500k…8M]),
# so their curves could not be diffed against the frozen ruler at any point — defeating the cpu:max tier's
# whole purpose (the delta vs the pinned rig, ENVELOPE §1d). Those cells add `500000` — present in BOTH
# committed grids and sustainable unquota'd on c7g.xlarge — so the diff has an anchor. It is NEVER added to a
# `cpu=0.5` cell: 500k under a 0.5 quota is Unsustainable by construction (that is the M2 defect the low grid
# fixed). The escape hatch of FIND-4.7-2 rides the SAME field: a backoff SESSION cell may be given a
# LOWER anchor (e.g. `250,…`) if the smoke shows its low anchor does not sustain — a decision the smoke makes,
# never a grid pre-applied here. The RATIFIED value is asserted against what the runner RENDERS by
# `bench/tests/l3c_matrix_manifest.rs` (CLAUDE.md rule 7).
cell_rates() { # <exec-json>
    local r
    r=$(field "$1" rates)
    if [ "$r" = "null" ] || [ -z "$r" ]; then
        printf '%s' "$RATES"
    else
        printf '%s' "$r"
    fi
}

# ── COMMAND LINES. Derived in ONE place from the ratified cell, so a probe cannot be enumerated one way and
#    executed another.
#
# `--mark-window` goes to EXACTLY ONE process per execution: the one that runs the SWEEP (`floor`). Two
# writers would race on the same `<key>.sweep-begin` and its mtime would be the LAST toucher's — the bracket
# must be the MEASUREMENT's, not the pod's (D3: pod creation is not measurement start). `conclave-node`
# accepts the flag and is deliberately NOT given it.
#
# ★ THE METRIC ID IS **DERIVED FROM THE ADDRESS**, NEVER FROM A FLAG (`tcp_metric_for`, `session_metric_for`).
#   A loopback peer/bind ⇒ the committed loopback ids (`tcp-loopback-rt`, `session-tcp-rt`); a ROUTABLE one ⇒
#   the pod2pod ids (`tcp-pod2pod-rt`, `session-pod2pod-rt`). So the runner cannot record a pod-to-pod path
#   under the committed loopback baseline's id even by mistake — and `matrix.json` declares exactly the ids
#   these addresses produce.
floor_command() { # <exec-json> <key> <mode: solo|listen-loopback|listen-podip|peer> <peer-ip>
    local exec_json="$1" key="$2" mode="$3" peer_ip="$4"
    local probe idle note wire="" rates
    probe=$(field "$exec_json" probe)
    idle=$(field "$exec_json" idle)
    # FIND-4.7-3: the cell's OWN grid when the matrix ratified one, else the global $RATES.
    rates=$(cell_rates "$exec_json")
    note="L3.C cell=$(field "$exec_json" cell) replica=$(field "$exec_json" replica) run=$(field "$exec_json" run) (D16; DISCLOSED, NON-GATING)"

    # ── L3C-4 BUCKET 1: the OBSERVED RENDEZVOUS. This floor is the SWEEPER (the one marker), so it AWAITS a
    #    bracket-eligible sample of THIS cell in the collector's own output BEFORE it stamps `.sweep-begin` —
    #    closing the container-cgroup PRE-WINDOW race (the pod slice becomes host-observable a few ms before
    #    the container scope). A TWO-POD cell ALSO awaits the PEER, but with `--await-observed-instrument`,
    #    NOT a second `--await-observed`: the gate checks the `--instrument-facts` series with only
    #    `check_instrument_facts` (pod_cgroup present), so holding the peer to the SUBJECT's full 5-condition
    #    bar would be STRICTER than the gate and spuriously time out a valid cell (security FIND-1-1). The
    #    SUBJECT `--await-observed` is a literal token, so `bench/tests/shell_invocations.rs` executes it
    #    against floor's real parser; the conditional `--await-observed-instrument` rides in a variable, the
    #    same accepted pattern as the conditional `--peer` / `--listen` in `$wire` (validated instead by the
    #    instrument-role lockstep test, which spawns floor with the flag).
    local subject_facts peer_await=""
    subject_facts="${FACTS_DIR_IN_POD}/${key}.jsonl"
    if [ "$(field "$exec_json" geometry)" = "two-pod" ]; then
        peer_await=" --await-observed-instrument ${FACTS_DIR_IN_POD}/${key}-peer.jsonl"
    fi

    case "$mode" in
    solo) wire="" ;;
    # DEFAULT bind address — NO `--listen-addr`. This is the topology the committed `session-tcp-rt` baseline
    # was recorded through, which is why the single-pod session cell keeps that metric id.
    listen-loopback) wire="--listen ${PEER_PORT} --listen-timeout 300" ;;
    # The pod IP, via the downward API. `$(POD_IP)` is expanded by the KUBELET, not by the shell — never
    # 0.0.0.0, so the §7 posture stays as tight as a pod allows. A routable bind ⇒ `session-pod2pod-rt`.
    listen-podip) wire="--listen ${PEER_PORT} --listen-addr \$(POD_IP) --listen-timeout 300" ;;
    # `floor --probe tcp --peer <ip:port>` CONNECTS OUT to a `tcp-echo --listen` in the peer pod. floor is the
    # measured process here (it is a FLOOR), so it runs in the SUBJECT pod — and because it does not `--listen`,
    # it stamps its cgroup facts into `env_facts` (the SUBJECT's slot), which is exactly right.
    peer)
        [ -n "$peer_ip" ] || probe_die "floor_command: --peer mode without a peer IP"
        wire="--peer ${peer_ip}:${PEER_PORT}"
        ;;
    *) probe_die "floor_command: unknown mode $mode" ;;
    esac

    case "$probe" in
    ring | framed)
        printf 'floor --probe %s --rates %s --n %s --mark-window %s --await-observed %s%s --out %s/%s.json --env-note "%s" --run "%s"' \
            "$probe" "$rates" "$SAMPLES" "$OUT_DIR_IN_POD" "$subject_facts" "$peer_await" "$OUT_DIR_IN_POD" "$key" "$note" "$key"
        ;;
    # M3: `--read-timeout 30`. The committed default is 1 s, and a >1 s CFS-throttle stall would become a
    # LostSample that VOIDS THE WHOLE RATE — deleting the exact tail this campaign came for.
    tcp | tcp-pod2pod)
        printf 'floor --probe tcp %s --rates %s --n %s --read-timeout 30 --mark-window %s --await-observed %s%s --out %s/%s.json --env-note "%s" --run "%s"' \
            "$wire" "$rates" "$SAMPLES" "$OUT_DIR_IN_POD" "$subject_facts" "$peer_await" "$OUT_DIR_IN_POD" "$key" "$note" "$key"
        ;;
    log)
        printf 'floor --probe log --idle %s --rates %s --n %s --mark-window %s --await-observed %s%s --out %s/%s.json --env-note "%s" --run "%s"' \
            "$idle" "$rates" "$SAMPLES" "$OUT_DIR_IN_POD" "$subject_facts" "$peer_await" "$OUT_DIR_IN_POD" "$key" "$note" "$key"
        ;;
    cadence)
        printf 'floor --probe cadence --idle %s --duration %s --mark-window %s --await-observed %s%s --out %s/%s.json --env-note "%s" --run "%s"' \
            "$idle" "$CADENCE_SECS" "$OUT_DIR_IN_POD" "$subject_facts" "$peer_await" "$OUT_DIR_IN_POD" "$key" "$note" "$key"
        ;;
    session)
        # `--idle` is NOT passed: floor's session arm ignores it (the NODE takes its own `--idle`), and a flag
        # that is accepted-and-ignored reads as a label somebody set.
        printf 'floor --probe session %s --rates %s --n %s --read-timeout 30 --mark-window %s --await-observed %s%s --out %s/%s.json --env-note "%s" --run "%s"' \
            "$wire" "$rates" "$SAMPLES" "$OUT_DIR_IN_POD" "$subject_facts" "$peer_await" "$OUT_DIR_IN_POD" "$key" "$note" "$key"
        ;;
    *)
        probe_die "unknown probe \`$probe\` in the ratified matrix — the runner REFUSES to invent a command
  line for a cell whose CPU demand nobody derived."
        ;;
    esac
}

# The SUBJECT node's command in a session cell (single-pod: loopback; two-pod: the driver's pod IP).
# `--timeout 300` caps a failed cell at five minutes: today a failed driver leaves the node BUSY-SPINNING A
# CORE FOR AN HOUR beside every subsequent cell on the same box.
node_command() { # <exec-json> <key> <connect-ip>
    local exec_json="$1" key="$2" ip="$3"
    [ -n "$ip" ] || probe_die "node_command: no connect IP"
    printf 'conclave-node --connect %s:%s --connect-timeout 120 --idle %s --timeout 300 --log-capacity %s --env-out %s/%s.subject.json' \
        "$ip" "$PEER_PORT" "$(field "$exec_json" idle)" "$LOG_CAPACITY" "$OUT_DIR_IN_POD" "$key"
}

# ── render a template: `render <template> NAME=VALUE …`. No value may contain `|` (the sed delimiter).
render() {
    local template="$1"
    shift
    local args=() kv name value
    for kv in "$@"; do
        name="${kv%%=*}"
        value="${kv#*=}"
        args+=(-e "s|__${name}__|${value}|g")
    done
    sed "${args[@]}" "$template"
}

runtime_line() { # <runtime>  — the runtimeClassName line, or nothing for runc (the node's default handler)
    case "$1" in
    gvisor) printf 'runtimeClassName: gvisor' ;;
    runc) printf '' ;;
    *) probe_die "unknown runtime $1" ;;
    esac
}

# The subject's CPU request / limit.
#   * A QUOTA'D cell is Guaranteed (requests == limits), so the pod slice's `cpu.max` IS the cell's label and
#     the host-side gate can authenticate the label against the kernel.
#   * `cpu: max` is UNQUOTA'D BY CONSTRUCTION — there is no way to express "no CFS quota" in a Guaranteed
#     pod. The cell is Burstable and its slice lives under `kubepods-burstable.slice/`. MEASURED locally: an
#     unquota'd cgroup reports `cpu.max = max 100000`, `nr_periods = 0`, `nr_throttled = 0` and a FULL
#     `usage_usec` — exactly what DEBT-7's coefficient needs, and why D4's `nr_periods == 0 ⇒ REFUSE` tooth
#     is conditioned on a quota being ATTACHED.
cpu_request() { # <cpu> <demand-millicores>
    if [ "$1" = "max" ]; then printf '%sm' "$2"; else printf '%s' "$1"; fi
}
cpu_limit_line() { # <cpu>
    if [ "$1" = "max" ]; then printf ''; else printf 'cpu: "%s"' "$1"; fi
}

# ── render ONE planned execution's manifests. Pure: no cluster, no kubectl. `<peer-ip>` is a placeholder when
#    rendering offline and the REAL pod IP when running.
render_subject() { # <exec-json> <key> <node> <peer-ip> -> stdout
    local exec_json="$1" key="$2" node="$3" peer_ip="$4"
    local cpu demand geometry probe rline cpureq cpulim
    cpu=$(field "$exec_json" cpu)
    demand=$(field "$exec_json" demand_millicores)
    geometry=$(field "$exec_json" geometry)
    probe=$(field "$exec_json" probe)
    rline=$(runtime_line "$(field "$exec_json" runtime)")
    cpureq=$(cpu_request "$cpu" "$demand")
    cpulim=$(cpu_limit_line "$cpu")

    if [ "$geometry" = "single-pod" ] && [ "$probe" = "session" ]; then
        # THE GEOMETRY CONTROL. The pod slice's quota is the SUM of the two containers' limits, so the cell's
        # `cpu` label is SPLIT between them: the driver needs its own cgroup (that split IS the M1 fix under
        # runc) and the node needs the rest. MEASURED (docker --cpus=0.5, the same shared-cgroup shape): the
        # cell still produces a curve, but its p99 is 54 ms of pure CFS stall and the pacer is starved
        # alongside the subject — DISCLOSED, and the reason the attributable CNI-hop number comes from the
        # UNQUOTA'D pair, where neither half throttles.
        local milli driver_milli node_milli driver_req driver_lim node_req node_lim
        milli=$(to_millicores "$cpu")
        if [ "$milli" = "max" ]; then
            driver_req="$DRIVER_CPU"
            node_req="1000m"
            driver_lim=""
            node_lim=""
        else
            driver_milli=$((milli / 2))
            node_milli=$((milli - driver_milli))
            driver_req="${driver_milli}m"
            node_req="${node_milli}m"
            driver_lim="cpu: \"${driver_milli}m\""
            node_lim="cpu: \"${node_milli}m\""
        fi
        # No RUNTIME_LINE: this geometry is runc-ONLY (M9), and the template has no placeholder for one.
        render "$HERE/pod-session.yaml" \
            "CELL=$key" "NODE=$node" \
            "DRIVER_CPU_REQUEST=$driver_req" "DRIVER_CPU_LIMIT_LINE=$driver_lim" \
            "NODE_CPU_REQUEST=$node_req" "NODE_CPU_LIMIT_LINE=$node_lim" \
            "IMAGE=$IMAGE" \
            "DRIVER_COMMAND=$(floor_command "$exec_json" "$key" listen-loopback "")" \
            "NODE_COMMAND=$(node_command "$exec_json" "$key" 127.0.0.1)"
        return
    fi

    local command
    case "${geometry}:${probe}" in
    # The node connects to the driver pod's `floor --probe session --listen`.
    two-pod:session) command=$(node_command "$exec_json" "$key" "$peer_ip") ;;
    # The FLOOR connects OUT to the peer pod's `tcp-echo --listen`. floor is the measured process, so it lives
    # HERE, in the subject. (Both two-pod geometries therefore create the PEER first and read its pod IP —
    # there is no inverted case. My first draft had one, from assuming `tcp-echo` could only `--connect`; the
    # binary's own usage string says otherwise, and rule 2 exists for exactly that.)
    two-pod:tcp-pod2pod) command=$(floor_command "$exec_json" "$key" peer "$peer_ip") ;;
    single-pod:*) command=$(floor_command "$exec_json" "$key" solo "") ;;
    *) probe_die "no subject command for ${geometry}/${probe}" ;;
    esac
    render "$HERE/pod-single.yaml" \
        "CELL=$key" "RUNTIME_LINE=$rline" "NODE=$node" \
        "CPU_REQUEST=$cpureq" "CPU_LIMIT_LINE=$cpulim" \
        "IMAGE=$IMAGE" "COMMAND=$command"
}

# The PEER/DRIVER pod. In BOTH two-pod geometries it is the LISTENER, so it is created FIRST and the subject
# is rendered against its pod IP.
render_peer() { # <exec-json> <key> <node> -> stdout
    local exec_json="$1" key="$2" node="$3"
    local probe command
    probe=$(field "$exec_json" probe)
    case "$probe" in
    # `tcp-echo --listen <addr>` binds ITS OWN pod IP (downward API, kubelet-expanded) and accepts ONE driver.
    # `--accept-timeout 600` covers the subject pod's schedule + image start + connect; if the driver never
    # arrives, the peer exits rather than sitting on the node forever beside the next cell.
    tcp-pod2pod) command="tcp-echo --listen \$(POD_IP):${PEER_PORT} --accept-timeout 600" ;;
    session) command=$(floor_command "$exec_json" "$key" listen-podip "") ;;
    *) probe_die "probe $probe has no two-pod peer" ;;
    esac
    render "$HERE/pod-driver.yaml" \
        "CELL=$key" "NODE=$node" "CPU_REQUEST=$DRIVER_CPU" "CPU_LIMIT_LINE=cpu: \"$DRIVER_CPU\"" \
        "IMAGE=$IMAGE" "COMMAND=$command"
}

# Render EVERY planned execution's manifests. The runner does this before the first cell and validates each
# one client-side: a broken template must cost 5 seconds, not the price of the matrix.
render_all_manifests() { # <dir>
    local dir="$1" exec_json key
    mkdir -p "$dir"
    while IFS= read -r exec_json; do
        key=$(execution_key "$exec_json")
        render_subject "$exec_json" "$key" "a-measured-node" "10.255.255.255" >"$dir/${key}.subject.yaml"
        if [ "$(field "$exec_json" geometry)" = "two-pod" ]; then
            render_peer "$exec_json" "$key" "a-measured-node" >"$dir/${key}.peer.yaml"
        fi
    done < <(enumerate_executions)
}

# ═══════════════════════════════════════════════════════════════════════════════════════════════════════
# The cluster half. None of this runs for `--list-cells` / `--render-manifests`.
# ═══════════════════════════════════════════════════════════════════════════════════════════════════════

# The collector pod on a node. It is the ONLY way to reach a completed cell's artifact (`kubectl cp` is
# exec+tar and CANNOT exec into a pod whose containers have all terminated) — and it is where the GATE runs,
# because the window marks' HOST-SET mtimes exist only on that node.
collector_on() { # <node>
    kubectl get pods -n kube-system -l name=l3c-hostfacts \
        -o jsonpath="{.items[?(@.spec.nodeName=='${1}')].metadata.name}"
}

# Read a file out of the node through the collector. FAILS CLOSED and LOUDLY: an empty artifact handed to the
# gate is how "the pod never wrote anything" becomes "the gate refused it and nobody knows why".
fetch_from_node() { # <collector> <path-in-pod> <local-path>
    local tmp="${3}.tmp"
    if ! kubectl exec -n kube-system "$1" -- cat "$2" >"$tmp"; then
        rm -f "$tmp"
        printf '  !!! could not read %s from the node (the error is above — it is EVIDENCE)\n' "$2" >&2
        return 1
    fi
    if [ ! -s "$tmp" ]; then
        rm -f "$tmp"
        printf '  !!! %s is EMPTY on the node — that is not evidence\n' "$2" >&2
        return 1
    fi
    mv "$tmp" "$3"
}

# ── Poll a pod's `.status.phase` until it is <want> OR terminal, breaking on either (P2-9/12). Prints the
#    final phase; returns 0 iff phase == <want>.
#
#    `kubectl wait --for=jsonpath='{.status.phase}'=Succeeded` CANNOT short-circuit on `Failed`: a cell that
#    dies at second 3 burns the WHOLE 25-minute timeout before the runner learns it failed. Polling and
#    breaking on `Succeeded|Failed` turns a failed cell from 25 wasted minutes into ~2 seconds. `sleep 2` is a
#    2 s poll cadence, not a synchronisation primitive — the terminal states are absorbing, so the phase we
#    print is the phase that stuck.
wait_pod_phase() { # <pod> <timeout-seconds> <want-phase>
    local pod="$1" timeout="$2" want="$3" waited=0 phase
    while [ "$waited" -lt "$timeout" ]; do
        phase=$(kubectl get "pod/$pod" --ignore-not-found -o jsonpath='{.status.phase}')
        case "$phase" in
        "$want")
            printf '%s' "$phase"
            return 0
            ;;
        Succeeded | Failed)
            # A TERMINAL phase that is not the one we wanted (e.g. we waited for Running and it Failed): stop
            # NOW instead of burning the timeout, and report it as a non-match.
            printf '%s' "$phase"
            return 1
            ;;
        esac
        sleep 2
        waited=$((waited + 2))
    done
    printf 'Timeout(last=%s)' "${phase:-<none>}"
    return 1
}

# ── ONE PLANNED EXECUTION, end to end.
execute_one() { # <exec-json> <node>
    local exec_json="$1" node="$2"
    local key cell runtime cpu probe idle expect geometry
    key=$(execution_key "$exec_json")
    cell=$(field "$exec_json" cell)
    runtime=$(field "$exec_json" runtime)
    cpu=$(field "$exec_json" cpu)
    probe=$(field "$exec_json" probe)
    idle=$(field "$exec_json" idle)
    expect=$(field "$exec_json" expect_throttle)
    geometry=$(field "$exec_json" geometry)

    local subject="l3c-${key}" peer="l3c-${key}-peer" collector
    collector=$(collector_on "$node")
    if [ -z "$collector" ]; then
        printf '  !!! %s: no host-facts collector on node %s — the cell would be unauthenticatable\n' \
            "$key" "$node" >&2
        return 1
    fi

    printf '=== %s  [node=%s runtime=%s cpu=%s probe=%s idle=%s geometry=%s expect_throttle=%s]\n' \
        "$key" "$node" "$runtime" "$cpu" "$probe" "$idle" "$geometry" "$expect"

    # ── LIFECYCLE, BEFORE: delete BOTH pods unconditionally, and WAIT. (`--ignore-not-found` already exits 0;
    #    a `|| true` here would hide a real failure to delete — which is CONTAMINATION, not noise.)
    kubectl delete pod "$subject" "$peer" --ignore-not-found --wait=true
    # ── PRE-FLIGHT: the node must be EMPTY of l3c pods. `sed -n …p` (never `grep`) so "no match" is not an
    #    error status we would then have to swallow.
    local on_node squatters
    on_node=$(kubectl get pods -o jsonpath="{range .items[?(@.spec.nodeName=='${node}')]}{.metadata.name}{'\n'}{end}")
    squatters=$(printf '%s\n' "$on_node" | sed -n 's|^\(l3c-.*\)$|\1|p')
    if [ -n "$squatters" ]; then
        printf '  !!! %s: node %s is NOT EMPTY — these l3c pods are still on it:\n%s\n' \
            "$key" "$node" "$squatters" >&2
        return 1
    fi
    # ── D6: the facts file, the artifact and the window marks are deleted PER EXECUTION. A stale sample from
    #    a previous pod, bracketed against this run's marks, is a fabricated delta the gate cannot see.
    kubectl exec -n kube-system "$collector" -- rm -f \
        "${FACTS_DIR_IN_POD}/${key}.jsonl" "${FACTS_DIR_IN_POD}/${key}-peer.jsonl" \
        "${OUT_DIR_IN_POD}/${key}.json" "${OUT_DIR_IN_POD}/${key}.subject.json" \
        "${OUT_DIR_IN_POD}/${key}.sweep-begin" "${OUT_DIR_IN_POD}/${key}.sweep-end"

    mkdir -p "$OUT/manifests"
    local subject_yaml="$OUT/manifests/${key}.subject.yaml" peer_yaml="$OUT/manifests/${key}.peer.yaml"
    local floor_pod="$subject" ip=""

    case "$geometry" in
    two-pod)
        # ONE ORDER FOR BOTH TWO-POD GEOMETRIES: **the peer LISTENS, so the peer goes first.**
        #   * `session`     — the peer IS the driver: `floor --probe session --listen --listen-addr $(POD_IP)`.
        #                     It runs the sweep ⇒ it writes the artifact and marks the window.
        #   * `tcp-pod2pod` — the peer is the echo: `tcp-echo --listen $(POD_IP):7777`. The SUBJECT runs
        #                     `floor --probe tcp --peer <ip>` ⇒ the subject writes the artifact.
        # (Both peers are LISTENERS in the shipped binaries. Read the usage strings, do not guess: my first
        # draft inverted this geometry and would have rendered a `tcp-echo --connect` that does not exist.)
        render_peer "$exec_json" "$key" "$node" >"$peer_yaml"
        kubectl apply -f "$peer_yaml"
        # Poll, so a peer that FAILS (bad image, OOM, bind error) aborts in ~2 s instead of burning 15 minutes.
        if [ "$(wait_pod_phase "$peer" 900 Running)" != "Running" ]; then
            printf '  !!! %s: the peer pod did not reach Running (it Failed or timed out) — ABORTING the cell\n' \
                "$key" >&2
            return 1
        fi
        ip=$(kubectl get "pod/$peer" -o jsonpath='{.status.podIP}')
        if [ -z "$ip" ]; then
            printf '  !!! %s: the peer pod has no podIP\n' "$key" >&2
            return 1
        fi
        render_subject "$exec_json" "$key" "$node" "$ip" >"$subject_yaml"
        kubectl apply -f "$subject_yaml"
        # NOT `[ … ] && floor_pod=…` : under `set -e` a FALSE test makes that statement return 1 and kills the
        # function. That is the M-class defect that killed the last runner on cell #1 (a `set -u` expansion).
        if [ "$probe" = "session" ]; then
            floor_pod="$peer" # the DRIVER runs the sweep, so IT is the pod that finishes when the measurement does
        fi
        ;;
    single-pod)
        render_subject "$exec_json" "$key" "$node" "" >"$subject_yaml"
        kubectl apply -f "$subject_yaml"
        ;;
    *) probe_die "unknown geometry ${geometry}" ;;
    esac

    local failed=0
    if [ "$geometry" = "two-pod" ]; then
        # Both halves MUST land on the same node, or the "CNI hop" we are measuring is a cross-AZ network
        # hop. `nodeSelector` (NEVER `nodeName`) keeps the scheduler — and with it the anti-affinity M9
        # measured working — in the loop, so this is an ASSERTION, not a hope.
        local subject_node peer_node
        subject_node=$(kubectl get "pod/$subject" -o jsonpath='{.spec.nodeName}')
        peer_node=$(kubectl get "pod/$peer" -o jsonpath='{.spec.nodeName}')
        if [ "$subject_node" != "$peer_node" ]; then
            printf '  !!! %s: subject on [%s] but peer on [%s] — ABORTING the cell\n' \
                "$key" "$subject_node" "$peer_node" >&2
            kubectl delete pod "$subject" "$peer" --ignore-not-found --wait=true
            return 1
        fi
    fi

    # ── WAIT on the pod that runs the SWEEP: it is the one that finishes when the MEASUREMENT is over. Poll
    #    (P2-9/12), so a cell that FAILS mid-sweep aborts in ~2 s instead of holding the node for 25 minutes.
    local sweep_phase
    sweep_phase=$(wait_pod_phase "$floor_pod" "$POD_DEADLINE_SECONDS" Succeeded)
    if [ "$sweep_phase" != "Succeeded" ]; then
        printf '  !!! %s: %s did not Succeed (phase=%s) — NOT published.\n' \
            "$key" "$floor_pod" "$sweep_phase" >&2
        # ── B′ / EVIDENCE PRESERVATION (additive, NOT a gating change). `floor` writes its `--out` artifact
        #    UNCONDITIONALLY — "the artifact is written EVEN when invalid — it is the evidence of what went
        #    wrong" (floor.rs) — but this branch used to SKIP the fetch, so that evidence DIED with the
        #    ephemeral cluster, contradicting floor's own design. ARCHIVE the logs and the artifact best-effort
        #    for a re-examiner, then STILL fail the cell. The archived artifact is NEVER handed to the gate and
        #    NEVER published (it is `<key>.failed-artifact.json`, a name nothing downstream reads); a genuinely
        #    crashed pod that wrote nothing simply leaves nothing to archive — recorded, never swallowed.
        if kubectl logs "pod/$floor_pod" --all-containers >"$OUT/${key}.failed.log" 2>&1; then
            printf '  archived logs → %s (last 40 lines):\n' "$OUT/${key}.failed.log" >&2
            tail -n 40 "$OUT/${key}.failed.log" >&2
        else
            printf '  !!! %s: …and its logs are unreadable too (nothing to archive)\n' "$key" >&2
        fi
        if kubectl exec -n kube-system "$collector" -- test -s "${OUT_DIR_IN_POD}/${key}.json"; then
            if fetch_from_node "$collector" "${OUT_DIR_IN_POD}/${key}.json" "$OUT/${key}.failed-artifact.json"; then
                printf '  archived the failed cell'"'"'s artifact → %s (evidence ONLY, never gated, never published)\n' \
                    "$OUT/${key}.failed-artifact.json" >&2
            fi
        else
            printf '  %s: no artifact on the node to archive (the pod wrote none before it failed)\n' "$key" >&2
        fi
        failed=1
    fi

    # ── THE FLOOR STDOUT LOG (SUCCESS path). The `observed-rendezvous satisfied` line the L3.C-4 BUCKET-1
    #    rendezvous prints — and every `RUN VALID`/`RUN INVALID` line — lives ONLY in `floor`'s container log,
    #    which the pod-delete below destroys. `floor_pod` reached Succeeded here, so its log is readable now.
    #    A PURE ADD (a new `<key>.floor.log`) that changes no measurement or gate logic — an audit trail for the
    #    paid matrix, and what `smoke.sh`'s gVisor-rendezvous verdict greps. `if !` so an unreadable/already-
    #    reaped log NOTES and continues, never aborts (no `2>/dev/null`/`|| true`: stderr is redirected to the
    #    file, not silenced). A cell that FAILED its sweep keeps its `.failed.log` above; a Succeeded one gets
    #    this `.floor.log`.
    if [ "$failed" -eq 0 ]; then
        if ! kubectl logs "pod/$floor_pod" --all-containers >"$OUT/${key}.floor.log" 2>&1; then
            printf '  (note) %s: could not archive the floor STDOUT log to %s\n' "$key" "$OUT/${key}.floor.log" >&2
        fi
    fi

    # ── The evidence, THROUGH THE COLLECTOR (the cell's containers have terminated).
    if [ "$failed" -eq 0 ]; then
        fetch_from_node "$collector" "${OUT_DIR_IN_POD}/${key}.json" "$OUT/${key}.json" || failed=1
    fi
    if [ "$failed" -eq 0 ]; then
        fetch_from_node "$collector" "${FACTS_DIR_IN_POD}/${key}.jsonl" "$OUT/${key}.hostfacts.jsonl" || failed=1
    fi
    # ── THE INSTRUMENT'S OWN CGROUP (two-pod cells). The driver is Guaranteed at an EXPLICIT limit precisely
    #    so this file exists and can answer *"did the pacer itself throttle — and therefore manufacture this
    #    curve?"*. For `tcp-pod2pod` the peer is the ECHO: a throttled echo peer inflates every measured RTT,
    #    so the tail would be the PEER's, not the subject's. CLAUDE.md rule 4 is not a preference — a cell
    #    whose instrument-integrity cannot be READ has not proven it ran outside the subject's cgroup, so it
    #    is not evidence. FAIL CLOSED.
    if [ "$failed" -eq 0 ] && [ "$geometry" = "two-pod" ]; then
        fetch_from_node "$collector" "${FACTS_DIR_IN_POD}/${key}-peer.jsonl" \
            "$OUT/${key}-peer.hostfacts.jsonl" || failed=1
    fi

    # ── THE GATE, RUN ON THE NODE. The window marks' mtimes are set by the HOST kernel and exist only there;
    #    copying them to a laptop would hand the gate a timestamp set by `tar`. The REAL producer's bytes go
    #    to the REAL consumer with no transport in between (CLAUDE.md rule 3).
    if [ "$failed" -eq 0 ]; then
        local uid
        uid=$(kubectl get "pod/$subject" -o jsonpath='{.metadata.uid}')
        if [ -z "$uid" ]; then
            printf '  !!! %s: cannot read the subject pod UID — the facts cannot be bound to THIS run (D6)\n' \
                "$key" >&2
            failed=1
        else
            # RECORDED, because the pod is deleted at the end of this function and the UID dies with it. D6:
            # `--expect-cell` is MATHEMATICALLY INVARIANT to the stale-facts error it was documented to catch
            # (the cell name is identical on every re-run, forever; the term that changes — the pod UID —
            # appears nowhere in the comparison). The UID is the only thing that binds these facts to THIS RUN,
            # so it is kept as evidence and re-used by anything that re-examines the cell (smoke.sh does).
            printf '%s' "$uid" >"$OUT/${key}.pod-uid"
        fi
    fi
    if [ "$failed" -eq 0 ]; then
        # A two-pod / two-container cell's artifact is written by the DRIVER, which cannot see the SUBJECT's
        # cgroup. The subject writes its own facts (`conclave-node --env-out`); absent ⇒ the gate refuses.
        local subject_facts=()
        if [ "$probe" = "session" ] &&
            kubectl exec -n kube-system "$collector" -- test -s "${OUT_DIR_IN_POD}/${key}.subject.json"; then
            subject_facts=(--subject-facts "${OUT_DIR_IN_POD}/${key}.subject.json")
        fi
        # FIND-2-3: the INSTRUMENT'S facts (the driver/echo peer, fetched above) are now READ by the gate, not
        # merely declared "FAIL CLOSED" and left phantom. `--instrument-facts` REFUSES the cell if the pacer
        # (session) or the echo (tcp-pod2pod) throttled DURING the measurement window — a throttled instrument
        # manufactures the curve (rule 4), so a two-pod cell whose peer throttled is not evidence.
        local instrument_facts=()
        if [ "$geometry" = "two-pod" ]; then
            instrument_facts=(--instrument-facts "${FACTS_DIR_IN_POD}/${key}-peer.jsonl")
        fi
        if kubectl exec -n kube-system "$collector" -- l3c-verify \
            --cell "${OUT_DIR_IN_POD}/${key}.json" \
            --host-facts "${FACTS_DIR_IN_POD}/${key}.jsonl" \
            --window-marks "$OUT_DIR_IN_POD" \
            --expect-cell "$key" \
            --expect-pod-uid "$uid" \
            --label-sandbox "$runtime" \
            --label-cpu-limit "$cpu" \
            --label-idle "$idle" \
            --label-expect-throttle "$expect" \
            ${subject_facts[@]+"${subject_facts[@]}"} \
            ${instrument_facts[@]+"${instrument_facts[@]}"} >"$OUT/${key}.verify.txt" 2>&1; then
            printf '  PUBLISH %s\n' "$key"
        else
            printf '  !!! REFUSED %s — NOT published (see %s)\n' "$key" "$OUT/${key}.verify.txt" >&2
            failed=1
        fi
    fi

    # ── LIFECYCLE, AFTER: unconditionally, both pods, and WAIT. The next cell on this node starts clean.
    kubectl delete pod "$subject" "$peer" --ignore-not-found --wait=true
    return "$failed"
}

# ── ONE MEASURED NODE: this replica's executions, SERIALLY (one cell per node at a time).
#    ★ It iterates `enumerate_executions` — THE SAME FUNCTION `--list-cells` prints. The replica filter is a
#      PROJECTION of the one list, never a second list. ★
#    The N replicas run in PARALLEL, one per node. (The correction that cost a review round: the
#    `requiredDuringScheduling` anti-affinity's topologyKey is `kubernetes.io/hostname`, so it forbids two
#    cells PER NODE, not per cluster. It serialized on the ONE-NODE smoke cluster and a VENUE property was
#    promoted into a DESIGN property.)
run_replica() { # <replica> <node>
    local replica="$1" node="$2" exec_json
    while IFS= read -r exec_json; do
        [ "$(field "$exec_json" replica)" = "$replica" ] || continue
        if ! execute_one "$exec_json" "$node"; then
            printf '%s\n' "$(execution_key "$exec_json")" >>"$OUT/failed.$replica"
        fi
    done < <(enumerate_executions)
}

# ── FF5: the smoke's receipt. This runner REFUSES TO START without it. It is bound to the IMAGE DIGEST (the
#    digest check is `require_running_image_digest`, AFTER the collector rolls out — the collector must be
#    running to read its imageID) — NOT to HEAD (P2-8: the smoke's "COMMIT the evidence" step moves HEAD, so a
#    HEAD-equality gate deadlocks; the digest is the immutable binding).
require_preflight() {
    require_tool jq
    [ -f "$PREFLIGHT" ] || probe_die "no PREFLIGHT-OK receipt at $PREFLIGHT.

  \`smoke.sh\` is the MANDATORY EXIT CRITERION (CLAUDE.md rule 3) and the ONLY thing that has ever fed the
  REAL collector's REAL bytes to the REAL gate on a REAL node, in all four geometries. Five separate P0s each
  zeroed a whole 54-cell run on their own. RUN THE SMOKE."
    local ok image
    ok=$(jq -r '.preflight' "$PREFLIGHT")
    [ "$ok" = "OK" ] || probe_die "the preflight receipt does not say OK: $PREFLIGHT"
    image=$(jq -r '.image' "$PREFLIGHT")
    [ "$image" = "$IMAGE" ] || probe_die "the preflight receipt was written for IMAGE=$image but this run uses
  IMAGE=$IMAGE. A smoke that validated a DIFFERENT image has validated nothing about this one."
    jq -e 'all(.verdicts[]; . == "PASS")' "$PREFLIGHT" >/dev/null \
        || probe_die "the preflight receipt carries a verdict that is not PASS: $(jq -c '.verdicts' "$PREFLIGHT")"

    # M4 (FIND-2-8): DEMAND IS A MEASURED FACT. The smoke measured the real pod-slice demand of each cpu:max
    # cadence cell's (runtime, probe, geometry) class — a gVisor slice's includes the sentry tax D9's model
    # OMITS. REFUSE if any ratified `demand_millicores` is >20% BELOW its class's measured demand: D9's
    # `no ⇒ demand ≤ 0.5×quota` legality proof computed from a demand that understates reality passes a control
    # that is really contaminated. (`5·declared < 4·measured` ⟺ `declared < 0.8·measured`, integer-exact.)
    local cell_json runtime probe geometry declared class measured cell_name
    while IFS= read -r cell_json; do
        runtime=$(field "$cell_json" runtime)
        probe=$(field "$cell_json" probe)
        geometry=$(field "$cell_json" geometry)
        declared=$(field "$cell_json" demand_millicores)
        cell_name=$(field "$cell_json" cell)
        class="${runtime}|${probe}|${geometry}"
        measured=$(jq -r --arg c "$class" '.measured_demand[$c] // "none"' "$PREFLIGHT")
        # Only classes the smoke MEASURED (the cpu:max cadence cells) are gated; the rest have no comparand.
        if [ "$measured" = "none" ]; then
            continue
        fi
        # ★ FAIL-CLOSED on a MALFORMED receipt value (NOTE-1) ★ — a present-but-non-integer `measured` (a
        # float / string / `null` from a corrupted receipt) would COERCE TO 0 inside `$((measured * 4))` and
        # silently ADMIT an under-declared cell (fail-OPEN — the `[ "null" -gt 0 ]` class smoke.sh:16 warns of).
        # A demand we cannot read as a positive integer is not evidence; REFUSE. (`… || probe_die` handles the
        # grep exit under `set -e` — no `2>/dev/null`, the STDERR is never silenced.)
        printf '%s' "$measured" | grep -qE '^[1-9][0-9]*$' || probe_die "M4 / FIND-2-8: the preflight receipt's
  measured demand for class \`$class\` is \`$measured\`, not a positive integer. A malformed receipt value must
  fail CLOSED — never coerce to a bash integer error that admits an under-declared cell. Re-run the smoke to
  regenerate $PREFLIGHT."
        if [ "$((declared * 5))" -lt "$((measured * 4))" ]; then
            probe_die "M4 / FIND-2-8: cell \`$cell_name\` declares demand ${declared} mc, but its
  (runtime,probe,geometry) class \`$class\` MEASURED ${measured} mc in the smoke — MORE than 20% higher. The
  ratified demand UNDERSTATES the real pod-slice demand (a gVisor slice carries the sentry tax D9's model
  omits), so this cell's D9 legality proof (\`no ⇒ demand ≤ 0.5×quota\`, \`yes ⇒ demand ≥ 1.5×quota\`) is
  computed from a fiction. Re-derive \`demand_millicores\` for this class from the MEASURED value in
  $PREFLIGHT and re-ratify the matrix — do NOT route around it."
        fi
    done < <(jq -c '.cells[]' "$MATRIX")

    # ★ CEILING-PREFLIGHT TOOTH (bucket 2, rule 7 — the M4 MIRROR) ★ — RATES ARE BOUND TO A MEASURED CEILING.
    # The smoke measured each quota'd class's SUSTAINABLE throughput C (its (runtime,probe,geometry,quota,idle)
    # ceiling — e.g. gVisor cpu=0.5 tcp topped at 3947 ops/s, session-spin at 558, session-backoff at ~1071).
    # A ratified per-cell grid whose LOWEST anchor sits above ½C is a grid the class cannot sustain: every
    # offered rate goes RUN INVALID, the curve is EMPTY, and the cell measures NOTHING (the M2 defect this
    # bucket exists to kill). REFUSE unless `2 × min(rates) ≤ C`, integer-exact (the M4 form).
    # ★ THE KEY CARRIES THE IDLE AXIS (design § THE gVISOR DEEP-PARK CEILING, fix 1) ★ — spin and backoff get SEPARATE ceilings.
    # Without it, the SPIN cell's CPU-bound ceiling (session-spin ~558) lumped onto the BACKOFF cell, which
    # PARKS and has a different (deep-park ~1071) ceiling — a false refusal. Classes the smoke recorded NO
    # ceiling for — cpu:max (unquota'd, no class here) and cadence (sweeps no rate) — are SKIPPED, like M4's `none`.
    local cpu rates min ceiling qclass idle wall r n_r
    # The wall-time budget (split-variance tooth below): the pod deadline LESS the disclosed non-sweep overhead
    # (rendezvous ≤60 s + warmups + artifact write + end-rendezvous ≈ 100 s). Computed once, shared per cell.
    local wall_budget=$((POD_DEADLINE_SECONDS - 100))
    while IFS= read -r cell_json; do
        cpu=$(field "$cell_json" cpu)
        [ "$cpu" = "max" ] && continue # unquota'd — no ceiling class, and 500k is its D10-ruler overlap
        runtime=$(field "$cell_json" runtime)
        probe=$(field "$cell_json" probe)
        geometry=$(field "$cell_json" geometry)
        idle=$(field "$cell_json" idle)
        cell_name=$(field "$cell_json" cell)
        rates=$(cell_rates "$cell_json")
        qclass="${runtime}|${probe}|${geometry}|${cpu}|${idle}"
        ceiling=$(jq -r --arg c "$qclass" '.measured_ceiling[$c] // "none"' "$PREFLIGHT")
        # Only classes the smoke MEASURED a ceiling for are gated (cadence sweeps no rate ⇒ no ceiling class;
        # backoff-session sustained the grid ⇒ no ceiling). The rest have no comparand — SKIP, like M4.
        [ "$ceiling" = "none" ] && continue
        # ★ FAIL-CLOSED on a MALFORMED receipt value (NOTE-1) ★ — same hazard as the M4 tooth above: a
        # present-but-non-integer `ceiling` (a float / string / `null` from a corrupted receipt) would make
        # `[ "$((min * 2))" -gt "$ceiling" ]` a bash integer error ⇒ the `if` evaluates FALSE ⇒ the cell is
        # ADMITTED (fail-OPEN). A ceiling we cannot read as a positive integer is not a ceiling; REFUSE.
        printf '%s' "$ceiling" | grep -qE '^[1-9][0-9]*$' || probe_die "CEILING / bucket-2: the preflight
  receipt's measured ceiling for class \`$qclass\` is \`$ceiling\`, not a positive integer. A malformed receipt
  value must fail CLOSED — never coerce to a bash integer error that admits a below-ceiling-unsustainable grid.
  Re-run the smoke to regenerate $PREFLIGHT."
        min=$(printf '%s' "$rates" | tr ',' '\n' | sort -n | head -1)
        if [ "$((min * 2))" -gt "$ceiling" ]; then
            probe_die "CEILING / bucket-2: cell \`$cell_name\` sweeps a grid whose LOWEST anchor is ${min} ops/s,
  but its class \`$qclass\` MEASURED a sustainable ceiling of only ${ceiling} ops/s in the smoke — so
  2×${min} > ${ceiling}, i.e. the lowest anchor is above ½ the class ceiling. Under that quota every offered
  rate goes RUN INVALID, the curve is EMPTY, and the cell measures nothing (the M2 defect). Re-anchor
  \`rates\` for this class at or below ½ the MEASURED ceiling in $PREFLIGHT and re-ratify — do NOT route
  around it."
        fi

        # ★ WALL-TIME PREFLIGHT TOOTH — SPLIT-VARIANCE (design § THE B′ MATRIX TIMEOUT, item 2) ★ — THE SWEEP
        # MUST FIT THE POD DEADLINE. A cell's per-anchor cost splits on where the anchor sits vs its class
        # ceiling C, because the two regimes carry DIFFERENT box-variance:
        #   * RATE-BOUND anchors (2r ≤ C): the pacer clocks the sends at exactly r/s, so the cost is n(r)/r with
        #     NO margin — a DETERMINISTIC, box-INDEPENDENT quantity (proven: the 963 s projection for
        #     session2pod-spin matched that cell's own smoke HOST-WINDOW observed_ns to 0.2 %). Cheap to keep.
        #   * CEILING-BOUND anchors (2r > C): the class pins at ≈C REGARDLESS of the offered rate, so the cost is
        #     n(r)/C — and THIS is where a slower box bites, so budget for C HALVING: 2 × n(r)/C.
        # REFUSE unless `Σ_{2r≤C} n(r)/r + 2·Σ_{2r>C} n(r)/C ≤ pod_deadline − 100`. The pre-trim B′ grid projects
        # ~9224 s against C≈1109 (and TIMED OUT all 9 runs); the trimmed grid projects ~570 s; session2pod-spin's
        # 100,250,5000 projects ~1226 s and STAYS (its low anchors are rate-bound valid data — NOT B′'s redundant
        # above-ceiling points). samples_for_rate(r,N) = min(N, max(SAMPLE_FLOOR, r × MAX_MEASURE_SECONDS)) —
        # harness.rs:224 is the authority (SAMPLE_FLOOR :65 = 50000, MAX_MEASURE_SECONDS :58 = 30); the Rust
        # computes the real per-rate n at run time, this is the offline projection. Integer-exact; each rate
        # fail-closed as a positive integer; C already validated above; the offline mirror is
        # `bench/tests/l3c_matrix_manifest.rs` (rule 7).
        local sample_floor=50000 max_measure_seconds=30
        wall=0
        for r in $(printf '%s' "$rates" | tr ',' ' '); do
            printf '%s' "$r" | grep -qE '^[1-9][0-9]*$' || probe_die "WALL-TIME / B′: cell \`$cell_name\` has a
  non-integer offered rate \`$r\` in grid \`$rates\` — a rate we cannot read as a positive integer cannot be
  projected against the pod deadline. Fail CLOSED; re-ratify."
            n_r=$((r * max_measure_seconds))
            [ "$n_r" -lt "$sample_floor" ] && n_r=$sample_floor
            [ "$n_r" -gt "$SAMPLES" ] && n_r=$SAMPLES
            if [ "$((r * 2))" -le "$ceiling" ]; then
                # RATE-BOUND (2r ≤ C): deterministic pacing, no margin.
                wall=$((wall + n_r / r))
            else
                # CEILING-BOUND (2r > C): pinned at ≈C; budget for C halving on a slower box (2 × n(r)/C).
                wall=$((wall + 2 * (n_r / ceiling)))
            fi
        done
        printf '  WALL-TIME (split-variance): %s sweeps %s against C=%s ⇒ ~%ss (must be ≤ %ss = %ss deadline − 100s overhead)\n' \
            "$cell_name" "$rates" "$ceiling" "$wall" "$wall_budget" "$POD_DEADLINE_SECONDS"
        if [ "$wall" -gt "$wall_budget" ]; then
            probe_die "WALL-TIME / B′ (design § THE B′ MATRIX TIMEOUT): cell \`$cell_name\` sweeps grid \`$rates\`
  against its class \`$qclass\` ceiling of ${ceiling} ops/s ⇒ a split-variance projected sweep of ~${wall}s, MORE
  than the ${wall_budget}s budget (${POD_DEADLINE_SECONDS}s pod deadline − 100s non-sweep overhead). Each anchor
  above ½C pins at ≈${ceiling} ops/s and costs 2×n(r)/${ceiling}s, so the sweep OVERRUNS the deadline and TIMES
  OUT (FACT B: the pre-trim B′ grid projected ~9224s and timed out all 9 runs). Trim the grid so its
  above-ceiling anchors fit the budget, and re-ratify — do NOT raise the pod deadline to route around a class
  that cannot sweep the grid in time."
        fi
    done < <(jq -c '.cells[]' "$MATRIX")

    printf 'PREFLIGHT-OK accepted: image=%s (git provenance=%s)\n' "$image" "$(jq -r '.git' "$PREFLIGHT")"
}

# ── P2-8 / SEC-1: bind the receipt to the IMAGE DIGEST, on EVERY measured node's collector — not just
#    `.items[0]`. The campaign runs N=3 replicas, one collector per node, and the ~54 SUBJECT pods carry the
#    tag@digest ref that `build-image.sh` now emits, so containerd resolves them BY DIGEST regardless of pull
#    policy. But a mutable tag can still be re-pushed between the smoke and this run, and a collector that
#    happened to pull earlier would run OLD bytes while a peer runs new ones. Checking a single item would
#    authenticate ONE of three nodes and leave the other two — where cells actually run in parallel — bound to
#    nothing. Run AFTER the collector rolls out (its imageID is only readable when it is Running).
require_running_image_digest() {
    local receipt running_ids id count
    receipt=$(jq -r '.image_digest' "$PREFLIGHT")
    [ -n "$receipt" ] || probe_die "the preflight receipt carries no image_digest — nothing to bind the
  running collectors to (P2-8)."
    running_ids=$(kubectl get pods -n kube-system -l name=l3c-hostfacts \
        -o jsonpath='{range .items[*]}{.status.containerStatuses[0].imageID}{"\n"}{end}' | sed -n '/[^[:space:]]/p')
    [ -n "$running_ids" ] || probe_die "no collector is reporting a container imageID — the receipt cannot be
  bound to the image DIGEST (P2-8). No l3c-hostfacts pod is Running with a container status."
    count=0
    while IFS= read -r id; do
        count=$((count + 1))
        [ "$id" = "$receipt" ] || probe_die "the smoke validated collector image DIGEST
    $receipt
  but a collector now running on the matrix cluster reports
    $id
  A mutable tag ($IMAGE) was re-pushed between the smoke and this run — the smoke validated a DIFFERENT image,
  or the N collectors do not all run the same bytes. Re-run the smoke against the image this matrix will use."
    done <<EOF
$running_ids
EOF
    printf 'IMAGE-DIGEST accepted on %s collector(s): %s\n' "$count" "$receipt"
}

main() {
    # Lift the optional `--only-cell <name>` filter out of the args from ANY position, leaving the MODE ($1)
    # and its operand (`--render-manifests`'s DIR at $2) exactly where the case below expects them. `set -u` is
    # on, so re-set the positionals through a guarded empty-array expansion (bash 3.2-safe).
    local -a rest=()
    while [ "$#" -gt 0 ]; do
        case "$1" in
        --only-cell)
            ONLY_CELL="${2:?--only-cell requires a cell name}"
            shift 2
            ;;
        *)
            rest+=("$1")
            shift
            ;;
        esac
    done
    if [ "${#rest[@]}" -gt 0 ]; then
        set -- "${rest[@]}"
    else
        set --
    fi

    case "${1:---run}" in
    --list-cells)
        enumerate_executions
        exit 0
        ;;
    --render-manifests)
        IMAGE="${IMAGE:-IMAGE-NOT-SET}"
        render_all_manifests "${2:?--render-manifests requires a directory}"
        exit 0
        ;;
    --run) ;;
    *)
        usage
        exit 2
        ;;
    esac

    require_tool kubectl jq sed
    IMAGE="${IMAGE:?set IMAGE to the ECR ref}"
    # SEC-7: `$IMAGE` is substituted into every manifest by `render()`, which builds a `sed s|__IMAGE__|…|`.
    # The components `build-image.sh` produces cannot contain these, but a HAND-TYPED `IMAGE` is the intended
    # input path, and a `|` would break out of the sed replacement (an `&` its own hazard). The `@` in the new
    # `tag@digest` ref is fine — it is not in the set. The guarantee lives where the assumption is USED.
    case "$IMAGE" in
    *[\|\&\\]*) probe_die "IMAGE contains one of \`| & \\\` — it is substituted into every manifest via a
  \`sed s|__IMAGE__|\$IMAGE|\` and those characters would break the replacement. A legitimate ECR ref
  (\`<acct>.dkr.ecr.<region>.amazonaws.com/<repo>:<tag>@sha256:<digest>\`) contains none of them." ;;
    esac
    require_preflight
    mkdir -p "$OUT" "$OUT/manifests"

    # P2: the DaemonSets are not optional — without the collector there are NO host facts and every cell is
    # refused AFTER the run is paid for. APPLY them (idempotent), then ASSERT the rollout. Applying here and
    # not in a runbook step is deliberate: the smoke runs on its OWN cluster, which it destroys, so the matrix
    # cluster has never seen them. "The operator remembers to apply the collector" is not a mechanism.
    # ★ SEQUENCE THE APPLIES (P1-4). ★ The collector reads `runsc --version` ONCE at startup and the gate
    # REFUSES a gVisor cell whose `runtime_version` is `LookupFailed`. Apply BOTH and wait on BOTH and the
    # collector can start before the installer's `cp runsc` lands ⇒ a PERMANENT LookupFailed ⇒ every cell on
    # that node refused. So the installer's rollout must COMPLETE before the collector is even applied.
    kubectl apply -f "$HERE/gvisor-installer.yaml"
    kubectl -n kube-system rollout status ds/gvisor-installer --timeout=10m
    render "$HERE/hostfacts-collector.yaml" "IMAGE=$IMAGE" | kubectl apply -f -
    kubectl -n kube-system rollout status ds/l3c-hostfacts --timeout=5m

    # The GATE must EXIST where we will run it, ON EVERY NODE — a bare `l3c-verify` that is not there exits
    # 127, the `if` takes the else branch, and EVERY cell prints "REFUSED": a missing binary masquerading as
    # the gate. SEC-1: the gate runs on EACH collector (the window marks' host-set mtimes exist only on that
    # node), and the N replicas run in parallel, so probing `.items[0]` alone leaves two nodes' gates unproven.
    local all_collectors collector
    all_collectors=$(kubectl get pods -n kube-system -l name=l3c-hostfacts \
        -o jsonpath='{range .items[*]}{.metadata.name}{"\n"}{end}' | sed -n '/[^[:space:]]/p')
    [ -n "$all_collectors" ] || probe_die "no l3c-hostfacts pod exists — no cell could be authenticated"
    for collector in $all_collectors; do
        kubectl exec -n kube-system "$collector" -- l3c-verify --help >/dev/null \
            || probe_die "l3c-verify is not runnable inside collector $collector — the gate would be a missing
  binary on that node, and every cell run there would be REFUSED after the run is paid for."
    done

    # P2-8: NOW that the collector is running, bind the smoke's receipt to the image DIGEST it actually runs.
    require_running_image_digest

    # N MEASURED NODES, one replica each. D8 ratified N=3×M=3 and `cluster.yaml` provisions exactly three. A
    # run on fewer is NOT the ratified reduction, and DEBT-7 cannot close on a single draw from a lottery S0.4
    # measured at 5.35× spread.
    local nodes replicas node_count
    nodes=$(kubectl get nodes -l conclave/role=measured -o jsonpath='{range .items[*]}{.metadata.name}{"\n"}{end}')
    replicas=$(jq -r '.replicas' "$MATRIX")
    node_count=$(printf '%s\n' "$nodes" | sed -n '/[^[:space:]]/p' | wc -l | tr -d ' ')
    [ "$node_count" -eq "$replicas" ] || probe_die "the matrix ratifies N=$replicas replicas but the cluster
  has $node_count measured nodes. One cell per node at a time, one replica per node, in parallel — that is
  what N=$replicas MEANS. Fix the cluster; do not reduce the plan."

    # ── CLAIM 10 (DISCLOSED, rule-8 LIVE read — NEVER gated). For EACH measured node: its allocatable CPU and
    #    the SUM of already-scheduled pod CPU requests (the DaemonSets are running by now — the applies above —
    #    and no matrix cell has launched, so this is the daemonset+system request FLOOR). Resolves claim 10 —
    #    could a cpu=3.5 (3500m Guaranteed) gVisor cell EVER fit: allocatable − requests ≥ 3500m? The
    #    `gvisor-cpu3-*` cell is DROPPED regardless (illegal under the ½-quota demand rule), so this NEVER gates;
    #    it EMITS the honest covariate the last run left blind — the RC8-shaped silent obligation the ~3695mc
    #    figure in this file had no live read for. A `set +e` WINDOW (not a swallow) so a kubectl error PRINTS
    #    and the disclosed read continues, never aborts the matrix; an EMPTY allocatable is ANNOUNCED, not hidden
    #    (no `2>/dev/null`/`|| true` — the RC8 positive control is that allocatable.cpu is known-present on a
    #    Ready node, so a blank means the read, not the fact, is missing).
    printf '\n=== CLAIM-10: measured-node allocatable CPU vs scheduled requests (DISCLOSED, rule 8 — never gated) ===\n'
    : >"$OUT/node-allocatable.jsonl"
    local mnode alloc req
    for mnode in $nodes; do
        set +e
        alloc=$(kubectl get node "$mnode" -o jsonpath='{.status.allocatable.cpu}')
        # `describe node`'s "Allocated resources" cpu row is the SUM of scheduled pods' cpu requests.
        req=$(kubectl describe node "$mnode" | awk '/Allocated resources:/{f=1} f && $1=="cpu"{print $2, $3; exit}')
        set -e
        [ -n "$alloc" ] || printf '  !!! node=%s: allocatable.cpu read produced NOTHING — a silent obligation (rule 8)\n' "$mnode" >&2
        printf '  node=%s  allocatable.cpu=%s  scheduled_cpu_requests=%s  (a cpu=3.5 / 3500m cell fits iff allocatable−requests≥3500m)\n' \
            "$mnode" "${alloc:-<empty>}" "${req:-<none>}"
        printf '{"node":"%s","allocatable_cpu":"%s","scheduled_cpu_requests":"%s"}\n' \
            "$mnode" "$alloc" "$req" >>"$OUT/node-allocatable.jsonl"
    done

    # Render EVERY planned manifest and validate it client-side. A broken template must cost five seconds,
    # not the price of the matrix (five P0s in one round were manifest defects that nobody had executed).
    printf 'validating every planned manifest client-side (no cluster spend)…\n'
    render_all_manifests "$OUT/manifests-preflight"
    local manifest
    for manifest in "$OUT/manifests-preflight"/*.yaml; do
        kubectl create --dry-run=client -f "$manifest" >/dev/null \
            || probe_die "a planned manifest does not even parse: $manifest"
    done
    printf 'every planned manifest parses.\n'

    rm -f "$OUT"/failed.*

    local replica=1 node
    for node in $nodes; do
        run_replica "$replica" "$node" &
        replica=$((replica + 1))
    done
    wait

    printf '\n==================== L3.C MATRIX COMPLETE ====================\n'
    printf 'artifacts: %s\n' "$OUT"
    # No `cat … || true`: a glob that matches nothing is not a failure to swallow, it is a loop that runs
    # zero times.
    local failures="" failure_file
    for failure_file in "$OUT"/failed.*; do
        [ -e "$failure_file" ] || continue
        failures="${failures}$(cat "$failure_file")
"
    done
    if [ -n "$failures" ]; then
        printf '\nREFUSED / FAILED executions — NOT evidence, NOT published:\n%s' "$failures"
        printf '\nA refusal is the gate WORKING. Fix the cell, or record why it cannot run — do NOT route around it.\n'
    fi
    printf '\nNOW DESTROY THE CLUSTER:\n'
    printf '  eksctl delete cluster -f %s/cluster.yaml --disable-nodegroup-eviction\n' "$HERE"
}

# EXECUTED ⇒ run the matrix. SOURCED ⇒ define the functions and do nothing else.
#
# `smoke.sh` SOURCES this file and calls `execute_one` on REAL cells from THE RATIFIED MATRIX. That is the
# whole point of FF5: the smoke must exercise the code the campaign will actually run, on the cells the
# campaign will actually run — not a parallel implementation of it that agrees with itself. (The last smoke
# had its own copy of the cell pipeline AND its own copy of the evidence-reading logic. Both drifted. One of
# them then printed a fabricated design verdict out of a schema mismatch.)
if [ "${BASH_SOURCE[0]}" = "${0}" ]; then
    main "$@"
fi
