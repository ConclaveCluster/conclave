# just `{{param}}` interpolation is NOT injection-safe like a shell `$var`

A `just` shebang recipe substitutes `{{n}}` as RAW TEXT into the script source
before bash parses it. So `[[ "{{n}}" =~ ^[1-9][0-9]*$ ]]` with n=`$(cmd)` becomes
`[[ "$(cmd)" =~ ... ]]` and bash runs `cmd` during the guard's OWN expansion —
the regex never protects against `$(...)`/backtick command substitution. A payload
whose stdout is a valid integer (`$(evil; echo 7)`) even PASSES the regex and flows
on to every other `{{n}}` site. Verified empirically (just 1.55).

Contrast measure-cloud.sh's HOUSE pattern `[[ "$N" =~ ... ]]` where N="$2": a shell
VARIABLE. `"$N"` expansion is non-recursive, so `$(...)` stays literal and the regex
rejects it with NO execution. THAT is injection-safe.

Fix for a just recipe: `set export := true` (or `export` the params) and validate/use
`$n`/`$out` shell-variable forms, not `{{n}}`/`{{out}}`. Verified injection-safe.

Severity in Conclave S0: NOTE only — record-baseline is operator-invoked, no trust
boundary. But do not accept "we added a regex guard on `{{param}}`" as mirroring the
house pattern; it closes shape injection (`;` space `&&`), never command substitution.
