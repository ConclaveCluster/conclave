# A test that greps a binary's output for a DIGIT STRING makes every arbitrary number in that output a flake

`the_second_witness_is_host_derived_and_absent_is_not_zero` asserts `!printed.contains("179")` — 179 ns is the
WRONG (in-pod-derived) witness value, and the gate must never print it. Perfectly reasonable. But it means
**every number the binary prints is now load-bearing**, including ones nobody thought of:

* **serde's error text.** `missing field 'usage_usec' at line 1 column 179` — a BYTE COLUMN decided a
  must-survive test. Fix: report the reason + the file + the line the gate counts ITSELF, and drop serde's
  `" at line L column C"` suffix (`e.to_string().split(" at line ").next()`). In a JSONL file the column of a
  2 kB single-line object tells an operator nothing anyway — it is noise, and noise made of arbitrary digits
  is worse than useless.
* **the system temp dir.** macOS gives `/var/folders/<random>/<random>/T/` — an arbitrary digit string the
  test cannot control, printed in every path-bearing refusal. Fix: put fixtures under `CARGO_TARGET_TMPDIR`
  and give them **digit-free** names (assert that in the fixture constructor).
* **`SystemTime::now()` in a disclosure line.** A UNIX epoch in nanoseconds is a 19-digit string. Today's
  starts `178…`; in October 2026 it starts `179…` — **a test that passes today and fails forever after a date
  nobody chose.** Fix: pin the fixture's window to a FIXED absolute instant and set the file mtimes with
  `std::fs::File::set_times` (std, stable since 1.75), so every number the binary prints is deterministic.

**Rule: if a test greps output for a substring of digits, every number in that output must be either (a) a
value the fixture pins, or (b) removed from the output.** Do not "fix" it by nudging the fixture's numbers
until the collision goes away — that is a coincidence-dodge, and the next number you add re-opens it.

Seen at L3.C-3.
