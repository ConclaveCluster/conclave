# A peer that prints TWO stdout lines dies of SIGPIPE if a reader takes only the first and drops the pipe

`tcp-echo --listen` / `conclave-follower --listen` announce `LISTEN addr=…` then `LISTEN identity …` as
two SEPARATE `println!`s (Rust's stdout is a `LineWriter`, so that is two `write` syscalls). A test that
spawns the peer with `Stdio::piped()`, reads ONE line, and lets the `BufReader` drop closes the pipe's
READ end — and the peer's NEXT stdout write takes **SIGPIPE**. Rust RESETS SIGPIPE to its default
(terminate) in a spawned child, so this is a real death, surfacing later as a mysterious
`Connection refused` when the driver tries to connect.

It bit at L4.1b: `l41b_follower_peer.rs` keeps the reader alive in a `_stdout` field precisely for this
(with a comment saying so), but `l41b_chain_proof.rs` does not — and the two lines were separated by a
~1.2 s IMDS read on a non-EC2 box, so `read_line` returned line 1 while line 2 was still unwritten.

**The fix that holds for every reader lifetime: read the identity FIRST, then emit BOTH lines in ONE
`print!` carrying both newlines**, and never touch stdout again. A `LineWriter` flushes everything up to
the LAST newline in one underlying write, so both lines land atomically and there is no later write to
kill. Ordering the IMDS read before the announcement costs ~1.2 s per spawn on a laptop (`connect_timeout`
to 169.254.169.254 with no route) and ~0 on EC2, where it matters.

Do NOT "fix" this by swallowing the write error (`let _ = writeln!(stdout, …)`) — that is a suppression,
and the `LISTEN identity` line is the launcher's RC8 AZ cross-check.

Related: [[a-listen-echo-peer-serves-one-connection-per-process-so-a-multi-run-cross-node-launcher-needs-a-reaccept-loop]],
[[bench-cli-stdout-is-data-not-logging]].
