A "WIRED but UNTESTED" human-readable display loop (a print loop deleting it leaves the
suite GREEN — the phantom-wiring gap) is closed by a BINARY/e2e test driving the real
process via `Command::new(env!("CARGO_BIN_EXE_<bin>"))` and asserting only on exit status
+ stdout, with THREE independent teeth:
  (1) DELETION — rig the fixture so the rendered curve auto-scales to a NON-ns unit (pick
      p99.9 >= 1000 ns so a ` µs` row is mandatory), then assert >=1 non-machine line
      carries ` µs`/` ns`. Deleting the print loop leaves only machine lines and this goes
      red — that is the whole point.
  (2) PHANTOM ROW — re-render the artifact the binary itself wrote (`--out`, loaded via the
      same `drift::load` the gate uses) through the same library renderer (`fmt_ns`) and
      require a VERBATIM hit in the human section (all tail stats of any point, need one
      hit — robust to column choices). Defeats a hard-coded/canned ` µs` row that ignores
      the curve. Mirrors `fmt_units.rs::floor_ring_human_table_renders_the_real_curve_via_fmt_ns`.
  (3) PLACEMENT ("human block AFTER machine block") — assert the FIRST human-row line's
      index in stdout is GREATER than the last machine line's index (`SPREAD`). Find both
      with `.position(...)`: `l.starts_with("SPREAD ")` for the delimiter, and
      `!is_machine_line(l) && (l.contains(" µs") || l.contains(" ns"))` for the first human
      row. A table printed BEFORE the delimiter (interleaved) puts the human index first
      and fails — this is the RED-until-the-placement-fix teeth.
MICRO SIGN: define `const MICRO: char = '\u{00B5}';` locally and build ` µs` via
`format!(" {MICRO}s")` (the Greek mu U+03BC vs micro U+00B5 glyph trap; do NOT paste a raw
µ). Machine-line filter: `line.contains("ASSEMBLED") || contains("BOX-SPREAD") ||
contains("SPREAD")` (BOX-SPREAD contains SPREAD, so both covered). REUSE the sibling
binary test's helpers verbatim (`tmp`/`point`/`run`/`write_run`/`assemble`/`low`/`mid`/
`high`) — the low/mid/high p99.9 median is 3000@100000 / 5000@200000 => fmt_ns => "3.00 µs"
/ "5.00 µs" appear verbatim. Note (1)+(2) pass on day 1 (table already wired); only (3) is
RED until the placement fix. DRIFT ORACLE: baseline-assembly / post-run display is
off-hot-path (drift.rs "the gate is not a measured layer … carries no drift budget") — NO
tail-percentile budget to assert; say so, do not fabricate one (SPEC §8 D3).
