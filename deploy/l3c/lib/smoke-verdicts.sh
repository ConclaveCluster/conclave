#!/usr/bin/env bash
# L3.C — SHARED smoke verdict helpers. Sourced by `smoke.sh` (the producer) AND by
# `tests/window-bracket-hazard.sh` (the RED hazard proof), so the shipped function and the tested function are
# ONE definition — never a mirror. (A hazard test that copied `windowed_field` verbatim would validate a
# COPY, not the shipped code: the exact rule-3 shape L3.C exists to kill, and a regression to
# `lifetime_absolute` would stay green in the copy while the real function drifted.)
#
# Nothing here writes to STDOUT when sourced (a stray line would corrupt any parsed stdout in a caller).

# `windowed_field <key> <periods|throttled>` — the SUBJECT pod-slice's WINDOW-BRACKETED counter delta, parsed
# from `l3c-verify`'s own `HOST-WINDOW … windowed_delta={periods=N,throttled=N,…}` note in the honest gate
# transcript `execute_one` wrote to `$OUT/<key>.verify.txt`. The gate computed it by bracketing the
# `.sweep-begin`/`.sweep-end` marks (its D3 read); we read the `windowed_delta={…}` block ONLY, NEVER
# `lifetime_absolute={…}` (which folds in the gVisor sentry-boot throttle burst that lands BEFORE the window —
# reading the wrong block re-opens the both-backoff false-pass this bracketing closes). Empty output ⇒ the note
# is absent/unparseable ⇒ the caller treats it as an instrument fault and fails CLOSED. ONE method for both
# gated verdicts (CLAUDE.md rule 1b — never a second, subtly-different re-bracketing of the same counters).
#
# Requires the caller to have set `$OUT` (the results dir holding `<key>.verify.txt`), exactly as `smoke.sh`
# and the hazard test both do.
windowed_field() { # <key> <periods|throttled>
    local block
    block=$(grep -oE 'windowed_delta=\{[^}]*\}' "$OUT/${1}.verify.txt" | head -1)
    [ -n "$block" ] || return 0
    printf '%s' "$block" | grep -oE "$2=[0-9]+" | head -1 | cut -d= -f2
}
