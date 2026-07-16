#!/usr/bin/env bash
# Conclave — record the authoritative CROSS-NODE TCP RTT floor on an ephemeral PAIR of
# pinned ARM Graviton boxes (SPEC §8 D19: the cross-node measurement venue = two bare
# c7g.xlarge launched and destroyed TOGETHER; L4.0-FLOOR-DESIGN.md §4). This is the pair-mode
# sibling of scripts/measure-cloud.sh; that single-box launcher is NOT touched, so every
# committed same-host baseline it records stays byte-identical (the lower-risk choice: the
# pair topology — two boxes, a placement group, an inverted rendezvous, an SG scoped to
# private IPs, and an ORDERED multi-resource teardown — shares little real code with the
# single-box path, and folding it in would put the committed recording tool's carefully
# tuned single-instance teardown at risk for no DRY payoff).
#
# The floor: box B runs `tcp-echo --listen <B-private-ip>:PORT` (announces its IMDS venue
# identity), box A runs the `floor --probe tcp --peer <B-private-ip>:PORT` sweep (a full-size
# warmup then M measured runs). floor authenticates the venue PHYSICALLY from both ends' IMDS
# identity (`venue_metric`, the RC8 fix) and records `tcp-crossnode-rt` (same-AZ) or
# `tcp-crossaz-rt` (cross-AZ), never a flag an operator could set.
#
# Two arms (SPEC §8 D19):
#   * same-az  (default; the GATING floor `tcp-crossnode-rt`) — both boxes in ONE cluster
#     placement group (the tightest network placement EC2 offers; the D10 analog of taskset
#     for the network ruler). A cluster CPG pins both instances to one AZ.
#   * cross-az (the disclosed `tcp-crossaz-rt`) — the two boxes in two named AZs, NO placement
#     group (a cross-AZ cluster CPG is invalid). D7/L6 needs this arm (correlated-failure cost).
#
# ★ TEARDOWN SAFETY (the critical property — a launcher bug is what leaks PAID instances) ★
#   * Each resource id (each instance, the SG, the CPG, the key pair) is registered in the
#     teardown set the INSTANT its create-call returns — BEFORE the next resource is created —
#     so a mid-launch failure (an `InsufficientInstanceCapacity` on box B is common under CPG
#     co-location) still reaps box A + the CPG + the SG + the key pair.
#   * Every resource (both instances, the SG, the CPG, the key pair) is TAGGED
#     `project=conclave run-id=<id>`, so any orphan a SIGKILL could leave is FINDABLE for a
#     MANUAL cleanup (there is NO auto-reaper tool in this repo — see the residual below).
#   * The cloud-init `shutdown -h +40` self-destruct backstop is baked into BOTH instances at
#     first boot, so an orphan created during the launch->SSH window self-terminates even if
#     this orchestrator is SIGKILLed before the EXIT trap runs (with
#     instance-initiated-shutdown-behavior=terminate the halt is a terminate).
#   * The EXIT/INT/TERM trap terminates BOTH instances and WAITS for `terminated`, THEN deletes
#     the CPG (a CPG deletes only once empty) and the SG (only once its ENIs are gone), each
#     with a retry, then the key pair.
#   * ★ HONEST residual of a hard kill (SIGKILL of THIS orchestrator, trap never runs) ★ — the
#     cloud-init `shutdown -h` self-terminates the INSTANCES (the ONLY PAID resource, so a hard
#     kill is paid-SAFE). The FREE CPG/SG/key pair are NOT auto-reaped by anything (no reaper is
#     built); they must be cleaned up MANUALLY. Find them by tag, then delete:
#       aws ec2 describe-placement-groups  --filters Name=tag:project,Values=conclave
#       aws ec2 describe-security-groups   --filters Name=tag:project,Values=conclave
#       aws ec2 describe-key-pairs         --filters Name=tag:project,Values=conclave
#     then delete the orphaned ids (CPGs are region-limited, so clean them up promptly).
#
# Usage:
#   scripts/measure-cloud-pair.sh --out <dir> --rates <csv> [--arm same-az|cross-az] [--n N]
#                                 [--runs M] [--run ID] [--port PORT]
#
# --out is ALWAYS a DIRECTORY (a pair produces M artifacts + the peer's announced identity +
# a provenance file). --runs M (default 1) is the M runs this pair contributes to the D10
# two-stage N=7 pairs × M=3 (SPEC §8 D19). The measured artifacts land as run-1.json …
# run-M.json (run ids "${RUN}-r1" … "${RUN}-rM").
#
# ★ GRID VALIDATION — --rates is REQUIRED, and it is MEASURED, never guessed (measure-first, D10). ★
# A cross-node TCP ping-pong is single-in-flight, so its throughput ceiling is ~1/RTT: same-AZ
# (~50-100 µs) sustains ~10-20k rt/s, cross-AZ (~0.5-1 ms) only ~1-2k rt/s. `floor --probe tcp`'s
# committed grid [10k,50k,400k,800k] is LOOPBACK-tuned — every one of those rates is UNSUSTAINABLE
# on a real wire, so the default sweep would yield no AC7-valid sustained point AND overrun the +40
# cloud-init backstop chasing rates the physics forbids. So the campaign (task #90) works in TWO passes:
#   PASS 1 — SMOKE ceiling probe: one cheap short-`--n` (e.g. 5-25k) run per arm over a WIDE low
#     candidate grid, e.g. `--rates 200,500,1000,2000,5000,10000,20000 --n 20000`. Read the
#     `RUN VALID` machine lines off floor's stdout — the highest sustained rate is the arm's ceiling.
#   PASS 2 — CAMPAIGN: pass a PRUNED grid strictly BELOW that ceiling (a handful of ascending rates)
#     as `--rates` to the N=7×M=3 run. Each sustained rate then collects ~min(--n, max(50k, rate×30))
#     samples (~30-50 s/rate), so both arms fit the +40 window and produce a real tail-vs-rate curve.
# The exact pruned rates are the smoke's OUTPUT (do not hardcode them here); `floor` enforces the grid
# is strictly ascending positive rates. --n defaults to 200000 (the per-rate cap keeps low rates at the
# 50k floor either way — a modest --n just bounds the highest sustained rate's sample count).
#
# Env overrides (the frozen config — change deliberately, it moves the floor):
#   CONCLAVE_BENCH_REGION (us-east-1)  CONCLAVE_BENCH_ITYPE (c7g.xlarge)  CONCLAVE_BENCH_PIN (2,3)
#   CONCLAVE_BENCH_AZ_A / CONCLAVE_BENCH_AZ_B (us-east-1a / us-east-1b) — the cross-az arm ONLY.
set -euo pipefail

REGION="${CONCLAVE_BENCH_REGION:-us-east-1}"
ITYPE="${CONCLAVE_BENCH_ITYPE:-c7g.xlarge}"
PIN="${CONCLAVE_BENCH_PIN:-2,3}"
AZ_A="${CONCLAVE_BENCH_AZ_A:-us-east-1a}"
AZ_B="${CONCLAVE_BENCH_AZ_B:-us-east-1b}"
TARGET="aarch64-unknown-linux-musl"

# Each `tcp-echo --listen` iteration waits this long for the NEXT floor to connect before
# failing CLOSED. Generous enough to cover the cold box's boot + cloud-init + first connect;
# between runs a re-bind is milliseconds, so this only ever bounds the FIRST accept in practice.
ACCEPT_TIMEOUT_SECS="120"
# How long box A's floor RETRIES a refused connect (floor --listen-timeout) — covers the peer's
# re-bind gap between runs. floor's own default is 30 s; passed explicitly so the flag is real
# and validated by bench/tests/shell_invocations.rs (rule 2).
CONNECT_TIMEOUT_SECS="30"

ARM="same-az"; OUT=""; N="200000"; RUN="pair-$(date +%Y%m%dT%H%M%S)"; RUNS="1"; PORT="9000"; RATES=""
while [ $# -gt 0 ]; do
  case "$1" in
    --arm)   ARM="$2"; shift 2 ;;
    --out)   OUT="$2"; shift 2 ;;
    --n)     N="$2"; shift 2 ;;
    --rates) RATES="$2"; shift 2 ;;
    --run)   RUN="$2"; shift 2 ;;
    --runs)  RUNS="$2"; shift 2 ;;
    --port)  PORT="$2"; shift 2 ;;
    *) echo "unknown arg: $1" >&2; exit 2 ;;
  esac
done
[ -n "$OUT" ] || { echo "error: --out <dir> is required" >&2; exit 2; }
# --rates is REQUIRED and has NO default: the cross-node link is 1/RTT-ceilinged (same-AZ ~10-20k rt/s,
# cross-AZ ~1-2k rt/s), so `floor --probe tcp`'s LOOPBACK-tuned committed grid [10k,50k,400k,800k] is
# UNSUSTAINABLE cross-node — every rate would fail AC7 (no sustained point) and the sweep would overrun
# the +40 cloud-init backstop trying to reach rates the physics forbids. The SUSTAINABLE band is MEASURED
# per arm by the smoke (see the "GRID VALIDATION" note in the header), never guessed here.
[ -n "$RATES" ] || { echo "error: --rates <csv> is required — the arm-appropriate SUSTAINABLE grid the smoke determined (the loopback default grid overruns a cross-node link; see header GRID VALIDATION)" >&2; exit 2; }

# Validate every value that reaches a remote command line or an AWS call (defence in depth on
# top of the printf %q quoting below): a strict allowlist for each structural arg.
[[ "$ARM" =~ ^(same-az|cross-az)$ ]] || { echo "error: invalid --arm (same-az|cross-az)" >&2; exit 2; }
[[ "$N" =~ ^[1-9][0-9]*$ ]]         || { echo "error: invalid --n (positive integer)" >&2; exit 2; }
[[ "$RATES" =~ ^[1-9][0-9]*(,[1-9][0-9]*)*$ ]] || { echo "error: invalid --rates (comma-separated positive integers; floor additionally enforces STRICTLY ASCENDING)" >&2; exit 2; }
[[ "$RUNS" =~ ^[1-9][0-9]*$ ]]     || { echo "error: invalid --runs (positive integer)" >&2; exit 2; }
[[ "$PORT" =~ ^[1-9][0-9]{1,4}$ ]] || { echo "error: invalid --port (1..65535)" >&2; exit 2; }
[ "$PORT" -le 65535 ]              || { echo "error: invalid --port (1..65535)" >&2; exit 2; }
[[ "$PIN" =~ ^[0-9]+(,[0-9]+)*$ ]] || { echo "error: invalid pin (comma-separated cpu ids)" >&2; exit 2; }
[[ "$RUN" =~ ^[A-Za-z0-9._-]+$ ]]  || { echo "error: invalid --run id (allowlist [A-Za-z0-9._-])" >&2; exit 2; }
[[ "$AZ_A" =~ ^[a-z]{2,}-[a-z]+-[0-9][a-z]$ ]] || { echo "error: invalid CONCLAVE_BENCH_AZ_A shape" >&2; exit 2; }
[[ "$AZ_B" =~ ^[a-z]{2,}-[a-z]+-[0-9][a-z]$ ]] || { echo "error: invalid CONCLAVE_BENCH_AZ_B shape" >&2; exit 2; }
if [ "$ARM" = "cross-az" ] && [ "$AZ_A" = "$AZ_B" ]; then
  echo "error: --arm cross-az needs two DIFFERENT AZs (CONCLAVE_BENCH_AZ_A/_B are both $AZ_A)" >&2; exit 2
fi

# The number of connections box A's floor makes = one full-size warmup + M measured runs. Box
# B's re-accept loop serves EXACTLY this many, then exits 0 (a clean, self-terminating rendezvous).
COUNT=$((RUNS + 1))

# ---- guaranteed ORDERED teardown (armed BEFORE any temp file or cloud resource exists) ----
# Each id is filled the INSTANT its create-call returns (see the launch section), so a failure
# at ANY point tears down everything created so far — the partial-launch atomicity obligation.
RUN_ID="conclave-l4pair-$(date +%s)-$$"
KEY_NAME=""; KEY_FILE=""; KNOWN_HOSTS=""; SG_ID=""; CPG_NAME=""
A_ID=""; B_ID=""; LISTEN_OUT=""; ECHO_PID=""
cleanup() {
  local code=$?
  set +e
  # Stop holding box B's re-accept loop open (the remote tcp-echo dies with the instance below,
  # but reap the local ssh so it does not linger).
  [ -n "$ECHO_PID" ] && kill "$ECHO_PID" 2>/dev/null

  # 1. Terminate BOTH instances and WAIT for `terminated` — the CPG and the SG cannot be deleted
  #    while an instance (and its ENI) still references them.
  local ids=()
  [ -n "$A_ID" ] && ids+=("$A_ID")
  [ -n "$B_ID" ] && ids+=("$B_ID")
  if [ "${#ids[@]}" -gt 0 ]; then
    echo ">> terminating ${ids[*]}"
    aws ec2 terminate-instances --instance-ids "${ids[@]}" --region "$REGION" >/dev/null 2>&1
    aws ec2 wait instance-terminated --instance-ids "${ids[@]}" --region "$REGION" 2>/dev/null
  fi

  # 2. Delete the SG (only after the ENIs are gone; retry the DependencyViolation window).
  if [ -n "$SG_ID" ]; then
    for _ in 1 2 3 4 5 6; do aws ec2 delete-security-group --group-id "$SG_ID" --region "$REGION" 2>/dev/null && break; sleep 5; done
  fi

  # 3. Delete the CPG LAST (a CPG deletes only once EMPTY — after both instances are terminated).
  if [ -n "$CPG_NAME" ]; then
    for _ in 1 2 3 4 5 6; do aws ec2 delete-placement-group --group-name "$CPG_NAME" --region "$REGION" 2>/dev/null && break; sleep 5; done
  fi

  # 4. Delete the key pair and remove the local temp files.
  [ -n "$KEY_NAME" ] && aws ec2 delete-key-pair --key-name "$KEY_NAME" --region "$REGION" >/dev/null 2>&1
  [ -n "$KEY_FILE" ] && rm -f "$KEY_FILE"
  [ -n "$KNOWN_HOSTS" ] && rm -f "$KNOWN_HOSTS"
  [ -n "$LISTEN_OUT" ] && rm -f "$LISTEN_OUT"
  echo ">> teardown done (exit $code); if a hard kill left orphans, find them by tag: project=conclave run-id=$RUN_ID (no auto-reaper — delete manually, see header)"
}
# EXIT covers normal + `set -e`; INT/TERM cover Ctrl-C / kill so an orphan never leaks.
trap cleanup EXIT INT TERM

# Per-run known_hosts pins each host key on first connection (TOFU) and verifies it on every
# later call in THIS run (same rationale as measure-cloud.sh: freshly launched boxes in an SG
# scoped to this host's IP; the two-stage median-of-medians cross-check dilutes any poisoned run).
KNOWN_HOSTS="$(mktemp -t conclave-pair-known.XXXXXX)"
SSH_OPTS=(-o StrictHostKeyChecking=accept-new -o UserKnownHostsFile="$KNOWN_HOSTS" \
          -o BatchMode=yes -o ConnectTimeout=10 -o LogLevel=ERROR)

# Common tag block for every resource (`--tag-specifications 'ResourceType=<t>,Tags=[…]'`), so a
# MANUAL cleanup can find any orphan by project + run-id (no auto-reaper is built — see the header).
tags_for() { printf 'ResourceType=%s,Tags=[{Key=Name,Value=conclave-l4-pair},{Key=project,Value=conclave},{Key=run-id,Value=%s}]' "$1" "$RUN_ID"; }

echo ">> [1/8] cross-building static floor + tcp-echo ($TARGET)"
cargo zigbuild --release --target "$TARGET" -p conclave-bench --bin floor >/dev/null
cargo zigbuild --release --target "$TARGET" -p conclave-bench --bin tcp-echo >/dev/null
FLOOR_BIN="target/$TARGET/release/floor"
ECHO_BIN="target/$TARGET/release/tcp-echo"
[ -f "$FLOOR_BIN" ] || { echo "build produced no floor binary" >&2; exit 1; }
[ -f "$ECHO_BIN" ]  || { echo "build produced no tcp-echo binary" >&2; exit 1; }

echo ">> [2/8] provisioning ephemeral access (key pair + SG scoped to this host + CPG)"
KEY_NAME="conclave-pair-$RUN_ID"
# Key file via mktemp (mode 0600 from birth), written under a tight umask, so the private key is
# never world-readable (no write->chmod race, no leaked mktemp base file).
KEY_FILE="$(mktemp -t conclave-pair-key.XXXXXX)"
( umask 077; aws ec2 create-key-pair --key-name "$KEY_NAME" --region "$REGION" \
    --tag-specifications "$(tags_for key-pair)" \
    --query KeyMaterial --output text > "$KEY_FILE" )
MYIP="$(curl -fsS https://checkip.amazonaws.com | tr -d '\n')"
[[ "$MYIP" =~ ^[0-9]{1,3}(\.[0-9]{1,3}){3}$ ]] || { echo "error: could not determine this host's public IP for the SSH SG rule" >&2; exit 1; }
SG_ID="$(aws ec2 create-security-group --group-name "conclave-pair-sg-$RUN_ID" \
  --description "conclave ephemeral L4 pair floor" --region "$REGION" \
  --tag-specifications "$(tags_for security-group)" --query GroupId --output text)"
# SSH from THIS host only. The probe port is authorized LATER, once both PRIVATE IPs are known
# (SPEC §8 D19: the probe traffic is admitted on the pair's private IPs only, never 0.0.0.0/0).
aws ec2 authorize-security-group-ingress --group-id "$SG_ID" --protocol tcp --port 22 \
  --cidr "$MYIP/32" --region "$REGION" >/dev/null

# same-az: one cluster placement group pins both boxes to one AZ (the tightest network placement).
# cross-az: NO placement group (a cross-AZ cluster CPG is invalid); the two AZs are set per-instance.
if [ "$ARM" = "same-az" ]; then
  CPG_NAME="conclave-pair-cpg-$RUN_ID"
  aws ec2 create-placement-group --group-name "$CPG_NAME" --strategy cluster --region "$REGION" \
    --tag-specifications "$(tags_for placement-group)" >/dev/null
fi

AMI="$(aws ssm get-parameters --names /aws/service/ami-amazon-linux-latest/al2023-ami-kernel-default-arm64 \
  --region "$REGION" --query 'Parameters[0].Value' --output text)"
[[ "$AMI" =~ ^ami-[0-9a-f]+$ ]] || { echo "error: could not resolve the AL2023 arm64 AMI id (got: $AMI)" >&2; exit 1; }

# Boot-time self-destruct backstop, baked into BOTH instances: cloud-init schedules a halt
# (a terminate, given instance-initiated-shutdown-behavior=terminate) ~40 min out, so an orphan
# created by a SIGKILL DURING the launch->SSH window self-terminates. `shutdown -h +40` returns
# at once, so cloud-init completes normally. The AWS CLI base64-encodes --user-data for us.
USERDATA="$(printf '#!/bin/bash\nshutdown -h +40\n')"

# Placement flags differ per arm: same-az launches BOTH into the CPG; cross-az launches each into
# its own AZ. Built as arrays so an empty element never becomes a stray "" arg (set -u safe).
placement_args_a=(); placement_args_b=()
if [ "$ARM" = "same-az" ]; then
  placement_args_a=(--placement "GroupName=$CPG_NAME")
  placement_args_b=(--placement "GroupName=$CPG_NAME")
else
  placement_args_a=(--placement "AvailabilityZone=$AZ_A")
  placement_args_b=(--placement "AvailabilityZone=$AZ_B")
fi

launch_box() { # <placement-args…> -> echoes the instance id; the caller registers it in the teardown set
  aws ec2 run-instances --image-id "$AMI" --instance-type "$ITYPE" \
    --key-name "$KEY_NAME" --security-group-ids "$SG_ID" --region "$REGION" --count 1 \
    --instance-initiated-shutdown-behavior terminate --user-data "$USERDATA" "$@" \
    --tag-specifications "$(tags_for instance)" \
    --query 'Instances[0].InstanceId' --output text
}

echo ">> [3/8] launching box A (driver) then box B (echo) — $ARM arm"
# ★ PARTIAL-LAUNCH ATOMICITY ★ — box A's id is captured into the teardown set BEFORE box B is
# launched, so an InsufficientInstanceCapacity (common on the 2nd box under CPG co-location) or
# any other failure launching box B still reaps box A + the CPG + the SG + the key pair.
A_ID="$(launch_box "${placement_args_a[@]}")"
[[ "$A_ID" =~ ^i-[0-9a-f]+$ ]] || { echo "error: box A launch returned no instance id (got: $A_ID)" >&2; exit 1; }
B_ID="$(launch_box "${placement_args_b[@]}")"
[[ "$B_ID" =~ ^i-[0-9a-f]+$ ]] || { echo "error: box B launch returned no instance id (got: $B_ID)" >&2; exit 1; }
aws ec2 wait instance-running --instance-ids "$A_ID" "$B_ID" --region "$REGION"

echo ">> [4/8] recording GROUND-TRUTH placement (control plane) + authorizing the probe port"
# The launcher independently records the ACTUAL placement from the control plane (instance-id, AZ,
# subnet, private IP, public DNS) — the ground truth the AZ cross-check (§7) diffs against what each
# box ANNOUNCES from its own IMDS (sec FIND-L4.0A-3). This is an AUTHENTICATED instrument read
# (rule 8): NO `2>/dev/null`/`|| true`, and every field is shape-validated fail-closed — a malformed
# or empty read REFUSES the run rather than defaulting to a hole.
describe() { # instance-id field-query -> the field value (fail-closed on empty)
  aws ec2 describe-instances --instance-ids "$1" --region "$REGION" \
    --query "Reservations[0].Instances[0].$2" --output text
}
A_AZ="$(describe "$A_ID" 'Placement.AvailabilityZone')"
B_AZ="$(describe "$B_ID" 'Placement.AvailabilityZone')"
A_SUBNET="$(describe "$A_ID" 'SubnetId')"
B_SUBNET="$(describe "$B_ID" 'SubnetId')"
A_PRIV="$(describe "$A_ID" 'PrivateIpAddress')"
B_PRIV="$(describe "$B_ID" 'PrivateIpAddress')"
A_DNS="$(describe "$A_ID" 'PublicDnsName')"
B_DNS="$(describe "$B_ID" 'PublicDnsName')"
for pair in "A_AZ:$A_AZ" "B_AZ:$B_AZ"; do
  [[ "${pair#*:}" =~ ^[a-z]{2,}-[a-z]+-[0-9][a-z]$ ]] || { echo "error: ground-truth ${pair%%:*} malformed: ${pair#*:}" >&2; exit 1; }
done
for pair in "A_PRIV:$A_PRIV" "B_PRIV:$B_PRIV"; do
  [[ "${pair#*:}" =~ ^[0-9]{1,3}(\.[0-9]{1,3}){3}$ ]] || { echo "error: ground-truth ${pair%%:*} malformed: ${pair#*:}" >&2; exit 1; }
done
# Fail-CLOSED on the public DNS name: `describe --output text` prints the literal string `None` for an
# absent field, which a bare `[ -n ]` would PASS (then every SSH targets host `None`). Require the real
# EC2 public-DNS shape so an instance without public DNS (e.g. a non-default VPC) refuses here, loudly.
for pair in "A_DNS:$A_DNS" "B_DNS:$B_DNS"; do
  [[ "${pair#*:}" =~ ^ec2-[0-9-]+\..*\.amazonaws\.com$ ]] || { echo "error: ground-truth ${pair%%:*} is not an EC2 public DNS name (got: ${pair#*:}) — need it to SSH" >&2; exit 1; }
done

# Ground-truth placement sanity per arm (the CPG / the two AZs actually took effect).
if [ "$ARM" = "same-az" ] && [ "$A_AZ" != "$B_AZ" ]; then
  echo "error: same-az arm but the boxes landed in different AZs ($A_AZ vs $B_AZ) — the CPG did not co-locate them" >&2; exit 1
fi
if [ "$ARM" = "cross-az" ] && [ "$A_AZ" = "$B_AZ" ]; then
  echo "error: cross-az arm but both boxes landed in $A_AZ — the requested AZs did not take effect" >&2; exit 1
fi

# Admit the probe port on the pair's PRIVATE IPs only (SPEC §8 D19 — never 0.0.0.0/0). Box A
# connects OUT to box B's listener, so box B needs inbound from A's private IP; B's own /32 is
# authorized too (harmless — only box B listens) so a reconnect from either private IP is admitted.
aws ec2 authorize-security-group-ingress --group-id "$SG_ID" --protocol tcp --port "$PORT" \
  --cidr "$A_PRIV/32" --region "$REGION" >/dev/null
aws ec2 authorize-security-group-ingress --group-id "$SG_ID" --protocol tcp --port "$PORT" \
  --cidr "$B_PRIV/32" --region "$REGION" >/dev/null

echo ">> [5/8] waiting for SSH, shipping binaries, capturing kernel + ENA provenance"
wait_ssh() { # public-dns -> 0 when SSH answers, else fail closed
  local dns="$1"
  for _ in $(seq 1 40); do
    if ssh "${SSH_OPTS[@]}" -i "$KEY_FILE" "ec2-user@$dns" true 2>/dev/null; then return 0; fi
    sleep 5
  done
  return 1
}
wait_ssh "$A_DNS" || { echo "SSH never came up on box A ($A_DNS)" >&2; exit 1; }
wait_ssh "$B_DNS" || { echo "SSH never came up on box B ($B_DNS)" >&2; exit 1; }
scp -q "${SSH_OPTS[@]}" -i "$KEY_FILE" "$FLOOR_BIN" "ec2-user@$A_DNS:/home/ec2-user/floor"
scp -q "${SSH_OPTS[@]}" -i "$KEY_FILE" "$ECHO_BIN"  "ec2-user@$B_DNS:/home/ec2-user/tcp-echo"
A_KREL="$(ssh "${SSH_OPTS[@]}" -i "$KEY_FILE" "ec2-user@$A_DNS" 'uname -r')"
B_KREL="$(ssh "${SSH_OPTS[@]}" -i "$KEY_FILE" "ec2-user@$B_DNS" 'uname -r')"
# ENA adaptive-interrupt-moderation state (cloud NOTE): so the tens-of-µs tail is INTERPRETED,
# not silently "tuned away". `ethtool -c` is a query (no root needed); a box or image without it
# records a NAMED sentinel — NOT a swallowed default (rule 5/8: absent is a fact, not a hole).
capture_ena() { # public-dns -> the primary NIC's coalescing config, or a named UNAVAILABLE
  # `set -o pipefail` on the REMOTE so an ethtool failure is not masked by the trailing `tr` (it
  # would otherwise exit 0 and record a partial line as if the read succeeded — rule 8: an absent
  # fact must surface AS absent, never as a benign default).
  local dns="$1" out
  if out="$(ssh "${SSH_OPTS[@]}" -i "$KEY_FILE" "ec2-user@$dns" \
      'set -o pipefail; dev=$(ip -o -4 route show to default | awk "{print \$5}"); ethtool -c "$dev" | tr "\n" ";"')"; then
    printf '%s' "$out"
  else
    printf 'UNAVAILABLE (ena coalescing read failed on %s)' "$dns"
  fi
}
A_ENA="$(capture_ena "$A_DNS")"
B_ENA="$(capture_ena "$B_DNS")"

echo ">> [6/8] running the floor: box B tcp-echo re-accept loop (x$COUNT) + box A warmup + $RUNS measured"
KREL_NOTE="$ITYPE/AL2023 A[$A_KREL]/B[$B_KREL]/taskset$PIN"
ENVNOTE="$KREL_NOTE arm=$ARM placement=$([ "$ARM" = same-az ] && echo "cpg:$CPG_NAME" || echo "az:$A_AZ+$B_AZ") A=$A_AZ B=$B_AZ"
LISTEN_OUT="$(mktemp -t conclave-pair-listen.XXXXXX)"

# ── Box B: a re-accept loop of EXACTLY $COUNT `tcp-echo --listen` iterations, held open by a
# BACKGROUND ssh so it runs WHILE box A drives its floor runs. Each iteration re-reads its own IMDS
# identity, announces `LISTEN addr=` + `LISTEN identity …`, accepts ONE floor connection, echoes
# until EOF, exits, and the loop rebinds for the next run (std TcpListener sets SO_REUSEADDR, and
# floor RETRIES a refused connect for --listen-timeout, so the rebind gap is invisible). After
# $COUNT connections the loop exits 0 — a self-terminating rendezvous the `wait` below reaps.
q_count="$(printf %q "$COUNT")"; q_baddr="$(printf %q "$B_PRIV:$PORT")"; q_at="$(printf %q "$ACCEPT_TIMEOUT_SECS")"
ssh -T "${SSH_OPTS[@]}" -i "$KEY_FILE" "ec2-user@$B_DNS" \
  "bash -s -- $q_count $q_baddr $q_at" > "$LISTEN_OUT" 2>&1 <<'REMOTE_B' &
set -euo pipefail
count="$1"; addr="$2"; accept_timeout="$3"
chmod +x tcp-echo
cloud-init status --wait >/dev/null 2>&1 || true
for _ in $(seq 1 "$count"); do
  ./tcp-echo --listen "$addr" --accept-timeout "$accept_timeout"
done
REMOTE_B
ECHO_PID=$!

# ── Box A: a full-size discarded warmup (drain boot noise, warm the NIC/cache/frequency) then
# $RUNS measured runs, pinned to the isolated cores. Warmup AND measured use the SAME arm-appropriate
# --rates + --n, so the warmup settles the box against the very grid it will be measured on (and never
# overruns the +40 backstop chasing the loopback default's unsustainable high rates). The warmup is LOUD
# (no `|| true`): a warmup that cannot connect to the peer means the pair rendezvous is broken, and every
# measured run would fail too — fail fast (the one deliberate divergence from the single-box launcher,
# where a discarded warmup is best-effort). Injection-safe: a FIXED script over stdin, every dynamic value
# a printf %q-quoted positional arg.
q_peer="$(printf %q "$B_PRIV:$PORT")"; q_n="$(printf %q "$N")"; q_pin="$(printf %q "$PIN")"
q_env="$(printf %q "$ENVNOTE")"; q_run="$(printf %q "$RUN")"; q_runs="$(printf %q "$RUNS")"
q_ct="$(printf %q "$CONNECT_TIMEOUT_SECS")"; q_rates="$(printf %q "$RATES")"
ssh -T "${SSH_OPTS[@]}" -i "$KEY_FILE" "ec2-user@$A_DNS" \
  "bash -s -- $q_peer $q_n $q_pin $q_env $q_run $q_runs $q_ct $q_rates" <<'REMOTE_A'
set -euo pipefail
peer="$1"; n="$2"; pin="$3"; envnote="$4"; run="$5"; runs="$6"; ct="$7"; rates="$8"
chmod +x floor
cloud-init status --wait >/dev/null 2>&1 || true
# Full discarded warmup sweep (same --rates + --n) — connects to the peer's FIRST re-accept iteration.
taskset -c "$pin" ./floor --probe tcp --peer "$peer" --listen-timeout "$ct" --rates "$rates" --out /tmp/warmup.json --n "$n" --env-note warmup --run warmup >/dev/null 2>&1
for j in $(seq 1 "$runs"); do
  taskset -c "$pin" ./floor --probe tcp --peer "$peer" --listen-timeout "$ct" --rates "$rates" --out "/tmp/measure-$j.json" --n "$n" --env-note "$envnote" --run "${run}-r$j"
done
REMOTE_A

# Reap box B's re-accept loop. It should have served exactly $COUNT connections and exited 0; a
# non-zero status means the peer did not serve every run cleanly, so the measurement's integrity
# is in doubt — fail closed rather than publish it.
echo_status=0; wait "$ECHO_PID" || echo_status=$?; ECHO_PID=""
[ "$echo_status" = 0 ] || { echo "error: box B tcp-echo re-accept loop exited $echo_status — the peer did not serve all $COUNT runs cleanly" >&2; exit 1; }

echo ">> [7/8] pulling artifacts + AZ cross-check (ground truth vs announced vs derived label)"
mkdir -p "$OUT"
for j in $(seq 1 "$RUNS"); do
  scp -q "${SSH_OPTS[@]}" -i "$KEY_FILE" "ec2-user@$A_DNS:/tmp/measure-$j.json" "$OUT/run-$j.json"
done
cp "$LISTEN_OUT" "$OUT/peer-listen.txt"

# The peer's ANNOUNCED AZ (from tcp-echo's `LISTEN identity … az=<x>` stdout line) vs the control
# plane's ground truth — the backstop for the self-reported AZ half of the metric (sec FIND-L4.0A-3).
# grep in an `if`/`$( )` does not trip set -e; a missing line yields an empty ANNOUNCED_B and refuses.
ANNOUNCED_B="$(awk '/LISTEN identity/ { for (i=1;i<=NF;i++) if ($i ~ /^az=/) { sub(/^az=/,"",$i); print $i; exit } }' "$LISTEN_OUT")"
[ -n "$ANNOUNCED_B" ] || { echo "error: box B announced no venue identity (no 'LISTEN identity … az=' line) — cannot cross-check the AZ" >&2; exit 1; }
[ "$ANNOUNCED_B" = "$B_AZ" ] || { echo "error: box B ANNOUNCED az=$ANNOUNCED_B but the control plane placed it in $B_AZ — the peer's self-reported AZ disagrees with ground truth (RC8: refusing a mislabelled venue)" >&2; exit 1; }

# The metric floor DERIVED from both ends' IMDS identity (`venue_metric`) must match what the
# ground-truth placement says this arm should record — the strongest cross-check: a peer that lied
# about its AZ would make the derived label disagree with the launcher's independent observation.
if [ "$ARM" = "same-az" ]; then EXPECT_METRIC="tcp-crossnode-rt"; else EXPECT_METRIC="tcp-crossaz-rt"; fi
for j in $(seq 1 "$RUNS"); do
  if ! grep -q "\"metric\": \"$EXPECT_METRIC\"" "$OUT/run-$j.json"; then
    echo "error: run-$j.json did not record the expected metric $EXPECT_METRIC for the $ARM arm — the driver-derived venue label disagrees with the ground-truth placement" >&2; exit 1
  fi
done

echo ">> [8/8] writing provenance -> $OUT/provenance.txt"
{
  echo "# Conclave L4.0 cross-node RTT floor — pair provenance"
  echo "run-id:        $RUN_ID"
  echo "run:           $RUN"
  echo "arm:           $ARM"
  echo "expect-metric: $EXPECT_METRIC"
  echo "region:        $REGION"
  echo "itype:         $ITYPE"
  echo "pin:           $PIN"
  echo "runs (M):      $RUNS"
  echo "n:             $N"
  echo "port:          $PORT"
  echo "ami:           $AMI"
  echo "placement:     $([ "$ARM" = same-az ] && echo "cluster-placement-group=$CPG_NAME" || echo "cross-az (no placement group)")"
  echo "sg:            $SG_ID"
  echo "env-note:      $ENVNOTE"
  echo "-- box A (driver) --   instance=$A_ID az=$A_AZ subnet=$A_SUBNET private-ip=$A_PRIV kernel=$A_KREL"
  echo "-- box B (echo)   --   instance=$B_ID az=$B_AZ subnet=$B_SUBNET private-ip=$B_PRIV kernel=$B_KREL"
  echo "az-cross-check: box B announced az=$ANNOUNCED_B == ground-truth $B_AZ (OK); derived metric == $EXPECT_METRIC (OK)"
  echo "ena-moderation A: $A_ENA"
  echo "ena-moderation B: $B_ENA"
  echo "peer-announced-identity (box B LISTEN identity line):"
  grep 'LISTEN identity' "$LISTEN_OUT" || echo "  (none captured)"
} > "$OUT/provenance.txt"

echo ">> $RUNS measurement(s) + provenance written to $OUT/ (arm: $ARM, metric: $EXPECT_METRIC, run: $RUN-r1..-r$RUNS)"
