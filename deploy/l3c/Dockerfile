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
# SEC-3: PINNED BY DIGEST. `rust:1.96.1-bookworm` is a MUTABLE tag; this image runs privileged + hostPID (the
# collector), so it must not trust an upstream tag that can move. The digest below is the linux/arm64/v8
# manifest of `rust:1.96.1-bookworm` (obtained via `docker buildx imagetools inspect`). `--platform` is kept
# for intent; the digest already selects arm64.
FROM --platform=linux/arm64 rust:1.96.1-bookworm@sha256:809725748b728a8e1f8621a3c76e49fba8780c16d99ceda20abdb44d32665c30 AS builder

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
# SEC-3: PINNED BY DIGEST — the linux/arm64/v8 manifest of `debian:bookworm-slim`. Same reason as the builder:
# a mutable base tag under a privileged, hostPID image is exactly the trust this campaign otherwise removes.
FROM --platform=linux/arm64 debian:bookworm-slim@sha256:9b67294679b30e5d6ab257b40594feeb4a4b81f7fcf4131f4decf0d6a212a9b0

# `procps`/`util-linux` give the in-pod capture its kernel facts; `ca-certificates` for artifact upload.
# SEC-3 (apt): these three are DELIBERATELY NOT version-pinned. `apt-get update` fetches the CURRENT bookworm
# index over the network — pinning `pkg=<ver>` freezes nothing the base-image digest does not already, and a
# pinned bookworm point-release is REMOVED from the mirror the moment it is superseded, which turns a security
# update into a broken build. These packages are inert measurement helpers (`ps`, `nsenter`, CA bundle), never
# on the measured path, in an image destroyed after each run; the base-image DIGEST fixes libc/toolchain, which
# is what a delta must be attributable against. Reproducibility that matters (the arm64 base) is pinned; the
# apt layer is disclosed as unpinned rather than pinned to a version that will not exist next month.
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
# FIND-4.7-5: a bare `docker run <img>` sanity check that ACTUALLY EXITS 0. `floor` has no `--help` (and no
# args ⇒ a usage error, exit 1), so the old `floor --help` was a committed invocation that always failed
# (rule 2). `l3c-verify --help` is a fast-path that prints usage to stdout and exits 0 (FIND-2-1), so it proves
# a campaign binary is present and runnable in the image. Every pod OVERRIDES this CMD, so it is only the
# human's `docker run` smoke. VERIFIED: `l3c-verify --help` ⇒ exit 0; `floor`/`floor --help` ⇒ exit 1.
CMD ["l3c-verify --help"]
