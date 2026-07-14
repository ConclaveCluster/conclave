# `#[serde(deny_unknown_fields)]` is a NO-OP on a tagged enum — hand-write the wrapper's Deserialize

`#[serde(deny_unknown_fields)]` binds on a STRUCT, but it is a documented serde no-op on an
internally/adjacently tagged enum. So a `Fact<T>` = `#[serde(tag="state", content="value")]` enum
SILENTLY DROPS a third sibling key: `{"state":"present","value":0,"junk":1}` deserializes fine and
PUBLISHES — the R1 `Option`→`Ok(None)` hole reproduced one level down, and any "unknown key ⇒ REFUSE"
claim about the wrapper is materially FALSE (a false rationale is worse than no check).

FIX that keeps the wire format byte-identical: keep `#[derive(Serialize)]` with the tag attrs, but
REMOVE `Deserialize` from the derive and hand-write it. Parse the wrapper as a private 2-field struct
`{ state: String, value: serde_json::Value }` WITH `#[serde(deny_unknown_fields)]` (which DOES bind on a
struct), then re-interpret `value` by `state` via `serde_json::from_value` into per-variant content
structs that ALSO carry `deny_unknown_fields`. Bound the impl on `T: DeserializeOwned`. Round-trip is
preserved because Serialize is untouched. (L3.C-3 R2 FIND-R2-2, `bench/src/hostfacts.rs::Fact`.)
