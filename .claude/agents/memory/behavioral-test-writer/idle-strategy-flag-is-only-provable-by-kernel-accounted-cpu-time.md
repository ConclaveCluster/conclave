# An `--idle spin|backoff` flag is ONLY provable by kernel-accounted CPU time

A parked (Backoff) node and a busy-spinning node answer the wire IDENTICALLY: same frames, same
values, same correctness. So EVERY functional/wire/round-trip test in the suite passes against a
node that parsed `--idle backoff` and constructed `BusySpin` anyway — the phantom wiring is
invisible to the prime directive's usual observables. And it is not cosmetic: at L3.C a
parsed-and-dropped `--idle` makes spin ≡ backoff by construction, so the D13 cell is a FALSE
REFUTATION manufactured by the instrument.

The one honest observable is the CPU the OS charged the process. Open a session, go SILENT (the
duty loop then does nothing but idle), wait a fixed window, and read
`ps -o time= -p <pid>` (portable across macOS `0:03.12` and Linux `00:00:03`; parse
`[[DD-]HH:]MM:SS[.ff]` by folding on ':' with `acc*60 + part`). Over a 3 s window a spinner accrues
~3 CPU-seconds and a parked node ~0 (BackoffIdleStrategy tops out at a 1 ms park).

CRAFT:
* Run the arms (default / spin / backoff) CONCURRENTLY in ONE window so box load is common-mode —
  a differential, not an absolute (the DEBT-5 box-independence lesson).
* Thresholds with 2+ orders of magnitude of slack: spin >= 0.8 s (27% of one core — even a heavily
  oversubscribed box cannot push a runnable spinner under it), backoff <= 0.4 s.
* Include the DEFAULT arm: it is the additivity oracle (the committed baseline was recorded under
  BusySpin; an implementer "consistently" defaulting to the product-wide Backoff moves a committed
  number).
* TAKE `common::floor_serial()` even though no `floor` is spawned: the test deliberately pegs cores,
  and an overlapping `floor` sweep would be starved into a spurious `RUN INVALID` — DEBT-3's flake
  from the other side.

The session-TIMEOUT half of the same CLI is observable at the wire instead: a `--timeout 1` node
must CLOSE a silent client's connection (client reads EOF); the DEFAULT (86 400 s) must not, over
the same window. Pair them — one differential test, two arms.
