# The shm-ipc floor's echo is a busy-spinning SEPARATE PROCESS ⇒ the dev-box e2e is pathologically oversubscription-sensitive

> **⚠️ CORRECTED at DEBT-13 (2026-07-14): the `2000`-anchor advice below is REFUTED.** The claim that 2000
> "reliably sustains 24/24" held only in ISOLATED soaks; under a full `just test` with a 6-CPU-spinner load
> the 2k anchor (20.9 ms slack at `--n 2000`) recorded `achieved 1864 < 1960` and FLAKED. The shm e2e was
> re-pointed onto the small-`n` `--rates 10,25,8000000` (`N=5`, 44-110 ms slack) like ring/log, and a
> committed-grid lock now guards the `[2_000, 500_000, …]` grid. The busy-spin-child insight below is still
> correct; the anchor is not. See [[flake-fix-small-n-anchor-is-the-robust-standard-and-the-full-parallel-suite-under-load-is-the-only-arbiter]].

S0.4 (SPEC §10 AC5, `bench/src/probes/shm.rs` + `bench/src/bin/shm-echo.rs`) is unlike every
prior floor's echo: the ring's echo is a same-process THREAD, the UDP echo BLOCKS in
`recv_from` (no CPU while idle), and fdatasync is not CPU-bound. The shm echo is a real
SEPARATE OS process (the AC5 cross-PROCESS point) that BUSY-SPINS polling an `AtomicU64`
`ping` cell over a `MAP_SHARED` mmap. So each e2e `floor --probe shm` process pegs TWO cores
(driver + echo), and the several parallel e2e `floor` processes `cargo test` runs oversubscribe
the dev box far harder than any prior floor. When a driver/echo PAIR is descheduled together, a
round trip stalls a whole scheduler quantum, so the achieved-rate sustain check (`>= 98%` offered)
fails intermittently at EVERY busy-spin rate — even the ring-class 500k+ ones. Measured on a
10-core darwin box: idle raw ceiling ~3.7M rt/s, but under an 8-way soak (16 busy procs) even a
2000 rt/s anchor occasionally missed sustain.

WHY THE E2E STILL PASSES (and how to tune the grid): the pre-written floor e2e assertion is
`success` = `floor` exit 0 = `artifact.valid` = curve NON-EMPTY (≥1 sustained rate), NOT that
any SPECIFIC rate sustains, plus ≥1 unsustainable rate for the AC7 `RUN INVALID` teeth. So the
fix is a very low safety anchor PREPENDED to the ring-derived grid: grid
`[2_000, 500_000, 1_000_000, 2_000_000, 4_000_000, 8_000_000]` — 2000 (500µs period) reliably
sustains (or, when it doesn't, some other rate does) so the curve is always non-empty; 4M/8M are
unsustainable everywhere (AC7). Across repeated 8-way soaks the curve was non-empty 24/24 and AC7
fired 24/24, and the full `cargo test` suite's 3 e2e shm runs passed every repeat. This is the
SAME low-anchor discipline UDP (500k→10k) and fdatasync (100→25) applied — pick the anchor under
the K-way-LOADED ceiling, not the idle one — pushed far lower because the busy-spin CHILD makes
the load pathological. VERIFY by reproducing the load (parallel `floor --probe shm` soak +
`--no-fail-fast` full-suite repeats), never a single idle run. The structural floor tests pin NO
specific rate, so lowering the anchor never touches an assertion. Seen at S0.4 (2026-07-10).

Bonus idioms confirmed this slice: `AtomicU64::from_ptr(mmap.as_ptr().add(off) as *mut u64)` is
the clean way to view `memmap2` `MmapMut` cells as cross-process atomics (page-aligned base +
8-multiple offsets satisfy alignment; only atomic access ⇒ sound); size the region file
(`set_len(4096)`) BEFORE `map_mut` (mapping past EOF SIGBUSes); resolve a spawned sibling binary
via `current_exe().parent()` then its parent (covers `target/<profile>/` for `floor` and
`target/<profile>/deps/` for test binaries), env-overridable, missing = hard error (no stub);
clippy 1.96 flags `x % k == 0` → `x.is_multiple_of(k)` (`-D warnings`, apply the suggestion).
