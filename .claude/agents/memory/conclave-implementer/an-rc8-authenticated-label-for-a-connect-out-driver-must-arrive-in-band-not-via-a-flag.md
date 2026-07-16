# An RC8-authenticated label for a connect-out driver must arrive IN-BAND over the connection, never via a flag/stdin

When Integration-First requires wiring an RC8 "authenticated physical fact" label into a driver that
CONNECTS OUT to a peer (e.g. `floor --probe tcp --peer <addr>` reaching a `tcp-echo --listen` peer in another
pod), the peer's identity CANNOT reach the driver by:
- a CLI flag / env var — an operator could set it, so it is not authenticated (the exact RC8 hazard);
- the peer's stdout — the driver is in another pod and never reads it;
- stdin / a file — still operator-forgeable.

The only authenticated transport is **in-band over the connection the driver establishes to the real peer**:
the peer reads its OWN identity (IMDS instance-id + AZ) at setup and writes it as a one-line PREAMBLE the
instant the connection is up, BEFORE the measured protocol begins. The driver reads its own IMDS, reads the
peer's preamble, and combines them in the pure derivation (`venue_metric`). An operator cannot forge a
cross-AZ label without standing up two real boxes in two real AZs.

Load-bearing details that made it pass every gate (L4.0, `bench/src/probes/tcp.rs`):
- **Consume the preamble OFF the measured path** (in `connect_to_peer`/`echo_listen` construction, before
  `run_probe`), byte-at-a-time up to `\n`, so the timed round-trip stays byte-identical to the committed
  floor. The committed `tcp-loopback-rt` baseline is recorded through the OTHER (`--connect`/`echo_serve`)
  path, which you do NOT touch — so it stays byte-identical and `just ci` is unaffected.
- **Short-circuit the loopback case** (`peer.is_loopback()`): dev/CI boxes have no IMDS, so a real
  `venue_metric` call there returns `LookupFailed`→REFUSE. The existing loopback `--peer` behavioral test
  expects a valid `tcp-loopback-rt` run, so loopback must derive `TCP_METRIC` from the ADDRESS and merely
  CONSUME (not consult) the preamble. Keep the pure `venue_metric` handling the all-`AbsentByConstruction`
  loopback case too, so the anti-`Option` test is provable offline without a cloud pair.
- **The IMDS reader fails FAST** (`TcpStream::connect_timeout` ~1s to `169.254.169.254:80`) and returns the
  tagged `LookupFailed`, never a swallowed error — so a box without IMDS does not stall construction and the
  loopback test costs ~1s, not a hang. Works whether or not the CI box happens to be a cloud instance.
- **Keep `LISTEN addr=<ip:port>` its own untouched stdout line** (an existing parser does
  `strip_prefix("LISTEN addr=").parse::<SocketAddr>()`); put the announced identity on a SEPARATE
  `LISTEN identity …` line. Sentinels for the non-`Present` states use uppercase+underscore
  (`LOOKUP_FAILED`) so they cannot collide with a real lowercase instance-id/AZ.

Related: [[a-detector-sourced-from-the-thing-it-detects-is-not-a-detector]] (RC8 lineage).
