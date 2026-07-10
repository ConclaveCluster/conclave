A ONE-WAY durability floor (fdatasync page-write, S0.3) has NO echoed value to corrupt,
so the ring/UDP corrupting-echo anti-phantom pattern does NOT map. The anti-phantom is
instead an OUT-OF-BAND read-back of the durable artifact, split into a positive/negative
pair driven directly on the REAL probe (not through measure_rate):
  - The probe's constructor pre-seeds the observed slot with a KNOWN sentinel (construction
    ZEROS via one unmeasured sync_all), so a phantom no-op round_trip that returns Ok
    without writing leaves the sentinel and is DETECTED (committed == 0 != last_written).
  - POSITIVE control: K real round_trips on the identity probe, then a TEST-ONLY out-of-band
    observer (committed_token(), reads the durable FILE, never on the timed path) == the
    K-th intent (last_written_token(), a test-only accessor) AND != 0. Assertions are
    RELATIONAL (durable == last_written) — never a hard-coded token value — because the
    monotonic counter's start is not design-pinned; only != 0 is absolute (the
    anti-sentinel tooth).
  - MANDATORY NEGATIVE: a with_write_transform(fn(u64)->u64) seam corrupts the per-sample
    write (|t| t.wrapping_add(1_000_000)); durable == last_written + C AND != last_written.
    A constant/no-op/token-ignoring phantom cannot track token+transform. This is the
    one-way analog of "corrupt the echo and the observable flips": corrupt the WRITE and the
    durable bytes flip. The transform is a const referenced inside the closure — a const is
    substituted, not captured, so |t| t.wrapping_add(CONST) still coerces to fn(u64)->u64.
KNOWN LIMITATION to state in the test doc, not paper over: a read from the same handle hits
the page cache, so read-back proves a token-DEPENDENT durable WRITE, NOT a media flush
(that needs power-loss testing, out of scope). That sync_data() is on the path + its error
propagates is covered by the reviewer's code read + the measured latency magnitude on D10.
SUSTAIN test: measure_rate at a self-chosen LOW rate (the grid's guaranteed-sustainable
lowest), assert only !LostSample + n==n (both robust to an Unsustainable TIMING verdict —
the engine records every completed sample; only a genuine IO-error drop lowers n). A slow
syscall floor's grid starts far below D10's ring-specific ">=500kHz" (follow the UDP
precedent, no SPEC amendment). DRIFT ORACLE unchanged: peer floor => NoBaseline via the real
drift-gate binary on BOTH the floor output and the committed baseline; D4 teeth stay in
drift_diff.rs. Committed-baseline test = intended-RED on the dev box via the linux+aarch64
D10-authenticity conjunction + the NOT-DEV-SCAFFOLD/NOT-D10-AUTHORITATIVE teeth.
