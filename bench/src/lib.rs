//! `conclave-bench` — the ruler.
//!
//! Get-out-the-way, measure-first: the open-loop, coordinated-omission-corrected,
//! tail-only benchmark harness and the hardware-floor probes (SPEC §10, slice S0)
//! live here. S0.1 fills the engine ([`harness`]) and the first floor probe
//! ([`probes::ring`]) through the full adversarial loop.
//!
//! The drift gate (F7) — the co-equal oracle that diffs a run artifact against the
//! prior layer's baseline and fails on D4 drift — lives in [`drift`].
//!
//! The L1 commit-latch framing ring lifted into `conclave-core` at L2 (its first runtime
//! consumer); the framed + log/apply floor probes ([`probes::framed`], [`probes::log_apply`])
//! drive `conclave_core` primitives through this harness.

pub mod drift;
pub mod fmt;
pub mod harness;
pub mod probes;
