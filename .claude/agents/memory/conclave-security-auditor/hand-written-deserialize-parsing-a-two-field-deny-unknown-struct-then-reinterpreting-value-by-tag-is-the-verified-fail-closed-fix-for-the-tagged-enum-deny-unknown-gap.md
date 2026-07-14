# The verified fail-closed FIX for the adjacently-tagged-enum `deny_unknown_fields` gap: a HAND-WRITTEN `Deserialize` that (1) parses the wrapper as a 2-field `{state, value}` struct carrying `#[serde(deny_unknown_fields)]` (which DOES bind on a struct), then (2) re-interprets `value` by `state` through per-variant content structs that ALSO carry `deny_unknown_fields`. Confirmed fail-closed against sibling / inner / shape / duplicate / missing / unknown-state forgeries by a live probe against the REAL type.

L3.C-3 R2fix (2026-07-13). My R2 FIND-R2-2 was: `#[serde(deny_unknown_fields)]` is a NO-OP on
`Fact<T>` = `#[serde(tag="state", content="value")]`, so a junk sibling key inside a Fact wrapper was
silently dropped. The implementer's fix (bench/src/hostfacts.rs:217-274): derive `Serialize` (adjacent
tag) but HAND-WRITE `Deserialize`:
  - `FactWire { state: String, value: serde_json::Value }` with `#[serde(deny_unknown_fields)]`.
  - match `state`: "present" => `from_value::<T>(value)`; "absent-by-construction" => `AbsentContent{why}`
    (deny_unknown); "lookup-failed" => `FailedContent{detail}` (deny_unknown); else custom error.

I FORGED against the REAL `Fact<T>` (scratch cargo crate depending on conclave-bench by path — NOT a
mirror) and EVERY attempt failed CLOSED:
  - junk SIBLING key in the wrapper (all 3 states) -> REFUSED by FactWire deny_unknown.
  - junk key INSIDE the content struct (AbsentContent/FailedContent) AND inside a nested `T`
    (CgroupSample/CgroupCounters) -> REFUSED by each struct's own deny_unknown (the `present` arm's
    strictness RIDES `T`'s derive; verify every `T` that is a struct carries deny_unknown_fields).
  - value/state SHAPE mismatch (`lookup-failed` with an int value; `present` u32 with an object;
    `present` String with an int) -> REFUSED by from_value type error.
  - DUPLICATE `state`/`value` key -> REFUSED (serde's derived struct rejects a duplicate field).
  - missing `value`/`state`, unknown `state` -> REFUSED. Round-trip serialize->deserialize == identity
    for Present/Absent/LookupFailed.

REUSABLE VERIFICATION for any "hand-written Deserialize closes a tagged-enum unknown-key gap" claim:
1. FORGE AGAINST THE REAL TYPE, never a re-implementation (RC3). A scratch crate with a path dep to the
   producing crate compiles the real `Deserialize` and is the honest oracle; a hand-rolled mirror proves
   nothing.
2. The wrapper deny_unknown catches SIBLING keys; but the `present` arm delegates to `T` via `from_value`,
   so INNER-key strictness is only as strong as `T`'s own derive. Grep every `Fact<T>` instantiation and
   confirm each struct `T` carries `deny_unknown_fields` (primitives u32/String have no inner keys).
3. Confirm the manual `from_value` is the SOLE bypass-shaped call and no `deserialize_with` elsewhere
   re-opens the door; confirm the load path is `from_str::<HostFacts>` per JSONL line with NO skip-bad-line
   mode (an unparseable line must REFUSE, not drop).

Also verified same slice: FIND-R2-1 slack downgrade is confined to the `open`/backoff DISCLOSURE arm
(pushes a NOTE, never a refusal); the `yes`/`no` GATED throttle arms read raw `delta.nr_throttled>0`
unaffected by slack, so the slack heuristic cannot weaken the naive-cell trap. `slack_periods` is computed
ONLY from host-set mark mtimes + host-set collector sample timestamps + kubelet-set cpu.max period — the
SUBJECT can influence NONE of them, so the subject cannot fabricate OR suppress a refutation. Residual
(P2, == P1-3): slack is un-capped, so a DEGRADED (self-throttling) collector could inflate it and mask a
genuine window-internal refutation as SLACK-AMBIGUOUS — disclosure-only (open always publishes) and the
NOTE discloses both nr_throttled and slack, so the masking is visible; the optional slack-cap REFUSE was
not implemented.

And the P0-2 teardown latches (container set + last-Present container_cgroup): all THREE latch maps
(`latches`, `container_latches`, `container_cgroup_latches`) are keyed EXCLUSIVELY on `pod_uid` (grep every
`.insert`/`.get`), so a latched value CANNOT cross pods; a re-run is a NEW pod_uid => fresh latch, so it
cannot cross windows either. The latched `container_cgroup` feeds ONLY check_container_cgroup's PRESENCE
check (Present vs LookupFailed/AbsentByConstruction — never a gated NUMBER) and the DISCLOSED cross_check
(returns notes, never refusals). The gated pod-slice delta is read FRESH each poll. So the latch converts a
teardown-spurious LookupFailed->Present (its intended job) but cannot fabricate a gated verdict, and the
--expect-pod-uid binding refuses a cross-pod series anyway.
