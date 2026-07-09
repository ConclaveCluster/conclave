Renaming a serde-serialized struct field (e.g. `offered_rate_hz` → `offered_ops_per_sec`
on CurvePoint/RunArtifact) is NOT a local edit: it couples (1) the production struct +
every format-string token that emits the JSON key, (2) test files that destructure or
access the field, (3) committed JSON fixtures under tests/, and (4) any committed
artifact (the baseline). In an adversarial split where the implementer owns production
and the test writer owns tests/fixtures, the gate is RED in isolation and only goes
green when BOTH sides land — so verify with the counterpart's side present in the shared
tree (grep the tests dir for old vs new names first). The committed-artifact side (a real
baseline JSON) legitimately lags and is regenerated separately, so its load/deserialize
test failing is EXPECTED, not a defect. Substring-safety when doing a mechanical
replace_all sweep: rename the longer identifier first (`offered_rate_hz` before
`rate_hz`, else `rate_hz`→x corrupts `offered_rate_hz`). Also sweep prose "Hz" unit
mentions to match (Forbidden Pattern 10 docstring–code fidelity). Seen at S0.1 fix round.
