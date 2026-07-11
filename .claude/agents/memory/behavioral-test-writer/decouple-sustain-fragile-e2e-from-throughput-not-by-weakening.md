A real-syscall floor e2e test whose `assert!(success)` / `assert!(!valid_lines.is_empty())`
COUPLE to the dev box sustaining a grid rate (see
[[real-syscall-floor-e2e-valid-couples-to-devbox-sustaining-lowest-grid-rate]]) flakes when
`cargo test --all` self-oversubscribes the box by spawning many `floor` processes at once
(parallel threads WITHIN a binary AND across the 4 probe binaries as separate processes).
Harden WITHOUT weakening — two prongs, both anti-suppression-clean:

PRONG A — decouple the ASSERTION from sustain (per fragile test):
  * Re-key the wiring proof on an output line the producer emits UNCONDITIONALLY, before any
    sustain/exit-code decision. Here `fmt::render_curve_table` pushes its header note even for
    an EMPTY curve, and `floor` runs the table print loop BEFORE deriving its exit code, so
    `assert!(stdout.lines().any(|l| l == HEADER))` proves the display path is wired regardless
    of whether any rate sustained. Verify the "unconditional" claim in a PURE fixture
    (`render_curve_table(&[])` -> header present) so the decoupling rests on a proven property,
    not a hope.
  * Keep the machine-contract guard SUSTAIN-TOLERANT: iterate whatever `RUN VALID` lines are
    PRESENT (>=1 on a quiet box, possibly 0 under load) and assert each is well-formed; an
    empty loop is honest, never a failure. Do NOT assert "at least one RUN VALID".
  * RELOCATE the exact contract to a pure fixture (no binary, no sweep): a hand-built
    `Vec<CurvePoint>` -> `render_curve_table` -> assert exact LITERAL cell tokens. Tokenise
    rows with `split_whitespace()` to pin CONTENT + column ORDER exactly while staying robust
    to cosmetic column padding. Straddle every band cut (999/1000, 999_999/1_000_000) and pin
    the offered RATE staying a BARE integer (a renderer that auto-scaled the rate makes
    token[0] "1.00"/"µs" -> fail). This is STRONGER than the fragile live proof, so no coverage
    is lost — which is what LICENSES dropping the fragile assertions (decoupling, not weakening).

PRONG B — remove the contention at its ROOT (all e2e, no assertion touched): a std-only
CROSS-BINARY advisory lock in a shared `tests/common/mod.rs`, included via
`#[path = "common/mod.rs"] mod common;` in every file (the subdir + #[path] idiom keeps cargo
from compiling `common` as its own test binary). `floor_serial() -> FloorGuard` acquires an
`O_EXCL` lockfile (`create_new(true)`) at a FIXED temp path, spins on AlreadyExists, and
Drop-removes it. Hold it as a NAMED local `let _serial = common::floor_serial();` at the top of
EACH floor-spawning helper (ALL of them, incl. a scratch-dir variant — a half-guarded set still
races) so it lives across `.output()`. `let _ =` would drop instantly and defeat it. Must be
robust or it wedges the suite: FAIL-OPEN on any non-contention error (no-op guard), STALE
reclaim (steal a lockfile older than a threshold safely ABOVE the worst single run — 30s vs
~2s sweeps — so a live-but-slow holder is never robbed), and OWNERSHIP-CHECKED release (stamp
PID, Drop only if it still holds our PID) so a stale-stolen guard never deletes the new owner's
lock. This serializes across THREADS (intra-binary) and PROCESSES (cross-binary) on one file.
Accepted cost: floor-e2e runs serially (fdatasync binary ~15s) — documented, the trade for zero
flake. SERIALIZE EVERY SPAWNER, and re-verify: the "at most one floor at a time" claim is only
true if ALL binaries that `Command::new(env!("CARGO_BIN_EXE_floor"))` hold the lock — a file added
by a LATER commit (here a DEBT-4 `sample_budget_e2e.rs` with its own `run_floor_ring`) silently
falsifies it. Prove it with `grep -rl CARGO_BIN_EXE_floor tests/` and confirm each real spawn site
(NOT the doc-comment mentions) acquires `floor_serial`; guard BOTH helpers in a file that has two.
Note the SAME-USER scope in the module doc: O_EXCL create_new + sticky /tmp is a same-user CI/dev
serializer, not a cross-tenant boundary (the shm O_NOFOLLOW lesson doesn't apply — create_new never
opens a pre-existing symlink, it fails AlreadyExists → fail-open). This is PARALLELISM control, the sanctioned side of the anti-suppression line; weakening
an assertion to dodge the same failure is the sham side.

TWO refinements a wiring audit forced on me:
  * DECOUPLE ALL SIBLINGS, NOT ONE. If N tests in a file spawn the same binary and couple to
    sustain, Prong A on ONE of them leaves the other N-1 flaky. Grep the file for `assert!(
    success` / unconditional `is_empty()` / unconditional `any(RUN VALID)` and confirm the ONLY
    survivors are inside a tolerant loop or an `if <present> {..}` guard. Two distinct root
    causes hide here: floor-vs-floor OVERSUBSCRIPTION (the lock fixes it) vs the box simply
    being too loaded to sustain even ONE floor's rate — the latter reproduces even with
    `--test-threads=1`, so the lock is INERT for it and ONLY Prong-A decoupling saves those
    tests. Confirm the fix by looping the retargeted tests under a core-saturating load
    single-threaded; they must stay green while the floor genuinely fails to sustain.
  * THE LINE: a DISPLAY-WIRING test (does the human/print path run + render correctly?) CAN be
    decoupled — its contract relocates to a pure fixture and the live proof keys on an
    unconditionally-emitted line. A MEASUREMENT-VALIDITY floor-probe test (`assert!(success)`
    on floor_*_probe: the run recorded a VALID curve) must NOT be — its `success` IS the proof;
    decoupling it would delete the measurement. Genuine ambient-load-too-heavy on those is a
    quiet-box / flake-triage condition, not a fragility. (Beware leftover load: background
    workers you spawn to STRESS the box outlive their parent shell — a stray `yes` fleet made
    the irreducible UDP `success` proofs fail; `pkill` them and re-run isolated to confirm.)
