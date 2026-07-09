# just `{{param}}` is TEXTUAL (injection-bypassable); `$param` is an exported env var (safe)

In just 1.55, `{{param}}` interpolation splices the RAW operator value into the shebang-recipe
SOURCE before bash parses it. So a regex guard like `[[ "{{n}}" =~ ^[0-9]+$ ]]` only blocks SHAPE
metachars — a value `n=$(touch x; echo 7)` becomes `[[ "$(touch x; echo 7)" =~ … ]]`, whose
command substitution EXECUTES during the guard's OWN expansion, then returns `7` and PASSES the
regex. VERIFIED the bypass fires (created the marker file) and passed the guard.

FIX (D10-1-8b, 2026-07-09): declare the recipe params `$`-PREFIXED — `record-baseline
$probe="ring" $out="…" $n="7" $samples="…" $m="3":` — so just EXPORTS each as an environment
VARIABLE and the body reads shell vars `"$probe"`/`"$out"`/`"$n"`/`"$samples"`/`"$m"`. Bash
expands env vars NON-RECURSIVELY: a `$(…)` embedded in the value stays LITERAL and never executes,
so `[[ "$n" =~ … ]]` genuinely gates the value. VERIFIED: injection value stayed literal (error
printed `n=$(touch …; echo 7)` verbatim, NO marker file created), guard rejected it exit 2.
This genuinely mirrors measure-cloud.sh's house pattern (it validates `$N`/`$PROBE` shell vars).

- `$`-prefix does NOT change positional binding — args are still positional (just 1.55 has no
  keyword args); `just record-baseline udp bench/baselines/udp-loopback-rt.json` still works.
- Verify: `just --dry-run record-baseline` renders (body shows `$n`/`$probe` guards, no `{{}}`);
  each reject case exits 2 BEFORE any build (guards precede mktemp/zigbuild); a `$(…)` value
  stays literal (check no marker file was created).
- When the FINDING already names the mechanism + a VERIFIED fix, still reproduce it locally
  (a throwaway testjust) to lock the before→after evidence — don't just trust the claim.
