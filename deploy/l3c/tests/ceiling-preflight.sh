#!/usr/bin/env bash
# Self-checking proof of require_preflight's CEILING and WALL-TIME teeth (L3C-4 BUCKET 2 + § THE B′ MATRIX
# TIMEOUT, the M4 mirror / rule 7).
#
# The CEILING tooth REFUSES a quota'd cell whose `2 × min(rates)` exceeds its (runtime|probe|geometry|cpu|idle)
# class's SMOKE-MEASURED ceiling C, and ACCEPTS one where `2 × min(rates) <= C`. The WALL-TIME tooth
# (split-variance) additionally REFUSES a ceiling-CLEARING grid whose above-ceiling anchors cannot sweep within
# the pod deadline. This drives the REAL require_preflight (SOURCED from run-matrix.sh — rule 3: the real
# function on real bytes, never a re-implemented mirror) with a synthetic PREFLIGHT receipt + a synthetic
# single-cell MATRIX, toggling only the cell's `rates`.
#
# ★ STDERR IS EVIDENCE — never hidden. ★ require_preflight prints its REFUSAL REASON to stderr, so this test
# BRANCHES on the exit code (never swallowing the failure) and never silences stderr — the evidence-shell guard
# enforces exactly this, and it is right. Only the noisy "accepted" STDOUT is dropped; the REFUSE arm's stderr
# is captured to a FILE so this test can ASSERT the refusal NAMES the ceiling. Exit 0 iff both arms behave AND
# the refusal is legible.
set -euo pipefail

SELF_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"

# SOURCED ⇒ run-matrix.sh defines its functions (require_preflight, field, cell_rates, probe_die, require_tool)
# and runs NOTHING (its `main` is guarded by `[ "${BASH_SOURCE[0]}" = "${0}" ]`). IMAGE must be set before the
# source only because require_preflight compares the receipt image to it; the top level does not require it.
export IMAGE="ceiling-preflight-test:pinned@sha256:0000000000000000000000000000000000000000000000000000000000000000"
# shellcheck source=/dev/null
. "${SELF_DIR}/../run-matrix.sh"

work="$(mktemp -d)"
trap 'rm -rf "${work}"' EXIT
export PREFLIGHT="${work}/preflight.json"
export MATRIX="${work}/matrix.json"

# A receipt valid enough to REACH the ceiling tooth: preflight OK, image match, all verdicts PASS, an EMPTY
# measured_demand (so the M4 demand tooth skips every cell), and measured ceilings keyed EXACTLY as
# require_preflight builds `qclass`: runtime|probe|geometry|cpu|IDLE (the idle axis, design § THE gVISOR DEEP-PARK CEILING fix 1).
# Carries THREE: the gVisor cpu=0.5 tcp class ($1, the raw JSON fragment — `3947` healthy, a malformed shape for
# the NOTE-1 arm), plus a session-two-pod SPIN ceiling (250, CPU-bound) and BACKOFF ceiling (1071, deep-park) —
# DELIBERATELY different, so the idle-axis arm below can prove a backoff cell is gated against ITS OWN ceiling,
# not the spin's (the exact lumping bug the idle axis fixes).
write_preflight() {
    cat >"${PREFLIGHT}" <<JSON
{ "preflight":"OK",
  "image":"${IMAGE}",
  "git":"ceiling-preflight-test",
  "image_digest":"sha256:test",
  "verdicts":["PASS"],
  "measured_demand":{},
  "measured_ceiling":{ "gvisor|tcp|single-pod|0.5|none": $1,
                       "gvisor|session|two-pod|0.5|spin": 250,
                       "gvisor|session|two-pod|0.5|backoff": 1071,
                       "gvisor|session|two-pod|0.5": 250 } }
JSON
}
# ★ THE LAST ENTRY IS A REVERT-TRAP ★ — a STALE non-idle-keyed spin ceiling (250) under the OLD `…|cpu` key. The
# fixed idle-keyed lookup NEVER reads it (the backoff cell reads `…|0.5|backoff` = 1071). But if the idle axis
# were REVERTED (qclass drops `|idle`), the backoff cell's lookup would fall back to this 250 and the idle-axis
# arm below would REFUSE 2×250=500 > 250 ⇒ RED. A real fixed-smoke receipt carries no such entry; it is here
# ONLY so a revert of the idle axis reddens this test instead of silently re-introducing the false refusal.
write_preflight 3947

# One quota'd gVisor cpu=0.5 tcp cell (idle=none) whose rates are $1.
write_matrix() {
    cat >"${MATRIX}" <<JSON
{ "replicas":1, "runs":1, "driver_cpu":"2000m", "cells":[
  { "cell":"gvisor-cpu05-tcp", "runtime":"gvisor", "cpu":"0.5", "probe":"tcp",
    "metric":"tcp-rt", "idle":"none", "expect_throttle":"no",
    "demand_millicores":1000, "geometry":"single-pod", "rates":"$1" } ] }
JSON
}

# One quota'd gVisor cpu=0.5 session two-pod BACKOFF cell whose rates are $1 (for the idle-axis arm).
write_backoff_matrix() {
    cat >"${MATRIX}" <<JSON
{ "replicas":1, "runs":1, "driver_cpu":"2000m", "cells":[
  { "cell":"gvisor-cpu05-session2pod-backoff", "runtime":"gvisor", "cpu":"0.5", "probe":"session",
    "metric":"session-pod2pod-rt", "idle":"backoff", "expect_throttle":"open",
    "demand_millicores":1000, "geometry":"two-pod", "rates":"$1" } ] }
JSON
}

# ── ACCEPT arm: 2 × min(500) = 1000 <= C=3947 ⇒ require_preflight must SUCCEED. probe_die EXITS on refusal, so
#    run it in a SUBSHELL and BRANCH on the exit — never swallowing the failure. Only the noisy "accepted" STDOUT is dropped;
#    stderr stays visible (it is empty on acceptance — and if it is NOT, that evidence reaches the terminal).
write_matrix "500,1000,2000,5000"
if ( require_preflight ) >/dev/null; then
    :
else
    echo "FAIL: require_preflight REFUSED a cell whose 2×min(rates)=1000 <= C=3947 — the ceiling tooth is too strict" >&2
    exit 1
fi

# ── REFUSE arm: 2 × min(2000) = 4000 > C=3947 ⇒ the ceiling tooth must FIRE. Capture the refusal to a FILE
#    (allowed; the guard forbids only stderr-silencing and failure-swallowing) so we can prove the refusal NAMES the
#    ceiling — a refusal nobody can read is a refusal nobody honours (RC8).
write_matrix "2000,5000"
errfile="${work}/refuse.stderr"
if ( require_preflight ) >/dev/null 2>"${errfile}"; then
    echo "FAIL: require_preflight ACCEPTED a cell whose 2×min(rates)=4000 > C=3947 — the ceiling tooth did NOT fire" >&2
    exit 1
fi
if ! grep -qi 'ceiling' "${errfile}"; then
    echo "FAIL: require_preflight refused but its message does not NAME the ceiling (an unreadable refusal). Got:" >&2
    cat "${errfile}" >&2
    exit 1
fi

# ── MALFORMED arm (NOTE-1, security P2): a PRESENT-but-MALFORMED ceiling must fail CLOSED. Before the fix,
#    `[ "$((min*2))" -gt "null" ]` was a bash integer error ⇒ the `if` evaluated FALSE ⇒ the cell was ADMITTED
#    (fail-OPEN, the `[ "null" -gt 0 ]` class). require_preflight now validates the value is a positive integer
#    and REFUSES otherwise. Regression-guard EACH corrupted shape a receipt can carry: a string `"null"`, a
#    float `3.5`, and trailing garbage `"3947x"`. The matrix stays a sustainable grid (2×min ≤ 3947), so the
#    ONLY thing that can refuse is the malformed-value validation — which fires BEFORE the min comparison.
write_matrix "500,1000,2000,5000"
malformed_stderr="${work}/malformed.stderr"
for bad in '"null"' '3.5' '"3947x"'; do
    write_preflight "${bad}"
    if ( require_preflight ) >/dev/null 2>"${malformed_stderr}"; then
        echo "FAIL: require_preflight ADMITTED a cell whose class ceiling is MALFORMED (${bad}) — fail-OPEN, the NOTE-1 regression" >&2
        exit 1
    fi
    if ! grep -qi 'not a positive integer' "${malformed_stderr}"; then
        echo "FAIL: require_preflight refused a malformed ceiling (${bad}) but did not name it 'not a positive integer'. Got:" >&2
        cat "${malformed_stderr}" >&2
        exit 1
    fi
done

# ── IDLE-AXIS arm (design § THE gVISOR DEEP-PARK CEILING fix 1): a session two-pod BACKOFF cell must be gated against its OWN
#    class ceiling (`…|backoff` = 1071), NOT the CPU-bound SPIN ceiling (250) the old idle-blind key lumped onto
#    it. The trimmed B′ grid `250,500,5000` has 2×min = 500 ≤ 1071 ⇒ the ceiling tooth ADMITS. With the idle axis
#    REVERTED, the lookup would fall to the stale `…|0.5` = 250 revert-trap ⇒ 500 > 250 ⇒ REFUSE. So this arm
#    ADMITS iff the idle axis holds — the regression guard for the false refusal the fix removed. (The grid is
#    the trimmed B′ shape, so it ALSO clears the wall-time tooth — this arm isolates the CEILING-KEY logic.)
write_preflight 3947 # reset from the malformed arm's last iteration back to the healthy receipt
write_backoff_matrix "250,500,5000"
if ( require_preflight ) >/dev/null 2>"${work}/idle-axis.stderr"; then
    :
else
    echo "FAIL: require_preflight REFUSED the re-ratified backoff cell whose 2×min(rates)=500 <= its OWN backoff" >&2
    echo "      class ceiling (1071) — the idle axis is not separating spin (250) from backoff (1071); it gated" >&2
    echo "      the parked cell against the CPU-bound spin ceiling (the lumping bug fix 1 removes). Got:" >&2
    cat "${work}/idle-axis.stderr" >&2
    exit 1
fi

# ── WALL-TIME arm (design § THE B′ MATRIX TIMEOUT item 2): the split-variance tooth is INDEPENDENT of the
#    ceiling tooth — a grid can clear `2×min ≤ C` and still be refused because its ABOVE-ceiling anchors cannot
#    sweep within the pod deadline. The PRE-TRIM B′ grid (250,500,5000,10000,50000,100000) against the deep-park
#    backoff ceiling (C=1071) has 2×min=500 ≤ 1071 (ceiling tooth would ADMIT) but projects ~9542s ≫ the 1400s
#    budget (1500s deadline − 100s overhead) ⇒ the WALL-TIME tooth FIRES (this is FACT B: that grid timed out all
#    9 matrix runs). The message must NAME the wall-time/deadline (an unreadable refusal is no refusal — RC8).
write_backoff_matrix "250,500,5000,10000,50000,100000"
walltime_stderr="${work}/walltime.stderr"
if ( require_preflight ) >/dev/null 2>"${walltime_stderr}"; then
    echo "FAIL: require_preflight ADMITTED the pre-trim B′ grid (250,500,5000,10000,50000,100000, ~9542s projected)" >&2
    echo "      whose 2×min=500 clears the ceiling (1071) but whose above-ceiling anchors CANNOT sweep within the" >&2
    echo "      pod deadline — the split-variance WALL-TIME tooth did NOT fire (FACT B: this grid timed out 9/9)." >&2
    exit 1
fi
if ! grep -qiE 'wall|deadline' "${walltime_stderr}"; then
    echo "FAIL: require_preflight refused the pre-trim B′ grid but its message does not NAME the wall-time/deadline. Got:" >&2
    cat "${walltime_stderr}" >&2
    exit 1
fi
# The TRIMMED grid must ADMIT — BOTH teeth pass: 2×250=500 ≤ 1071 AND ~580s ≤ 1400s.
write_backoff_matrix "250,500,5000"
if ( require_preflight ) >/dev/null 2>"${work}/walltime-admit.stderr"; then
    :
else
    echo "FAIL: require_preflight REFUSED the trimmed B′ grid (250,500,5000: ~580s ≤ 1400s, 2×min=500 ≤ 1071) —" >&2
    echo "      the wall-time tooth is too strict on a grid that fits the deadline. Got:" >&2
    cat "${work}/walltime-admit.stderr" >&2
    exit 1
fi

echo "OK: the ceiling tooth ACCEPTS 2×min≤C, REFUSES 2×min>C (naming the ceiling), FAILS CLOSED on a malformed ceiling (naming it not a positive integer), gates a backoff cell against its OWN backoff ceiling (not the spin's, via the idle axis), and — via the split-variance WALL-TIME tooth — REFUSES a ceiling-clearing grid whose above-ceiling anchors overrun the pod deadline (naming it) while ADMITTING the trimmed grid that fits"
