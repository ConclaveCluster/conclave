# L3.C (SPEC §8 D16) — the containerized-characterization image.
#
# This image is the MEASUREMENT HARNESS, not the product. It is built for **linux/arm64** so it runs on the
# SAME instance type / ISA / family as the frozen D10 ruler (`c7g.xlarge`, Graviton) — every delta L3.C
# publishes must be attributable to the CONTAINER, never to a CPU swap.
#
# Toolchain is pinned to the workspace's `rust-toolchain.toml` (1.96.1). glibc-dynamic (the workspace links
# `libc`/`memmap2`), so the runtime stage is Debian — matching the builder's glibc. A musl/static build would
# be a gratuitous divergence from the binary `just ci` gates.
#
# DEBT-7 (PLAN ▶ forward obligation) is served by `floor --probe cadence` — a client-free, single-threaded
# idle probe that measures the node duty loop's iterations/wall-second under the cell's CFS quota, i.e.
# `cycle_cost`. It deliberately does NOT ship the `session_liveness_clock_drift` TEST binary, which was the
# first plan and was WRONG: that test drives a busy-spinning paced client AND the node in ONE process, so
# under a 0.5-CPU quota its client would contend with the very duty loop being timed — **M1 recurring one
# level down, inside the instrument built to fix M1.** The only thing in the quota'd cgroup must be the loop
# under test.

# ---- builder ----------------------------------------------------------------------------------------
FROM --platform=linux/arm64 rust:1.96.1-bookworm AS builder

WORKDIR /build

# Copy the manifests first so the dependency layer caches independently of source churn.
COPY rust-toolchain.toml Cargo.toml Cargo.lock ./
COPY conclave-core/Cargo.toml conclave-core/
COPY bench/Cargo.toml bench/

# Now the sources.
COPY conclave-core/ conclave-core/
COPY bench/ bench/

RUN cargo build --release --workspace

# ---- runtime ----------------------------------------------------------------------------------------
FROM --platform=linux/arm64 debian:bookworm-slim

# `procps`/`util-linux` give the in-pod capture its kernel facts; `ca-certificates` for artifact upload.
RUN apt-get update \
 && apt-get install -y --no-install-recommends ca-certificates procps util-linux \
 && rm -rf /var/lib/apt/lists/*

COPY --from=builder /build/target/release/floor          /usr/local/bin/floor
COPY --from=builder /build/target/release/conclave-node  /usr/local/bin/conclave-node
COPY --from=builder /build/target/release/l3c-verify     /usr/local/bin/l3c-verify
# P0-7 (Step-4.7 cloud seat): the `tcp` probe SPAWNS `tcp-echo` — `resolve_echo_binary()` looks for it NEXT TO
# current_exe(). Absent, it fails CLOSED at construction and every tcp cell dies. It is not optional.
COPY --from=builder /build/target/release/tcp-echo       /usr/local/bin/tcp-echo
# D1 — THE COLLECTOR IS A RUST BINARY THAT SHARES THE GATE'S TYPES. It emits the same `HostFacts` that
# `l3c-verify` (right above it, same image, same crate) deserializes, so a schema drift between producer and
# consumer is a COMPILE ERROR rather than a P0 found on a paid-for cluster. It replaces 160 lines of bash+jq in
# `hostfacts-collector.yaml` — a producer written in a language in which `absent`, `null`, `""` and `0` are the
# same thing, which is the one distinction the whole gate rests on.
COPY --from=builder /build/target/release/l3c-hostfacts  /usr/local/bin/l3c-hostfacts

# FF1 — the positive-control preamble, SHIPPED, because the collector EXECUTES it before producing evidence
# (`bash /usr/local/lib/l3c/probe.sh authenticate-host /host/sys/fs/cgroup`). A preamble that lives only in the
# repo is a preamble the instrument never runs.
COPY deploy/l3c/lib/probe.sh /usr/local/lib/l3c/probe.sh

# The durable-write probe scratches on /var/tmp (the S0.3 lesson: /tmp is tmpfs on AL2023 ⇒ fdatasync is a
# no-op ⇒ a RAM number mislabelled "EBS"). Not used by the L3.C probe set, but keep the invariant intact.
RUN mkdir -p /var/tmp && chmod 1777 /var/tmp

# Unprivileged, default seccomp (D11): the product runtime must run in a managed container with no
# elevation. Nothing here needs root.
RUN useradd -u 10001 -m conclave
USER 10001

ENTRYPOINT ["/bin/sh", "-c"]
CMD ["floor --help"]
