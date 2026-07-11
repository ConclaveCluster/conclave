A socket-option CORRECTNESS guard (TCP_NODELAY on the TCP-loopback floor L3.0 — anti-Nagle:
without set_nodelay(true) the floor measures Nagle's ~40ms batching timer, not the transport, a
phantom number) must be proven by exposing the REAL socket handle so the TEST calls the OS
getsockopt, NOT by trusting a probe-owned bool accessor. A `fn nodelay(&self) -> io::Result<bool>`
accessor is FAKEABLE: a stub returns `Ok(true)` (a forbidden-pattern-10 docstring-code divergence
the reviewer must catch, but a stub PASSES the test) — worthless per the prime directive. Instead
spec `fn stream(&self) -> &std::net::TcpStream` returning the driver's OWN accepted, connected
stream (the SAME one round_trip writes/reads — the identity/corrupt tests exercise it), and assert
`probe.stream().nodelay().unwrap()`. TcpStream::nodelay() is a real getsockopt(TCP_NODELAY) reading
kernel socket state; a stub cannot both carry real round-trips over a &TcpStream AND lie about its
option. This is the socket analogue of "assert the observable, never a bool field". Note honestly
in the test: only the DRIVER-side option is unit-observable; the CHILD/peer-side option (also
required) is covered by the measured D10 latency magnitude + reviewer code-read, not a unit test.

FAIL-CLOSED for a connect-based cross-process peer (tcp-echo --connect <addr>): prove it at the
CHILD BINARY CLI, deterministically — `tcp-echo` with NO --connect, and with --connect present but
VALUELESS, must exit NON-ZERO (mirror shm-echo's required-arg CLI). This is pure-CLI, zero-network,
zero-DNS, no-hang → un-fakeable (a stub that exits 0 trips !success; a hanging stub wedges the
test). AVOID the network-refused form (`--connect 127.0.0.1:1` or bind-then-drop): loopback-refused
is usually instant but a bad `--connect` STRING can trigger a SLOW DNS lookup (to_socket_addrs on a
non-literal host), and bind-then-drop races a port reuse — both flake risks. The `new()`-level
missing-BINARY fail-closed reuses the shm `resolve_echo_binary` discipline (reviewer code-read), so
no extra probe seam is needed just for a test (speculative-generality avoided). This CLI-spawn test
lives in the probe-direct crossing file (already compile-RED via probes::tcp) so `CARGO_BIN_EXE_
<echo-bin>` — which only resolves once the bin exists — does NOT contaminate the compile-TODAY
floor_*_probe file. It is NOT a `floor` spawn, so it does NOT take the DEBT-3 floor_serial lock
(that lock serializes `floor` sweeps only; a one-shot echo-CLI spawn cannot oversubscribe).

Everything else on a TCP-loopback peer floor MIRRORS shm exactly (cross-process anti-phantom =
distinct child_pid() + external `kill -9` via the reported pid + pre-kill self-pid guard; corrupt
child = token+1 → identity-verify mismatch → LostSample; peer-floor drift oracle = NoBaseline;
committed-baseline = linux+aarch64 conjunction + no DEV-SCAFFOLD, data-dependent intended-RED until
the D10 recording; NO !tmpfs tooth — TCP has no backing file). The new floor_*_probe file is a NEW
`CARGO_BIN_EXE_floor` spawn site → it MUST take common::floor_serial() (re-grep
`grep -rl CARGO_BIN_EXE_floor tests/` per the DEBT-3 lesson).
