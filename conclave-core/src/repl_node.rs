//! The L4 leader node composition (SPEC §12 rung L4, §9; §8 D20) — the client session path + replication.
//!
//! A [`LeaderNode`] is the L4 leader runtime: ONE thread running the client-facing [`SessionNode`] duty
//! cycle (ingress → append → apply → respond — byte-for-byte L3.1a/L3.1b) PLUS the follower-facing
//! [`FollowerLink`] duties (`replicate_poll` + `ack_poll`) over one follower connection. The client PATH
//! gains nothing (no clock/alloc/lock/copy); the duty CYCLE gains two polls (design §D20). Commit stays
//! LEADER-LOCAL: the client's commit + response never wait for the follower ack (`follower_durable` is
//! OBSERVED, never read on the client path — its first consumer is L5's quorum).
//!
//! ```text
//! loop {
//!     let work = session.service_cycle()          // client: ingress + apply + egress + liveness
//!              + link.replicate_poll(session.log())// stream the retained log to the follower
//!              + link.ack_poll(session.log());     // consume the follower's JOIN handshake + ACKs
//!     if stop { return; }
//!     if session.is_closed() { return; }           // the client is gone/timed out — the leader's purpose
//!     idle.idle(work);                             // D13: back off when there is no work
//! }
//! ```
//!
//! A DEAD follower does NOT stall the leader (D17-L4): [`FollowerLink`] closes on EOF and the client keeps
//! serving UNIMPAIRED (the retained log IS the retransmit buffer, so a reconnecting follower catches up
//! from its boundary with no separate machinery). The follower runtime is [`crate::replication::FollowerNode`].

use std::net::TcpStream;
use std::sync::atomic::{AtomicBool, Ordering};

use crate::clock::Clock;
use crate::idle::IdleStrategy;
use crate::log::Log;
use crate::replication::FollowerLink;
use crate::session::Authenticator;
use crate::session_node::SessionNode;

/// The L4 leader runtime composition root (design §D20): a client-facing [`SessionNode`] + a follower-facing
/// [`FollowerLink`] + an idle strategy, driven on ONE thread. The client path is byte-for-byte the L3.1a/
/// L3.1b code (composed via [`SessionNode::service_cycle`]); the added replication duties run on the same
/// cycle, bounded by `MAX_REPL_BURST` so they cannot starve the client duties.
pub struct LeaderNode<A: Authenticator, C: Clock> {
    /// The client-facing session (owns the log the leader appends to, applies, and streams).
    session: SessionNode<A, C>,
    /// The follower-facing replication duty over one follower connection.
    link: FollowerLink,
    /// How the duty loop waits when there is no work (D13). Defaults to [`IdleStrategy::backoff`].
    idle: IdleStrategy,
}

impl<A: Authenticator, C: Clock> LeaderNode<A, C> {
    /// Assemble a leader node over a connected `client` stream, a connected `follower` stream, an
    /// append-only `log`, an injected `authenticator` (the D15 seam), and an injected `clock` (the L3.1b
    /// liveness source). The client session is built exactly as a standalone [`SessionNode`] (the client
    /// path is unchanged); the follower link is set non-blocking internally. The idle strategy defaults to
    /// the product-default [`IdleStrategy::backoff`] (override with [`with_idle`](LeaderNode::with_idle)).
    pub fn new(client: TcpStream, follower: TcpStream, log: Log, authenticator: A, clock: C) -> LeaderNode<A, C> {
        LeaderNode {
            session: SessionNode::new(client, log, authenticator, clock),
            link: FollowerLink::new(follower),
            idle: IdleStrategy::backoff(),
        }
    }

    /// Run the composed duty cycle until `stop` is set (Acquire) OR the CLIENT connection fails closed (a
    /// protocol violation, an idle-timeout, or client EOF — the leader's purpose is serving the client). A
    /// dead FOLLOWER does not end the loop (D17-L4): [`FollowerLink`] closes and the client keeps serving.
    pub fn run(&mut self, stop: &AtomicBool) {
        loop {
            let work = self.service_cycle();
            if stop.load(Ordering::Acquire) {
                return;
            }
            if self.session.is_closed() {
                return;
            }
            self.idle.idle(work);
        }
    }

    /// One iteration of the composed leader duty cycle (client `service_cycle` + `replicate_poll` +
    /// `ack_poll`), returning the work count — WITHOUT the stop/idle wait. The client path is byte-for-byte
    /// the L3.1a/L3.1b code; the two replication polls are the only additions to the cycle.
    pub fn service_cycle(&mut self) -> usize {
        self.session.service_cycle()
            + self.link.replicate_poll(self.session.log())
            + self.link.ack_poll(self.session.log())
    }

    /// Whether the CLIENT connection has failed closed (the signal [`run`](LeaderNode::run) exits on).
    pub fn is_closed(&self) -> bool {
        self.session.is_closed()
    }

    /// Whether the FOLLOWER connection has failed closed (EOF / a malformed control frame / a refused
    /// JOIN). A closed follower link does NOT impair the client path (D17-L4).
    pub fn follower_link_closed(&self) -> bool {
        self.link.is_closed()
    }
}
