# An fdatasync/durability probe's scratch MUST be on block storage (`/var/tmp`), never `/tmp` (tmpfs)

On cloud Linux AMIs (e.g. AL2023, the D10 Graviton) `/tmp` is a `tmpfs` (RAM) mount. The
kernel wires a tmpfs inode's flush op to `noop_fsync`, so `fdatasync()`/`fsync()` on a
`/tmp` file is a NO-OP — a durability probe there records a RAM-write latency mislabeled as
an EBS/disk durability floor (a fabricated number). `std::env::temp_dir()` returns `/tmp`
on Linux, so it is the WRONG default for a durability scratch.

Fix (S0.3 FIND-1-1/1-3): default the scratch dir to `/var/tmp` (stays on the EBS root fs on
AL2023; APFS/durable on the macOS dev box), add a `--scratch-dir` override, and DEFEND it
in-band: (a) the committed-baseline test asserts `!provenance.environment.contains("tmpfs")`;
(b) `measure-cloud.sh` runs `findmnt -no SOURCE,FSTYPE -T /var/tmp` on the remote box,
REFUSES (exit non-zero) if FSTYPE is tmpfs, and stamps `scratch=<dir>[<SOURCE> <FSTYPE>]`
into the env-note so the storage medium (the dominant durability variable) is in provenance.

Related root-cause discipline for the scratch file itself:
- Open with `.create_new(true)` (`O_CREAT|O_EXCL`), NOT `.create(true).truncate(true)` — a
  predictable name + `O_TRUNC` without `O_EXCL` is a symlink confused-deputy (arbitrary-file
  truncation on a shared host). O_EXCL fails closed on any pre-existing path incl. a symlink.
- The measured durable op is `pwrite`+`fdatasync` (use `FileExt::write_all_at(&page, 0)` /
  `read_exact_at`, which take `&File`) — NOT `lseek`+`write`+`fdatasync`. Positioned pwrite
  drops the seek from both the hot path AND construction; pwrite/pread are seccomp/gVisor-safe.
Seen at S0.3 Round-2 (2026-07-09).
