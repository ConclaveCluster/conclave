#!/usr/bin/env bash
# Conclave — record an authoritative floor measurement on an ephemeral, pinned ARM
# Graviton box (SPEC §8 D10: the dev laptop's tail is not reproducible; authoritative
# baselines/drift runs happen on a tuned, single-tenant Graviton spun on-demand,
# measured, and destroyed after every run).
#
# Flow: cross-build a static floor binary -> launch a c7g.xlarge from a frozen config
# (fixed instance type + latest AL2023 arm64 AMI + taskset pinning) WITH a boot-time
# self-destruct backstop baked into cloud-init user-data -> ship it -> a throwaway
# FULL-SIZE warmup sweep (same --n as the record, so the cold box fully settles) -> the
# MEASURED run pinned to isolated cores -> pull the artifact back -> ALWAYS tear it down.
#
# Economy: the instance lives only for the run; an EXIT/INT/TERM trap terminates it and
# deletes the ephemeral key pair + security group even on failure or Ctrl-C, and the
# cloud-init `shutdown -h +40` backstop — armed at FIRST BOOT, so it covers the whole
# launch->SSH-ready window that no SSH-based backstop could — self-terminates any orphan
# even if the orchestrator is SIGKILLed before the trap runs (--keep cancels it on
# connect). With instance-initiated-shutdown-behavior=terminate the halt is a terminate.
#
# Usage:
#   scripts/measure-cloud.sh --out <path> [--probe ring] [--n N] [--run ID] [--runs M] [--keep]
#
# --runs M (default 1) records M back-to-back measured runs on the SAME box after one
# shared full-size warmup — the M runs a box contributes to the D10 two-stage baseline
# (spec v1.3: N boxes × M runs). With --runs 1 (the default), --out is the exact output
# FILE and behaviour is unchanged. With --runs >1, --out is a DIRECTORY into which the M
# artifacts land as run-1.json … run-M.json (run ids "${RUN}-r1" … "${RUN}-rM"), for
# `record-baseline` to collect as one `assemble-baseline --box` group.
# Env overrides (the frozen config — change deliberately, it moves the floor):
#   CONCLAVE_BENCH_REGION (us-east-1)  CONCLAVE_BENCH_ITYPE (c7g.xlarge)
#   CONCLAVE_BENCH_PIN (2,3)
#
# --keep stops (not terminates) the instance after the run and prints its id, for
# fast reuse; run with `--destroy <id>` to fully remove a kept instance.
set -euo pipefail

REGION="${CONCLAVE_BENCH_REGION:-us-east-1}"
ITYPE="${CONCLAVE_BENCH_ITYPE:-c7g.xlarge}"
PIN="${CONCLAVE_BENCH_PIN:-2,3}"
TARGET="aarch64-unknown-linux-musl"

PROBE="ring"; OUT=""; N="1000000"; RUN="cloud-$(date +%Y%m%dT%H%M%S)"; RUNS="1"; KEEP=0; IDLE=""
while [ $# -gt 0 ]; do
  case "$1" in
    --probe) PROBE="$2"; shift 2 ;;
    --out) OUT="$2"; shift 2 ;;
    --n) N="$2"; shift 2 ;;
    --run) RUN="$2"; shift 2 ;;
    --runs) RUNS="$2"; shift 2 ;;
    # OPTIONAL, `log` probe only: the injected duty idle strategy (SPEC §12 L2, D13). Empty
    # (default) ⇒ no --idle flag reaches floor ⇒ the committed BusySpin baseline path, byte-
    # identical for every other probe. `backoff` records the disclosed (non-gating) sweep.
    --idle) IDLE="$2"; shift 2 ;;
    --keep) KEEP=1; shift ;;
    --destroy) # fully remove a previously --kept instance and exit
      aws ec2 terminate-instances --instance-ids "$2" --region "$REGION" >/dev/null
      echo ">> terminating $2"; exit 0 ;;
    *) echo "unknown arg: $1" >&2; exit 2 ;;
  esac
done
[ -n "$OUT" ] || { echo "error: --out <path> is required" >&2; exit 2; }

# Validate every value that will reach the remote command line (defence in depth on top
# of the printf %q quoting below): a strict allowlist for the structural args.
[[ "$PROBE" =~ ^[a-z][a-z0-9-]*$ ]] || { echo "error: invalid --probe (allowlist [a-z0-9-])" >&2; exit 2; }
[[ "$N" =~ ^[0-9]+$ ]]              || { echo "error: invalid --n (digits only)" >&2; exit 2; }
[[ "$RUNS" =~ ^[1-9][0-9]*$ ]]     || { echo "error: invalid --runs (positive integer)" >&2; exit 2; }
[[ -z "$IDLE" || "$IDLE" =~ ^(spin|backoff)$ ]] || { echo "error: invalid --idle (spin|backoff, or empty)" >&2; exit 2; }
[[ "$PIN" =~ ^[0-9]+(,[0-9]+)*$ ]] || { echo "error: invalid pin (comma-separated cpu ids)" >&2; exit 2; }

# ---- guaranteed teardown (armed BEFORE any temp file or cloud resource exists) ----
INSTANCE_ID=""; SG_ID=""; KEY_NAME=""; KEY_FILE=""; KNOWN_HOSTS=""
cleanup() {
  local code=$?
  set +e
  if [ -n "$INSTANCE_ID" ] && [ "$KEEP" = 0 ]; then
    echo ">> terminating $INSTANCE_ID"
    aws ec2 terminate-instances --instance-ids "$INSTANCE_ID" --region "$REGION" >/dev/null 2>&1
    aws ec2 wait instance-terminated --instance-ids "$INSTANCE_ID" --region "$REGION" 2>/dev/null
  elif [ -n "$INSTANCE_ID" ] && [ "$KEEP" = 1 ]; then
    echo ">> stopping (kept) $INSTANCE_ID — reuse or: scripts/measure-cloud.sh --destroy $INSTANCE_ID"
    aws ec2 stop-instances --instance-ids "$INSTANCE_ID" --region "$REGION" >/dev/null 2>&1
  fi
  if [ -n "$SG_ID" ] && [ "$KEEP" = 0 ]; then
    for _ in 1 2 3 4 5 6; do aws ec2 delete-security-group --group-id "$SG_ID" --region "$REGION" 2>/dev/null && break; sleep 5; done
  fi
  [ -n "$KEY_NAME" ] && [ "$KEEP" = 0 ] && aws ec2 delete-key-pair --key-name "$KEY_NAME" --region "$REGION" >/dev/null 2>&1
  [ -n "$KEY_FILE" ] && rm -f "$KEY_FILE"
  [ -n "$KNOWN_HOSTS" ] && rm -f "$KNOWN_HOSTS"
  echo ">> teardown done (exit $code)"
}
# EXIT covers normal + `set -e`; INT/TERM cover Ctrl-C / kill so an orphan never leaks.
trap cleanup EXIT INT TERM

# Per-run known_hosts pins the host key on first connection (TOFU) and verifies it on
# every later call in THIS run, so a mid-run key swap is caught. Residual risk: a MITM
# present from the very first connection cannot be detected by TOFU — accepted because
# the box is freshly launched by us into an SSH SG scoped to this host's IP, and the
# two-stage median-of-medians cross-check (record-baseline) further dilutes any single
# poisoned run.
KNOWN_HOSTS="$(mktemp -t conclave-bench-known.XXXXXX)"
# The same missing liveness bound this option set had in `measure-cloud-pair.sh` (FIND-16-1):
# `ConnectTimeout` bounds only connection setup and the initial handshake, and `ServerAliveInterval`
# defaults to 0, so an established `ssh`/`scp` that stalls hangs until OS TCP keepalive (~7200 s).
#
# The EXPOSURE HERE IS MILDER and is stated accurately rather than copied: this script's `cleanup()`
# makes no ssh/scp call at all — it goes straight to `terminate-instances` — so a stall cannot block the
# teardown the way it can in the pair launcher. What it does block is the RUN, which then never reaches
# its trap; the `shutdown -h +40` backstop is the operative mitigation, and it covers the soft case. The
# bound turns a 40-minute burn into a ~60 s failure.
#
# ★ IT IS NOT "FREE", AND THIS IS THE D10 RULER — so the cost is DERIVED, not asserted (FIND-19-1). ★
# Per `ssh_config(5)`, `ServerAliveInterval` fires after N seconds with NO DATA RECEIVED FROM THE SERVER.
# The warmup and ALL M measured runs execute inside ONE `ssh -T` session below, and `floor` emits only at
# rate boundaries — so keepalives fire INSIDE a measured rate and wake sshd on the box under measurement.
# Derived from the committed anchors (`n/rate` seconds of server silence, one exchange per 15 s):
#
#   fdatasync-page-write  25 ops/s, n=5000  -> 200 s per rate -> ~13 exchanges WITHIN one measured rate
#   fdatasync-page-write 100 ops/s, n=5000  ->  50 s per rate ->  ~3 exchanges WITHIN one measured rate
#   a 10k socket anchor      n=200000       ->  20 s per rate ->  ~1 exchange per 150 000 samples
#
# An sshd wake is µs-scale. Against fdatasync's ms-scale operations it is invisible; against the socket
# anchors it is ~1 perturbed sample in 150 000 — the p99.999 tier, which D12 treats as DISCLOSED-ONLY and
# does not gate. So: not a gated-tier effect, and now derived rather than waved away as costless. If a
# future probe's committed grid puts a rate where 1-in-150k lands inside a GATED percentile, this bound
# must be re-derived before that baseline is recorded.
SSH_OPTS=(-o StrictHostKeyChecking=accept-new -o UserKnownHostsFile="$KNOWN_HOSTS" \
          -o BatchMode=yes -o ConnectTimeout=10 \
          -o ServerAliveInterval=15 -o ServerAliveCountMax=4 -o LogLevel=ERROR)

echo ">> [1/6] cross-building static floor ($TARGET)"
cargo zigbuild --release --target "$TARGET" -p conclave-bench --bin floor >/dev/null
BIN="target/$TARGET/release/floor"
[ -f "$BIN" ] || { echo "build produced no binary" >&2; exit 1; }

# shm + tcp + session floors ONLY: each spawns a separate peer PROCESS (`shm-echo` / `tcp-echo` /
# `conclave-node`), so cross-build that too and ship it NEXT TO floor (below) under its own name, so
# floor's current_exe()-relative resolution finds it. ECHO_NAME/ECHO_BIN stay empty for every other
# probe ⇒ ring/udp/fdatasync/log are byte-identical to before.
ECHO_NAME=""; ECHO_BIN=""
case "$PROBE" in
  shm) ECHO_NAME="shm-echo" ;;
  tcp) ECHO_NAME="tcp-echo" ;;
  session) ECHO_NAME="conclave-node" ;;
esac
if [ -n "$ECHO_NAME" ]; then
  cargo zigbuild --release --target "$TARGET" -p conclave-bench --bin "$ECHO_NAME" >/dev/null
  ECHO_BIN="target/$TARGET/release/$ECHO_NAME"
  [ -f "$ECHO_BIN" ] || { echo "build produced no $ECHO_NAME binary" >&2; exit 1; }
fi

echo ">> [2/6] provisioning ephemeral access (key pair + SG scoped to this host)"
SUFFIX="$(date +%s)-$$"
KEY_NAME="conclave-bench-$SUFFIX"
# Create the key file via mktemp (mode 0600 from birth) and write into it under a tight
# umask, so the private key is NEVER world-readable — no write->chmod race and no leaked
# mktemp base file (the path IS the file we clean up), unlike a `$(mktemp).pem` suffix.
KEY_FILE="$(mktemp -t conclave-bench-key.XXXXXX)"
( umask 077; aws ec2 create-key-pair --key-name "$KEY_NAME" --region "$REGION" \
    --query KeyMaterial --output text > "$KEY_FILE" )
MYIP="$(curl -fsS https://checkip.amazonaws.com | tr -d '\n')"
SG_ID="$(aws ec2 create-security-group --group-name "conclave-bench-sg-$SUFFIX" \
  --description "conclave ephemeral bench ssh" --region "$REGION" --query GroupId --output text)"
aws ec2 authorize-security-group-ingress --group-id "$SG_ID" --protocol tcp --port 22 \
  --cidr "$MYIP/32" --region "$REGION" >/dev/null
AMI="$(aws ssm get-parameters --names /aws/service/ami-amazon-linux-latest/al2023-ami-kernel-default-arm64 \
  --region "$REGION" --query 'Parameters[0].Value' --output text)"

echo ">> [3/6] launching $ITYPE (frozen config; AMI $AMI)"
# Boot-time self-destruct backstop: cloud-init runs this as root on first boot and
# schedules a halt (which terminates, given instance-initiated-shutdown-behavior=
# terminate) ~40 min out — so an orphan created by a SIGKILL DURING the launch->SSH
# window still self-terminates. `shutdown -h +40` returns immediately, so cloud-init
# still completes normally. The AWS CLI base64-encodes --user-data for us.
USERDATA="$(printf '#!/bin/bash\nshutdown -h +40\n')"
INSTANCE_ID="$(aws ec2 run-instances --image-id "$AMI" --instance-type "$ITYPE" \
  --key-name "$KEY_NAME" --security-group-ids "$SG_ID" --region "$REGION" --count 1 \
  --instance-initiated-shutdown-behavior terminate --user-data "$USERDATA" \
  --tag-specifications 'ResourceType=instance,Tags=[{Key=Name,Value=conclave-bench-ephemeral},{Key=project,Value=conclave}]' \
  --query 'Instances[0].InstanceId' --output text)"
aws ec2 wait instance-running --instance-ids "$INSTANCE_ID" --region "$REGION"
PUBDNS="$(aws ec2 describe-instances --instance-ids "$INSTANCE_ID" --region "$REGION" \
  --query 'Reservations[0].Instances[0].PublicDnsName' --output text)"

echo ">> [4/6] waiting for SSH on $PUBDNS"
ready=0
for _ in $(seq 1 40); do
  if ssh "${SSH_OPTS[@]}" -i "$KEY_FILE" "ec2-user@$PUBDNS" true 2>/dev/null; then ready=1; break; fi
  sleep 5
done
[ "$ready" = 1 ] || { echo "SSH never came up" >&2; exit 1; }

# The boot-time backstop (cloud-init `shutdown -h +40`) is already armed. When --keep,
# the operator wants to reuse the box, so cancel the scheduled halt now that we have
# connected; a non-keep run leaves it armed (belt to the EXIT-trap teardown's braces).
if [ "$KEEP" = 1 ]; then
  echo ">> --keep: cancelling the boot-time self-destruct backstop"
  ssh "${SSH_OPTS[@]}" -i "$KEY_FILE" "ec2-user@$PUBDNS" 'sudo shutdown -c' >/dev/null 2>&1 || \
    echo "!! warning: could not cancel the self-destruct backstop; the kept box will halt ~40 min after boot" >&2
fi

echo ">> [5/6] shipping binary + full-size warmup + measured run (pinned to cores $PIN)"
scp -q "${SSH_OPTS[@]}" -i "$KEY_FILE" "$BIN" "ec2-user@$PUBDNS:/home/ec2-user/floor"
# shm/tcp ONLY: ship the echo peer NEXT TO floor (/home/ec2-user/$ECHO_NAME) so floor's
# current_exe()-relative resolution finds it. Empty ECHO_BIN ⇒ skipped (byte-identical).
[ -n "$ECHO_BIN" ] && scp -q "${SSH_OPTS[@]}" -i "$KEY_FILE" "$ECHO_BIN" "ec2-user@$PUBDNS:/home/ec2-user/$ECHO_NAME"
KREL="$(ssh "${SSH_OPTS[@]}" -i "$KEY_FILE" "ec2-user@$PUBDNS" 'uname -r')"
ENVNOTE="$ITYPE/AL2023 $KREL/taskset$PIN"

# fdatasync floor ONLY (ring/udp untouched): the scratch MUST live on durable block
# storage, never tmpfs (RAM) — on tmpfs the kernel wires fdatasync to noop_fsync, so the
# recorded number would be a RAM write mislabelled as an EBS durability floor (Round-2
# FIND-1-1/1-3). Probe the backing mount of the fixed `/var/tmp` scratch dir on the remote
# box, REFUSE tmpfs (fail-closed — a fabricated no-op number is worse than no number), and
# record the backing device+fstype (the dominant durability variable) in provenance.
SCRATCH_DIR=""
case "$PROBE" in
  fdatasync)
    SCRATCH_DIR="/var/tmp"
    # findmnt -T resolves the mount backing the target path; -no SOURCE,FSTYPE prints just
    # "<device> <fstype>". SCRATCH_DIR is a fixed literal, printf %q-quoted defensively.
    SCRATCH_MNT="$(ssh "${SSH_OPTS[@]}" -i "$KEY_FILE" "ec2-user@$PUBDNS" \
      "findmnt -no SOURCE,FSTYPE -T $(printf %q "$SCRATCH_DIR")")"
    SCRATCH_FSTYPE="$(echo "$SCRATCH_MNT" | awk '{print $NF}')"
    [ "$SCRATCH_FSTYPE" != "tmpfs" ] || {
      echo "error: fdatasync scratch dir $SCRATCH_DIR is tmpfs (RAM) on the remote box — fdatasync would be a no-op; refusing to record a fabricated durability floor" >&2
      exit 1
    }
    ENVNOTE="$ENVNOTE scratch=$SCRATCH_DIR[$SCRATCH_MNT]"
    ;;
esac

# Injection-safe remote execution: a FIXED script is fed over stdin (`bash -s`), and every
# dynamic value is passed as a positional arg, each printf %q-quoted into the command line
# so a quote/space/metachar in a value (e.g. --run, or the box's uname) can never break out
# of its argument. The warmup sweep uses the SAME --n as the record so the box fully settles.
# ONE warmup then $RUNS measured runs on the SAME box: for --runs 1 the single run is written
# to /tmp/measure.json with run id "$run" (unchanged); for --runs >1 each run j lands at
# /tmp/measure-$j.json with run id "${run}-r$j".
q_probe="$(printf %q "$PROBE")"; q_n="$(printf %q "$N")"; q_pin="$(printf %q "$PIN")"
q_env="$(printf %q "$ENVNOTE")"; q_run="$(printf %q "$RUN")"; q_runs="$(printf %q "$RUNS")"
# The scratch dir (empty for ring/udp, /var/tmp for fdatasync) is a 7th positional; the
# remote script adds `--scratch-dir` to floor only when it is non-empty, so ring/udp
# invocations stay byte-identical.
q_scratch="$(printf %q "$SCRATCH_DIR")"
# The idle strategy (empty for every probe but a `log --idle backoff` disclosed sweep) is an
# 8th positional; the remote adds `--idle` to floor only when non-empty ⇒ byte-identical otherwise.
q_idle="$(printf %q "$IDLE")"
# The echo peer name (empty for every probe but shm/tcp) is a 9th positional; the remote makes
# it executable only when non-empty ⇒ byte-identical otherwise.
q_echo="$(printf %q "$ECHO_NAME")"
ssh -T "${SSH_OPTS[@]}" -i "$KEY_FILE" "ec2-user@$PUBDNS" \
  "bash -s -- $q_probe $q_n $q_pin $q_env $q_run $q_runs $q_scratch $q_idle $q_echo" <<'REMOTE'
set -euo pipefail
probe="$1"; n="$2"; pin="$3"; envnote="$4"; run="$5"; runs="$6"; scratchdir="$7"; idle="${8:-}"; echoname="${9:-}"
chmod +x floor
# shm/tcp ONLY: the echo peer was shipped next to floor under its own name; make it executable
# too (scp does not preserve the +x bit). Empty echoname (every other probe) skips this ⇒
# byte-identical.
[ -n "$echoname" ] && chmod +x "$echoname"
cloud-init status --wait >/dev/null 2>&1 || true
# fdatasync passes --scratch-dir (durable block storage, verified non-tmpfs above); ring/udp
# pass an empty scratchdir ⇒ no extra flag ⇒ byte-identical to before.
scratch_args=()
[ -n "$scratchdir" ] && scratch_args=(--scratch-dir "$scratchdir")
# idle_args is empty for every committed baseline (⇒ floor's default BusySpin); a `log --idle
# backoff` disclosed sweep adds `--idle backoff`. Empty ⇒ byte-identical to before this flag.
idle_args=()
[ -n "$idle" ] && idle_args=(--idle "$idle")
# Full discarded warmup sweep (same --n): drain boot noise, warm caches, settle frequency.
taskset -c "$pin" ./floor --probe "$probe" "${scratch_args[@]}" "${idle_args[@]}" --out /tmp/warmup.json --n "$n" --env-note warmup --run warmup >/dev/null 2>&1 || true
if [ "$runs" -eq 1 ]; then
  # Single recorded run — byte-identical to the pre-`--runs` behaviour.
  taskset -c "$pin" ./floor --probe "$probe" "${scratch_args[@]}" "${idle_args[@]}" --out /tmp/measure.json --n "$n" --env-note "$envnote" --run "$run"
else
  # $runs back-to-back recorded runs on the same settled box (distinct run ids).
  for j in $(seq 1 "$runs"); do
    taskset -c "$pin" ./floor --probe "$probe" "${scratch_args[@]}" "${idle_args[@]}" --out "/tmp/measure-$j.json" --n "$n" --env-note "$envnote" --run "${run}-r$j"
  done
fi
REMOTE

if [ "$RUNS" -eq 1 ]; then
  echo ">> [6/6] pulling artifact -> $OUT"
  scp -q "${SSH_OPTS[@]}" -i "$KEY_FILE" "ec2-user@$PUBDNS:/tmp/measure.json" "$OUT"
  echo ">> measurement written to $OUT (env: $ENVNOTE, run: $RUN)"
else
  echo ">> [6/6] pulling $RUNS artifacts -> $OUT/"
  mkdir -p "$OUT"
  for j in $(seq 1 "$RUNS"); do
    scp -q "${SSH_OPTS[@]}" -i "$KEY_FILE" "ec2-user@$PUBDNS:/tmp/measure-$j.json" "$OUT/run-$j.json"
  done
  echo ">> $RUNS measurements written to $OUT/ (env: $ENVNOTE, run: $RUN-r1..-r$RUNS)"
fi
