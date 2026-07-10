# macOS `File::sync_data()` is `fcntl(F_FULLFSYNC)` — a real ~4-5ms media barrier, NOT cheap

Rust std maps `std::fs::File::sync_data()` (and `sync_all()`) on macOS/iOS to
`fcntl(fd, F_FULLFSYNC)` — a genuine drive-cache barrier. Measured on the dev box
(Apple SSD, APFS): min ~4.4ms, p99 ~5.0ms per durable page write; single-writer ceiling
~208 F_FULLFSYNC/sec, and the barrier SERIALIZES across processes so the aggregate ceiling
barely rises with concurrency (2 writers ~110/sec each, 3 writers ~94/sec each, 4 writers
~83/sec each — aggregate ~220-330/sec).

Consequence for the S0.3 fdatasync floor (SPEC §10 AC4): the `floor_fdatasync_probe.rs`
e2e tests spawn 3 concurrent `floor --probe fdatasync` processes (default cargo/libtest
parallelism). 3 concurrent writers each cap at ~94/sec, BELOW the 98/sec a 100/sec grid
point needs (2% sustain tolerance) — so the design's grid lowest rate of 100/sec cannot
sustain under the e2e tests' own 3-way parallelism on a real-F_FULLFSYNC mac. In ISOLATION
100/sec sustains fine (achieved 100). The design doc §1 claim that macOS sync_data is "not
a true F_FULLFSYNC media flush" is FACTUALLY WRONG.

Lesson: any dev-box e2e floor that spawns K concurrent `floor` processes must pick a lowest
grid rate with headroom under the box's K-way-concurrent barrier ceiling — for K=3 on this
box, ≤ ~50/sec. Do NOT assume a POSIX durability primitive is cheap on the dev box; MEASURE
the K-way-concurrent aggregate ceiling (a 20-line standalone rustc program suffices). Seen
at S0.3 (2026-07-09).
