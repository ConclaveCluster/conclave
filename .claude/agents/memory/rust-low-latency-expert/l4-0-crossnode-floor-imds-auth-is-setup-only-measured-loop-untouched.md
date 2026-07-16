---
name: l4-0-crossnode-floor-imds-auth-is-setup-only-measured-loop-untouched
description: L4.0 cross-node TCP floor — how the IMDS venue-authentication instrument stays off the measured ping-pong loop
metadata:
  type: project
---

L4.0 (`tcp-crossnode-rt` / `tcp-crossaz-rt`, Commit A, `tcp.rs`) adds RC8 physical venue
authentication (IMDS instance-id+AZ) to the `--peer` TCP floor WITHOUT touching the measured loop.
Verified drift-clean:

- The measured hot path is `TcpProbe::round_trip` (tcp.rs:886) — write 8B / read 8B into reused
  `recv_buf`, 2 syscalls/op, zero alloc. The L4.0 diff never touches it. `metric` is still a
  `&'static str` set once at construction (`venue_metric` returns `&'static str`).
- All new work is in `connect_to_peer` (SETUP, before the `TcpProbe` is returned) and `echo_listen`
  (before the token loop): `read_peer_identity` (byte-at-a-time, NOT BufReader — deliberately, so it
  cannot over-read into the token stream) + `read_venue_identity` (IMDS). The preamble read uses
  `IDENTITY_PREAMBLE_TIMEOUT` (10s) then RESETS to the measured `read_timeout` at tcp.rs:825 BEFORE
  the loop. floor.rs:581-584 passes the SAME `deadline` to both `connect_to_peer` and the loopback
  `with_read_timeout`, so the one variable is the venue.
- IMDS reads are bounded (`connect_timeout`/`set_read_timeout`/`set_write_timeout` all
  `IMDS_TIMEOUT`=1s); any failure → `ImdsField::LookupFailed` → `venue_metric` REFUSES. No
  `2>/dev/null`/`|| true`/`unwrap_or_default` (the `.ok()?` in `imds_token` fails to LookupFailed, a
  refusal, not a benign default).
- Symmetry is the load-bearing correctness invariant: `echo_listen` (--listen) WRITES the preamble
  ↔ `connect_to_peer` (--peer) READS it; `echo_serve` (--connect) and `spawn_with` neither write nor
  read. The committed `tcp-loopback-rt` baseline is recorded via `spawn_with`+`echo_serve`, so it is
  byte-identical. The only in-repo `--listen` consumer is the geometry test, which drives via
  `floor --probe tcp --peer` (reads the preamble). Empirically confirmed: the geometry test still
  records `metric=tcp-loopback-rt valid=true`.

Lesson: for a floor that adds an authentication SEAM, the drift question is not "is there a syscall"
(there are many, in setup) but "does any byte of it fall inside the timed `round_trip`". Trace the
construction/loop boundary and the read-timeout reset point; that is where setup cost either stays
out or leaks in. See [[find19-fix-verify-cached-readpos-plus-cachepad128-is-semantically-identical-to-uncached]].
