Adding a field to the `RunArtifact`/`Provenance` schema with `#[serde(default)]` is NOT enough to
keep the committed baselines safe — `drift_diff.rs::schema_round_trips_without_losing_data_and_byte_stably`
(an F7 test) loads a fixture, re-serializes it, and demands the JSON be SEMANTICALLY EQUAL and
BYTE-STABLE. A plain `#[serde(default)] pub env_facts: EnvFacts` deserializes a factless baseline fine
but re-serializes it WITH `"env_facts": {"cpu_max": null, …}` — a key the file never had — so the
round-trip test fails and any tool that rewrites an artifact (`assemble-baseline`) would silently
mutate the D10 ruler.

The fix is `#[serde(default, skip_serializing_if = "Option::is_none")] pub env_facts: Option<EnvFacts>`,
and it is not merely mechanical: `None` ("no capture ever ran" — every pre-L3.C baseline) is a DIFFERENT
FACT from `Some(EnvFacts{all None})` ("the capture ran and the kernel exposed nothing" — the dev box),
and the emitter must always write the latter while a load/rewrite of the former must add nothing. The
authenticity gate refuses both, but for different stated reasons. Seen at L3.C-1 (env_facts).
