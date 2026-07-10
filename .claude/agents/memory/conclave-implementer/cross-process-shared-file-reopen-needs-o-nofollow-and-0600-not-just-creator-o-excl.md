# A cross-process shared file: creator uses O_EXCL, but the RE-OPENER (by name) must add O_NOFOLLOW + create 0o600

When one process CREATES a shared-mmap/temp file and a SEPARATE process RE-OPENS it BY NAME (the
S0.4 shm-ipc floor: `ShmProbe` creates the region, spawns `shm-echo` which re-opens the same path
`MAP_SHARED`), the creator's `O_EXCL` (`create_new(true)`, the S0.3 confused-deputy fix) protects
only the CREATE. It does NOT protect the child's re-open: a symlink swapped in at the path between
create and re-open would be followed, letting an attacker redirect the child to map+write an
arbitrary owner-writable file. Two coupled fixes on the RE-OPEN side (S0.4 FIND-1-2/1-3):
- `OpenOptions::new().read().write().custom_flags(libc::O_NOFOLLOW).open(path)` — refuses a symlink
  at the final path component (fails `ELOOP`/`io::ErrorKind::FilesystemLoop`, raw errno 62). Verified
  with a throwaway: regular file opens OK, symlink → refused. Needs `use std::os::unix::fs::OpenOptionsExt`.
- `.mode(0o600)` on the CREATE side (also `OpenOptionsExt`) — owner-only, not umask-default 0644;
  least-privilege by construction for a shared-host temp file (verified `-rw-------` statting the
  transient file mid-run). Applies to `create_new` opens.

`libc` is the right source for the portable `O_NOFOLLOW` constant (D9), added as a DIRECT dep with a
"const only" comment (it is already in-tree transitively via memmap2, so no new build cost). This is
distinct from the create-side lesson in [[fdatasync-scratch-must-be-var-tmp-not-tmp-tmpfs-is-a-noop]]:
that one is `O_EXCL` on CREATE; this one is `O_NOFOLLOW` on the cross-process RE-OPEN + `0o600` on
create. Expect BOTH to recur at the eventual memory-mapped log-buffer layer (the log is a shared file
mapped by multiple processes). Also: a private measurement/IPC peer binary that maps+writes whatever
`--region` path it is handed must carry a module-doc note that it is measurement-only / never reachable
across a SPEC §7 trust boundary / never accepts a peer-supplied path — reusing the shape across a trust
boundary is a NEW design point needing path validation + a §8 auth decision (FIND-1-4). Seen at S0.4
Round-2 (2026-07-10).
