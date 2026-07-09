//! The hardware-floor probes the engine measures.
//!
//! Each probe is a real same-host round-trip source implementing
//! [`crate::harness::Probe`]. S0.1 lands the in-process SPSC ring floor
//! ([`ring`], SPEC §10 AC2); S0.2 lands the UDP-loopback floor ([`udp`], SPEC §10
//! AC3). The fsync / IPC floors (AC4–AC5) remain demand-gated to later S0 slices
//! (YAGNI — no probe exists before its slice).

pub mod ring;
pub mod udp;
