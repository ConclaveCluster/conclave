#!/usr/bin/env bash
# L3.C — **FF1: THE POSITIVE CONTROL IS PART OF THE PROBE.** (CLAUDE.md rule 8 / RC8.)
#
# ═══════════════════════════════════════════════════════════════════════════════════════════════════════
#   A NULL RESULT FROM A PROBE THAT HAS NEVER PRODUCED A POSITIVE IS NOT A FACT — IT IS THE PROBE'S SILENCE.
# ═══════════════════════════════════════════════════════════════════════════════════════════════════════
#
# What this file is for, precisely (it is not a style guide — it is the generalization of a real defect):
#
#   `find` is NOT in `amazonlinux:2023`. It exited **127**. A `2>/dev/null` ate the error, the empty string
#   read as "no cgroup exists", and **THREE false verdicts — the premises of a REDESIGN — were a missing
#   binary.** The same swallowed 127 produced the (now retracted) claim that `crictl` is absent from the node.
#   Reading host `/proc/<pid>/*` without `hostPID: true` returns empty, which a first cut then DEFAULTED to
#   `runc` — mislabelling every gVisor cell.
#
# The failure is DIRECTIONAL: an unauthenticated probe fails toward *"nothing is there"* / *"it's the
# default"*, and **a null is exactly the shape of a design conclusion.** So: before any silence is believed,
# the instrument proves itself on a case whose answer is KNOWN — and it does so **inside the probe**, not in
# an operator's memory.
#
# ── HOW IT IS WIRED (a preamble nobody sources is a wish) ──────────────────────────────────────────────
#   * `run-matrix.sh` and `smoke.sh` **source** it (`. lib/probe.sh`) and call `require_tool` before the
#     first command whose output becomes evidence.
#   * The **host-facts collector DaemonSet** EXECUTES it as its own pre-flight —
#     `bash /usr/local/lib/l3c/probe.sh authenticate-host && exec l3c-hostfacts …` — so the collector cannot
#     produce one byte of evidence unless the host PID namespace and the host cgroupfs are demonstrably
#     visible to it. It is shipped into the image by `deploy/l3c/Dockerfile`.
#
# ── THE RULES IT ENFORCES ─────────────────────────────────────────────────────────────────────────────
#   * A missing tool is a **LOUD DEATH THAT NAMES THE TOOL**, before the evidence command runs. A
#     `require_tool` that warns and continues is `2>/dev/null` with extra steps: the empty result still
#     reaches the artifact and the silence is still read as a fact.
#   * `2>/dev/null` and `|| true` are FORBIDDEN on any command whose output becomes evidence — enforced as a
#     greppable lint over `deploy/l3c/**/*.sh` by
#     `bench/tests/l3c_probe_authentication.rs::no_evidence_shell_silences_stderr_or_swallows_a_failure`.
#     **STDOUT may be quiet; STDERR is EVIDENCE.**
#   * Nothing here writes to STDOUT when sourced. `run-matrix.sh --list-cells` prints JSON on stdout and a
#     single stray banner would corrupt the ratified-parameter oracle's input.
#
# Bash 3.2 compatible (macOS ships bash 3.2 as `/bin/bash`; the test invokes plain `bash`).

# The host's init, as the kernel reports it through `/proc/1/exe`. On an EKS AL2023 node PID 1 is systemd.
# Without `hostPID: true` PID 1 is the CONTAINER's own entry process — which is exactly the failure this
# check exists to catch, and it is why the check NAMES what it actually saw.
L3C_HOST_INIT_NAMES="systemd init"

# The cgroup-v2 directory whose existence we KNOW on a Kubernetes node: the kubelet's own pod hierarchy.
# `require_cgroupfs` uses it as its POSITIVE CONTROL — if the instrument cannot see a directory that
# demonstrably exists, its report that "this cell has no cgroup" is the instrument's silence, not a fact.
L3C_CGROUP_POSITIVE_CONTROL="kubepods.slice kubepods"

# A loud death. STDERR, always — the operator must see WHAT was missing, not a blank result.
probe_die() {
    printf 'l3c-probe FATAL: %s\n' "$*" >&2
    exit 1
}

# `require_tool <name>…` — every named tool must be on PATH. Exits NON-ZERO NAMING THE TOOL otherwise.
#
# WHY IT EXITS RATHER THAN RETURNS: the caller's next line is the evidence command. A warn-and-continue
# would let the evidence command run without its dependency, produce an empty result, and hand that emptiness
# to a design decision. `find` exited 127 exactly once and cost this slice a redesign.
require_tool() {
    if [ "$#" -eq 0 ]; then
        probe_die "require_tool: called with no tool name (the probe cannot authenticate nothing)"
    fi
    for _tool in "$@"; do
        # stdout is silenced (the path is not evidence); STDERR IS NOT. A missing tool dies below, named.
        if ! command -v "$_tool" >/dev/null; then
            # NOTE: this message deliberately does NOT spell out the redirection it is warning about — the
            # greppable lint in `bench/tests/l3c_probe_authentication.rs` scans every non-comment line of every
            # shell here, and it is RIGHT to: a lint with an opt-out marker is a lint that dies. Caught by
            # running it.
            probe_die "required tool \`$_tool\` is NOT on PATH (PATH=$PATH).

  This probe REFUSES to run without it. It does not warn-and-continue, because the empty output of a tool that
  does not exist is INDISTINGUISHABLE from the empty output of a tool that found nothing — and this slice has
  already published three false verdicts, and one retracted claim, on exactly that confusion: \`find\` is not
  in amazonlinux:2023, it exited 127, the error was SILENCED, and the empty string was read as a measurement."
        fi
    done
    unset _tool
}

# `require_host_pid` — PROVE we are in the HOST's PID namespace before reading any host `/proc/<pid>/exe`.
#
# THE DEFECT IT CATCHES: without `hostPID: true`, the host's PIDs do not exist in this namespace. Every
# `readlink /proc/<pid>/exe` returns nothing, the sandbox identity degrades to "no procs found", and a first
# cut DEFAULTED that to `runc` — silently mislabelling every gVisor cell. `absent` != `null` != `0`.
#
# THE POSITIVE CONTROL: `/proc/1/exe` must resolve to the HOST's init (`systemd`). If we can read it and it
# is the host's init, the namespace is genuinely shared. If PID 1 is our own container's entry process, we
# are in a private namespace — and the probe says SO, naming what it saw, instead of returning silence.
require_host_pid() {
    require_tool readlink basename
    if [ ! -e /proc/1/exe ]; then
        probe_die "/proc/1/exe does not exist — this is not a Linux /proc, so no host process can be
  identified. Every sandbox-identity lookup would return empty, and empty has already been read as \`runc\`."
    fi
    _init_exe=$(readlink /proc/1/exe) || probe_die "cannot readlink /proc/1/exe — \`privileged: true\` and
  \`hostPID: true\` are both required to read the host's init. An unreadable link is NOT evidence of anything."
    _init_name=$(basename "$_init_exe")
    for _known in $L3C_HOST_INIT_NAMES; do
        if [ "$_init_name" = "$_known" ]; then
            unset _init_exe _init_name _known
            return 0
        fi
    done
    probe_die "PID 1 is \`$_init_exe\`, which is NOT the host's init (expected one of: $L3C_HOST_INIT_NAMES).

  ⇒ THIS PROCESS IS NOT IN THE HOST PID NAMESPACE. \`hostPID: true\` is missing from the manifest. Every host
  /proc read would return EMPTY, and this slice has already shipped a collector that defaulted that emptiness
  to \`runc\` — labelling a real gVisor cell as unsandboxed. REFUSING rather than guessing."
}

# `require_cgroupfs [root]` — PROVE the HOST's cgroup-v2 tree is mounted here, with a POSITIVE CONTROL.
#
# THE DEFECT IT CATCHES: a `hostPath: /` mount does NOT include `/sys` (submounts are not recursive), so
# `/sys/fs/cgroup` inside the collector was EMPTY — and an empty cgroup tree reads as "no cell is throttling".
#
# `root` is injectable (the `env::capture(root)` pattern the Rust side already uses) so this function is
# executable against a synthetic fixture tree on a laptop, not only on a node.
require_cgroupfs() {
    _root="${1:-/sys/fs/cgroup}"
    if [ ! -d "$_root" ]; then
        probe_die "cgroup root $_root is not a directory — the host cgroup tree is NOT mounted. Every
  throttling counter would be unreadable, and an unreadable counter has already published as \`0\`."
    fi
    if [ ! -f "$_root/cgroup.controllers" ]; then
        probe_die "$_root/cgroup.controllers is absent — this is not a cgroup-v2 hierarchy. The whole L3.C
  measurement reads cgroup-v2 \`cpu.max\`/\`cpu.stat\`; on v1 they do not exist and every read returns empty."
    fi
    # ★ THE POSITIVE CONTROL ★ — find something we KNOW is there. If the instrument cannot see the kubelet's
    # own pod hierarchy, then its silence about a CELL's cgroup is the INSTRUMENT's silence, not a measurement.
    # Pure shell globbing: NO `find` (which is what started all of this).
    for _known in $L3C_CGROUP_POSITIVE_CONTROL; do
        if [ -d "$_root/$_known" ]; then
            unset _root _known
            return 0
        fi
    done
    probe_die "POSITIVE CONTROL FAILED: none of ($L3C_CGROUP_POSITIVE_CONTROL) exists under $_root.

  The kubelet's pod hierarchy is not visible from here, so this instrument CANNOT see a cell's cgroup at all.
  Its report that a cell 'has no cgroup' would be its OWN blindness — which is precisely how three false
  'NO CGROUP FOUND' verdicts became the premises of a redesign. REFUSING."
}

# `require_host_binary <path>…` — PROVE the node's own binaries are visible under the host mount, before a
# fact that depends on one is read as a silence.
#
# THE DEFECT IT CATCHES (P1-4 / FF1): the collector reads `<host-root>/usr/local/bin/runsc --version` ONCE at
# startup; the gate REFUSES any gVisor cell whose `runtime_version` is `LookupFailed`. If the collector starts
# before the `gvisor-installer` DaemonSet's `cp runsc …/usr/local/bin/` has landed, that read fails, the fact
# LATCHES to `LookupFailed`, and EVERY cell on that node is refused for the life of the collector — a silence
# read as a permanent verdict, on a paid, non-reproducible cluster. `run-matrix.sh`/`smoke.sh` now sequence the
# installer's rollout ahead of the collector; this is the belt-and-braces that dies LOUDLY NAMING `runsc` if
# the race is ever lost anyway, instead of latching the silence.
require_host_binary() {
    if [ "$#" -eq 0 ]; then
        probe_die "require_host_binary: called with no path (the probe cannot authenticate nothing)"
    fi
    for _bin in "$@"; do
        if [ ! -x "$_bin" ]; then
            probe_die "required host binary \`$_bin\` is missing or not executable.

  This probe REFUSES to run without it. The host-facts collector reads \`runsc --version\` here ONCE, and the
  gate REFUSES a gVisor cell whose \`runtime_version\` could not be read — so a collector that started before the
  gvisor-installer finished copying \`runsc\` would latch that failure and refuse EVERY cell on this node,
  silently. A missing binary is NAMED, not swallowed."
        fi
    done
    unset _bin
}

# `probe_authenticate_host` — the collector's pre-flight, in ONE call. Run BEFORE the first byte of evidence.
#
# The node's `runsc` is required here too: it is the binary the collector reads to answer `runtime_version`,
# and a gVisor cell has no authenticatable identity without it. Its path is the host root's `usr/local/bin/runsc`
# — derived from the cgroup-root argument (the collector mounts the host under `/host` and passes
# `/host/sys/fs/cgroup`), so on the node it is `/host/usr/local/bin/runsc` and on a bare host it is
# `/usr/local/bin/runsc`.
probe_authenticate_host() {
    require_tool readlink basename cat
    require_host_pid
    _cgroup_root="${1:-/sys/fs/cgroup}"
    require_cgroupfs "$_cgroup_root"
    _host_root="${_cgroup_root%/sys/fs/cgroup}"
    require_host_binary "${_host_root}/usr/local/bin/runsc"
    printf 'PROBE-AUTH-OK host_init=%s cgroup_root=%s runsc=%s\n' \
        "$(readlink /proc/1/exe)" "$_cgroup_root" "${_host_root}/usr/local/bin/runsc"
    unset _cgroup_root _host_root
}

# Executed directly (`bash lib/probe.sh authenticate-host`) ⇒ run the named check. SOURCED ⇒ define functions
# and print NOTHING (a stray stdout line would corrupt `run-matrix.sh --list-cells`, whose stdout is parsed).
if [ "${BASH_SOURCE[0]}" = "${0}" ]; then
    case "${1:-}" in
        authenticate-host) probe_authenticate_host "${2:-/sys/fs/cgroup}" ;;
        *)
            printf 'usage: probe.sh authenticate-host [cgroup-root]\n' >&2
            printf '   or: . probe.sh   # then: require_tool <t>… | require_host_pid | require_cgroupfs [root]\n' >&2
            exit 2
            ;;
    esac
fi
