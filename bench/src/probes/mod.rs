//! The hardware-floor probes the engine measures.
//!
//! Each probe is a real same-host source implementing [`crate::harness::Probe`].
//! S0.1 lands the in-process SPSC ring floor ([`ring`], SPEC §10 AC2); S0.2 lands the
//! UDP-loopback floor ([`udp`], SPEC §10 AC3); S0.3 lands the durable page-cache write
//! floor ([`fdatasync`], SPEC §10 AC4); S0.4 lands the same-host shared-memory IPC floor
//! ([`shm`], SPEC §10 AC5) — the last S0 hardware floor. L1 lands the first PRODUCT-code
//! probe: the framed round-trip through the commit-latch ring ([`framed`], SPEC §12 L1),
//! diffed cross-layer against the ring floor. L2 lands the log/apply/respond round-trip through
//! the node composition root ([`log_apply`], SPEC §12 L2), diffed cross-layer against the framed
//! prior layer AND (D12 GATING) the composed ring floor. L3.0 lands the client↔node TCP-loopback
//! transport floor ([`tcp`], SPEC §12 L3.0, §8 D5 = TCP) — a cross-PROCESS peer floor
//! (`NoBaseline`); the real drift verdict belongs to the L3.1 layer above it. L3.1a lands the
//! thin-client command layer ([`session_tcp`]).
//!
//! L3.C adds the one probe that is NOT a rate sweep: [`cadence`] times the node's IDLE duty loop under
//! a CFS quota (DEBT-7's `cycle_cost`). It records no latency curve and never enters a drift diff.
//!
//! L4.1b lands the first PIPELINED probe: [`repl`] measures the replication leg (`append → stream →
//! follower splice/apply → ack`) through the DECOUPLED [`crate::pipelined`] engine rather than the
//! blocking one-in-flight [`crate::harness`] one — an ack covers a RANGE, so many samples complete at
//! once. It also carries the box-B stateful follower peer and the two cells' DERIVED metric table.

pub mod cadence;
pub mod fdatasync;
pub mod framed;
pub mod log_apply;
pub mod repl;
pub mod ring;
pub mod session_tcp;
pub mod shm;
pub mod tcp;
pub mod udp;
