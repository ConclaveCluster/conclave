# A `--listen` echo peer serves ONE connection per process, so a multi-run cross-node pair launcher needs a re-accept loop

`tcp-echo --listen <addr>` (`echo_listen`, `bench/src/probes/tcp.rs`) binds, announces `LISTEN addr=` +
`LISTEN identity …`, accepts EXACTLY ONE connection, echoes until the driver's EOF, then RETURNS Ok(()) —
i.e. the process EXITS after one connection. The cross-node floor drives box A's `floor --probe tcp --peer`
in SEPARATE processes: one full-size warmup + M measured runs = **1+M sequential connections**. So on box B
you cannot start one `tcp-echo --listen` and expect it to serve them all.

The rendezvous that works (`scripts/measure-cloud-pair.sh`, L4.0 Commit B):
- **Box B runs a re-accept LOOP of exactly `COUNT=1+M` `tcp-echo --listen` iterations** (`for _ in $(seq 1
  $COUNT); do ./tcp-echo --listen "$addr" --accept-timeout T; done`), held open by a BACKGROUND ssh so it
  runs WHILE box A drives its floor runs (foreground ssh). After COUNT connections the loop exits 0 — a
  self-terminating rendezvous the launcher reaps with `wait "$ECHO_PID"` (a non-zero wait ⇒ the peer did not
  serve every run cleanly ⇒ fail closed).
- **The rebind gap between iterations is invisible:** std `TcpListener` sets `SO_REUSEADDR`, so the port
  rebinds immediately even with a lingering TIME_WAIT, and `floor`'s `connect_with_retry` RETRIES a
  `ConnectionRefused` for `--listen-timeout` (default 30 s) — so box A's next floor connects the moment box B
  rebinds. Each iteration re-reads its own IMDS identity and re-announces (consistent — same box).
- **The warmup is LOUD (no `|| true`)** in the pair topology: a warmup that cannot reach the peer means the
  rendezvous is broken and every measured run would fail too — fail fast (the one deliberate divergence from
  the single-box launcher, where a discarded warmup is best-effort). It still consumes iteration 1 of COUNT.

Verified offline (rule 3b free repro, this box): loopback `--peer 127.0.0.1` records `tcp-loopback-rt` (the
preamble read works on macOS); non-loopback `--peer 192.168.x` REFUSES fail-closed with the venue_metric
`LookupFailed` message (no IMDS off-cloud) — the authenticator's positive control, 5/5 deterministic (one
cold-start invocation surfaced a transient `os error 35`/EAGAIN instead of the clean refusal, not reproducible;
on Linux the socket is blocking + SO_RCVTIMEO so a spurious early EAGAIN cannot occur — a NOTE, not a defect).

Related: [[an-rc8-authenticated-label-for-a-connect-out-driver-must-arrive-in-band-not-via-a-flag]],
[[shell-invocations-scanner-only-sees-literal-flag-tokens-on-a-binary-line]].
