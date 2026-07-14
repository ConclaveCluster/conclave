# An evidence field must not be an `Option` — and the tagged enum that replaces it must be ADJACENTLY tagged

**`#[serde(default)]` on an `Option<T>` is a NO-OP.** A missing key deserializes to `Ok(None)` silently, with
or without the attribute. So *removing* `#[serde(default)]` does NOT make a missing key a parse error, and any
comment that says it does is a FALSE RATIONALE — the team then trusts a fail-closed guarantee it does not
have. (Three places in the conclave repo asserted exactly that. All three were false.)

An evidence field must therefore be a **non-`Option` tagged enum that NAMES its states**:

```rust
#[serde(tag = "state", content = "value", rename_all = "kebab-case")]  // ADJACENT, not internal
pub enum Fact<T> {
    Present(T),
    AbsentByConstruction { why: String },   // the thing is not there, and that IS the measured fact
    LookupFailed { detail: String },        // the COLLECTOR failed — NOT the same thing
}
```
plus `#[serde(deny_unknown_fields)]` on every struct. Then missing / null / unknown key ⇒ serde error ⇒ the
gate refuses, exactly as it refuses an absent fact.

**★ The trap: `#[serde(tag = "state")]` (INTERNAL tagging) COMPILES and then dies at runtime for any `T` that
is not a map.** serde cannot serialize an internally-tagged newtype variant containing a `u32`, a `String` or
a `Vec` — you get a runtime error at the first `Fact<u32>`, not a compile error. A design doc that sketches
`#[serde(tag=...)] enum Fact<T> { Present(T), ... }` is sketching something that cannot exist. Use
`tag = "state", content = "value"` (adjacent), which carries any `T`.

Two more rules that fall out of the same doctrine:
* **`AbsentByConstruction` is admissible ONLY where physics permits it**, and the CONSUMER checks that
  (e.g. "no container cgroup" is a fact only when the sandbox is runsc). Otherwise it is the collector's
  silence wearing a fact's clothes.
* **`LookupFailed` ⇒ always REFUSE.** An instrument that could not take the reading has not produced a fact.

Seen at L3.C-3, where a `null` collapsed "gVisor has no container cgroup (measured)" into "we could not read
the container cgroup", and the gate printed *"NOT-APPLICABLE (no container cgroup under runsc)"* for a **runc**
cell whose lookup merely failed — deleting that half of the matrix's only cross-check with a message that
blamed gVisor.
