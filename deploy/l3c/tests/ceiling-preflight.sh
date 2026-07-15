#!/usr/bin/env bash
# Self-checking proof of require_preflight's CEILING tooth (L3C-4 BUCKET 2, the M4 mirror / rule 7).
#
# The tooth REFUSES a quota'd cell whose `2 × min(rates)` exceeds its (runtime|probe|geometry|cpu) class's
# SMOKE-MEASURED ceiling C, and ACCEPTS one where `2 × min(rates) <= C`. This drives the REAL require_preflight
# (SOURCED from run-matrix.sh — rule 3: the real function on real bytes, never a re-implemented mirror) with a
# synthetic PREFLIGHT receipt + a synthetic single-cell MATRIX, toggling only the cell's `rates`.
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
# measured_demand (so the M4 demand tooth skips every cell), and ONE measured ceiling for the gVisor cpu=0.5
# tcp class — keyed EXACTLY as require_preflight builds `qclass`: runtime|probe|geometry|cpu. $1 is the raw
# JSON fragment for that ceiling value (`3947` for a healthy receipt; a malformed shape for the NOTE-1 arm).
write_preflight() {
    cat >"${PREFLIGHT}" <<JSON
{ "preflight":"OK",
  "image":"${IMAGE}",
  "git":"ceiling-preflight-test",
  "image_digest":"sha256:test",
  "verdicts":["PASS"],
  "measured_demand":{},
  "measured_ceiling":{ "gvisor|tcp|single-pod|0.5": $1 } }
JSON
}
write_preflight 3947

# One quota'd gVisor cpu=0.5 tcp cell whose rates are $1.
write_matrix() {
    cat >"${MATRIX}" <<JSON
{ "replicas":1, "runs":1, "driver_cpu":"2000m", "cells":[
  { "cell":"gvisor-cpu05-tcp", "runtime":"gvisor", "cpu":"0.5", "probe":"tcp",
    "metric":"tcp-rt", "idle":"none", "expect_throttle":"no",
    "demand_millicores":1000, "geometry":"single-pod", "rates":"$1" } ] }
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

echo "OK: the ceiling tooth ACCEPTS 2×min≤C, REFUSES 2×min>C (naming the ceiling), and FAILS CLOSED on a malformed ceiling (naming it not a positive integer)"
