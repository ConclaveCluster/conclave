//! The client↔node TCP-loopback transport floor probe (SPEC §12 L3.0, §8 D5).
//!
//! This measures the speed of light for a same-host, cross-PROCESS TCP round-trip: a
//! fixed 8-byte token (a monotonic `u64`, native-endian) written by the driver process
//! over a connected `127.0.0.1` TCP stream, echoed back through the same connection by a
//! SEPARATE `tcp-echo` child process, then read back and identity-verified by the driver.
//! Two syscalls per op on the measured hot path (`write` + `read`), ZERO per-op heap
//! allocation (a reused `[u8; 8]` buffer, a `Copy` token) — the bare transport, no framing
//! (framing is the L3.1 LAYER cost, diffed against THIS floor; parsing a frame here would
//! measure the wrong thing).
//!
//! It resolves **D5 (client↔node transport = TCP)** and measures TCP's floor as the
//! committed **`tcp-loopback-rt`** baseline. Like every S0 floor it is a **PEER floor** — a
//! DISTINCT metric with no drift relationship to the ring ([`super::ring`]), the UDP-loopback
//! round-trip ([`super::udp`]), the durable page-cache write ([`super::fdatasync`]), or the
//! shared-memory IPC round-trip ([`super::shm`]): TCP is not a layer "below" any of them — so
//! the drift gate takes the honest `NoBaseline` path for this floor. The REAL D4/D12 drift
//! verdict belongs to the L3.1 LAYER (diffed against the recomposed prior `log-apply-rt` ⊕
//! `tcp-loopback-rt`, ENVELOPE §2), not to this floor.
//!
//! # Why `TCP_NODELAY` on BOTH ends (a correctness requirement, not tuning)
//!
//! Nagle's algorithm batches small writes (coalescing until an ack or ~40 ms). For a latency
//! floor this is fatal: without `set_nodelay(true)` the floor would measure Nagle's batching
//! timer, not the transport — a phantom number. So the driver's accepted stream AND the
//! `tcp-echo` child's connected stream each `set_nodelay(true)`; Nagle on EITHER end would
//! coalesce. The driver-side option is proven by the `stream().nodelay()` assertion in
//! `bench/tests/tcp_crossing.rs`; the child-side is set in [`echo_serve`].
//!
//! # The cross-process architecture (the anti-phantom, S0.4 lineage)
//!
//! The DRIVER owns the listener: [`TcpProbe::new`] binds `127.0.0.1:0`, learns the ephemeral
//! port synchronously (no race), spawns `tcp-echo --connect <addr>`, and completes a BOUNDED
//! accept handshake (non-blocking `accept` polled against a deadline, `try_wait`-ing the child
//! each iteration so a child that dies or never connects fails construction closed — the shm
//! `await_ready` discipline, never a fixed sleep). The `tcp-echo` child `connect`s back,
//! `set_nodelay(true)`, then reflects each 8-byte token until EOF/error (see [`echo_serve`]).
//!
//! The cross-PROCESS property is proven three ways in `bench/tests/tcp_crossing.rs`, none of
//! which a same-process thread fake can satisfy: a corrupting child ([`TcpProbe::with_corrupt_echo`]
//! spawns `tcp-echo --corrupt`, which echoes `token + 1`) surfaces as a token mismatch (a lost
//! sample); the child's pid ([`TcpProbe::child_pid`]) differs from the driver's; and SIGKILL-ing
//! that pid mid-run breaks the connection so the next round-trip fails within the bounded read
//! timeout rather than hanging.
//!
//! # Anti-phantom contract
//!
//! [`TcpProbe::round_trip`] identity-verifies the echoed token ALWAYS — it is transform-UNAWARE.
//! The corrupting transform lives ONLY in the child (`tcp-echo --corrupt`), so a corrupting echo
//! surfaces as a mismatch — the proof that the round-trip genuinely crosses the connection rather
//! than returning a locally-remembered or constant value. `floor --probe tcp` instantiates the
//! real identity [`TcpProbe::new`] (the production path); the corrupt echo is reachable ONLY via
//! the test seam — no phantom-in-production.
//!
//! # D9 / D11 (pure std, cloud-native)
//!
//! Pure `std::net` (`TcpStream` / `TcpListener` / `Shutdown`) — no new dependency. A plain TCP
//! loopback socket is unprivileged, default-seccomp-safe, gVisor-supported, and cross-pod
//! (io_uring / kernel-bypass are D11-banned and unnecessary). `std::net` IS the hardened
//! standard.

use std::io::{self, Read, Write};
use std::net::{IpAddr, Ipv4Addr, Shutdown, SocketAddr, TcpListener, TcpStream};
use std::path::PathBuf;
use std::process::{Child, Command};
use std::time::{Duration, Instant};

use crate::harness::{Probe, ProbeError};

/// The metric id the LOOPBACK transport floor records under — the artifact `metric` and the drift
/// baseline filename stem.
pub const TCP_METRIC: &str = "tcp-loopback-rt";

/// The metric id the TWO-POD transport floor records under (design D7/D8).
///
/// **The pod-to-pod session LAYER needs a same-geometry FLOOR to stand on** — that is the L1/L2/L3.1a
/// gating discipline: a layer is diffed against the floor beneath it, and a layer measured across a
/// CNI/veth hop cannot be diffed against a floor measured over loopback without publishing the hop as
/// layer overhead. *Renaming a layer cell is not running a floor cell*, so this floor is a real `tcp`
/// probe against a real external `tcp-echo` peer in another pod.
///
/// **SUPERSEDED for routable peers by [`venue_metric`] at L4.0.** The `floor --probe tcp --peer` production
/// path no longer records this id for a routable peer — it AUTHENTICATES the venue physically via IMDS
/// (`tcp-crossnode-rt` / `tcp-crossaz-rt`, or REFUSE), which is the RC8 fix for the single collapsed bucket
/// this id was (design §3). It is RETAINED only because the frozen L3.C `the_metric_is_derived_from_the_
/// physical_path` test pins [`tcp_metric_for`] as a pure function.
pub const TCP_POD2POD_METRIC: &str = "tcp-pod2pod-rt";

/// Canonicalise an address for CLASSIFICATION: an IPv4-MAPPED IPv6 address (`::ffff:a.b.c.d`) becomes
/// the IPv4 address it denotes; everything else is unchanged.
///
/// ★ Every `is_unspecified()` / `is_loopback()` predicate under `bench/src` must go through this first,
/// and the reason is a MEASURED bypass, not a style preference. ★ `Ipv6Addr::is_unspecified()` is true only for
/// `::`, so `[::ffff:0.0.0.0]` passes a naive wildcard refusal — and the kernel then binds the TRUE
/// wildcard: measured on this tree, `TcpListener::bind("[::ffff:0.0.0.0]:0")` reports `[::]` and accepts
/// a `127.0.0.1` connection. A peer that refuses `0.0.0.0` and `::` but admits `::ffff:0.0.0.0` is a §7
/// boundary control failing OPEN, which for `conclave-follower` means an unauthenticated, state-applying
/// D20 listener on every interface.
///
/// The same mapping matters for `is_loopback()` (`[::ffff:127.0.0.1]` is not `::1`), where the naive form
/// fails CLOSED — a mapped loopback peer would be sent down the IMDS venue path and REFUSED rather than
/// classified as the loopback floor. That is safe but wrong, so it is canonicalised for consistency.
///
/// **The scope is `bench/src`, and it is the scope the guard actually enforces**
/// ([`no_address_predicate_in_this_crate_bypasses_the_canonicalisation`] walks exactly that tree —
/// FIND-5-5). Integration-test targets are OUTSIDE it by construction, so raw predicates there are not
/// violations of this rule; an AUDIT of them at L4.1b found two, both benign —
/// `bench/tests/l41b_cell2_venue_refusal.rs::routable_local_ipv4` filters inside an `IpAddr::V4` match
/// arm, which no mapped form can reach, and `bench/tests/l3c_pod2pod_geometry.rs` asserts a `floor` child
/// ANNOUNCED the literal `127.0.0.1` it was told to bind. That is a dated audit record, NOT a live
/// invariant: nothing checks the count, so read it as "these two were examined", never as "there are
/// exactly two today" (FIND-10-4 — a measured count in a docstring decays with every commit).
pub fn canonical_ip(ip: IpAddr) -> IpAddr {
    match ip {
        IpAddr::V6(v6) => v6.to_ipv4_mapped().map_or(IpAddr::V6(v6), IpAddr::V4),
        v4 => v4,
    }
}

/// Whether `ip` denotes the WILDCARD ("every address on this host"), including the IPv4-mapped form that
/// a naive [`IpAddr::is_unspecified`] misses. See [`canonical_ip`] for the measured bypass this closes.
pub fn is_wildcard(ip: IpAddr) -> bool {
    canonical_ip(ip).is_unspecified()
}

/// Which metric a TCP floor sweep records under, **DERIVED FROM THE PHYSICAL PATH the packets take** —
/// never from a flag the operator could forget. A loopback peer is the loopback floor (the committed
/// baseline's path); a routable peer is a pod-to-pod floor, one CNI/veth hop away.
///
/// **SUPERSEDED for routable peers by [`venue_metric`] at L4.0.** In production ([`TcpProbe::connect_to_peer`])
/// this is now used only as the LOOPBACK CLASSIFIER (`== TCP_METRIC` ⇒ the committed loopback floor's path);
/// a routable peer's metric is derived by [`venue_metric`] from both ends' authenticated IMDS identity, and
/// [`TCP_POD2POD_METRIC`] is never recorded. Retained as a pure function only because the frozen L3.C
/// `the_metric_is_derived_from_the_physical_path` test pins it.
pub fn tcp_metric_for(peer: IpAddr) -> &'static str {
    // CANONICALISED: see [`canonical_ip`]. Here the naive form fails CLOSED in practice — a mapped
    // loopback peer would not match `TCP_METRIC` in `connect_to_peer`'s short-circuit and would be sent
    // down the IMDS venue path, which REFUSES on a dev box — so this is classification correctness
    // rather than exposure. It is fixed anyway: two predicates must agree on what an address denotes.
    if canonical_ip(peer).is_loopback() {
        TCP_METRIC
    } else {
        TCP_POD2POD_METRIC
    }
}

/// The metric id the SAME-AZ CROSS-NODE transport floor records under — the GATING L4.0 floor (SPEC §12 L4,
/// §8 D18/D19).
///
/// TWO DIFFERENT physical `c7g.xlarge` boxes in the SAME availability zone (the tightest honest cross-node
/// placement — a cluster placement group): the speed-of-light of the replication ack leg, the number the L4
/// LAYER's overhead is diffed against. Like every S0/L3 floor it is a **PEER floor** (`NoBaseline`) — the real
/// D4/D12 drift verdict belongs to the L4.1 LAYER above it (the L3.0 precedent), never to this floor.
pub const TCP_CROSSNODE_METRIC: &str = "tcp-crossnode-rt";

/// The metric id the CROSS-AZ transport floor records under — the DISCLOSED L4.0 arm (SPEC §8 D19).
///
/// Two boxes in DIFFERENT availability zones: a wider network path than same-AZ, DISCLOSED and never gated
/// (the gating ruler must be the tightest honest floor, or software overhead could hide inside the fatter
/// cross-AZ physics). It exists because D7/L6's durability fork is argued with the cross-AZ RTT price of
/// dissolving correlated-host-failure risk. A DISTINCT metric from [`TCP_CROSSNODE_METRIC`] so the
/// metric-keyed differ never diffs a cross-AZ curve against the tighter same-AZ floor.
pub const TCP_CROSSAZ_METRIC: &str = "tcp-crossaz-rt";

/// One IMDS-read venue field (an EC2 instance-id or availability zone) as a TAGGED ENUM that NAMES its
/// states (measurement-integrity rule 5: `absent` != `null` != `0`) — NEVER an `Option<String>`.
///
/// [`AbsentByConstruction`](ImdsField::AbsentByConstruction) ("a same-host loopback run has NO cross-node
/// identity BY DESIGN") and [`LookupFailed`](ImdsField::LookupFailed) ("the IMDS read FAILED — a hole") are
/// DIFFERENT FACTS with DIFFERENT outcomes in [`venue_metric`]: the former derives the loopback floor, the
/// latter REFUSES the run. An `Option` would collapse both into one silent `None` — the exact RC8 hazard this
/// type exists to prevent (design §3).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ImdsField {
    /// The IMDS read SUCCEEDED and returned this value.
    Present(String),
    /// There is NO cross-node identity by construction — a same-host loopback run (a fact, not a failure).
    AbsentByConstruction,
    /// The IMDS read FAILED (timeout / non-200 / empty). A hole, never a default — it REFUSES the run.
    LookupFailed,
}

/// One probe end's physically-authenticated venue identity: the instance-id and availability zone it read
/// FROM IMDS (design §3). The metric a cross-node sweep records under is DERIVED from BOTH ends' identities by
/// [`venue_metric`], never from a flag an operator could set (the RC8 fix).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct VenueIdentity {
    /// This end's EC2 instance-id.
    pub instance_id: ImdsField,
    /// This end's EC2 availability zone.
    pub az: ImdsField,
}

/// Why [`venue_metric`] REFUSED to derive a metric — a fail-closed venue is not a measurement.
#[derive(Debug)]
pub enum VenueRefusal {
    /// Both ends are the SAME instance: a "cross-node" round-trip measured on ONE box is a phantom. This is
    /// the venue authenticator's own POSITIVE CONTROL (design §3) — proof the instrument can say "no".
    SameInstance,
    /// An IMDS field FAILED to read (or the pair's identity is incoherent): the venue cannot be
    /// authenticated, so the run is refused (rule 5 — a failed read is a hole, never a benign default).
    LookupFailed,
}

/// One probe end's COHERENT venue classification, or the reason it cannot be authenticated.
enum VenueEnd<'a> {
    /// A same-host loopback venue: no cross-node identity by construction (both fields absent by design).
    Loopback,
    /// A real EC2 box that read both its instance-id and AZ from IMDS.
    Cloud {
        /// The box's instance-id.
        instance_id: &'a str,
        /// The box's availability zone.
        az: &'a str,
    },
}

/// Reduce one probe end to its coherent classification, REFUSING an unauthenticatable identity (rule 5).
fn classify(end: &VenueIdentity) -> Result<VenueEnd<'_>, VenueRefusal> {
    match (&end.instance_id, &end.az) {
        // A FAILED read in EITHER field ⇒ the identity is a hole, never a default: refuse the run FIRST, so a
        // failed read can never fall through to a benign label (rule 5).
        (ImdsField::LookupFailed, _) | (_, ImdsField::LookupFailed) => Err(VenueRefusal::LookupFailed),
        // Both absent BY CONSTRUCTION ⇒ the loopback venue (a legitimate fact, NOT a failure).
        (ImdsField::AbsentByConstruction, ImdsField::AbsentByConstruction) => Ok(VenueEnd::Loopback),
        // Both read successfully ⇒ a real cloud box.
        (ImdsField::Present(instance_id), ImdsField::Present(az)) => Ok(VenueEnd::Cloud {
            instance_id: instance_id.as_str(),
            az: az.as_str(),
        }),
        // A MIXED end (one field present, one absent-by-construction) is INCOHERENT — a box has BOTH IMDS
        // facts or is loopback with NEITHER, never one of each; such an identity cannot be authenticated.
        _ => Err(VenueRefusal::LookupFailed),
    }
}

/// Derive the metric a cross-node TCP round-trip records under, from BOTH ends' physically-authenticated IMDS
/// identity (design §3, AC1) — the RC8 heart of the L4.0 floor: the label follows the PHYSICAL PATH, never a
/// flag an operator could set.
///
/// TOTAL over the [`ImdsField`] states and ORDER-INDEPENDENT (the venue A<->B is the same fact as B<->A):
///  * ANY [`LookupFailed`](ImdsField::LookupFailed) in any of the four fields ⇒ `Err(LookupFailed)` — a
///    failed read never falls through to a benign label (rule 5).
///  * both ends fully [`AbsentByConstruction`](ImdsField::AbsentByConstruction) ⇒ `Ok(TCP_METRIC)` — the
///    loopback floor (a DIFFERENT fact from a failed read, which is why an `Option` cannot model this).
///  * both ends [`Present`](ImdsField::Present): same instance-id ⇒ `Err(SameInstance)` (one physical box —
///    the positive control); different instance, same AZ ⇒ `Ok(TCP_CROSSNODE_METRIC)` (the gating floor);
///    different AZ ⇒ `Ok(TCP_CROSSAZ_METRIC)` (the disclosed arm).
///  * any incoherent/mixed identity (including one loopback end paired with one cloud end) ⇒ REFUSE
///    fail-closed.
pub fn venue_metric(local: &VenueIdentity, peer: &VenueIdentity) -> Result<&'static str, VenueRefusal> {
    match (classify(local)?, classify(peer)?) {
        (VenueEnd::Loopback, VenueEnd::Loopback) => Ok(TCP_METRIC),
        (
            VenueEnd::Cloud {
                instance_id: local_id,
                az: local_az,
            },
            VenueEnd::Cloud {
                instance_id: peer_id,
                az: peer_az,
            },
        ) => {
            if local_id == peer_id {
                // ONE physical box: a cross-node RTT here is a phantom (the positive control).
                Err(VenueRefusal::SameInstance)
            } else if local_az == peer_az {
                Ok(TCP_CROSSNODE_METRIC)
            } else {
                Ok(TCP_CROSSAZ_METRIC)
            }
        }
        // One loopback end + one cloud end is an incoherent pairing (a cross-node floor with a loopback
        // participant) — refuse fail-closed rather than emit a plausible metric for a mismatched venue.
        _ => Err(VenueRefusal::LookupFailed),
    }
}

/// The EC2 Instance Metadata Service link-local endpoint (`169.254.169.254:80`, IMDSv2). Read OFF the
/// measured path, once at setup. On the bare-EC2 D10 venue this responds in microseconds; anywhere else the
/// connect fails fast (no route) or times out — a failed read becomes [`ImdsField::LookupFailed`], NEVER a
/// swallowed error (design §3, rule 8: no `2>/dev/null`, no `|| true`, no `unwrap_or_default`).
const IMDS_ENDPOINT: SocketAddr = SocketAddr::new(IpAddr::V4(Ipv4Addr::new(169, 254, 169, 254)), 80);

/// Timeout on every IMDS connect/read/write. Short so a run on a box WITHOUT IMDS (a dev laptop, a CI
/// runner) fails to [`ImdsField::LookupFailed`] promptly instead of stalling the sweep's construction.
const IMDS_TIMEOUT: Duration = Duration::from_secs(1);

/// The IMDSv2 session-token TTL, in seconds (the max IMDS allows). The token is fetched once and reused for
/// the two metadata GETs; a short-lived measurement never needs it to outlive the setup.
const IMDS_TOKEN_TTL_SECONDS: u32 = 21_600;

/// A hard cap on the IMDS response body read (defense-in-depth). The endpoint is a hardcoded link-local
/// address (never attacker-reachable), and a real token / instance-id / AZ response is well under a
/// kilobyte — so this only bounds a pathological or spoofed responder, never a legitimate read.
const MAX_IMDS_RESPONSE: u64 = 16 * 1024;

/// The on-the-wire / on-stdout sentinel for [`ImdsField::LookupFailed`]. Uppercase with an underscore, so it
/// can NEVER collide with a real EC2 instance-id (lowercase `i-` + hex) or availability zone (lowercase
/// alphanumerics + hyphens) — the parse is unambiguous.
const IDENTITY_LOOKUP_FAILED: &str = "LOOKUP_FAILED";

/// The sentinel for [`ImdsField::AbsentByConstruction`] (a loopback run). It is never emitted by
/// [`read_venue_identity`] (which reads IMDS and yields only `Present`/`LookupFailed`); carried only so the
/// encode/decode pair is TOTAL over the three tagged-enum states.
const IDENTITY_ABSENT_BY_CONSTRUCTION: &str = "ABSENT_BY_CONSTRUCTION";

/// How long the driver waits for the peer's identity preamble before failing CLOSED. Generous: the peer reads
/// its own IMDS BEFORE it accepts, then writes the preamble the instant the connection is up, so it arrives
/// within one RTT — this bounds only a peer that never announces (a refused cell, never a hang).
pub(crate) const IDENTITY_PREAMBLE_TIMEOUT: Duration = Duration::from_secs(10);

/// A hard cap on the peer identity preamble line, so a hostile or broken peer cannot make the driver read
/// unboundedly. A real `instance=… az=…` line is well under 100 bytes.
const MAX_IDENTITY_PREAMBLE_LEN: usize = 512;

/// Read THIS box's authenticated venue identity (instance-id + availability zone) from EC2 IMDSv2, OFF the
/// measured path (design §3). A token-first IMDSv2 exchange: `PUT /latest/api/token`, then two GETs carrying
/// the token. ANY failure (no route, timeout, non-200, empty body) yields [`ImdsField::LookupFailed`] for the
/// affected field — a hole surfaced as a hole, never a default (rule 5/8). There is deliberately NO env/flag
/// override: the label must be an authenticated PHYSICAL FACT, never a value an operator can set (RC8).
pub(crate) fn read_venue_identity() -> VenueIdentity {
    let Some(token) = imds_token() else {
        // No token ⇒ not on an IMDSv2 box (or IMDS unreachable): BOTH fields are a failed read.
        return VenueIdentity {
            instance_id: ImdsField::LookupFailed,
            az: ImdsField::LookupFailed,
        };
    };
    VenueIdentity {
        instance_id: imds_field(&token, "/latest/meta-data/instance-id"),
        az: imds_field(&token, "/latest/meta-data/placement/availability-zone"),
    }
}

/// Fetch an IMDSv2 session token, or `None` on any failure (the caller then reports every field as
/// `LookupFailed`). A minimal blocking HTTP/1.1 `PUT` over `std::net` — no new dependency (D9/D11: pure std).
fn imds_token() -> Option<String> {
    // `Content-Length: 0` declares the empty body EXPLICITLY: some HTTP servers reject a body-less PUT
    // without it, and this hand-rolled request is never exercised against real IMDS until the paid box —
    // so a missing header would fail silently to `LookupFailed` (a mystery refusal). The Commit-B smoke
    // asserts the positive path returns `Present` before the campaign.
    let extra = format!("X-aws-ec2-metadata-token-ttl-seconds: {IMDS_TOKEN_TTL_SECONDS}\r\nContent-Length: 0\r\n");
    let body = imds_request("PUT", "/latest/api/token", &extra).ok()?;
    let token = body.trim();
    if token.is_empty() {
        None
    } else {
        Some(token.to_string())
    }
}

/// GET one IMDS metadata `path` with the session `token`, returning [`ImdsField::Present`] on a non-empty
/// 200 body and [`ImdsField::LookupFailed`] on ANY failure (design §3, rule 5 — a failed read is a hole).
fn imds_field(token: &str, path: &str) -> ImdsField {
    let header = format!("X-aws-ec2-metadata-token: {token}\r\n");
    match imds_request("GET", path, &header) {
        Ok(body) if !body.trim().is_empty() => ImdsField::Present(body.trim().to_string()),
        _ => ImdsField::LookupFailed,
    }
}

/// One bounded, blocking HTTP/1.1 request to IMDS (`method` `path`, plus `extra_headers`), returning the
/// response BODY on a `200` status and an error otherwise (non-200, unreadable, malformed). `Connection:
/// close` so `read_to_end` terminates on the server's EOF; every socket operation is bounded by
/// [`IMDS_TIMEOUT`] so a box without IMDS fails fast rather than hanging the sweep's construction.
fn imds_request(method: &str, path: &str, extra_headers: &str) -> io::Result<String> {
    let mut stream = TcpStream::connect_timeout(&IMDS_ENDPOINT, IMDS_TIMEOUT)?;
    stream.set_read_timeout(Some(IMDS_TIMEOUT))?;
    stream.set_write_timeout(Some(IMDS_TIMEOUT))?;
    let request =
        format!("{method} {path} HTTP/1.1\r\nHost: 169.254.169.254\r\nConnection: close\r\n{extra_headers}\r\n");
    stream.write_all(request.as_bytes())?;
    // Bound the response read (defense-in-depth): a pathological responder cannot make us buffer without
    // limit. `Connection: close` means a legitimate IMDS reply still terminates on EOF well within the cap.
    let mut response = Vec::new();
    (&stream).take(MAX_IMDS_RESPONSE).read_to_end(&mut response)?;
    let text = String::from_utf8_lossy(&response);
    let (head, body) = text
        .split_once("\r\n\r\n")
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidData, "IMDS response had no header/body split"))?;
    // The status line is `HTTP/1.1 200 …`; anything but 200 is a failed read (a token endpoint that is
    // disabled, a metadata path that does not exist, an IMDSv1-only box refusing the token PUT).
    let status_ok = head
        .lines()
        .next()
        .and_then(|line| line.split_whitespace().nth(1))
        .is_some_and(|code| code == "200");
    if status_ok {
        Ok(body.to_string())
    } else {
        Err(io::Error::other(format!(
            "IMDS {method} {path} returned a non-200 status: {:?}",
            head.lines().next()
        )))
    }
}

/// Render a [`VenueIdentity`] to the `instance=<tok> az=<tok>` fields shared by the stdout `LISTEN identity`
/// line and the on-connection preamble. Each field encodes to its raw value ([`ImdsField::Present`]) or an
/// unambiguous sentinel ([`ImdsField::LookupFailed`] / [`ImdsField::AbsentByConstruction`]).
pub(crate) fn render_identity_fields(identity: &VenueIdentity) -> String {
    format!(
        "instance={} az={}",
        encode_identity_token(&identity.instance_id),
        encode_identity_token(&identity.az)
    )
}

/// Encode one [`ImdsField`] to its wire/stdout token: the raw value, or a sentinel that cannot collide with a
/// real instance-id/AZ (so the decode is unambiguous — `absent != null != 0`).
fn encode_identity_token(field: &ImdsField) -> &str {
    match field {
        ImdsField::Present(value) => value.as_str(),
        ImdsField::LookupFailed => IDENTITY_LOOKUP_FAILED,
        ImdsField::AbsentByConstruction => IDENTITY_ABSENT_BY_CONSTRUCTION,
    }
}

/// Decode one identity token back to its [`ImdsField`] — the inverse of [`encode_identity_token`]. A token
/// equal to a sentinel is that tagged state; anything else is a `Present` value.
fn decode_identity_token(token: &str) -> ImdsField {
    match token {
        IDENTITY_LOOKUP_FAILED => ImdsField::LookupFailed,
        IDENTITY_ABSENT_BY_CONSTRUCTION => ImdsField::AbsentByConstruction,
        value => ImdsField::Present(value.to_string()),
    }
}

/// Write the peer's authenticated venue identity to the driver over the connection, BEFORE the token loop
/// (off the measured path) — the RC8 seam by which the driver reaches the peer's IMDS-authenticated identity
/// WITHOUT an operator-settable flag (the connection goes to the real peer; the identity is its own IMDS
/// read). Newline-terminated so the driver reads exactly one bounded line.
fn write_identity_preamble(stream: &mut TcpStream, identity: &VenueIdentity) -> io::Result<()> {
    stream.write_all(identity_preamble_line(identity).as_bytes())
}

/// The exact bench-layer identity preamble LINE a peer announces on the connection: `identity
/// instance=<tok> az=<tok>\n`, newline-terminated so the driver reads exactly one bounded line.
///
/// Public because the L4.1b box-B peer (`conclave-follower`) announces the SAME line ahead of the D20
/// replication wire, and its acceptance suite feeds this REAL producer to the REAL consumer
/// ([`read_peer_identity`]) rather than mirroring the format in a fixture (measurement-integrity rule 3).
pub fn identity_preamble_line(identity: &VenueIdentity) -> String {
    format!("identity {}\n", render_identity_fields(identity))
}

/// Read the peer's announced venue identity preamble from the connection (design §3): one bounded,
/// newline-terminated `identity instance=<tok> az=<tok>` line. FAIL-CLOSED — a peer that closes before
/// announcing, an over-long line, non-UTF-8, or a line missing a field is an error, so an un-authenticatable
/// peer refuses the run rather than measuring an unlabelled venue. Off the measured path (once, at setup), so
/// the byte-at-a-time read never touches a per-op hot path — and it reads EXACTLY the preamble line, leaving
/// the token stream untouched for the round-trips.
pub(crate) fn read_peer_identity(stream: &TcpStream) -> io::Result<VenueIdentity> {
    let line = read_preamble_line(stream)?;
    parse_identity_fields(&line)
}

/// Read ONE bounded, newline-terminated bench-layer preamble line from `stream`, byte at a time so the
/// stream that FOLLOWS it (the token loop, or the D20 replication wire) is left untouched.
///
/// FAIL-CLOSED: a peer that closes before announcing, an over-long line, or non-UTF-8 is an error, so an
/// un-authenticatable peer refuses the run rather than measuring an unlabelled venue. Off the measured
/// path (once, at setup), so the byte-at-a-time read never touches a per-op hot path.
///
/// A TOTAL deadline, not just a per-read one: the caller sets the socket read timeout to
/// [`IDENTITY_PREAMBLE_TIMEOUT`], which bounds each single-byte read — but a peer dripping one byte just
/// under that timeout could take (timeout × [`MAX_IDENTITY_PREAMBLE_LEN`]) to fail closed, ~85 minutes,
/// stalling a paid pair. Bound the WHOLE line to one timeout, fail-closed on overrun.
pub(crate) fn read_preamble_line(mut stream: &TcpStream) -> io::Result<String> {
    let deadline = Instant::now() + IDENTITY_PREAMBLE_TIMEOUT;
    let mut raw = Vec::with_capacity(64);
    let mut byte = [0u8; 1];
    loop {
        if Instant::now() >= deadline {
            return Err(io::Error::new(
                io::ErrorKind::TimedOut,
                "the peer did not finish announcing its bench-layer preamble line within the timeout",
            ));
        }
        match stream.read(&mut byte) {
            Ok(0) => {
                return Err(io::Error::new(
                    io::ErrorKind::UnexpectedEof,
                    "the peer closed the connection before announcing its bench-layer preamble line",
                ));
            }
            Ok(_) => {}
            // A spurious `WouldBlock`/`Interrupted` is NOT a peer that failed to announce: a not-yet-settled
            // socket can surface EAGAIN on the first read (observed on macOS cold-start), and a signal can
            // interrupt a blocking read. Retry until the REAL total deadline (enforced at the loop top) rather
            // than refusing a peer that would have spoken — a false negative in a fail-closed seam. On the
            // Linux/EC2 venue a blocking socket + `SO_RCVTIMEO` only yields `WouldBlock` at the true timeout,
            // by which point the deadline check above already refuses.
            Err(error) if matches!(error.kind(), io::ErrorKind::WouldBlock | io::ErrorKind::Interrupted) => {
                continue;
            }
            Err(error) => return Err(error),
        }
        if byte[0] == b'\n' {
            break;
        }
        raw.push(byte[0]);
        if raw.len() > MAX_IDENTITY_PREAMBLE_LEN {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "the peer's bench-layer preamble line exceeded the maximum length without a newline",
            ));
        }
    }
    String::from_utf8(raw).map_err(|_| {
        io::Error::new(
            io::ErrorKind::InvalidData,
            "the peer's bench-layer preamble line was not UTF-8",
        )
    })
}

/// Parse an `instance=<tok> az=<tok>` identity line into a [`VenueIdentity`]. A line missing either field is a
/// malformed preamble (a non-conforming peer) and fails CLOSED — distinct from a well-formed `LOOKUP_FAILED`
/// token, which is a legitimately-reported failed read the venue derivation then refuses.
pub(crate) fn parse_identity_fields(line: &str) -> io::Result<VenueIdentity> {
    let mut instance_id = None;
    let mut az = None;
    for token in line.split_whitespace() {
        // A DUPLICATE field is a malformed announcement, not a last-one-wins update. The launcher's own
        // AZ cross-check reads the FIRST `az=` token off the peer's stdout while this parser would
        // otherwise keep the LAST — so a peer announcing two could satisfy the launcher's ground-truth
        // check with one value and hand the derivation the other. That is a differential between two
        // readers of one line, i.e. exactly the hole an anti-lying control must not have. There is no
        // legitimate duplicate: the sole producer (`render_identity_fields`) emits each field once.
        let duplicate = |slot: &Option<ImdsField>, field: &str| -> io::Result<()> {
            if slot.is_some() {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    format!("the peer's venue identity preamble repeats the `{field}=` field: {line:?}"),
                ));
            }
            Ok(())
        };
        if let Some(value) = token.strip_prefix("instance=") {
            duplicate(&instance_id, "instance")?;
            instance_id = Some(decode_identity_token(value));
        } else if let Some(value) = token.strip_prefix("az=") {
            duplicate(&az, "az")?;
            az = Some(decode_identity_token(value));
        }
    }
    match (instance_id, az) {
        (Some(instance_id), Some(az)) => Ok(VenueIdentity { instance_id, az }),
        _ => Err(io::Error::new(
            io::ErrorKind::InvalidData,
            format!("the peer's venue identity preamble is missing an instance= or az= field: {line:?}"),
        )),
    }
}

/// The fixed offered-rate grid (round-trips/sec) the TCP-loopback floor is swept over,
/// strictly ascending. STARTING grid, to be validated + pruned by the first two-stage D10
/// recording on the AUTHORITATIVE environment (SPEC §8 D10) exactly as the udp/shm/fdatasync
/// grids were — an ephemeral pinned `c7g.xlarge`, NOT the darwin dev box (whose tails are not
/// reproducible within D4's 2×), N=7 boxes × M=3 runs. The committed baseline
/// `bench/baselines/tcp-loopback-rt.json` is recorded there via
/// `just record-baseline tcp bench/baselines/tcp-loopback-rt.json`, never a local run; any
/// non-reproducible point is DROPPED (the udp-100k / fdatasync-500 precedent, a DEBT-N entry).
///
/// A TCP-loopback round-trip is a two-syscall kernel round-trip in the SAME ~10 µs class as
/// UDP (anchor: `udp-loopback-rt` p99.9 ≈ 11–13 µs). Unlike the shm floor's busy-spinning
/// child, the `tcp-echo` child BLOCKS in `read_exact` (no CPU while idle, like the UDP echo's
/// blocking `recv`), so an e2e `floor --probe tcp` does NOT peg a core — the low anchor can
/// match UDP's, not shm's. The grid therefore mirrors UDP's `[10k, 50k, 400k, 800k]`:
///
/// - **10k round-trips/sec (a 100 µs period) — the loaded-box low anchor.** Set well below the
///   dev-box ceiling so it sustains RELIABLY under a parallel `just test` load — which the e2e
///   floor tests REQUIRE (the lowest rate must keep the recorded curve non-empty so `floor`
///   exits 0). UDP proved 10k holds under a heavy concurrent-suite soak (~2.5× headroom over a
///   ~40 µs loopback round-trip); TCP is the same syscall class. Not the idle ceiling — the
///   loaded one.
/// - **50k round-trips/sec** — the reproducible sustained-edge candidate on the pinned
///   `c7g.xlarge` (UDP's committed sustained edge; TCP is the same syscall class), tuned by the
///   real recording per the D10 v1.5 median-of-medians-VALUE bar.
/// - **400k / 800k round-trips/sec** are UNSUSTAINABLE on any same-host loopback (800k is a
///   1.25 µs period, below a two-syscall round-trip), so they bracket the sustained ceiling AND
///   guarantee at least one `RUN INVALID` (AC7) even on the faster Graviton.
///
/// A fixed grid also guarantees the baseline and a future same-metric candidate share offered
/// rates by construction (the emitter side of the disjoint-grid guard).
pub const TCP_OFFERED_RATES_OPS_PER_SEC: &[u64] = &[10_000, 50_000, 400_000, 800_000];

/// DEFAULT upper bound on how long one round-trip waits for its reply before recording a lost sample.
/// A same-host loopback reply arrives in microseconds, so this is only ever reached if the
/// echo is dead (e.g. after the kill test SIGKILLs the child and the kernel does not reset the
/// connection immediately) — it turns a would-be hang into a `LostSample` (which invalidates
/// the rate and triggers a re-run) rather than wedging the whole sweep. Mirrors
/// [`super::udp`]'s `CLIENT_READ_TIMEOUT`.
///
/// The committed `tcp-loopback-rt` baseline was recorded under THIS value, so it is the default
/// whenever `floor --read-timeout` is absent. The flag exists for the L3.C pod venue (M3): under a CFS
/// quota one throttle stall can exceed a second, and a lost sample voids the WHOLE rate — deleting the
/// exact tail the cell was run to measure.
pub const DEFAULT_READ_TIMEOUT: Duration = Duration::from_secs(1);

/// How long [`TcpProbe::new`] waits for the freshly spawned echo child to `connect` back
/// before failing construction closed. Generous so a cold box under heavy parallel test load
/// still connects in time; only reached if the child never comes up. Mirrors [`super::shm`]'s
/// `READY_TIMEOUT`.
const ACCEPT_TIMEOUT: Duration = Duration::from_secs(5);

/// Poll backoff between non-blocking `accept` attempts while awaiting the child's connection.
/// A short sleep (not a busy-spin) so the handshake does not peg a core; the child connects
/// within microseconds over loopback, so the first or second poll accepts it.
const ACCEPT_POLL_INTERVAL: Duration = Duration::from_millis(1);

/// How long `Drop` waits for the echo to observe the connection shutdown (EOF) and exit
/// gracefully before SIGKILL. Mirrors [`super::shm`]'s `STOP_TIMEOUT`.
const STOP_TIMEOUT: Duration = Duration::from_secs(2);

/// Poll backoff between `try_wait` checks while `Drop` waits for the echo to exit. A short
/// sleep (not a busy-spin) so teardown does not peg a core; the echo exits within microseconds
/// of observing EOF, so the first or second poll reaps it.
const STOP_POLL_INTERVAL: Duration = Duration::from_millis(1);

/// The echo child binary target name (built alongside `floor` in `target/<profile>/`, where
/// `measure-cloud.sh` also ships it).
const ECHO_BIN_NAME: &str = "tcp-echo";

/// Serve one echo process: `connect` to the driver's listener at `addr`, set `TCP_NODELAY`,
/// then reflect each 8-byte request token (transformed) back over the connection until the
/// driver closes it (EOF) or the connection breaks. This is the echo half of the round-trip
/// protocol, run by the `tcp-echo` child binary; the identity transform is production, a
/// corrupting transform is the anti-phantom test seam (`tcp-echo --corrupt`).
///
/// # Loopback-only (SPEC §7 security)
///
/// `addr` MUST be a loopback address. The measurement floor is same-host, same-user loopback,
/// and this is the single choke point EVERY caller (production `TcpProbe` and the `tcp-echo`
/// bin alike) passes through — so enforcing the constraint HERE makes the module-doc promise
/// ("MUST NEVER accept a peer/attacker-supplied target") hold by construction rather than by
/// convention. A non-loopback `addr` fails closed with `InvalidInput` BEFORE any `connect`; this
/// is invisible today (every current caller binds `127.0.0.1`) but is inherited for free by any
/// future L3.1 reuse.
///
/// The child needs no read timeout — it BLOCKS in `read_exact` until data or EOF (no CPU while
/// idle, the UDP-echo lineage). A clean close by the driver (`shutdown` on `Drop`) reads as
/// `UnexpectedEof`; a SIGKILLed driver reads as a connection reset — EITHER ends the loop with
/// a clean `Ok(())` exit (design §7 axis 4: child EOF/error ⇒ clean exit). Only a failed
/// `connect` (or the loopback refusal above) returns `Err`, which the driver's bounded accept
/// handshake observes as the child exiting before connecting (fail-closed).
pub fn echo_serve(addr: SocketAddr, transform: fn(u64) -> u64) -> io::Result<()> {
    // Refuse a non-loopback target at construction time, before any `connect` — the single choke
    // point every caller crosses, so the "never a peer/attacker-supplied target" contract holds
    // regardless of caller (§ doc above / SPEC §7). Executed once per child, off the measured
    // per-op hot path (~0 drift).
    // CANONICALISED: see [`canonical_ip`]. The naive form REFUSES a genuine `[::ffff:127.0.0.1]`
    // target — fail-closed and therefore safe, but wrong: that address IS loopback, and a §7 control
    // that misclassifies is a control the next reader cannot reason about.
    if !canonical_ip(addr.ip()).is_loopback() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "tcp-echo refuses a non-loopback --connect target (measurement floor is loopback-only)",
        ));
    }
    let mut stream = TcpStream::connect(addr)?;
    // Anti-Nagle on the child's end (§ module doc): Nagle here would coalesce the reply and
    // the floor would measure the batching timer instead of the transport.
    stream.set_nodelay(true)?;

    let mut buf = [0u8; 8];
    loop {
        match stream.read_exact(&mut buf) {
            Ok(()) => {
                let echoed = transform(u64::from_ne_bytes(buf));
                // A blocking loopback `write_all` does not return `WouldBlock`; any error here
                // means the driver closed the connection, so exit cleanly — the driver then
                // observes the missing reply as a lost sample.
                if stream.write_all(&echoed.to_ne_bytes()).is_err() {
                    return Ok(());
                }
            }
            // EOF (the driver's `shutdown`) or any socket error (a SIGKILLed driver's reset):
            // the driver is gone, so exit cleanly.
            Err(_) => return Ok(()),
        }
    }
}

/// Serve one echo process the OTHER way round (`tcp-echo --listen <addr>`): BIND `addr`, announce it,
/// accept ONE driver, and reflect tokens until it goes away — **the peer half of the `tcp-pod2pod-rt`
/// FLOOR** (design D7/D8).
///
/// # Why the echo listens instead of connecting (SPEC §7, and a live test)
///
/// [`echo_serve`] REFUSES a non-loopback `--connect` target, and that refusal is pinned by
/// `tcp_crossing.rs::tcp_echo_refuses_a_non_loopback_connect_target`. It is a real guard — a measurement
/// peer must never be pointed at an off-host target — and the pod-to-pod floor does **not** need it
/// weakened: it needs the geometry INVERTED. The echo binds its own pod IP (the downward API's
/// `status.podIP`) and the DRIVER connects out. The measured path is the same one either way (an
/// established TCP connection across one CNI/veth hop; the direction of the initial SYN is not on the
/// measured hot path), and no measurement peer ever gains the ability to connect off-host.
///
/// The WILDCARD is refused for the same reason `SessionTcpListener::bind` refuses it: a pod binds the ONE
/// address it was given, keeping the §7 posture as tight as a pod allows.
///
/// It announces `LISTEN addr=<ip:port>` on stdout BEFORE it blocks — that line is this binary's DATA
/// output, and an ephemeral port (`:0`) has no other way of reaching the driver. FAIL-CLOSED: a driver
/// that never arrives inside `accept_timeout` is an error, never a hang and never a fake success.
pub fn echo_listen(addr: SocketAddr, transform: fn(u64) -> u64, accept_timeout: Duration) -> io::Result<()> {
    // `is_wildcard`, not `is_unspecified`: the IPv4-MAPPED form `[::ffff:0.0.0.0]` is not unspecified by
    // that test yet binds the true wildcard (see `canonical_ip`).
    if is_wildcard(addr.ip()) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            format!(
                "tcp-echo --listen {addr} is the WILDCARD: bind the ONE address the driver will reach this \
                 peer on (its own pod IP), never every address on the host"
            ),
        ));
    }
    let listener = TcpListener::bind(addr)?;
    // The `LISTEN addr=<ip:port>` line stays a PURE socket address on its own line — the existing contract
    // every parser (the pod2pod geometry test, the deploy runner) relies on, unchanged.
    println!("LISTEN addr={}", listener.local_addr()?);

    // Read THIS peer's authenticated venue identity from IMDS (once, off the measured path — design §3), and
    // announce it on a SEPARATE stdout line so the pair-launcher can record BOTH ends' identity in provenance
    // (AC5). The label is a PHYSICAL FACT read from the kernel's metadata service, never a flag (RC8).
    let identity = read_venue_identity();
    println!("LISTEN identity {}", render_identity_fields(&identity));

    let mut stream = accept_external(&listener, accept_timeout)?;
    drop(listener);
    // Anti-Nagle on the peer's end (§ module doc): Nagle here would coalesce the reply and the floor
    // would measure the batching timer instead of the transport.
    stream.set_nodelay(true)?;
    // Announce the identity to the DRIVER over the connection, before the token loop — the RC8 seam by which
    // the driver reaches this peer's IMDS-authenticated identity to derive the metric via `venue_metric`. Off
    // the measured path (one small write at setup, never per op).
    write_identity_preamble(&mut stream, &identity)?;

    let mut buf = [0u8; 8];
    loop {
        match stream.read_exact(&mut buf) {
            Ok(()) => {
                let echoed = transform(u64::from_ne_bytes(buf));
                if stream.write_all(&echoed.to_ne_bytes()).is_err() {
                    return Ok(());
                }
            }
            // EOF (the driver's `shutdown`) or any socket error (a killed driver's reset): exit cleanly.
            Err(_) => return Ok(()),
        }
    }
}

/// Poll a listener for the external driver's connection against an explicit deadline — the same bounded
/// condition wait the spawn path uses, minus the `try_wait` (there is no child to reap). A driver that
/// never arrives is a `TimedOut` error: an unmeasured cell must fail closed rather than hang the job.
pub(crate) fn accept_external(listener: &TcpListener, accept_timeout: Duration) -> io::Result<TcpStream> {
    listener.set_nonblocking(true)?;
    let deadline = Instant::now() + accept_timeout;
    loop {
        match listener.accept() {
            Ok((stream, _peer)) => {
                // Back to blocking: the child's `read_exact` must block, not spin.
                stream.set_nonblocking(false)?;
                return Ok(stream);
            }
            Err(error) if error.kind() == io::ErrorKind::WouldBlock => {
                if Instant::now() >= deadline {
                    return Err(io::Error::new(
                        io::ErrorKind::TimedOut,
                        format!(
                            "no driver connected within {}s — the driver pod never arrived, so this peer \
                             measured nothing",
                            accept_timeout.as_secs()
                        ),
                    ));
                }
                std::thread::sleep(ACCEPT_POLL_INTERVAL);
            }
            Err(error) => return Err(error),
        }
    }
}

/// A real same-host, cross-process TCP-loopback round-trip probe.
///
/// Owns the driver's accepted `TcpStream` (the one `round_trip` writes and reads) and a handle
/// to the spawned `tcp-echo` child. Dropping the probe shuts the connection down (the child
/// sees EOF and exits), then reaps the child (SIGKILL as a last resort), so no echo process
/// leaks across the many probes a test run creates.
pub struct TcpProbe {
    /// The driver's accepted, connected loopback stream — the SAME one `round_trip` writes and
    /// reads, and that `stream()` hands back so a test can query its real `TCP_NODELAY`.
    stream: TcpStream,
    /// Reused receive buffer for the 8-byte reply — no per-op heap allocation.
    recv_buf: [u8; 8],
    /// Monotonic token written into each request so the echo can be verified.
    next_token: u64,
    /// The spawned echo process, retired on `Drop`. `None` in EXTERNAL-PEER mode
    /// ([`TcpProbe::connect_to_peer`]), where the echo is a process in another POD that this driver did
    /// not spawn and must not reap.
    child: Option<Child>,
    /// The metric this probe's curve is recorded under — DERIVED from the peer's address
    /// ([`tcp_metric_for`]), never chosen.
    metric: &'static str,
}

impl TcpProbe {
    /// Production constructor: an identity echo (the `tcp-echo` child reflects each token
    /// UNCHANGED), with the [`DEFAULT_READ_TIMEOUT`]. Fallible because locating the child binary,
    /// binding the listener, spawning the child, and completing the accept handshake can each fail
    /// (like [`super::shm::ShmProbe::new`]).
    pub fn new() -> io::Result<TcpProbe> {
        Self::spawn_with(false, DEFAULT_READ_TIMEOUT)
    }

    /// Production constructor with an explicit client read deadline — what `floor --probe tcp`
    /// instantiates, passing [`DEFAULT_READ_TIMEOUT`] unless `--read-timeout` moved it (M3: a >1 s
    /// CFS-throttle stall in a pod would otherwise become a lost sample that voids the whole rate).
    pub fn with_read_timeout(read_timeout: Duration) -> io::Result<TcpProbe> {
        Self::spawn_with(false, read_timeout)
    }

    /// Test-seam constructor: spawns `tcp-echo --corrupt`, whose echo writes back `token + 1`
    /// instead of `token`. Because [`round_trip`](TcpProbe::round_trip) is transform-UNAWARE
    /// and identity-verifies the reply, every sample mismatches and the run is a lost sample —
    /// the anti-phantom proof that the round-trip genuinely crosses the connection.
    pub fn with_corrupt_echo() -> io::Result<TcpProbe> {
        Self::spawn_with(true, DEFAULT_READ_TIMEOUT)
    }

    /// The OS process id of the spawned echo child. Distinct from the driver's
    /// `std::process::id()` — the proof that the echo is a SEPARATE process (the S0.4 lineage),
    /// not the ring's cross-thread hand-off.
    ///
    /// `None` in EXTERNAL-PEER mode: there is no child, because the echo runs in another POD. An honest
    /// `None` rather than a `0` sentinel — the anti-phantom tests feed this pid to `kill(1)`, and a
    /// sentinel there would be a live footgun (the `SessionTcpProbe::child_pid` lineage).
    pub fn child_pid(&self) -> Option<u32> {
        self.child.as_ref().map(Child::id)
    }

    /// A shared reference to the driver's OWN accepted, connected loopback stream — the same
    /// one `round_trip` writes and reads. Lets a test query the REAL `TCP_NODELAY` socket
    /// option via [`TcpStream::nodelay`] (a `getsockopt` syscall reading kernel state), not a
    /// probe-owned bool a stub could hard-code.
    pub fn stream(&self) -> &TcpStream {
        &self.stream
    }

    /// The single place construction actually happens; the constructors delegate here.
    /// Resolves the echo binary FIRST (so a missing binary fails closed before any socket is
    /// bound), binds the driver's listener, spawns the child, completes the bounded accept
    /// handshake, and sets `TCP_NODELAY` + the bounded `read_timeout` on the accepted stream.
    fn spawn_with(corrupt: bool, read_timeout: Duration) -> io::Result<TcpProbe> {
        // Fail closed on a missing echo binary BEFORE binding anything (no stub, no silent
        // no-op — a real construction error). Mirrors [`super::shm`]'s resolve-first discipline.
        let echo_bin = resolve_echo_binary()?;

        // The DRIVER owns the listener: bind loopback + an ephemeral port, and learn the port
        // synchronously so the child is told exactly where to connect (no race).
        //
        // Load-bearing assumption (SPEC §7): the `127.0.0.1` bind CLOSES the off-host boundary
        // fully — no remote peer can reach this listener. What it does NOT provide is a
        // socket-level uid gate: unlike the shm floor's `0o600` region file (a real owner-only
        // filesystem control), a loopback TCP port has NO owner check, and the ephemeral port is
        // `ps`-visible on the `tcp-echo --connect` command line, so any local uid that learns it
        // could race the `accept()` below. The floor's "same-user" integrity therefore rests on
        // the single-tenant, destroyed-per-run D10 venue plus the eventual L3.1 auth seam (SPEC
        // §8 D15), NOT on a socket-level uid control. A same-host PEER restriction over loopback
        // TCP simply IS the D15 auth handshake, correctly deferred to L3.1 — so do NOT bolt a
        // fake peer check on here (that would be speculative half-security this floor cannot honestly claim).
        let listener = TcpListener::bind("127.0.0.1:0")?;
        let local_addr = listener.local_addr()?;

        // Spawn `tcp-echo --connect <addr> [--corrupt]`.
        let mut command = Command::new(&echo_bin);
        command.arg("--connect").arg(local_addr.to_string());
        if corrupt {
            command.arg("--corrupt");
        }
        let mut child = command.spawn().map_err(|error| {
            io::Error::new(
                error.kind(),
                format!("failed to spawn the tcp-echo child {}: {error}", echo_bin.display()),
            )
        })?;

        // Bounded accept = the ready handshake. On any failure, reap the child so a failed
        // construction never leaks a process (before the probe owns it, its Drop cannot).
        let stream = match accept_child(&listener, &mut child) {
            Ok(stream) => stream,
            Err(error) => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(error);
            }
        };
        // The single connection is accepted; the listener is no longer needed.
        drop(listener);

        // From here the probe owns the child + connection, so its Drop cleans up on any further
        // error (the socket-option calls below).
        //
        // The spawn path always binds `127.0.0.1`, so it is ALWAYS the loopback metric — the topology the
        // committed `tcp-loopback-rt` baseline was recorded through, byte-identical.
        let probe = TcpProbe {
            stream,
            recv_buf: [0u8; 8],
            next_token: 1,
            child: Some(child),
            metric: TCP_METRIC,
        };
        // The accepted stream is blocking by default (Rust's `accept` does not inherit the
        // listener's non-blocking flag); make that explicit because the bounded read timeout
        // below (SO_RCVTIMEO) only has meaning in blocking mode.
        probe.stream.set_nonblocking(false)?;
        // Anti-Nagle on the driver's end (§ module doc), and a bounded read timeout so a
        // lost/late reply becomes a LostSample, never a hang (the udp lineage).
        probe.stream.set_nodelay(true)?;
        probe.stream.set_read_timeout(Some(read_timeout))?;
        Ok(probe)
    }

    /// EXTERNAL-PEER mode (`floor --probe tcp --peer <addr>`): connect OUT to a `tcp-echo --listen` peer
    /// that somebody else started — **the `tcp-pod2pod-rt` FLOOR** (design D7/D8).
    ///
    /// # Why the driver CONNECTS here, while the session driver LISTENS
    ///
    /// `tcp-echo --connect` REFUSES a non-loopback target ([`echo_serve`], SPEC §7) and that refusal is a
    /// live behavioural test — so the cross-pod peer cannot be reached by handing the echo a routable
    /// address. It is therefore the ECHO that binds its own pod IP and the DRIVER that connects out. The
    /// measured path is identical either way (one established TCP connection across one CNI/veth hop; the
    /// direction of the initial SYN is not on the measured hot path), and the §7 posture is strictly
    /// tighter: no measurement peer ever accepts an operator-supplied off-host *connect* target.
    ///
    /// FAIL-CLOSED: `connect_timeout` bounds a RETRY of a REFUSED connection only (the echo pod may still
    /// be starting — the same container-start race `conclave-node --connect-timeout` exists for). Every
    /// other error returns at once; a retry loop that swallowed every error would turn a real fault into a
    /// slow timeout.
    pub fn connect_to_peer(
        peer: SocketAddr,
        read_timeout: Duration,
        connect_timeout: Duration,
    ) -> io::Result<TcpProbe> {
        let stream = connect_with_retry(peer, connect_timeout)?;
        stream.set_nonblocking(false)?;
        stream.set_nodelay(true)?;
        // Read the peer's ANNOUNCED venue identity preamble FIRST (off the measured path), bounded so a peer
        // that never announces fails CLOSED rather than hanging. The measured `read_timeout` is installed
        // AFTER, for the round-trips.
        stream.set_read_timeout(Some(IDENTITY_PREAMBLE_TIMEOUT))?;
        let peer_identity = read_peer_identity(&stream)?;
        stream.set_read_timeout(Some(read_timeout))?;

        // DERIVE the metric from the PHYSICAL PATH (design §3, AC1). A LOOPBACK peer IS the committed
        // `tcp-loopback-rt` floor's path — `tcp_metric_for` classifies it, and the address is the
        // authoritative fact (the announced preamble is consumed to keep the token stream clean, but the
        // loopback label does not depend on it; `venue_metric` independently handles the all-absent loopback
        // case for the pure-function tests). A ROUTABLE peer is a CROSS-NODE venue: read THIS box's own IMDS
        // identity and combine it with the peer's authenticated announcement, REPLACING the old single
        // `tcp-pod2pod-rt` bucket that collapsed three physical paths into one unauthenticated label (the RC8
        // fix). A failed / incoherent / same-instance venue REFUSES the run — a cross-node floor that cannot
        // authenticate its own venue is not a measurement.
        let metric = if tcp_metric_for(peer.ip()) == TCP_METRIC {
            TCP_METRIC
        } else {
            let local = read_venue_identity();
            venue_metric(&local, &peer_identity).map_err(|refusal| {
                io::Error::new(
                    io::ErrorKind::InvalidInput,
                    format!(
                        "REFUSING the cross-node floor: the venue could not be authenticated ({refusal:?}). \
                         The metric a cross-node RTT records under is DERIVED from both ends' IMDS identity, \
                         never a flag — a same-instance pair (one box), a failed IMDS read, or an incoherent \
                         identity is not a measurable cross-node venue (design §3, RC8)"
                    ),
                )
            })?
        };
        Ok(TcpProbe {
            stream,
            recv_buf: [0u8; 8],
            next_token: 1,
            child: None,
            metric,
        })
    }
}

/// Connect to `addr`, RETRYING a refused connection until `timeout` elapses (`Duration::ZERO` ⇒ exactly
/// one attempt). Mirrors `conclave-node`'s `connect_with_retry`, and for the same measured reason: the
/// kubelet starts pods independently, so the driver races the peer pod's `bind`.
pub(crate) fn connect_with_retry(addr: SocketAddr, timeout: Duration) -> io::Result<TcpStream> {
    /// Backoff between attempts. Short: the peer binds within milliseconds of starting.
    const RETRY_INTERVAL: Duration = Duration::from_millis(100);

    let deadline = Instant::now() + timeout;
    loop {
        match TcpStream::connect(addr) {
            Ok(stream) => return Ok(stream),
            Err(error) if error.kind() == io::ErrorKind::ConnectionRefused && Instant::now() < deadline => {
                std::thread::sleep(RETRY_INTERVAL);
            }
            Err(error) => return Err(error),
        }
    }
}

impl Probe for TcpProbe {
    fn metric(&self) -> &str {
        self.metric
    }

    fn round_trip(&mut self) -> Result<(), ProbeError> {
        let token = self.next_token;
        self.next_token = self.next_token.wrapping_add(1);

        // Write the token's 8 native-endian bytes over the connected loopback stream.
        if self.stream.write_all(&token.to_ne_bytes()).is_err() {
            return Err(ProbeError::new("tcp write failed"));
        }

        // Read the 8-byte reply into the reused buffer (bounded by the read timeout) and verify
        // it against the IDENTITY expectation. This is transform-UNAWARE by design: a corrupting
        // echo returns `token + 1`, which is therefore detected as a lost sample. TCP is
        // reliable and ordered with exactly one token in flight, so a genuine loss cannot occur
        // on a live connection — a mismatch means the reply was corrupted (the anti-phantom
        // seam) and a read error means the peer is gone (the kill test) or a timeout fired.
        match self.stream.read_exact(&mut self.recv_buf) {
            Ok(()) if u64::from_ne_bytes(self.recv_buf) == token => Ok(()),
            Ok(()) => Err(ProbeError::new("tcp echo token mismatch")),
            Err(_) => Err(ProbeError::new("tcp read timed out or failed")),
        }
    }
}

impl Drop for TcpProbe {
    fn drop(&mut self) {
        // Close the connection so the peer's blocking `read_exact` returns EOF and it exits. In
        // EXTERNAL-PEER mode this is the ONLY shutdown signal the other pod's echo gets (we did not spawn
        // it and must not signal it) — and it is enough: the echo exits on EOF.
        let _ = self.stream.shutdown(Shutdown::Both);
        // Bounded wait for a graceful exit, then SIGKILL as a last resort, so no echo process
        // leaks across the many probes a test run creates. Every operation is best-effort: an
        // error here (e.g. the child was already reaped after a failed accept handshake) cannot
        // be propagated out of Drop and is discarded (a Drop must not panic).
        let Some(child) = self.child.as_mut() else {
            return;
        };
        let deadline = Instant::now() + STOP_TIMEOUT;
        loop {
            match child.try_wait() {
                Ok(Some(_)) => break,
                Ok(None) if Instant::now() >= deadline => {
                    let _ = child.kill();
                    let _ = child.wait();
                    break;
                }
                Ok(None) => std::thread::sleep(STOP_POLL_INTERVAL),
                Err(_) => break,
            }
        }
    }
}

/// Complete the ready handshake: poll the driver's listener for the child's connection against
/// an explicit deadline, `try_wait`-ing the child each iteration so a child that dies or never
/// connects fails construction closed — a condition wait with a deadline, never a fixed sleep
/// (the [`super::shm`] `await_ready` discipline). Returns the accepted stream on success.
fn accept_child(listener: &TcpListener, child: &mut Child) -> io::Result<TcpStream> {
    listener.set_nonblocking(true)?;
    let deadline = Instant::now() + ACCEPT_TIMEOUT;
    loop {
        match listener.accept() {
            Ok((stream, _peer)) => return Ok(stream),
            Err(error) if error.kind() == io::ErrorKind::WouldBlock => {
                // Fail fast if the child exited before connecting (e.g. a bad connect target or
                // a failed bind), rather than spinning to the full deadline.
                if let Ok(Some(status)) = child.try_wait() {
                    return Err(io::Error::other(format!(
                        "tcp-echo child exited before connecting (status: {status})"
                    )));
                }
                if Instant::now() >= deadline {
                    return Err(io::Error::new(
                        io::ErrorKind::TimedOut,
                        "tcp-echo child did not connect within the handshake deadline",
                    ));
                }
                std::thread::sleep(ACCEPT_POLL_INTERVAL);
            }
            Err(error) => return Err(error),
        }
    }
}

/// Locate the `tcp-echo` child binary next to the running binary
/// (`target/<profile>/tcp-echo`, where `floor` sits and where `measure-cloud.sh` ships it),
/// else one level up (covers a test binary in `target/<profile>/deps/`, whose sibling
/// `tcp-echo` is in the parent). Those two candidates cover every real layout — the local
/// `floor`/test binaries and the cloud rig — so no env override is offered (YAGNI). A missing
/// binary is a hard, fail-closed construction error (no stub). Mirrors [`super::shm`]'s
/// resolver.
fn resolve_echo_binary() -> io::Result<PathBuf> {
    let exe = std::env::current_exe()?;
    let dir = exe
        .parent()
        .ok_or_else(|| io::Error::other("the running binary has no parent directory"))?;

    let mut candidates = vec![dir.join(ECHO_BIN_NAME)];
    if let Some(parent) = dir.parent() {
        candidates.push(parent.join(ECHO_BIN_NAME));
    }
    for candidate in candidates {
        if candidate.is_file() {
            return Ok(candidate);
        }
    }
    Err(io::Error::new(
        io::ErrorKind::NotFound,
        format!(
            "could not locate the `{ECHO_BIN_NAME}` binary next to {} or its parent directory",
            exe.display()
        ),
    ))
}

#[cfg(test)]
mod identity_wire_codec_tests {
    //! FIND-1-1 regression guards for the RC8 identity WIRE-DECODE SEAM — the adapter that carries a peer's
    //! IMDS-authenticated identity across the connection and feeds [`venue_metric`] in production. The L4.0
    //! `venue_metric` tests (`bench/tests/l4_crossnode_venue.rs`) feed [`ImdsField`] values DIRECTLY, bypassing
    //! this codec; so the render/encode/parse/decode pair had NO test, and the reviewer showed a lethal
    //! mutation stayed green: flipping `decode_identity_token`'s `LOOKUP_FAILED => LookupFailed` arm to
    //! `=> Present("LOOKUP_FAILED")` — the exact rule-5/RC8 disaster where a peer whose IMDS FAILED announces
    //! `instance=LOOKUP_FAILED`, is decoded as a REAL id, and publishes crossnode/crossaz instead of REFUSING.
    //!
    //! These are measurement-integrity RULE 3 tests: they feed the REAL producer
    //! ([`render_identity_fields`]/[`encode_identity_token`]) to the REAL consumer
    //! ([`parse_identity_fields`]/[`decode_identity_token`]) — never a hand-written fixture on one side only.
    //! They are GREEN against the current (correct) code: regression guards for an untested-but-correct seam,
    //! not RED-then-GREEN. The socket-level cases in [`read_peer_identity`] (over-length, EOF, non-UTF-8,
    //! preamble timeout) need a live stream and are hardened separately; covered here is everything purely
    //! testable on a `&str`/`&VenueIdentity` — the codec bijection and the parse fail-closed.

    use super::*;

    /// PROVES (**FIND-1-1**, the most localized catch of the flagged mutation): `encode_identity_token` then
    /// `decode_identity_token` maps EVERY token back to ITS OWN tagged state — in particular the `LOOKUP_FAILED`
    /// sentinel decodes to the `LookupFailed` VARIANT, never a `Present` id that merely spells the sentinel.
    ///
    /// ANTI-FAKE: this drives the exact function the reviewer mutated. Under `LOOKUP_FAILED => Present(...)`
    /// the round-trip for the `LookupFailed` state, the `IDENTITY_LOOKUP_FAILED` equality, AND the `assert_ne!`
    /// all red — a failed read masquerading as a real id is caught at the byte boundary (`absent != null != 0`).
    #[test]
    fn encode_then_decode_token_round_trips_each_state_including_the_lookup_failed_sentinel() {
        for state in [
            ImdsField::Present("i-0abc123".to_string()),
            ImdsField::LookupFailed,
            ImdsField::AbsentByConstruction,
        ] {
            let token = encode_identity_token(&state);
            assert_eq!(
                decode_identity_token(token),
                state,
                "encode->decode must map each token back to ITS OWN state; token={token:?}"
            );
        }
        assert_eq!(
            decode_identity_token(IDENTITY_LOOKUP_FAILED),
            ImdsField::LookupFailed,
            "the LOOKUP_FAILED sentinel MUST decode to the LookupFailed variant (the exact FIND-1-1 mutation)"
        );
        assert_ne!(
            decode_identity_token(IDENTITY_LOOKUP_FAILED),
            ImdsField::Present(IDENTITY_LOOKUP_FAILED.to_string()),
            "a failed read must NEVER decode to a Present id that merely spells LOOKUP_FAILED — that is the \
             rule-5/RC8 disaster: an unauthenticated read publishing a benign-looking label"
        );
    }

    /// PROVES (**FIND-1-1**, req. 1 — the field-level render->parse round-trip): the REAL producer
    /// `render_identity_fields` feeding the REAL consumer `parse_identity_fields` maps each tagged state back to
    /// ITS OWN state, for both fields independently (a `LookupFailed` in EITHER slot survives as `LookupFailed`).
    ///
    /// ANTI-FAKE: the `LookupFailed` cases round-trip through the mutated `decode_identity_token`; under the
    /// mutation the parsed field is `Present("LOOKUP_FAILED")`, so `assert_eq!(parsed, original)` reds. The
    /// heterogeneous cases also prove the two fields are decoded INDEPENDENTLY (a codec that read only one slot
    /// would drop the other's state).
    #[test]
    fn render_then_parse_round_trips_each_tagged_state_to_its_own_state() {
        let cases = [
            VenueIdentity {
                instance_id: ImdsField::Present("i-0abc123".to_string()),
                az: ImdsField::Present("use1-az1".to_string()),
            },
            VenueIdentity {
                instance_id: ImdsField::LookupFailed,
                az: ImdsField::LookupFailed,
            },
            VenueIdentity {
                instance_id: ImdsField::AbsentByConstruction,
                az: ImdsField::AbsentByConstruction,
            },
            VenueIdentity {
                instance_id: ImdsField::Present("i-0def456".to_string()),
                az: ImdsField::LookupFailed,
            },
            VenueIdentity {
                instance_id: ImdsField::LookupFailed,
                az: ImdsField::Present("euw2-az3".to_string()),
            },
        ];
        for original in cases {
            let wire = render_identity_fields(&original);
            let parsed = parse_identity_fields(&wire).expect("the producer's own output must parse (rule 3)");
            assert_eq!(
                parsed, original,
                "render->parse must map each state back to ITS OWN state (a LookupFailed field must NOT come \
                 back as Present); wire={wire:?}"
            );
        }
    }

    /// PROVES (**FIND-1-1**, req. 2 — the DIFFERENTIAL RC8 control at the parse boundary, and the downstream
    /// disaster it prevents): a real-looking `Present` line and a `LOOKUP_FAILED` line decode to DIFFERENT
    /// tagged states, and — the whole point of the seam — a peer whose announced identity is `LOOKUP_FAILED`
    /// makes `venue_metric` REFUSE, while a genuine cross-node peer yields the gating floor.
    ///
    /// ANTI-FAKE: under the flagged mutation the `LOOKUP_FAILED` line decodes to `Present("LOOKUP_FAILED")`, so
    /// (a) `matches!(failed.instance_id, LookupFailed)` reds, and (b) `venue_metric(&local, &failed)` compares
    /// two Present ids and returns `Ok(TCP_CROSSAZ_METRIC)` instead of refusing — the exact bug: a failed-read
    /// peer publishing a cross-AZ metric. Asserting the REFUSAL is the one-second RC8 control at the seam.
    #[test]
    fn a_present_line_and_a_lookup_failed_line_decode_to_different_states_and_a_failed_peer_refuses() {
        let present = parse_identity_fields("identity instance=i-0abc123 az=use1-az1")
            .expect("a well-formed present line parses");
        let failed = parse_identity_fields("identity instance=LOOKUP_FAILED az=LOOKUP_FAILED")
            .expect("the LOOKUP_FAILED SENTINEL line is well-formed (a reported failed read), not malformed");

        assert_ne!(
            present, failed,
            "a present identity and a failed-read identity must decode to DIFFERENT states"
        );
        assert!(matches!(&present.instance_id, ImdsField::Present(v) if v == "i-0abc123"));
        assert!(
            matches!(&failed.instance_id, ImdsField::LookupFailed),
            "instance=LOOKUP_FAILED must decode to the LookupFailed variant, never Present(\"LOOKUP_FAILED\")"
        );
        assert!(
            matches!(&failed.az, ImdsField::LookupFailed),
            "az=LOOKUP_FAILED must decode to LookupFailed"
        );

        // The downstream consequence — the reason the seam matters. `local` shares an AZ with `present` and
        // differs in instance-id, so a real peer is the gating cross-node floor.
        let local = VenueIdentity {
            instance_id: ImdsField::Present("i-0local".to_string()),
            az: ImdsField::Present("use1-az1".to_string()),
        };
        assert!(
            matches!(venue_metric(&local, &failed), Err(VenueRefusal::LookupFailed)),
            "a peer whose announced identity is LOOKUP_FAILED must REFUSE the run — never publish a metric for \
             an unauthenticated venue (the FIND-1-1 disaster the decode mutation would cause)"
        );
        match venue_metric(&local, &present) {
            Ok(metric) => assert_eq!(
                metric, TCP_CROSSNODE_METRIC,
                "a real diff-instance same-AZ peer is crossnode"
            ),
            Err(refusal) => panic!("a genuine cross-node peer must yield the gating floor, not refuse: {refusal:?}"),
        }
    }

    /// PROVES (**FIND-1-1**, req. 3 — direct parse on literal wire input): `parse_identity_fields` reads the
    /// real `identity instance=<tok> az=<tok>` line literally (tolerating the `identity ` prefix
    /// `read_peer_identity` leaves on), and the `LOOKUP_FAILED` sentinel is a WELL-FORMED line that decodes to
    /// `LookupFailed`, not `Present` — even when only ONE field failed (the mixed line).
    #[test]
    fn parse_identity_fields_reads_the_wire_line_literally() {
        let ok = parse_identity_fields("identity instance=i-0abc az=use1").expect("well-formed line parses");
        assert_eq!(
            ok,
            VenueIdentity {
                instance_id: ImdsField::Present("i-0abc".to_string()),
                az: ImdsField::Present("use1".to_string()),
            }
        );

        // A MIXED line: az read fine, instance failed. The failed field stays LookupFailed; the good field
        // stays Present — proving the sentinel is decoded per-field, not all-or-nothing.
        let mixed =
            parse_identity_fields("identity instance=LOOKUP_FAILED az=use1").expect("well-formed sentinel line");
        assert!(matches!(&mixed.instance_id, ImdsField::LookupFailed));
        assert!(matches!(&mixed.az, ImdsField::Present(v) if v == "use1"));
    }

    /// PROVES (**FIND-2-1**): the wildcard refusal every `--listen` path shares sees the IPv4-MAPPED
    /// form, which a naive [`IpAddr::is_unspecified`] does not.
    ///
    /// ANTI-FAKE: MEASURED, not reasoned. `[::ffff:0.0.0.0].is_unspecified()` is `false`, and binding it
    /// on this tree produces a listener reported as `[::]` that accepts a `127.0.0.1` connection — a
    /// TRUE wildcard. So a peer refusing `0.0.0.0` and `::` while admitting `::ffff:0.0.0.0` is a SPEC §7
    /// boundary control failing OPEN, which for `conclave-follower` means an unauthenticated,
    /// state-applying D20 listener on every interface. The differential control is in the same test —
    /// every real bind address must still be ADMITTED, including the IPv4-mapped LOOPBACK, so this is a
    /// claim about a predicate that discriminates rather than one that refuses IPv6.
    #[test]
    fn the_wildcard_refusal_sees_the_ipv4_mapped_form() {
        for wildcard in ["0.0.0.0", "::", "::ffff:0.0.0.0", "::ffff:0:0"] {
            let ip: IpAddr = wildcard.parse().expect("a literal address");
            assert!(
                is_wildcard(ip),
                "{wildcard} denotes EVERY address on the host and must be refused by every --listen path. \
                 `::ffff:0.0.0.0` is the one a naive `is_unspecified()` misses: it reports false, and the \
                 kernel then binds the true wildcard"
            );
        }
        // DIFFERENTIAL CONTROL: a real bind address — including the IPv4-mapped loopback — is admitted,
        // and canonicalisation makes the mapped loopback classify as loopback rather than as a routable
        // peer (where it would be sent down the IMDS venue path and refused).
        for real in ["127.0.0.1", "10.0.1.23", "::1", "::ffff:127.0.0.1"] {
            let ip: IpAddr = real.parse().expect("a literal address");
            assert!(!is_wildcard(ip), "{real} is a specific address and must be ADMITTED");
        }
        assert!(
            canonical_ip("::ffff:127.0.0.1".parse().expect("a literal address")).is_loopback(),
            "the IPv4-mapped loopback must CLASSIFY as loopback — a naive `is_loopback()` says false \
             (it is not `::1`), which would send a mapped loopback peer down the cross-node IMDS path"
        );
    }

    /// PROVES (**FIND-5-1, the META-fix**): [`canonical_ip`]'s docstring claims *"every `is_unspecified()`
    /// / `is_loopback()` predicate under `bench/src` must go through this first"*, and THIS makes that
    /// claim checkable instead of aspirational.
    ///
    /// **The scope is `bench/src` — the walked tree, stated so the claim and the mechanism cannot drift
    /// apart (FIND-5-5).** It is NOT every `.rs` file in the repository: two raw predicates live in
    /// integration-test targets and are deliberately left raw, both verified benign (enumerated in
    /// [`canonical_ip`]'s docstring). `bench/src` is where a bypass has consequences — it is the code that
    /// binds listeners and labels curves.
    ///
    /// # Why a grep-shaped test, when the repo normally prefers behavioural ones
    ///
    /// Because the defect class is a MISSED SITE, not a wrong behaviour. Five review rounds of this slice
    /// produced the same shape — a stated mechanism narrower than its own description — and it recurred
    /// even after each individual site was fixed, because a reviewer's finding names ONE location while
    /// the rule covers N. When `canonical_ip` landed it was applied at four wildcard sites and missed
    /// three `is_loopback()` ones, one of which (`session_metric_for`) silently filed a loopback curve
    /// under the pod-to-pod metric. No behavioural test can catch the NEXT such site, because the next
    /// site does not exist yet; only a rule over the source can.
    ///
    /// A naive predicate is a violation wherever it appears in CODE. PROSE is excluded three ways —
    /// comment lines are skipped, occurrences inside a string literal are skipped, **and a comment line's
    /// quotes do not toggle the string state** — so a docstring or an assertion message may still discuss
    /// the naive form, which this module does at length and must be able to keep doing.
    ///
    /// There is a FOURTH exclusion, and it is a SELF-EXEMPTION rather than a prose rule: a line that calls
    /// `canonical_ip` is skipped, because the helper's own definition and its call sites legitimately
    /// contain the raw predicates. It is scoped to CODE (FIND-20-2) — the raw-line form let a mention in a
    /// trailing comment or a string suppress the scan for that line.
    ///
    /// **KNOWN LIMIT, stated as a limit and not as a boundary to be closed:** the exemption is
    /// line-granular, so a line mixing both — `canonical_ip(a).is_loopback() && b.is_loopback()` — is
    /// missed by the scoped form exactly as it was by the raw one. That is inherent to scanning by line,
    /// not a shape awaiting a sixth fix. It is recorded here so the next reader does not re-derive it, and
    /// deliberately NOT accompanied by a fresh completeness claim: restating totality on a newly-drawn
    /// boundary is what produced the five rounds this guard already cost.
    ///
    /// That third exclusion was missing and it was not cosmetic (FIND-5-5): dozens of comment lines under
    /// `bench/src` carry an odd `"` count, so the parser used to flip into "inside a string" on each of
    /// them and read every following line as prose until the next one — a window in which a planted
    /// predicate was NOT flagged. Stated as a DERIVATION rather than a count (FIND-10-4): **each
    /// odd-quote comment line opens a blind window that runs to the next one**, so the exposure is the
    /// span between consecutive such lines, which was ~3 % of the tree when it was found and moves with
    /// every commit. MEASURED both ways: a naive `is_loopback()` planted after an odd-quote comment in
    /// `repl.rs` is reported by name with the skip, and is silently missed without it.
    ///
    /// # ★ THE TOTALITY CLAIM LIVES IN A FIXTURE TABLE, NOT IN THIS PARAGRAPH (FIND-17-1) ★
    ///
    /// Read this before writing another sentence about what this guard covers. It has been through FIVE
    /// review rounds, every fix was individually correct, and every one then asserted completeness on a
    /// newly-drawn boundary that nothing re-checked — so the next round found the next shape. FIND-5-5
    /// (three missed sites) → FIND-10-2 (the end-of-file check named as a compensating control, and
    /// measurably not one) → FIND-15-1 ("one shape remains"; three did) → FIND-17-1 (escaped backslashes
    /// blind it on a *plain* string literal, and desync also happens at EVEN parity, which the refusal's
    /// own conjunct could never catch). **Partitioning was the defect. A sixth boundary is not the fix.**
    ///
    /// So no claim of the form *"modelled ∪ refused = everything"* is made here. What can be said:
    ///
    ///  * [`scan_source`] is the guard, and its doc states the three things it models — escape scrubbing
    ///    longest-first, trailing-comment truncation, and a refusal keyed on the OCCURRENCE of a
    ///    construct outside that model.
    ///  * [`the_source_scanner_sees_a_planted_predicate_through_every_shape_it_does_not_model`] runs that
    ///    same function over a table of fixtures, each hiding a real predicate behind a real shape, with
    ///    a positive and a negative control. **That table is the coverage claim.** It is executable, so
    ///    the next boundary is re-checked by a machine; extending the parser means adding an arm.
    ///  * The scope of the walk is `bench/src` (FIND-5-5), which is a separate statement from what the
    ///    parser can see within a file.
    ///
    /// The end-of-file assertion stays: it is the only thing that fires on an ODD number of desyncs,
    /// while the refusal covers the even case, and deleting a guard because an earlier rationale for it
    /// was wrong is rule 1b's error.
    #[test]
    fn no_address_predicate_in_this_crate_bypasses_the_canonicalisation() {
        let src = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
        let mut files: Vec<std::path::PathBuf> = Vec::new();
        collect_rust_sources(&src, &mut files);
        assert!(
            files.len() >= 5,
            "only {} sources were walked under bench/src — an empty walk would make this guard vacuous",
            files.len()
        );

        let mut violations: Vec<String> = Vec::new();
        for file in &files {
            let text = std::fs::read_to_string(file).unwrap_or_else(|e| panic!("{} readable: {e}", file.display()));
            let outcome = scan_source(&text);
            assert!(
                outcome.refusals.is_empty(),
                "{} carries a construct this guard's line parser does not model, at:\n  {}\nSuch a line \
                 desynchronises the parser for everything that follows, and a SECOND one silently \
                 RESYNCHRONISES it — so neither the violation scan nor the end-of-file check can see the \
                 blind window between them. Lift the construct onto its own line, or extend the parser AND \
                 add its arm to `the_source_scanner_sees_a_planted_predicate_through_every_shape_it_does_\
                 not_model`",
                file.display(),
                outcome.refusals.join("\n  ")
            );
            assert!(
                !outcome.ended_in_string,
                "the scanner reached the end of {} still inside a string literal — its parser has \
                 DESYNCHRONISED, and every line after the desync was classified as prose rather than \
                 code, so this guard would silently stop flagging. Fix the parser, never the assertion. \
                 (This fires on an ODD number of desyncs; an even number resynchronises and is caught by \
                 the refusal above, which is why both are kept — rule 1b.)",
                file.display()
            );
            for hit in outcome.violations {
                violations.push(format!("{}:{hit}", file.display()));
            }
        }
        assert!(
            violations.is_empty(),
            "these address predicates do NOT go through `canonical_ip`, contradicting its docstring's \
             claim that every one under `bench/src` does. `[::ffff:0.0.0.0]` is not `is_unspecified()` yet \
             binds the TRUE wildcard, and `[::ffff:127.0.0.1]` is not `is_loopback()` yet IS loopback — so \
             a bypassed site either exposes a listener on every interface or mislabels a curve. Route it \
             through `canonical_ip`/`is_wildcard`, or — if a site genuinely must use the raw form — say so \
             at the site AND amend that docstring, because its totality claim is what makes the next \
             reader assume the sweep was complete:\n  {}",
            violations.join("\n  ")
        );
    }

    /// What one scanned source yielded.
    struct ScanOutcome {
        /// `line:text` for each naive predicate found in CODE.
        violations: Vec<String>,
        /// `line:text` for each construct the parser does not model, found in CODE.
        refusals: Vec<String>,
        /// Whether the parser finished the file believing it was inside a string literal.
        ended_in_string: bool,
    }

    /// Whether byte `at` in `line` is CODE rather than string content, given the parser's state entering
    /// the line. The ONE place that decision is made — the needle scan, the comment truncation and the
    /// refusal all call it, so they cannot disagree about what is inside a string.
    fn is_code_at(line: &str, at: usize, in_string: bool) -> bool {
        !(in_string ^ (line[..at].matches('"').count() % 2 == 1))
    }

    /// Scan one Rust source for naive address predicates, and for constructs this parser does not model.
    ///
    /// **This function is the guard. `no_address_predicate_…` runs it over `bench/src`, and
    /// `the_source_scanner_sees_…` runs it over the fixture table — the same code, never a mirror.**
    ///
    /// What it models, and how (FIND-17-1 rewrote all three after the previous shape-enumeration was
    /// measured false in BOTH directions):
    ///
    ///  1. **Escapes are scrubbed longest-first: `\\` before `\"`.** `line.replace("\\\"", "")` alone does
    ///     not lex escape runs, so in `let sep = "\\";` the second backslash pairs with the CLOSING quote
    ///     and eats it — parity flips on a plain double-quoted literal, i.e. inside the class the parser
    ///     claims to handle. Removing `\\` first leaves `\"` meaning only what it says.
    ///  2. **A trailing comment is TRUNCATED, not refused.** Cutting the line at its first out-of-string
    ///     `//` — before the parity count and before the needle scan — takes `//` out of the unmodelled
    ///     set entirely and makes such lines SCANNABLE rather than rejected: strictly more coverage than
    ///     the refusal it replaces.
    ///  3. **The refusal keys on OCCURRENCE, never on odd parity.** The previous conjunct
    ///     (`unmodelled && odd`) rested on "odd parity IS the desynchronisation condition", which is false
    ///     both ways: a `\`-continued string whose closing line carries a one-quote trailing comment
    ///     desynchronises at EVEN parity. Occurrence alone is the condition the parser can actually
    ///     defend.
    fn scan_source(text: &str) -> ScanOutcome {
        // Assembled from fragments so this file's OWN source cannot match while it is being scanned.
        let needles = [concat!("is_", "loopback()"), concat!("is_", "unspecified()")];
        let helper = concat!("canonical", "_ip");
        let unmodelled = [
            concat!("/", "*"),  // a block comment opener
            concat!("*", "/"),  // a block comment closer
            concat!("r", "\""), // a raw string
            concat!("r", "#"),  // a hashed raw string
        ];
        let comment = concat!("/", "/");

        let mut outcome = ScanOutcome {
            violations: Vec::new(),
            refusals: Vec::new(),
            ended_in_string: false,
        };
        let mut in_string = false;
        for (index, line) in text.lines().enumerate() {
            let scrubbed = line.replace("\\\\", "").replace("\\\"", "").replace("'\"'", "");
            // TRUNCATE at the first out-of-string `//`: everything after it is prose.
            let code = match scrubbed
                .match_indices(comment)
                .find(|(at, _)| is_code_at(&scrubbed, *at, in_string))
            {
                Some((at, _)) => &scrubbed[..at],
                None => scrubbed.as_str(),
            };

            // Scoped to CODE, via the same predicate the needle and refusal scans use (FIND-20-2). The
            // raw-line form let a `canonical_ip` mention ANYWHERE on the line — including inside the
            // trailing comment the truncation already discarded, or inside a string — suppress the needle
            // scan for that line.
            if !code
                .match_indices(helper)
                .any(|(at, _)| is_code_at(code, at, in_string))
            {
                for needle in needles {
                    if code
                        .match_indices(needle)
                        .any(|(at, _)| is_code_at(code, at, in_string))
                    {
                        outcome.violations.push(format!("{}: {}", index + 1, line.trim()));
                    }
                }
            }
            if unmodelled
                .iter()
                .any(|c| code.match_indices(c).any(|(at, _)| is_code_at(code, at, in_string)))
            {
                outcome.refusals.push(format!("{}: {}", index + 1, line.trim()));
            }
            // The toggle runs on CODE, so a comment's quotes are never string delimiters — a whole-line
            // comment truncates to the empty string and cannot toggle at all.
            if code.matches('"').count() % 2 == 1 {
                in_string = !in_string;
            }
        }
        outcome.ended_in_string = in_string;
        outcome
    }

    /// PROVES (**FIND-17-1 — the mechanism that ENDS this loop**): a planted naive predicate is either
    /// SEEN or its shape is REFUSED, through every construct known to desynchronise this parser.
    ///
    /// # Why a fixture table and not another paragraph
    ///
    /// This guard has been through FIVE review rounds. Every fix was individually correct, and every one
    /// then restated a totality claim on a newly-drawn boundary that nothing re-checked — so the next
    /// round found the next shape. FIND-5-5 (three missed sites) → FIND-10-2 (the end-of-file check named
    /// as a compensating control, measurably not one) → FIND-15-1 ("one shape remains", three did) →
    /// FIND-17-1 (escaped backslashes blind it, and desync also happens at EVEN parity, which the
    /// refusal's own conjunct could never catch).
    ///
    /// **The table is the answer to that pattern.** It exercises the SAME [`scan_source`] the real guard
    /// runs — never a mirror — so a future boundary is re-checked by a machine rather than asserted in a
    /// docstring. Adding a shape to the parser means adding its arm HERE; the arms are the totality
    /// claim, and they are executable.
    ///
    /// ANTI-FAKE, two controls: the POSITIVE control plants the same predicate with no bracketing at all
    /// (it must be seen, so a scanner that saw nothing anywhere would fail), and the NEGATIVE control is
    /// the identical bracketing WITHOUT a predicate (it must yield no violation, so "seen" is a claim
    /// about a scanner that discriminates rather than one that reports everything). Every fixture line is
    /// assembled from fragments, because this file is itself inside the tree the real guard scans.
    #[test]
    fn the_source_scanner_sees_a_planted_predicate_through_every_shape_it_does_not_model() {
        let planted = concat!("    let _p = addr.ip().is_", "loopback();");
        // Each bracket is a line placed BOTH above and below the planted predicate — two occurrences,
        // because a single desync is caught by `ended_in_string` while an EVEN number resynchronises and
        // is the case that used to slip through silently.
        let trailing_comment = concat!("    let _a = 1; ", "/", "/ opens a window: \"");
        let block_comment = concat!("    let _b = 2; ", "/", "* he said \"hi *", "/");
        let raw_string = concat!("    let _c = ", "r", "#\"say \"hi\"", "#;");
        let escaped_backslash = "    let sep = \"\\\\\";";
        let continued_string = concat!(
            "    let msg = \"first part \\\n           second part\"; ",
            "/",
            "/ he said \"hi"
        );

        // (name, bracket, what the guard must do with a predicate between two of them)
        enum Expect {
            /// The parser models this shape, so the predicate itself must be reported.
            Seen,
            /// The parser does NOT model it, so the SHAPE must be refused before it can hide anything.
            Refused,
        }
        // An unmodelled construct on an EVEN-parity line. It cannot desynchronise the parser TODAY (for a
        // block comment or a raw string, desync coincides with odd parity), so it is here to pin the
        // refusal's UNCONDITIONALITY rather than a live hazard: re-adding the `&& odd parity` conjunct the
        // previous revision carried makes this arm — and only this arm — red. That conjunct rested on
        // "odd parity IS the desynchronisation condition", which the `\`-continued arm below disproves;
        // keeping the refusal keyed on OCCURRENCE means the next unmodelled shape does not have to honour
        // a coincidence for the guard to hold.
        let even_parity_block_comment = concat!("    let _d = 3; ", "/", "* he said \"hi\" *", "/");

        let arms = [
            ("trailing // comment", trailing_comment, Expect::Seen),
            ("block comment", block_comment, Expect::Refused),
            ("block comment, EVEN parity", even_parity_block_comment, Expect::Refused),
            ("raw string", raw_string, Expect::Refused),
            ("escaped backslash", escaped_backslash, Expect::Seen),
            ("`\\`-continued string, EVEN parity", continued_string, Expect::Seen),
        ];

        for (name, bracket, expect) in &arms {
            let fixture = format!("{bracket}\n{planted}\n{bracket}\n");
            let outcome = scan_source(&fixture);
            match expect {
                Expect::Seen => assert!(
                    !outcome.violations.is_empty(),
                    "ARM {name}: the parser claims to model this shape, so the planted predicate between \
                     two of them must be REPORTED — it was not. violations={:?} refusals={:?} \
                     ended_in_string={}\nfixture:\n{fixture}",
                    outcome.violations,
                    outcome.refusals,
                    outcome.ended_in_string
                ),
                Expect::Refused => assert!(
                    !outcome.refusals.is_empty(),
                    "ARM {name}: the parser does NOT model this shape, so it must be REFUSED outright \
                     rather than silently desynchronised past — it was not. violations={:?} \
                     refusals={:?} ended_in_string={}\nfixture:\n{fixture}",
                    outcome.violations,
                    outcome.refusals,
                    outcome.ended_in_string
                ),
            }
        }

        // ★ THE SELF-EXEMPTION, scoped to CODE (FIND-20-2). ★ Not expressible as an arm above: the table
        // brackets a planted line, and that middle line is reported however the brackets are treated — so
        // a bracket-shaped fixture would pass with the exemption broken. The case only bites when the
        // predicate and the `canonical_ip` mention share ONE line, with the mention in the trailing
        // comment the truncation already discarded. The raw-line form suppressed the whole line.
        let helper_in_a_trailing_comment = format!(
            "    let ok = addr.ip().is_{}(); {}{} {} is not needed here\n",
            "loopback",
            "/",
            "/",
            concat!("canonical", "_ip")
        );
        let exempted = scan_source(&helper_in_a_trailing_comment);
        assert!(
            !exempted.violations.is_empty(),
            "a `canonical_ip` mention in a line's TRAILING COMMENT must not exempt the CODE before it — \
             the self-exemption is scoped to code for exactly this reason. outcome={:?}",
            exempted.violations
        );
        // …and the exemption still WORKS where it is meant to: a genuine call site is not a violation.
        let genuine = scan_source(&format!(
            "    let ok = {}(addr.ip()).is_{}();\n",
            concat!("canonical", "_ip"),
            "loopback"
        ));
        assert!(
            genuine.violations.is_empty(),
            "a line that genuinely routes through the helper must stay exempt, or the guard would flag its \
             own call sites. outcome={:?}",
            genuine.violations
        );

        // POSITIVE CONTROL: the predicate alone, no bracketing — it must be seen, or every "Seen" arm
        // above could be passing for a reason that has nothing to do with the shape under test.
        let bare = scan_source(&format!("{planted}\n"));
        assert!(
            !bare.violations.is_empty(),
            "POSITIVE CONTROL FAILED: an unbracketed planted predicate was not reported, so this whole \
             table proves nothing about the shapes. outcome={:?}",
            bare.violations
        );

        // NEGATIVE CONTROL: the same bracketing, no predicate — no violation may be invented.
        for (name, bracket, _) in &arms {
            let clean = scan_source(&format!("{bracket}\n    let _q = 1;\n{bracket}\n"));
            assert!(
                clean.violations.is_empty(),
                "ARM {name} (negative control): a fixture with NO predicate produced violations {:?} — a \
                 scanner that reports everything discriminates nothing",
                clean.violations
            );
        }
    }

    /// Every `.rs` source under `dir`, recursively — the walk the guard above scans.
    fn collect_rust_sources(dir: &std::path::Path, found: &mut Vec<std::path::PathBuf>) {
        let Ok(entries) = std::fs::read_dir(dir) else {
            return;
        };
        for entry in entries {
            let path = entry.expect("dir entry").path();
            if path.is_dir() {
                collect_rust_sources(&path, found);
            } else if path.extension().is_some_and(|ext| ext == "rs") {
                found.push(path);
            }
        }
    }

    /// PROVES (**FIND-5-1**, the sibling classifier): the TCP floor's metric derivation also sees the
    /// IPv4-MAPPED loopback, so the same address cannot be loopback to one predicate and routable to
    /// another.
    ///
    /// ANTI-FAKE: the two controls make it a discriminating claim — plain loopback stays loopback, a
    /// routable peer stays pod-to-pod. Unlike its `session_metric_for` sibling this site fails CLOSED
    /// today (a mapped loopback peer takes the IMDS venue path and refuses), so what this pins is
    /// CLASSIFICATION AGREEMENT rather than exposure: `connect_to_peer` short-circuits on
    /// `tcp_metric_for(peer) == TCP_METRIC`, and a predicate that disagrees with `canonical_ip` about
    /// what an address denotes turns a legitimate loopback run into an unexplained refusal.
    #[test]
    fn the_tcp_metric_classifies_the_ipv4_mapped_loopback_as_loopback() {
        for loopback in ["127.0.0.1", "::1", "::ffff:127.0.0.1"] {
            let ip: IpAddr = loopback.parse().expect("a literal address");
            assert_eq!(
                tcp_metric_for(ip),
                TCP_METRIC,
                "{loopback} is a LOOPBACK peer — the committed `tcp-loopback-rt` floor's own path"
            );
        }
        for routable in ["10.0.1.23", "::ffff:10.0.1.23"] {
            let ip: IpAddr = routable.parse().expect("a literal address");
            assert_ne!(
                tcp_metric_for(ip),
                TCP_METRIC,
                "{routable} is reachable off-host, so it must NOT wear the loopback floor's id — \
                 otherwise the fix above is just 'classify everything as loopback'"
            );
        }
    }

    /// PROVES (**FIND-2-4 / N1**): a preamble REPEATING `instance=` or `az=` is REFUSED, so the two
    /// readers of that line can never disagree about what it says.
    ///
    /// ANTI-FAKE: a DIFFERENTIAL over the duplicate alone — the same line with each field once must
    /// PARSE, so this is a claim about a parser that discriminates rather than one that rejects. The
    /// hazard is a two-reader divergence: the launcher's `awk` takes the FIRST `az=` off box B's stdout
    /// to cross-check against the control plane, while this parser previously kept the LAST, so a peer
    /// announcing two could satisfy the ground-truth check with one value and hand the venue derivation
    /// the other. Refactoring this to a map-collect would silently restore last-one-wins, and nothing
    /// else in the tree would notice — which is why it is pinned here.
    #[test]
    fn parse_identity_fields_refuses_a_repeated_field() {
        for duplicate in [
            "identity instance=i-0abc az=use1 az=use2",
            "identity instance=i-0abc instance=i-0def az=use1",
            "identity instance=i-0abc az=use1 instance=i-0abc az=use1",
        ] {
            assert!(
                parse_identity_fields(duplicate).is_err(),
                "a preamble repeating a field must FAIL CLOSED — the sole producer emits each field once, \
                 so a duplicate is a non-conforming peer, and last-one-wins would open a divergence \
                 between the launcher's first-token read and this parser's: {duplicate:?}"
            );
        }
        // DIFFERENTIAL CONTROL: each field exactly once still parses.
        assert!(
            parse_identity_fields("identity instance=i-0abc az=use1").is_ok(),
            "a well-formed line must still parse, or the refusals above prove nothing"
        );
    }

    /// PROVES (**FIND-1-1**, req. 4 — fail-closed on a malformed preamble): a line missing the `instance=` or
    /// `az=` field is a non-conforming peer and `parse_identity_fields` returns `Err` — an un-authenticatable
    /// peer refuses the run rather than measuring an unlabelled venue.
    ///
    /// ANTI-FAKE: a MISSING field is distinct from a well-formed `LOOKUP_FAILED` token (a reported failed read,
    /// which parses OK and is refused later at `venue_metric`) — so this proves the parse fails closed on
    /// STRUCTURE, without swallowing the legitimate sentinel. (Over-length / non-UTF-8 / EOF are
    /// `read_peer_identity` socket-level guards, hardened separately; this covers the purely-`&str`-testable set.)
    #[test]
    fn parse_identity_fields_fails_closed_on_a_malformed_preamble() {
        for malformed in [
            "identity az=use1",                // missing instance=
            "identity instance=i-0abc",        // missing az=
            "instance=i-0abc",                 // missing az=, no identity prefix
            "",                                // empty line
            "identity garbage with no fields", // neither field present
        ] {
            assert!(
                parse_identity_fields(malformed).is_err(),
                "a preamble missing a field must FAIL CLOSED (the peer is non-conforming), not parse: {malformed:?}"
            );
        }
    }
}
