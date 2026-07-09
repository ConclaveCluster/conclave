//! The hardware-floor probes the engine measures.
//!
//! Each probe is a real same-host round-trip source implementing
//! [`crate::harness::Probe`]. S0.1 lands the in-process SPSC ring floor
//! ([`ring`], SPEC §10 AC2); the UDP / fsync / IPC floors (AC3–AC5) are
//! demand-gated to later S0 slices (YAGNI — no probe exists before its slice).

pub mod ring;
