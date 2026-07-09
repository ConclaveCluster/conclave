# Every committed-baseline test needs the SAME in-band D10-authenticity teeth

Each floor slice (S0.1 ring, S0.2 udp, next S0.3 fsync, S0.4 ipc) adds a
`committed_<metric>_baseline_is_a_real_valid_usable_artifact` test that loads
`bench/baselines/<metric>.json`. Structural checks (metric/unit/valid/ascending/
tail-order/throughput-tie/provenance-presence/drift-gate-accept) are NOT enough:
without in-band D10-authenticity teeth an accidental macOS dev-scaffold overwrite
slips past `just test`/`just ci` (only caught at review) — a "no fabricated numbers"
(SPEC §8 D3/D10) hole. The teeth must be applied IDENTICALLY to ALL committed-baseline
tests, or an asymmetry is itself a finding (FIND-2-1).

The teeth (two asserts on `provenance.environment`, which `floor` stamps from
`std::env::consts::{OS,ARCH}`):
1. `contains("linux") && contains("aarch64")` — the CONJUNCTION names the ARM-Linux
   Graviton class. `linux` alone would match a linux dev box; `aarch64` alone matches
   an Apple-Silicon dev box (macOS stamps `macos aarch64`, never `darwin`). Do NOT
   pin the `c7g` instance type (D10 config is frozen but revisable).
2. `!contains("DEV-SCAFFOLD") && !contains("NOT-D10-AUTHORITATIVE")` — reject the loud
   dev scaffold markers.

The real Graviton baseline (linux/aarch64) PASSES; a darwin dev scaffold is intended-RED
(fails clause 1's `linux` first). These teeth defend against the ACCIDENTAL overwrite,
not a deliberate hand-forge. Four asserts is small enough to duplicate per test file —
do NOT build a shared cross-file test module.
