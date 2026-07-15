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

## The SAME tmpfs-noop fact bites a SECOND context: deriving a physics ANCHOR/ceiling for fdatasync

L3.C-4 AC7 tooth. The AC7 "unsustainable" anchor is a rate a probe can NEVER sustain, so a test can assert
`RUN INVALID reason=Unsustainable` fires. I derived fdatasync's anchor from its Graviton REAL-DISK ceiling
(~100–500 ops/s, EBS-barrier-bound) and said "5000/50k already bites." WRONG — venue-blind. `cargo test`'s
tempdir is `/tmp` = tmpfs on Linux CI, where `fdatasync` is a NOOP, so the ceiling jumps to the **bare-syscall
~1M/s**. At ~1M/s a 5000/50k anchor SUSTAINS ⇒ the AC7 tooth silently stops biting — a green test guarding
nothing. **A physics anchor must clear the WORST-CASE (fastest) ceiling across every venue the test can run in,
which for fdatasync is the tmpfs ~1M/s, not the real-disk ~500.** Chosen anchor: **fdatasync = 5e7** (50× over
tmpfs ~1M). Generalisation: whenever you set an "impossible" rate for a probe whose speed depends on the
filesystem/hardware, derive it from the FASTEST plausible substrate, not the measured (slow) baseline —
otherwise a faster/emptier venue re-arms nothing. The team lead caught this because I had this very memory and
failed to apply it to anchor derivation; the fact "tmpfs fsync is a noop" is the same, the CONTEXT changed.

Related root-cause discipline for the scratch file itself:
- Open with `.create_new(true)` (`O_CREAT|O_EXCL`), NOT `.create(true).truncate(true)` — a
  predictable name + `O_TRUNC` without `O_EXCL` is a symlink confused-deputy (arbitrary-file
  truncation on a shared host). O_EXCL fails closed on any pre-existing path incl. a symlink.
- The measured durable op is `pwrite`+`fdatasync` (use `FileExt::write_all_at(&page, 0)` /
  `read_exact_at`, which take `&File`) — NOT `lseek`+`write`+`fdatasync`. Positioned pwrite
  drops the seek from both the hot path AND construction; pwrite/pread are seccomp/gVisor-safe.
Seen at S0.3 Round-2 (2026-07-09).
