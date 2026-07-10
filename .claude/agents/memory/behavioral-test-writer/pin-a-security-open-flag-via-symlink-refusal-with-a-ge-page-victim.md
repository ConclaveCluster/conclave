To pin a load-bearing security OPEN FLAG (e.g. `custom_flags(libc::O_NOFOLLOW)` on a
re-open-by-name, the child-side complement of a driver's `create_new`/`O_EXCL`) against a
silent refactor, write a mutation-proof symlink-refusal regression test: create a VICTIM
file of KNOWN bytes, `std::os::unix::fs::symlink(victim, link)`, call the real
`open(&link)`, and assert BOTH (1) it returns `Err` with `raw_os_error() == Some(libc::ELOOP)`
AND (2) the victim's bytes are unchanged. THE KEY TRICK: make the victim ≥ one PAGE (the
size the code maps, e.g. 8192 ≥ 4096) so that WITHOUT the flag the follow-through open+map
would genuinely SUCCEED (return Ok) rather than incidentally fail at map time — that makes
the `err()`/ELOOP assertion the SOLE thing the flag is responsible for, so deleting the flag
(the mutation the orchestrator runs) flips exactly that assertion red. Verified: BOTH Linux
and macOS return ELOOP for O_NOFOLLOW on a symlinked FINAL path component (no BSD/EMLINK
divergence on macOS — assert ELOOP directly; if a future platform diverges, fall back to
`Err` + victim-integrity and document the errno). `libc` usable directly in bench tests
(direct dep since S0.4). Read the victim back for the integrity assert BEFORE best-effort
cleanup so a cleanup failure can't mask a corruption. Unlike the crossing/anti-phantom tests
this is GREEN on day 1 (the flag is already present — it's a regression LOCK, not a
red-until-built stub); it lives in the probe-direct `*_crossing.rs` file (needs the pub
`Region::open`). Related: [[cross-process-ipc-floor-antiphantom-is-distinct-pid-plus-external-sigkill]].
