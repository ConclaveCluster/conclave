//! `conclave-bench` — the ruler.
//!
//! Get-out-the-way, measure-first: the open-loop, coordinated-omission-corrected,
//! tail-only benchmark harness and the hardware-floor probes (SPEC §10, slice S0)
//! live here. S0.1 fills the engine ([`harness`]) and the first floor probe
//! ([`probes::ring`]) through the full adversarial loop.
//!
//! The drift gate (F7) — the co-equal oracle that diffs a run artifact against the
//! prior layer's baseline and fails on D4 drift — lives in [`drift`].

pub mod drift;
pub mod fmt;
pub mod framing;
pub mod harness;
pub mod probes;
