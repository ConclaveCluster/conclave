//! `conclave-bench` — the ruler.
//!
//! Get-out-the-way, measure-first: the open-loop, coordinated-omission-corrected,
//! tail-only benchmark harness and the hardware-floor probes (SPEC §10, slice S0)
//! live here. Skeleton only at F1 — S0 fills it through the full adversarial loop.
//!
//! The drift gate (F7) — the co-equal oracle that diffs a run artifact against the
//! prior layer's baseline and fails on D4 drift — lives in [`drift`].

pub mod drift;
