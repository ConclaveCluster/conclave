#!/usr/bin/env bash
# L3.C (SPEC §8 D16) — BUILD AND PUSH THE CAMPAIGN IMAGE. ★ THE CAMPAIGN'S ENTRY POINT. ★
#
# ═══════════════════════════════════════════════════════════════════════════════════════════════════════
# THE GAP THIS CLOSES. `smoke.sh` and `run-matrix.sh` BOTH open with `IMAGE="${IMAGE:?set IMAGE to the ECR
# ref}"` — and until this file, **NOTHING IN THE REPO CREATED THAT IMAGE.** The ECR repository, the build, the
# push and the tag lived in an operator's shell history. That is precisely the category FF4 abolishes: *ad-hoc
# operator shell ceases to exist as a producer of facts.* And CLAUDE.md rule 2: **NEVER WRITE AN INVOCATION YOU
# HAVE NOT EXECUTED — a manifest that has never been run is not a manifest, it is a wish.** This one has been
# run, end to end, against the real account; that is the only reason it is here.
# ═══════════════════════════════════════════════════════════════════════════════════════════════════════
#
# ── THE OPERATOR'S SEQUENCE ────────────────────────────────────────────────────────────────────────────
#   ./deploy/l3c/build-image.sh        # prints the exact `export IMAGE=…` line, and the pushed DIGEST
#   export IMAGE=<that exact string>   # THE SAME STRING for both runs below — see below for why
#   ./deploy/l3c/smoke.sh              # the MANDATORY exit criterion; writes smoke-results/preflight-ok.json
#   ./deploy/l3c/run-matrix.sh --run   # refuses to start unless that receipt matches $IMAGE and its digest
#
# ★ DO NOT RE-RUN THIS BETWEEN THE SMOKE AND THE MATRIX. ★ An ECR tag is MUTABLE, so the campaign binds the
# IMAGE **DIGEST**, not the tag (`run-matrix.sh: require_running_image_digest`, P2-8): the smoke records the
# digest its collector actually ran, and the matrix refuses to start unless the collector it is about to use
# reports the SAME digest. A re-push under the same tag in between makes those two disagree and the matrix
# REFUSES — which is the guard working. Rebuild ⇒ re-smoke.
#
# ── WHY THE TAG IS THE GIT SHA ─────────────────────────────────────────────────────────────────────────
# The tag is the PROVENANCE: it names the code the bytes were built from. `latest` names nothing — and this
# string is carried forward into every pod spec, into `preflight-ok.json`'s `.image`, and into
# `require_preflight`, which compares it to `$IMAGE` **EXACTLY** ("a smoke that validated a DIFFERENT image has
# validated nothing about this one"). So it must be STABLE across the smoke and the matrix, which is why the
# operator exports it ONCE, from the line this script prints, and why the tag is NOT recomputed by them.
# It is deliberately NOT bound to HEAD *at run time*: the smoke's "COMMIT the evidence" step MOVES HEAD (P2-8),
# so a HEAD-equality gate would deadlock. The tag is a fact about the BUILD, frozen at the moment of the build.
#
# **A DIRTY TREE GETS `-dirty`.** The SHA then does not identify what is inside the image — `git checkout <sha>`
# would not reproduce these bytes — and the ref SAYS SO rather than claiming a provenance it does not have. A
# provenance field asserted rather than earned is a fabricated provenance field (D3).
#
# ── WHY linux/arm64 ────────────────────────────────────────────────────────────────────────────────────
# The cells run on `c7g.xlarge` (Graviton) — the SAME instance type as the frozen D10 ruler, so every delta
# L3.C publishes is attributable to the CONTAINER and never to a CPU swap. An amd64 image would not even start.
# The ARCHITECTURE IS READ BACK from the built image below, because a daemon whose default platform is not what
# you think produces an image that fails as `exec format error` in a CrashLoopBackOff — on a paid cluster.
#
# ── WHY THERE IS NO COMMITTED TRANSCRIPT HERE (FF3) ────────────────────────────────────────────────────
# Nothing downstream consumes one. The two facts this script produces — the IMAGE ref and the DIGEST — are
# re-established DOWNSTREAM by mechanisms that already gate: the smoke reads the digest off the RUNNING
# collector (`.status.containerStatuses[0].imageID`) and records it, and the matrix binds to that. The digest
# printed below is the operator's eyeball-match, not a premise anything rests on. A committed evidence file no
# gate reads would be ceremony, and ceremony is how a rule dies.
set -euo pipefail

HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"

# FF1 — the positive control is part of the probe (CLAUDE.md rule 8).
. "${HERE}/lib/probe.sh"

require_tool aws docker git sed

# The ECR repository the campaign pulls from. One repo, many SHA tags — an image per build, named by its code.
ECR_REPO="conclave-l3c"

say() { printf '\n\033[1m=== %s\033[0m\n' "$*"; }

# ── THE REGION IS READ FROM `cluster.yaml`, NEVER HARDCODED HERE (CLAUDE.md rule 7). The image has to exist
#    where the campaign's cluster pulls from; two places that must agree are one place that will drift, and a
#    region typo surfaces as an ImagePullBackOff on a cluster that costs 15 minutes to create.
REGION="$(sed -n 's/^[[:space:]]*region:[[:space:]]*\([a-z0-9-]*\).*/\1/p' "$HERE/cluster.yaml" | sed -n '1p')"
[ -n "$REGION" ] || probe_die "could not read \`metadata.region\` from $HERE/cluster.yaml. REFUSING to guess the
  region the campaign's cluster lives in — an image pushed to the wrong region is an ImagePullBackOff that costs
  a cluster creation to discover."

# ── ★ THE POSITIVE CONTROL FOR THE ENTIRE AWS PATH (FF1). ★
#    It runs BEFORE the first AWS call whose SILENCE would otherwise be read as a fact. Below,
#    `describe-repositories` failing is read as *"the repository does not exist"* — and an expired credential, a
#    revoked role, or no network fails **EXACTLY THE SAME WAY**. That is RC8's directional failure: the null is
#    the shape of the conclusion. So first we ask the API a question whose answer we KNOW (*who am I?*): if it
#    answers, a later refusal is a fact about the REPOSITORY; if it does not, we die here, naming why.
say "0/5  authenticating the AWS path (the positive control) + deriving the registry"
ACCOUNT="$(aws sts get-caller-identity --query Account --output text)"
# SEC-6: `[ -n ]` alone passes the 4-char string `None` — what `--output text` prints for a query that matched
# NOTHING (an unauthenticated call, a query typo). It would then fail closed by ACCIDENT (`REGISTRY=None.dkr…`
# → login fails), not by check, and RC8's whole point is that an accident is not a mechanism. An AWS account
# id is exactly 12 digits: reject empty OR anything with a non-digit, naming the silence for what it is.
case "$ACCOUNT" in
'' | *[!0-9]*) probe_die "\`aws sts get-caller-identity\` returned \`$ACCOUNT\`, not a 12-digit account id. The
  AWS path is not authenticated (\`--output text\` prints the literal \`None\` for an empty result), and every
  'not found' below would be this silence rather than a fact." ;;
esac
REGISTRY="${ACCOUNT}.dkr.ecr.${REGION}.amazonaws.com"
printf '  account=%s  region=%s  registry=%s\n' "$ACCOUNT" "$REGION" "$REGISTRY"

# ── THE PROVENANCE. The tag names the code; a dirty tree says so in the tag itself.
REPO_ROOT="$(git -C "$HERE" rev-parse --show-toplevel)"
GIT_SHA="$(git -C "$HERE" rev-parse --short HEAD)"
DIRTY="$(git -C "$REPO_ROOT" status --porcelain)"
# NOT `[ -n "$DIRTY" ] && TAG=…` : under `set -e` a FALSE test makes that statement return 1 and kills the
# script. That is the M-class defect that killed a previous runner on cell #1.
DIRTY_NOTE=""
if [ -n "$DIRTY" ]; then
    TAG="${GIT_SHA}-dirty"
    DIRTY_NOTE=" (DIRTY TREE — this image is NOT reproducible from the commit)"
    printf '\n⚠ THE WORKING TREE IS DIRTY — the tag is `%s`, not `%s`.\n' "$TAG" "$GIT_SHA" >&2
    printf '  `git checkout %s` would NOT reproduce these bytes, so the ref does not claim it does. Commit\n' \
        "$GIT_SHA" >&2
    printf '  before the PAID campaign: a published number whose image cannot be rebuilt from a commit has no\n' >&2
    printf '  provenance (D3). Uncommitted:\n%s\n' "$DIRTY" >&2
else
    TAG="$GIT_SHA"
fi
IMAGE="${REGISTRY}/${ECR_REPO}:${TAG}"

# ── 1. THE REPOSITORY, IDEMPOTENTLY. Create if absent; do not fail if present.
#
# ★ THE ONE DIRECTIONAL NULL IN THIS SCRIPT, AND IT IS DISCRIMINATED, NOT ASSUMED (RC8). ★
# *"`describe-repositories` failed"* is NOT the same fact as *"the repository does not exist"* — an AccessDenied,
# a throttle, a wrong region or a dead network fail **exactly the same way**, and `not found` is precisely the
# shape of the conclusion we are about to draw ("⇒ create it"). So the failure is READ, not counted: the
# combined output is CAPTURED (never `2>/dev/null` — it is evidence, and it is PRINTED below either way), and
# only the literal `RepositoryNotFoundException` earns the create branch. Anything else DIES, naming what it
# actually saw, instead of manufacturing an absence out of a broken instrument.
say "1/5  ensuring the ECR repository \`${ECR_REPO}\` exists in ${REGION}"
set +e
DESCRIBE_OUT="$(aws ecr describe-repositories --region "$REGION" --repository-names "$ECR_REPO" \
    --query 'repositories[0].repositoryUri' --output text 2>&1)"
DESCRIBE_STATUS=$?
set -e
if [ "$DESCRIBE_STATUS" -eq 0 ]; then
    printf '  it already exists: %s\n' "$DESCRIBE_OUT"
else
    # The error, IN FULL, before anything is concluded from it. STDOUT may be quiet; STDERR is EVIDENCE.
    printf '  describe-repositories exited %s:\n%s\n' "$DESCRIBE_STATUS" "$DESCRIBE_OUT" >&2
    case "$DESCRIBE_OUT" in
    *RepositoryNotFoundException*) ;;
    *)
        probe_die "…and that is NOT a RepositoryNotFoundException. The repository's existence is therefore
  UNKNOWN, and an unknown must never be read as ABSENT just because the probe went quiet — that is RC8, and a
  null is exactly the shape of the conclusion this branch would draw (\`⇒ create it\`). The \`sts\` control above
  proved the AWS path answers, so this failure is about THIS CALL: read the error, fix it, re-run."
        ;;
    esac
    printf '  ⇒ RepositoryNotFoundException: the repository is genuinely ABSENT. Creating it…\n'
    # Tag-mutability is left at the ECR DEFAULT (MUTABLE) on purpose: the campaign already binds the DIGEST
    # (require_running_image_digest), and an IMMUTABLE repository would refuse the `<sha>-dirty` re-push that
    # every iteration of a not-yet-committed campaign needs. The guard belongs where it already is.
    REPO_URI="$(aws ecr create-repository --region "$REGION" --repository-name "$ECR_REPO" \
        --tags Key=conclave/purpose,Value=l3c-characterization Key=conclave/ephemeral,Value=true \
        --query 'repository.repositoryUri' --output text)"
    printf '  created: %s\n' "$REPO_URI"
fi

# ── 2. LOGIN. The one command whose OUTPUT IS A SECRET (a 12-hour registry credential), so it is the one
#    command here that is not echoed — `--password-stdin` keeps it off the process table and out of the
#    terminal. `set -o pipefail` is on: a failure in EITHER half of this pipe kills the run.
say "2/5  logging docker in to ${REGISTRY}"
aws ecr get-login-password --region "$REGION" | docker login --username AWS --password-stdin "$REGISTRY"
# SEC-4: the login PERSISTS a 12-hour registry credential to ~/.docker/config.json (base64, reversible; no
# credsStore configured). It must not outlive this script. Register the logout NOW, so it runs on EVERY exit
# path — success, a `probe_die`, or a build/push failure. Unadorned: no `|| true`/`2>/dev/null` (the FF1 `.sh`
# lint forbids them, and a logout failure IS worth seeing); the EXIT trap preserves the script's exit status.
trap 'docker logout "$REGISTRY"' EXIT

# ── 3. BUILD. **THE CONTEXT IS THE REPO ROOT.** The Dockerfile COPYs `Cargo.toml`, `Cargo.lock`,
#    `rust-toolchain.toml`, `conclave-core/`, `bench/` (the workspace the measured binaries are compiled from)
#    AND `deploy/l3c/lib/probe.sh` (the FF1 preamble the collector EXECUTES before producing evidence). A
#    `deploy/l3c` context cannot see a single one of them. `.dockerignore` at the root keeps `target/` and
#    `.git/` out of the context that gets shipped to the daemon.
#
#    `--provenance=false`: ONE MANIFEST PER TAG, NOT AN INDEX. A default BuildKit build can push THREE
#    manifests under one tag — the arm64 image, a BuildKit *attestation* manifest, and an OCI **image index**
#    over them — and the tag then resolves to the INDEX. (SEC-8/FF3: this is the documented BuildKit behaviour,
#    engineered around here rather than a world-fact I have a committed transcript for.) Nothing in this
#    campaign consumes a provenance attestation, and nothing here is multi-platform (an amd64 image would not
#    start on Graviton at all). What an index would buy us is an AMBIGUITY: `<tag>` names an index digest, the
#    image inside it has a DIFFERENT digest, and which of the two a kubelet reports as `.imageID` — the field
#    the smoke records and the matrix binds (P2-8) — would be a claim nobody measured. `--provenance=false` is
#    the INPUT that asks for a single manifest; it is a wish until read back, so step 5 below READS the pushed
#    tag's `imageManifestMediaType` and REFUSES anything but a single image manifest (FIND-4.7-4). The flag
#    engineers around the hazard; the read-back is the guarantee.
say "3/5  building ${IMAGE} for linux/arm64 (context: ${REPO_ROOT})"
docker build --provenance=false --platform linux/arm64 -f "$HERE/Dockerfile" -t "$IMAGE" "$REPO_ROOT"

# ── 4. THE ARCHITECTURE, READ BACK FROM THE IMAGE — never assumed from the flag we passed. A daemon whose
#    default platform is not what you think, or a `--platform` silently ignored, yields an image that dies as
#    `exec format error` in a CrashLoopBackOff — discovered on a paid cluster, an hour and a cluster later.
say "4/5  the built image's ARCHITECTURE, read back (never assumed)"
ARCH="$(docker image inspect --format '{{.Architecture}}/{{.Os}}' "$IMAGE")"
printf '  %s\n' "$ARCH"
[ "$ARCH" = "arm64/linux" ] || probe_die "the built image is \`$ARCH\`, NOT arm64/linux.

  Every cell runs on c7g.xlarge (Graviton) — the SAME instance type as the frozen D10 ruler, so that every delta
  L3.C publishes is attributable to the CONTAINER and not to a CPU swap. A non-arm64 image would not even start
  on the node. REFUSING to push it."

# ── 5. PUSH, then READ THE DIGEST BACK **FROM THE REGISTRY** — not from the local daemon. A local `RepoDigests`
#    read is OUR claim about what we pushed; this is what the REGISTRY says the tag now resolves to, which is
#    what a node will pull. It is a READ-BACK, i.e. the push is not believed until the registry confirms it.
#
#    WHAT IT IS AND IS NOT: this digest is the operator's eyeball-match, and nothing more. The campaign's
#    binding is made CLUSTER-SIDE and is self-consistent without this line — `smoke.sh` records the digest the
#    RUNNING collector reports (`.status.containerStatuses[0].imageID`) and `run-matrix.sh`
#    (`require_running_image_digest`) refuses to start unless the collector it is about to use reports THAT SAME
#    digest. I have not measured what a kubelet reports for an image with more than one manifest, so the build
#    above makes sure there IS only one (`--provenance=false`) rather than asserting which one it would pick.
say "5/5  pushing ${IMAGE}"
docker push "$IMAGE"

DIGEST="$(aws ecr describe-images --region "$REGION" --repository-name "$ECR_REPO" \
    --image-ids "imageTag=$TAG" --query 'imageDetails[0].imageDigest' --output text)"
case "$DIGEST" in
sha256:*) ;;
*)
    # `--output text` prints the literal `None` for a query that matched nothing — a null wearing the shape of a
    # value. It is NOT a digest, and it must never be printed as one (rule 5: `absent` != `null` != `0`).
    probe_die "the registry did not return a sha256 digest for tag \`$TAG\` (it said: \`$DIGEST\`). The push
  cannot be confirmed, so there is nothing for the smoke's receipt to bind to."
    ;;
esac

# ── FIND-4.7-4: READ BACK THE MANIFEST KIND — never trust `--provenance=false` as an INPUT WISH. That flag
#    ASKS for a single manifest; nothing above confirms the registry stored one, and an INDEX digest is ALSO a
#    `sha256:*`, so the DIGEST check above would accept it. A daemon/buildx default change would then silently
#    reintroduce the index, and `require_running_image_digest` would mismatch on the paid cluster (the kubelet
#    reports the IMAGE's digest, not the index's). One extra `describe-images` field REFUSES that here.
MANIFEST_KIND="$(aws ecr describe-images --region "$REGION" --repository-name "$ECR_REPO" \
    --image-ids "imageTag=$TAG" --query 'imageDetails[0].imageManifestMediaType' --output text)"
case "$MANIFEST_KIND" in
application/vnd.oci.image.manifest.v1+json | application/vnd.docker.distribution.manifest.v2+json)
    printf '  manifest kind: %s (single image manifest — one digest)\n' "$MANIFEST_KIND"
    ;;
*)
    # An image index / manifest list is `*index*` / `*manifest.list*`; anything else is unrecognised. Either
    # way the tag does NOT resolve to a single image manifest, so which digest a kubelet picks is unmeasured
    # (the exact ambiguity `--provenance=false` exists to avoid). REFUSE, naming what the registry stored.
    probe_die "the pushed tag \`$TAG\` resolves to manifest media type
    $MANIFEST_KIND
  which is NOT a single image manifest (expected application/vnd.oci.image.manifest.v1+json or
  application/vnd.docker.distribution.manifest.v2+json). An image index / manifest list has ITS OWN digest,
  distinct from the image inside it, and which one a kubelet reports as \`.imageID\` — the field the campaign
  binds (P2-8) — is unmeasured. \`--provenance=false\` asked for one manifest and the registry did not store
  one; do NOT push a multi-manifest image to this campaign."
    ;;
esac

# ── SEC-1: the ref the operator exports is a TAG+DIGEST reference. The tag is the provenance (it names the
#    code); the `@sha256:…` makes containerd resolve BY DIGEST for EVERY pod on every node, regardless of the
#    kubelet's pull policy. Without it the ~54 privileged, hostPID SUBJECT pods carry only the MUTABLE tag and
#    the sole thing making them the same bytes is an `IfNotPresent` default set nowhere — a swapped image is
#    root on a node. Build/push above used the tag alone (you cannot `-t` a digest); this is the export ref.
IMAGE_PINNED="${IMAGE}@${DIGEST}"

printf '\n\033[1m════════ THE CAMPAIGN'"'"'S IMAGE ════════\033[0m\n\n'
printf 'export IMAGE=%s\n\n' "$IMAGE_PINNED"
printf '  tag@digest : %s\n' "$IMAGE_PINNED"
printf '  arch       : %s\n' "$ARCH"
printf '  git        : %s%s\n\n' "$(git -C "$HERE" rev-parse HEAD)" "$DIRTY_NOTE"
printf 'Export THAT EXACT STRING and use it for BOTH runs — `require_preflight` compares the smoke receipt'"'"'s\n'
printf '`.image` to $IMAGE character for character, and the `@sha256:…` pins every pod to these bytes:\n\n'
printf '  export IMAGE=%s\n' "$IMAGE_PINNED"
printf '  ./deploy/l3c/smoke.sh\n'
printf '  ./deploy/l3c/run-matrix.sh --run\n\n'
printf 'DO NOT re-run this script in between: the tag is mutable, the binding is the digest, and the matrix will\n'
printf 'REFUSE a collector whose digest is not the one the smoke validated. Rebuild ⇒ re-smoke.\n'
