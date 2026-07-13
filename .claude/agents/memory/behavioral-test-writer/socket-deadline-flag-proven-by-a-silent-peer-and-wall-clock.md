# A socket-DEADLINE flag is proven by a SILENT PEER + wall clock; and any peer-spawning test needs a BOUNDED accept

## The deadline
`--read-timeout <secs>` moves a client's `SO_RCVTIMEO`. An accessor (`fn read_timeout() -> Duration`)
is fakeable, and `TcpStream::read_timeout()` is only reachable at the PROBE level — it cannot prove
the `floor` BINARY passed the parsed value through (the phantom wiring). Sub-millisecond
"timeout fires on a healthy connection" tricks are NOT portable: Linux rounds `SO_RCVTIMEO` up to a
jiffy (~1 ms) and macOS to a tick (~10 ms), so a 1 µs deadline never fires and the test false-fails.

DO THIS: make the peer SILENT. In the external-node (`--listen`) mode the TEST is the peer — connect,
complete the handshake, then never answer a command. The client's first round-trip blocks in
`read_exact` until the deadline, `measure_rate` records a `LostSample`, the rate is invalid, the
curve is empty, the binary exits non-zero — and **the run's WALL TIME is the deadline**. Assert the
pair: default ⇒ elapsed in [0.5 s, 5 s] (the committed 1 s); `--read-timeout 8` ⇒ elapsed >= 6 s.
Kernel-timed, 7 seconds apart, un-fakeable, and it simultaneously proves fail-closed (no hang).
The LOWER bound matters: it catches an implementation that dropped the deadline and errored instantly.

## The bounded accept (a real bug I shipped and had to fix)
Any test that spawns a peer which must CONNECT BACK must use a BOUNDED accept — non-blocking
`accept` polled against a deadline, `try_wait`-ing the child each iteration — never `listener.accept()`.
At HEAD the peer REJECTS the not-yet-implemented flag and exits without connecting, so a blocking
accept HANGS the test forever instead of reporting a clean red. (`cargo test` printed
"has been running for over 60 seconds" and I had to kill it.) Same discipline the production probes
already use (`accept_child`). For the reverse direction (the binary listens, the test connects),
have the binary print `LISTEN addr=<ip:port>` after binding `:0` and have the test parse it off the
piped stdout via a channel + `recv_timeout` — race-free, no fixed port, no collision under parallel
`cargo test`, no sleep as synchronisation.

Related: [[cli-flag-failclosed-test-needs-a-positive-control-or-it-passes-at-head]],
[[socket-option-correctness-guard-expose-the-handle-not-a-probe-bool]].
