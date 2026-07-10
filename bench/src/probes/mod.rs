//! The hardware-floor probes the engine measures.
//!
//! Each probe is a real same-host source implementing [`crate::harness::Probe`].
//! S0.1 lands the in-process SPSC ring floor ([`ring`], SPEC §10 AC2); S0.2 lands the
//! UDP-loopback floor ([`udp`], SPEC §10 AC3); S0.3 lands the durable page-cache write
//! floor ([`fdatasync`], SPEC §10 AC4). The IPC floor (AC5) remains demand-gated to a
//! later S0 slice (YAGNI — no probe exists before its slice).

pub mod fdatasync;
pub mod ring;
pub mod udp;
