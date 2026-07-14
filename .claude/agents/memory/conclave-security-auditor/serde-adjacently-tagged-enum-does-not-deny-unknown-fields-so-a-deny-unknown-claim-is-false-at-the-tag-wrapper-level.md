# A serde ADJACENTLY-tagged enum (`#[serde(tag="state", content="value")]`) does NOT honor `deny_unknown_fields` at the wrapper's own object level — so a repo-wide "unknown key ⇒ REFUSE / schema drift is a compile error" doctrine is FALSE for every field typed as that enum, and a test that only injects an unknown key at the TOP-LEVEL struct proves the claim exactly where it already holds and NOT where it fails.

L3.C-3 R2 (2026-07-13). The whole schema-integrity story rests on `Fact<T>` = an
adjacently-tagged enum (`Present|AbsentByConstruction|LookupFailed`) replacing `Option<T>`,
with the claim (hostfacts.rs:24-29, :285-289; impl-r2-rust.md:25): "deny_unknown_fields on
every struct; a missing key, an unrecognised key, or a null is a PARSE ERROR; Unknown key ⇒
REFUSE." Every NESTED STRUCT (`CgroupCounters`, `CgroupSample`, `ProcEvidence`, `HostFacts`)
carries `#[serde(deny_unknown_fields)]` and DOES reject unknown keys. But the `Fact<T>`
enum's own adjacent object `{"state":…,"value":…}` SILENTLY IGNORES a third key: I fed the
real gate `restart_count = {state:"present", value:0, junk:1}` and it PUBLISHED (serde drops
`junk`). serde cannot apply `deny_unknown_fields` to an adjacently-tagged enum, so the guard
is structurally absent there.

- NO verdict-flip exploit today: `state`/`value` are still read by name and validated, so a
  junk sibling key buys nothing. It is a completeness/false-doctrine gap, not an auth bypass.
- WHY IT MATTERS: it is the exact "silent drop" failure the redesign existed to kill (the R1
  `Option`→`Ok(None)` P0), one level down — a future gating fact placed at the Fact-adjacent
  level would be silently ignored. And the load-bearing CLAIM ("unknown key ⇒ REFUSE") is
  materially false, which CLAUDE.md rule 1/3 treats as worse than no check: the team trusts a
  schema-drift guarantee it does not have for ~7 of its evidence fields.
- The unit test (`a_missing_evidence_field_is_a_parse_error_not_a_silent_none`, hostfacts.rs
  :1472-1479) injects the unknown key at the TOP LEVEL of `HostFacts` — where deny_unknown
  DOES fire — and generalizes the pass to "Unknown key ⇒ REFUSE". Classic rule-3: a
  fail-closed guarantee validated only where it holds.

REUSABLE: whenever a "no silent drop / deny_unknown_fields everywhere" claim rides a serde
enum, check the tagging. `deny_unknown_fields` is IGNORED on internally- and
adjacently-tagged enums (and untagged). Prove the claim by injecting a junk key INSIDE the
tag wrapper, not only at the outer struct. Fix: correct the claim, add a test pinning the
real behavior, and if wrapper-level rejection is required use a manual/`#[serde(deserialize_with)]`
validator (the attribute alone cannot deliver it).

ALSO seen same slice: D3 window-bracketing has UN-GATED SLACK. The delta is
`after_bracket − before_bracket` where before = last sample ≤ begin-mark-mtime and after =
first sample ≥ end-mark-mtime; throttling in the gaps [before,begin] and [end,after] leaks
into the "windowed" delta. At ≥10 Hz each slack ≤ ~1 CFS period, but a collector CAPPED at
100m CPU that itself throttles samples SPARSELY grows the slack to many periods. A single
leaked throttle flips the `open`/backoff disclosure to "★ D13 REFUTATION CANDIDATE ★ …
throttled DURING ITS MEASUREMENT WINDOW" — the exact false-refutation D3 exists to prevent,
reduced but not eliminated, and the NOTE asserts "during the window" while the same
HOST-WINDOW line discloses the slack the throttle actually sits in. slack_before_ns /
slack_after_ns are disclosed but NOTHING gates them. Fix: when delta.nr_throttled is within
the slack-period budget, mark the refutation SLACK-AMBIGUOUS rather than a candidate.
