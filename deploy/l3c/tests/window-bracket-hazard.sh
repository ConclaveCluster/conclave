#!/usr/bin/env bash
# ★ THE WINDOW-BRACKET HAZARD PROOF (B′ / architect ruling — the RED test made permanent). ★
#
# Demonstrates WHY the smoke's idle-axis physics verdicts (`smoke.sh` §5b) read the WINDOW-BRACKETED throttle
# delta — the one `l3c-verify` discloses in its `HOST-WINDOW … windowed_delta={…}` note — and NEVER the
# pod-LIFETIME delta. It is a false-pass FIX, not a style call, so its justification is kept EXECUTABLE here.
#
# ── THE HAZARD (write the ratio) ──────────────────────────────────────────────────────────────────────
# If `--idle` is silently stuck on BACKOFF for BOTH arms — one of the two wiring faults verdict 2 exists to
# catch — then the "spin" arm actually PARKED ⇒ it throttled ~0 IN THE MEASUREMENT WINDOW. But its pod-
# LIFETIME counters still carry the gVisor SENTRY-BOOT throttle burst, which happened BEFORE the window (the
# claim-13 confound). A LIFETIME read of that arm is therefore > 0 ⇒ verdict 1 ("a 0.5-quota spinner MUST
# throttle") FALSE-PASSES on boot alone, verdict 2 compares two near-zero ratios with unequal denominators
# (a coin flip), and a campaign whose spin cells ALL silently ran backoff sails through both gates.
# WINDOW-BRACKETED, the mis-wired spin arm's in-window delta is ~0 ⇒ verdict 1 FAILS ⇒ the fault dies.
#
# This test is SELF-CHECKING: it exits 0 iff, on ONE both-backoff fixture, the LIFETIME read false-passes
# verdict 1 AND the windowed read correctly fails it — and iff `windowed_field`'s parse reads the
# `windowed_delta` block, never the `lifetime_absolute` block (both of which carry a `throttled=` token).
set -euo pipefail

HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
# ★ Source the SHIPPED `windowed_field` — the SAME definition `smoke.sh` uses (`lib/smoke-verdicts.sh`). This
#   test validates the SHIPPED function, NEVER a copy: a copied helper would validate a mirror while the real
#   one drifted (e.g. a regression to reading `lifetime_absolute`) and this proof would stay green — the exact
#   rule-3 failure this de-duplication closes.
. "${HERE}/../lib/smoke-verdicts.sh"

command -v jq >/dev/null || {
    printf 'jq is required to run this hazard proof\n' >&2
    exit 2
}

fail=0
check() { # <description> <expected> <actual>
    if [ "$2" = "$3" ]; then
        printf '  PASS  %-46s (%s)\n' "$1" "$3"
    else
        printf '  !!!   %-46s expected=%s actual=%s\n' "$1" "$2" "$3" >&2
        fail=1
    fi
}

# ── THE FIXTURE: the "spin" arm of a both-backoff mis-wire. Boot burst (50 throttled) lands in periods
#    0..50, BEFORE the marked window [begin=3000, end=5000]; INSIDE the window the arm parks (0 throttled).
FACTS="$(mktemp)"
{
    printf '{"sampled_at_unix_ns":1000,"pod_cgroup":{"state":"present","value":{"cpu_stat":{"nr_throttled":0,"nr_periods":0}}}}\n'
    printf '{"sampled_at_unix_ns":2000,"pod_cgroup":{"state":"present","value":{"cpu_stat":{"nr_throttled":50,"nr_periods":50}}}}\n'
    printf '{"sampled_at_unix_ns":3000,"pod_cgroup":{"state":"present","value":{"cpu_stat":{"nr_throttled":50,"nr_periods":100}}}}\n'
    printf '{"sampled_at_unix_ns":4000,"pod_cgroup":{"state":"present","value":{"cpu_stat":{"nr_throttled":50,"nr_periods":250}}}}\n'
    printf '{"sampled_at_unix_ns":5000,"pod_cgroup":{"state":"present","value":{"cpu_stat":{"nr_throttled":50,"nr_periods":400}}}}\n'
    printf '{"sampled_at_unix_ns":6000,"pod_cgroup":{"state":"present","value":{"cpu_stat":{"nr_throttled":50,"nr_periods":450}}}}\n'
} >"$FACTS"

# (1) the LIFETIME read (last PRESENT sample minus first) — the naive read that FALSE-PASSES verdict 1.
LIFE_THR=$(jq -s '
    map(select(.pod_cgroup.state == "present"))
    | (.[-1].pod_cgroup.value.cpu_stat.nr_throttled - .[0].pod_cgroup.value.cpu_stat.nr_throttled)' "$FACTS")
check "lifetime throttled delta (the boot burst)" 50 "$LIFE_THR"
# verdict 1 on the lifetime number: > 0 ⇒ PASS ⇒ the hole.
[ "$LIFE_THR" -gt 0 ] && LIFE_V1=PASS || LIFE_V1=FAIL
check "verdict 1 on LIFETIME read (the HOLE)" PASS "$LIFE_V1"

# (2) the WINDOW-BRACKETED read — the SAME selection l3c-verify's D3 read uses (last sample <= begin, first
#     sample >= end), which is what its `windowed_delta` note reports. On this fixture it is ~0 ⇒ FAILS.
WIN_THR=$(jq -s --argjson begin 3000 --argjson end 5000 '
    map(select(.pod_cgroup.state == "present"))
    | ([.[] | select(.sampled_at_unix_ns <= $begin)] | last) as $before
    | ([.[] | select(.sampled_at_unix_ns >= $end)] | first) as $after
    | ($after.pod_cgroup.value.cpu_stat.nr_throttled - $before.pod_cgroup.value.cpu_stat.nr_throttled)' "$FACTS")
check "windowed throttled delta (in-window)" 0 "$WIN_THR"
[ "$WIN_THR" -gt 0 ] && WIN_V1=PASS || WIN_V1=FAIL
check "verdict 1 on WINDOWED read (the FIX)" FAIL "$WIN_V1"

rm -f "$FACTS"

# ── (3) the smoke's ACTUAL parse. `windowed_field` must read the `windowed_delta={…}` block, NEVER the
#    `lifetime_absolute={…}` block — both carry a `throttled=` token, and grabbing the wrong one re-opens the
#    exact hole above. This mirrors the note l3c-verify prints (disclose_window) with the two blocks DISAGREEING.
VERIFY="$(mktemp)"
printf 'PUBLISH cell=x metric=session-pod2pod-rt sandbox=runsc cpu_limit=0.5 idle=spin\n' >"$VERIFY"
printf 'HOST-WINDOW begin_ns=3000 end_ns=5000 observed_ns=2000 slack_before_ns=0 slack_after_ns=0 ' >>"$VERIFY"
printf 'windowed_delta={periods=300,throttled=0,throttled_usec=0,usage_usec=1234} ' >>"$VERIFY"
printf 'lifetime_absolute={periods=450,throttled=50,throttled_usec=99,usage_usec=9999} accounted_ns=1 artifact_wall_ns=1\n' >>"$VERIFY"

# The SHIPPED `windowed_field` (sourced from lib/smoke-verdicts.sh) reads "$OUT/<key>.verify.txt".
OUT="$(dirname "$VERIFY")"
key="$(basename "$VERIFY" .verify.txt)"
# Normalise: the helper reads "$OUT/<key>.verify.txt"; rename the tmp to that shape.
mv "$VERIFY" "$OUT/${key}.verify.txt"
check "windowed_field reads the WINDOWED throttled (0)" 0 "$(windowed_field "$key" throttled)"
check "windowed_field reads the WINDOWED periods (300)" 300 "$(windowed_field "$key" periods)"
# The proof it did NOT read the lifetime block: the lifetime throttled is 50, and the helper must NOT return it.
[ "$(windowed_field "$key" throttled)" = "50" ] && LEAK=leaked || LEAK=clean
check "windowed_field did NOT leak the lifetime throttled" clean "$LEAK"
rm -f "$OUT/${key}.verify.txt"

if [ "$fail" -eq 0 ]; then
    printf '\nHAZARD PROOF HOLDS: the LIFETIME read false-passes verdict 1 on the both-backoff mis-wire; the\n'
    printf 'WINDOW-BRACKETED read (and windowed_field'"'"'s parse of it) correctly FAILS it. The bracketing is\n'
    printf 'load-bearing, not stylistic.\n'
    exit 0
fi
printf '\nHAZARD PROOF BROKEN — see the failures above. The bracketing no longer catches the both-backoff mis-wire.\n' >&2
exit 1
