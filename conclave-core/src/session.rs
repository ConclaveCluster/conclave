//! The client↔node wire grammar + the D15 fail-closed auth seam (SPEC §12 rung L3.1a, §7, §8 D15).
//!
//! This is the FIRST untrusted-input boundary (design §0): every byte a client sends is
//! adversary-shaped, so the wire codec here is fail-closed by construction. The wire reuses the L1/L2
//! 8-byte frame header ([`crate::frame`]) verbatim over the TCP byte stream — ONE codec, no
//! fragmentation — and adds four client↔node `typ` values DISTINCT from the log's internal
//! DATA=1/PADDING=2. **All multi-byte fields are LITTLE-ENDIAN** (the L4 endianness pin pulled forward
//! now that the wire is public; `to_le`/`from_le` are byte-no-ops on the x86_64/aarch64 targets
//! Conclave ships to, D11). The header's two pad bytes are **require-zero on the wire** (the canonical
//! encoding — a non-zero pad is rejected fail-closed by the decoder in [`crate::connection`]).
//!
//! # The wire typs (design §1)
//!
//! | typ | name | dir | payload (LE, fixed unless noted) |
//! |---|---|---|---|
//! | 3 | [`TYP_SESSION_CONNECT`] | client→node | `credentials: [u8; 0..=MAX_CREDENTIALS_LEN]` (variable) |
//! | 4 | [`TYP_SESSION_EVENT`] | node→client | `session_id: u64 @0`, `reason: u8 @8`, `pad: [u8;7] @9` (16B) |
//! | 5 | [`TYP_SESSION_COMMAND`] | client→node | `session_id: u64 @0`, `seq: u64 @8`, `command: [u8;16] @16` (32B) |
//! | 6 | [`TYP_SESSION_RESPONSE`] | node→client | `seq: u64 @0`, `value: u64 @8` (16B) |
//! | 7 | [`TYP_SESSION_KEEPALIVE`] | client→node | `session_id: u64 @0` (8B) — pure UNLOGGED liveness, no reply (L3.1b design §1) |
//!
//! # Auth — the D15 fail-closed seam (mechanism = [`ConstantToken`]; depth → L9)
//!
//! The [`Authenticator`] is INJECTED into the node ([`crate::session_node::SessionNode`]) at
//! construction (the Aeron `Authenticator` lineage). The CLOSED default [`ConstantToken`] compares the
//! presented credentials against a node-held constant token: zero-config AND closed (the node has a
//! token without operator setup; a client must present EXACTLY it). Divergence from Aeron (recorded):
//! Aeron's shipped `DefaultAuthenticatorSupplier` authenticates EVERYTHING; SPEC §7 forbids that, so
//! Conclave's default is a closed compare. Timing-safe compare / real crypto / token
//! provisioning-and-rotation are the L9 mechanism depth (documented, out of scope here). **Fail-open
//! is a BLOCKER** (design §2): no path admits a command on an unauthenticated / rejected connection.
//!
//! # Determinism (SPEC §1/§6)
//!
//! The encoders read no clock/RNG and allocate nothing (fixed-size stack arrays). Sessions are not
//! logged at L3.1a, and the codec never touches the apply path — the register file has no
//! session-dependent state.

use crate::frame::{self, FRAME_HEADER_LEN, FRAME_VERSION};

/// Wire typ: `SESSION_CONNECT` (client→node) — the handshake open, carrying credentials (design §1).
pub const TYP_SESSION_CONNECT: u8 = 3;
/// Wire typ: `SESSION_EVENT` (node→client) — the handshake reply (`REASON_OPEN`/`REASON_REJECTED`).
pub const TYP_SESSION_EVENT: u8 = 4;
/// Wire typ: `SESSION_COMMAND` (client→node) — a correlated command on an authenticated session.
pub const TYP_SESSION_COMMAND: u8 = 5;
/// Wire typ: `SESSION_RESPONSE` (node→client) — the post-apply value for a command's `seq`.
pub const TYP_SESSION_RESPONSE: u8 = 6;
/// Wire typ: `SESSION_KEEPALIVE` (client→node) — pure UNLOGGED liveness on an authenticated session
/// (L3.1b design §1). Payload is the 8-byte `session_id` ONLY; no seq (keep-alives are not correlated /
/// not exactly-once, SPEC §9), no reply (fire-and-forget — the node never encodes a `SESSION_KEEPALIVE`,
/// so there is no keep-alive encoder here). A malformed / mismatched keep-alive fails closed
/// ([`crate::connection`], L3.1b design §3).
pub const TYP_SESSION_KEEPALIVE: u8 = 7;

/// `SESSION_EVENT` reason: session established, `session_id` valid (design §1).
pub const REASON_OPEN: u8 = 0;
/// `SESSION_EVENT` reason: auth failed / bad connect; `session_id == 0`, the node then closes (design §1).
/// The reason byte is the reserved extension point (L4 adds `REASON_REDIRECT = 2` — a USED field with
/// room, not speculative generality).
pub const REASON_REJECTED: u8 = 1;

/// `SESSION_EVENT` payload length: `session_id: u64 @0`, `reason: u8 @8`, `pad: [u8; 7] @9` (design §1).
pub const SESSION_EVENT_PAYLOAD_LEN: usize = 16;
/// `SESSION_COMMAND` payload length: `session_id: u64 @0`, `seq: u64 @8`, `command: [u8; 16] @16`.
pub const SESSION_COMMAND_PAYLOAD_LEN: usize = 32;
/// `SESSION_RESPONSE` payload length: `seq: u64 @0`, `value: u64 @8` (design §1).
pub const SESSION_RESPONSE_PAYLOAD_LEN: usize = 16;
/// `SESSION_KEEPALIVE` payload length: EXACTLY the 8-byte `session_id` (LE), L3.1b design §1. The
/// decoder require-EXACT-matches this length fail-closed (a shorter/longer keep-alive closes). Below the
/// 32-byte command payload, so [`MAX_WIRE_FRAME`] is unchanged.
pub const SESSION_KEEPALIVE_PAYLOAD_LEN: usize = 8;

/// Full `SESSION_EVENT` frame length (header + payload) — the fixed size the encoder emits.
pub const SESSION_EVENT_FRAME_LEN: usize = FRAME_HEADER_LEN + SESSION_EVENT_PAYLOAD_LEN;
/// Full `SESSION_RESPONSE` frame length (header + payload) — the fixed size the encoder emits.
pub const SESSION_RESPONSE_FRAME_LEN: usize = FRAME_HEADER_LEN + SESSION_RESPONSE_PAYLOAD_LEN;

/// The maximum credential length a `SESSION_CONNECT` may carry (design §5.1, the max-frame bound's
/// variable term). A named constant (never auto-derived; cgroup auto-sizing is L10). Bounds the one
/// variable-length payload BEFORE any allocation, defeating a huge-length credential DoS.
pub const MAX_CREDENTIALS_LEN: usize = 256;

/// The maximum wire frame length the decoder accepts (design §5.1, the max-frame bound — Aeron
/// termLength/8 lineage). A declared `len` above this is rejected fail-closed on the header, BEFORE
/// reading/allocating the payload, so a huge-length frame can never wedge the reader or exhaust memory.
/// `= HEADER + max(command 32, credentials bound 256)`.
pub const MAX_WIRE_FRAME: usize = FRAME_HEADER_LEN
    + if SESSION_COMMAND_PAYLOAD_LEN > MAX_CREDENTIALS_LEN {
        SESSION_COMMAND_PAYLOAD_LEN
    } else {
        MAX_CREDENTIALS_LEN
    };

/// The authenticator's verdict for a presented credential (design §2). Fail-closed by construction:
/// only [`Authenticated`](AuthOutcome::Authenticated) admits a session; everything else is
/// [`Rejected`](AuthOutcome::Rejected).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AuthOutcome {
    /// The credential is accepted — the node assigns a session and replies `REASON_OPEN`.
    Authenticated,
    /// The credential is refused — the node replies `REASON_REJECTED` and closes (admits nothing).
    Rejected,
}

/// The D15 auth seam (design §2): the node injects an `Authenticator`; the connection consults it on
/// every `SESSION_CONNECT`. The default [`ConstantToken`] is a closed token compare; a real deployment
/// injects a node-generated / secret-mounted token (provisioning depth = L9).
pub trait Authenticator {
    /// Decide whether `credentials` may open a session. MUST be fail-closed: return
    /// [`AuthOutcome::Rejected`] for anything but an exact match (SPEC §7 — Aeron's authenticate-
    /// everything default is forbidden).
    fn authenticate(&self, credentials: &[u8]) -> AuthOutcome;
}

/// The CLOSED default authenticator (D15): a node-held constant token. Zero-config AND closed — the
/// node has a token without operator setup, and a client must present EXACTLY it. NO crypto claim this
/// slice (a token compare, not a MAC); timing-safe compare / real crypto is the L9 mechanism depth.
pub struct ConstantToken {
    /// The exact credential bytes a client must present.
    expected: Vec<u8>,
}

impl ConstantToken {
    /// Construct the closed-default authenticator holding the node's constant token.
    ///
    /// # Panics
    /// Panics if `expected` is EMPTY — an empty token authenticates empty credentials (`[] == []`),
    /// which is the "authenticate everything" fail-open posture SPEC §7 forbids as a BLOCKER. Failing
    /// closed at the control's construction (a documented precondition, like the ring/log constructors'
    /// asserts) makes the fail-open latent impossible, not merely unused.
    pub fn new(expected: Vec<u8>) -> ConstantToken {
        assert!(
            !expected.is_empty(),
            "the node token must be non-empty — an empty token authenticates empty credentials (fail-open)"
        );
        ConstantToken { expected }
    }
}

impl Authenticator for ConstantToken {
    /// Accept iff the credential is EXACTLY the node's token. Fail-closed on an empty credential OR an
    /// empty token FIRST (belt-and-suspenders under the [`ConstantToken::new`] non-empty precondition —
    /// an empty match must never authenticate), then length-bounded (a credential longer than
    /// [`MAX_CREDENTIALS_LEN`] is rejected before the compare), then an exact byte compare — so an empty
    /// or wrong credential is [`AuthOutcome::Rejected`] (not a bypass). Fail-open is a BLOCKER.
    fn authenticate(&self, credentials: &[u8]) -> AuthOutcome {
        if credentials.is_empty() || self.expected.is_empty() {
            return AuthOutcome::Rejected;
        }
        if credentials.len() > MAX_CREDENTIALS_LEN {
            return AuthOutcome::Rejected;
        }
        if credentials == self.expected.as_slice() {
            AuthOutcome::Authenticated
        } else {
            AuthOutcome::Rejected
        }
    }
}

/// Encode a `SESSION_EVENT{session_id, reason}` frame (design §1): the 8-byte header (LE `len`,
/// `FRAME_VERSION`, `TYP_SESSION_EVENT`, require-zero pad) + the 16-byte payload (`session_id: u64 @0`
/// LE, `reason: u8 @8`, zero pad @9..16). A fixed stack array — no allocation, no clock/RNG.
pub fn encode_event(session_id: u64, reason: u8) -> [u8; SESSION_EVENT_FRAME_LEN] {
    let mut frame = [0u8; SESSION_EVENT_FRAME_LEN];
    // The header pad bytes @6..8 stay zero (the array is zero-initialized) — the canonical wire.
    frame::write_frame_header(&mut frame, FRAME_VERSION, TYP_SESSION_EVENT);
    frame::write_len(&mut frame, SESSION_EVENT_FRAME_LEN as i32);
    frame[FRAME_HEADER_LEN..FRAME_HEADER_LEN + 8].copy_from_slice(&session_id.to_le_bytes());
    frame[FRAME_HEADER_LEN + 8] = reason;
    // payload pad @9..16 stays zero (require-zero — canonical).
    frame
}

/// Encode a `SESSION_RESPONSE{seq, value}` frame (design §1): the 8-byte header + the 16-byte payload
/// (`seq: u64 @0` LE, `value: u64 @8` LE). A fixed stack array — no allocation, no clock/RNG. The
/// `value` is the POST-apply register value (`crate::log`'s `poll_apply`, UNCHANGED), so the response
/// is entangled with the applied state.
pub fn encode_response(seq: u64, value: u64) -> [u8; SESSION_RESPONSE_FRAME_LEN] {
    let mut frame = [0u8; SESSION_RESPONSE_FRAME_LEN];
    frame::write_frame_header(&mut frame, FRAME_VERSION, TYP_SESSION_RESPONSE);
    frame::write_len(&mut frame, SESSION_RESPONSE_FRAME_LEN as i32);
    frame[FRAME_HEADER_LEN..FRAME_HEADER_LEN + 8].copy_from_slice(&seq.to_le_bytes());
    frame[FRAME_HEADER_LEN + 8..FRAME_HEADER_LEN + 16].copy_from_slice(&value.to_le_bytes());
    frame
}
