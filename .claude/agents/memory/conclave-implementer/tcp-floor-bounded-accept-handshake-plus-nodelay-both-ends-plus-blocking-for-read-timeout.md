# A cross-process TCP-loopback floor = shm's spawn/Drop + udp's blocking round-trip, with 3 TCP-specific pins

The L3.0 `tcp-loopback-rt` floor (`TcpProbe` + `tcp-echo` bin) mirrors `shm`
(resolve-echo-binary-first / spawn / SIGKILL-Drop / distinct-pid / `--corrupt` seam) and
`udp` (blocking `write_all`+`read_exact` round-trip + a bounded read timeout → `LostSample`,
never a hang). Three TCP-specific pins a future transport slice must not miss:

1. **`TCP_NODELAY` on BOTH ends is a CORRECTNESS requirement, not tuning.** Nagle on the
   driver's accepted stream OR the child's connected stream coalesces the 8-byte writes and
   the floor measures the ~40 ms batching timer, not the transport. `set_nodelay(true)` on
   the accepted stream AND in `echo_serve` before the loop. A pre-written test asserts
   `probe.stream().nodelay() == true` via a real `getsockopt` — so expose the `&TcpStream`
   handle, never a probe-owned bool.

2. **The DRIVER owns the listener; the handshake is a BOUNDED accept (never `accept()` blind).**
   Bind `127.0.0.1:0`, learn `local_addr()` synchronously (no port race), spawn
   `tcp-echo --connect <addr>`, then `listener.set_nonblocking(true)` + poll `accept()` against
   a deadline, `try_wait`-ing the child each iteration so a child that dies/never connects
   fails construction CLOSED (the shm `await_ready` discipline, not a fixed sleep). Reap the
   child on any handshake failure BEFORE the probe owns it (its Drop cannot yet).

3. **`set_read_timeout(Some(..))` requires BLOCKING mode.** The listener's non-blocking flag
   (set for the bounded accept) does NOT transfer to the accepted stream on Linux/macOS (accept
   does not inherit O_NONBLOCK), so the accepted stream is already blocking — but call
   `set_nonblocking(false)` explicitly before `set_read_timeout`, because a read timeout
   (SO_RCVTIMEO) is a no-op on a non-blocking socket (reads return `WouldBlock` immediately and
   every sample false-fails as `LostSample`).

`echo_serve(addr, transform) -> io::Result<()>` does connect + `set_nodelay(true)` + the
`read_exact`/transform/`write_all` loop; it returns `Ok(())` on EOF (driver `shutdown`) OR any
socket error (SIGKILLed driver's reset) — child EOF/error ⇒ clean exit; only a failed connect
returns `Err`. Peer floor ⇒ `NoBaseline` drift path; the real D4/D12 verdict is the L3.1 LAYER's
(diffed against the recomposed prior `log-apply-rt` ⊕ `tcp-loopback-rt`), not this floor's.

`measure-cloud.sh` ships the echo peer generalized from shm-only to `case shm|tcp` via an
`ECHO_NAME` var (build `--bin $ECHO_NAME`, scp to `/home/ec2-user/$ECHO_NAME`, pass a 9th
positional to the remote so it `chmod +x "$echoname"`).
