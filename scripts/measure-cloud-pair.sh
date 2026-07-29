#!/usr/bin/env bash
# Conclave — record the authoritative CROSS-NODE TCP RTT floor on an ephemeral PAIR of
# pinned ARM Graviton boxes (SPEC §8 D19: the cross-node measurement venue = two bare
# c7g.xlarge launched and destroyed TOGETHER; L4.0-FLOOR-DESIGN.md §4). This is the pair-mode
# sibling of scripts/measure-cloud.sh. The pair TOPOLOGY is not folded into that single-box path — it
# keeps its own launch, rendezvous and teardown, so the RECORDING PATH every committed same-host baseline
# was produced through is unchanged. (An earlier version of this line claimed the single-box launcher was
# "NOT touched"; that stopped being true at FIND-16-1, which added the same `ServerAliveInterval` liveness
# bound there. The change is COMMENT plus two `ssh` options; the measured `floor` invocation, its flags
# and the remote schedule are untouched — verify with `git diff HEAD -- scripts/measure-cloud.sh`, and see
# that file's own note for the derivation of what the keepalives do and do not perturb. No line count is
# quoted here on purpose: the first draft of this trail said "11 insertions" and was already wrong by the
# end of the round that wrote it, because the derivation was then added to that same file.) The lower-risk choice stands: the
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
# ★ THREE CELLS (--cell), one launcher (L4.1b design §4) ★
#   * tcp-floor    (DEFAULT, the L4.0 floor — UNCHANGED): box B `tcp-echo --listen`, box A
#     `floor --probe tcp --peer`. Records tcp-crossnode-rt / tcp-crossaz-rt.
#   * repl-ack     (L4.1b cell 1): box B `conclave-follower --listen` (a STATEFUL FollowerNode —
#     tcp-echo is stateless and cannot serve the replication leg), box A `floor --probe repl --peer`.
#     Records repl-ack-rt, diffed D4 against the committed tcp-crossnode-rt wire floor.
#   * session-repl (L4.1b cell 2): box B the same `conclave-follower`, box A `floor --probe session
#     --follower-peer` in the DEFAULT spawn path (the exact loopback client edge the committed
#     session-tcp-rt baseline was recorded through) whose spawned conclave-node composes a LeaderNode.
#     Records session-tcp-repl-rt — the honest price of the added replication duty.
# Both replication cells are SAME-AZ ONLY under this campaign (design §F4): a cross-AZ replication arm
# has a reserved name but no ratified basis, and the cell-2 child REFUSES a cross-AZ venue outright.
# Box B's --log-capacity is a SHELL number, so both replication cells hold it against an EXECUTABLE
# oracle: box B announces its region in its preamble and box A REFUSES the sweep before measuring if it
# is smaller than the sweep needs (CLAUDE.md rule 7 — two processes, one arithmetic, checked by code).
#
# Usage:
#   scripts/measure-cloud-pair.sh --out <dir> --rates <csv> [--cell tcp-floor|repl-ack|session-repl]
#                                 [--arm same-az|cross-az] [--n N] [--runs M] [--run ID] [--port PORT]
#                                 [--log-capacity BYTES] [--validate-only]
#
# --validate-only runs every LOCAL check (shape, cell/arm legality, the D4-basis grid intersection, the
# projected wall-clock) and then EXITS 0 without building or launching anything. Use it to dry-run a
# campaign's arguments for $0; the offline test suite uses it so it can exercise both the refusals AND
# their differential controls without ever reaching a paid resource.
#
# --out is ALWAYS a DIRECTORY (a pair produces M artifacts + the peer's announced identity +
# a provenance file). --runs M (default 1) is the M runs this pair contributes to the D10
# two-stage N=7 pairs × M=3 (SPEC §8 D19). The measured artifacts land as run-1.json …
# run-M.json (run ids "${RUN}-r1" … "${RUN}-rM").
#
# ★ GRID VALIDATION — --rates is REQUIRED, MEASURED, and (for a LAYER cell) held against its D4 BASIS. ★
#
# A layer is gated by DIFFING it against a baseline, and `drift-gate` compares only the offered rates the
# two curves SHARE: a candidate whose grid misses the basis entirely returns DisjointGrid, and an entire
# 7-pair paid arm is then ungatable. The fixed-grid probes get that guarantee for free (a layer reuses its
# floor's committed grid by construction); `--probe repl` deliberately has NO committed grid, so the
# guarantee is replaced by an EXECUTABLE one: this launcher reads the cell's basis baseline and REFUSES
# unless --rates intersects it in at least MIN_SHARED_RATES points, before creating any cloud resource.
#   * repl-ack     -> bench/baselines/tcp-crossnode-rt.json  (rates 1000,3000,6000,10000)
#   * session-repl -> bench/baselines/session-tcp-rt.json     (rates 10000,50000)
# So the PASS-2 pruning below must prune WITHIN the basis's band, not merely below the measured ceiling.
# For the session-repl cell that means the committed session grid itself — and with `MIN_SHARED_RATES=2`
# against a TWO-rate basis, BOTH `10000` and `50000` must be present, not either (the grid check refuses
# a session-repl `--rates` sharing fewer than two).
#
# A cross-node TCP ping-pong is single-in-flight, so its throughput ceiling is ~1/RTT: same-AZ
# (~50-100 µs) sustains ~10-20k rt/s, cross-AZ (~0.5-1 ms) only ~1-2k rt/s. `floor --probe tcp`'s
# committed grid [10k,50k,400k,800k] is LOOPBACK-tuned — every one of those rates is UNSUSTAINABLE
# on a real wire, so the default sweep would yield no AC7-valid sustained point AND overrun the +40
# cloud-init backstop chasing rates the physics forbids. So the campaign (task #90) works in TWO passes:
#   PASS 1 — SMOKE ceiling probe: one cheap short-`--n` (e.g. 5-25k) run per arm over a WIDE low
#     candidate grid, e.g. `--rates 200,500,1000,2000,5000,10000,20000 --n 20000`. Read the
#     `RUN VALID` machine lines off floor's stdout — the highest sustained rate is the arm's ceiling.
#   PASS 2 — CAMPAIGN: pass a PRUNED grid as `--rates` to the N=7×M=3 run. "Pruned" means two things at
#     once, and BOTH are now enforced below rather than left to judgement:
#       (a) it must INTERSECT the cell's D4 basis grid (see GRID VALIDATION above), or the arm is
#           UNGATABLE. So it BRACKETS the ceiling with basis rates rather than sitting strictly below it —
#           design §F3(iii) is explicit that the open-loop grid is what LOCATES the ceiling, and a rate
#           beyond it is a legitimate DISCLOSED `RUN INVALID` data point, not a mistake to be avoided.
#           (This corrects the earlier "strictly BELOW that ceiling" guidance, which contradicted §F3(iii)
#           and would have pruned a `repl-ack` grid away from its own basis.)
#       (b) its projected wall-clock must fit the `shutdown -h +40` self-destruct backstop. Per-rate cost
#           is `samples_for_rate(rate, --n) / rate` where `samples_for_rate = min(n, max(50000, rate*30))`
#           — ~30 s for any rate at or above ~1667/s, but GROWING as `50000/rate` BELOW that (250 s at
#           200/s, 500 s at 100/s). A single low bracketing anchor can therefore blow the window on its
#           own, which the old "~30-50 s/rate" cost model hid. The projection is computed from that exact
#           arithmetic (warmup + M runs) and REFUSED before any cloud resource exists.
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

# Each accept on box B (a `tcp-echo --listen` iteration, or one turn of `conclave-follower`'s own
# re-accept loop) waits this long for the NEXT box-A run to connect before failing CLOSED. Generous
# enough to cover the cold box's boot + cloud-init + first connect; between runs a re-bind (or a
# re-accept) is milliseconds, so this only ever bounds the FIRST accept in practice.
ACCEPT_TIMEOUT_SECS="120"
# How long box A's floor RETRIES a refused connect (floor --listen-timeout) — covers the peer's
# re-bind gap between runs. floor's own default is 30 s; passed explicitly so the flag is real
# and validated by bench/tests/shell_invocations.rs (rule 2).
CONNECT_TIMEOUT_SECS="30"

# Box B's follower region for the replication cells. Generous by ~10x over a 5-rate x 200k-sample sweep
# (~24 MB of 24-byte command frames), because the log NEVER wraps and an undersized region fails box B
# closed MID-SWEEP. It is not a guess dressed as a measurement: box A holds this ANNOUNCED number
# against its own computed requirement and refuses BEFORE measuring if it falls short.
LOG_CAPACITY_DEFAULT="268435456"

# Box B's WAIT REGIME for the replication cells (D13). SPIN, and passed EXPLICITLY rather than left to
# the binary's default, so the regime a curve was recorded under is stamped in provenance. The D4 basis
# `tcp-crossnode-rt`'s peer BLOCKS in `read_exact` and is kernel-woken; a peer parking on the
# arrival-blind backoff ladder (up to 1 ms) would add that park to the 68-86 us p99.9 the diff gates,
# invisibly to both D4 axes (at saturation the ladder never escalates). Changing this changes the floor.
PEER_IDLE="spin"

CELL="tcp-floor"; ARM="same-az"; OUT=""; N="200000"; RUN="pair-$(date +%Y%m%dT%H%M%S)"; RUNS="1"; PORT="9000"
RATES=""; LOG_CAPACITY="$LOG_CAPACITY_DEFAULT"; VALIDATE_ONLY="0"
while [ $# -gt 0 ]; do
  case "$1" in
    --cell)  CELL="$2"; shift 2 ;;
    --arm)   ARM="$2"; shift 2 ;;
    --out)   OUT="$2"; shift 2 ;;
    --n)     N="$2"; shift 2 ;;
    --rates) RATES="$2"; shift 2 ;;
    --run)   RUN="$2"; shift 2 ;;
    --runs)  RUNS="$2"; shift 2 ;;
    --port)  PORT="$2"; shift 2 ;;
    --log-capacity) LOG_CAPACITY="$2"; shift 2 ;;
    --validate-only) VALIDATE_ONLY="1"; shift ;;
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
[[ "$CELL" =~ ^(tcp-floor|repl-ack|session-repl)$ ]] || { echo "error: invalid --cell (tcp-floor|repl-ack|session-repl)" >&2; exit 2; }
[[ "$ARM" =~ ^(same-az|cross-az)$ ]] || { echo "error: invalid --arm (same-az|cross-az)" >&2; exit 2; }
[[ "$LOG_CAPACITY" =~ ^[1-9][0-9]*$ ]] || { echo "error: invalid --log-capacity (positive integer bytes)" >&2; exit 2; }
# `Log::with_capacity` asserts the region fits the i32 frame-length word; refuse HERE rather than let
# box B bind, greet box A and PANIC mid-run (conclave-follower mirrors the same bound in its own CLI).
[ "$LOG_CAPACITY" -le 2147483647 ] || { echo "error: --log-capacity must fit the i32 frame-length word (at most 2147483647)" >&2; exit 2; }
# The two replication cells are SAME-AZ ONLY under this campaign (design §F4). `repl-ack-crossaz-rt` is a
# RESERVED name with no ratified D4 basis, and the cell-2 leader child REFUSES a cross-AZ venue outright —
# so a cross-AZ replication pair would burn two paid boxes to produce a refusal. The refusal lives HERE, in
# the launcher, and NOT in the instrument (which derives honestly), so a future cross-AZ arm changes only
# this expectation.
if [ "$CELL" != "tcp-floor" ] && [ "$ARM" = "cross-az" ]; then
  echo "error: --cell $CELL has no cross-AZ arm at L4.1b (design §F4): the metric name is reserved but its D4 basis is not ratified, and the cell-2 child refuses a cross-AZ venue" >&2; exit 2
fi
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

# ── B3: the --rates grid must INTERSECT the cell's D4 basis, or the whole arm is UNGATABLE. ────────────
# `drift-gate` compares only the offered rates the candidate and the basis SHARE; a grid that shares none
# yields DisjointGrid and a paid 7-pair arm produces a curve nothing can score. The fixed-grid probes get
# this for free (a layer reuses its floor's committed grid); `--probe repl` has no committed grid by
# design, so the guarantee is EXECUTABLE here instead — read the basis's own offered rates out of the
# committed baseline and refuse before any resource is created.
MIN_SHARED_RATES=2
case "$CELL" in
  tcp-floor)    BASIS_BASELINE="" ;;                                    # a FLOOR: NoBaseline, nothing to intersect
  repl-ack)     BASIS_BASELINE="bench/baselines/tcp-crossnode-rt.json" ;;
  session-repl) BASIS_BASELINE="bench/baselines/session-tcp-rt.json" ;;
esac
if [ -n "$BASIS_BASELINE" ]; then
  [ -f "$BASIS_BASELINE" ] || { echo "error: the $CELL cell's D4 basis baseline $BASIS_BASELINE is missing — refusing to run an arm whose gate has nothing to diff against" >&2; exit 2; }
  # The committed artifacts are pretty-printed JSON, so each curve point's offered rate is its own line.
  # A shape-validated read, fail-closed on an empty result (rule 8: no `|| true`, no swallowed failure).
  BASIS_RATES="$(awk -F'[:,]' '/"offered_ops_per_sec"/ { gsub(/[^0-9]/, "", $2); if ($2 != "") print $2 }' "$BASIS_BASELINE")"
  [ -n "$BASIS_RATES" ] || { echo "error: could not read any offered_ops_per_sec from $BASIS_BASELINE — refusing rather than assuming the grids intersect" >&2; exit 2; }
  shared=0
  for r in ${RATES//,/ }; do
    for b in $BASIS_RATES; do [ "$r" = "$b" ] && shared=$((shared + 1)) && break; done
  done
  if [ "$shared" -lt "$MIN_SHARED_RATES" ]; then
    echo "error: --rates ($RATES) shares only $shared rate(s) with the $CELL cell's D4 basis $BASIS_BASELINE (rates: $(echo "$BASIS_RATES" | tr '\n' ',' | sed 's/,$//')); at least $MIN_SHARED_RATES are required or drift-gate returns DisjointGrid and this paid arm is UNGATABLE" >&2
    exit 2
  fi
  echo ">> [0/8] grid check: --rates shares $shared rate(s) with $BASIS_BASELINE (>= $MIN_SHARED_RATES required)"
fi

# ── N3: refuse a grid whose PROJECTED wall-clock overruns the cloud-init self-destruct backstop. ───────
# Per-rate cost is `(512 warmup + samples_for_rate(rate, N)) / rate`, with
# `samples_for_rate = min(N, max(50000, rate*30))` — the harness's own arithmetic. It GROWS as
# `50000/rate` below ~1667/s, which is precisely where a low bracketing anchor hides. Box A runs one
# full-size warmup sweep plus $RUNS measured sweeps, all inside the +40 min backstop.
#
# ★ WHAT THIS MODELS, AND WHAT IT DOES NOT (FIND-N-3 — the first draft claimed "the harness's exact
# arithmetic … the real schedule and not a rule of thumb", which is false for the pipelined cell). ★
# It models the OFFER SCHEDULE only. For `--cell repl-ack` the DECOUPLED engine additionally drains
# TWICE per rate — once after the warmup window and once after the measured window
# (`measure_rate_reported` calls `drain_pending` at both) — each bounded by a 5 s stall deadline under a
# 60 s ABSOLUTE cap. So a rate BEYOND the ceiling can add up to **120 s**, not 60, that this model does
# not see, worst-cased at `120 s x (rates beyond the ceiling) x (M+1)`. This correction MATTERS because
# the note below calls the reserve budgeted rather than spare: it doubles the term it is weighed against. That is absorbed by the 600 s reserve in practice (a
# realistic bracketing grid adds tens of seconds), but the reserve is NOT free: `wait_ssh` alone can spend
# several minutes of it across two cold boxes, and scp/teardown take more. Treat the reserve as budgeted,
# not spare, and re-derive it here if the ceiling turns out low enough for the cap to bind repeatedly.
BACKSTOP_SECS=2400
SWEEP_BUDGET_SECS=$((BACKSTOP_SECS - 600))   # leave 10 min for boot, cloud-init, scp, and teardown
# `floor`'s per-rate warmup is 512 unrecorded samples (its `WARMUP` default; the launcher passes no
# `--warmup`), offered at the SAME rate — so it costs `512/rate` per rate and is part of the schedule for
# BOTH engines. It was missing from the first draft of this model.
FLOOR_WARMUP=512
per_sweep=0
bytes=0
for r in ${RATES//,/ }; do
  samples=$(( r * 30 )); [ "$samples" -lt 50000 ] && samples=50000
  [ "$samples" -gt "$N" ] && samples="$N"
  per_sweep=$(( per_sweep + (FLOOR_WARMUP + samples + r - 1) / r ))
  # A MIRROR of `repl_log_capacity_for_sweep`, not a call to it — moved here so the refusal costs $0
  # (rule 3b). Say MIRROR, because the difference is the whole risk: five constants are re-stated in shell
  # and nothing in the shell can see them drift. The DRIFT SURFACE is exactly `30` and `50000` (the
  # `samples_for_rate` branches, `bench/src/harness.rs`), `512` (floor's per-rate `WARMUP`), `24`
  # (`COMMAND_FRAME_BYTES` = 8-byte header + 16-byte record) and `65536`
  # (`LOG_CAPACITY_SLACK_BYTES`), the last two in `bench/src/probes/repl.rs`. What binds them is the
  # `the_launcher_capacity_preflight_agrees_with_the_harness_arithmetic` test in
  # `bench/tests/shell_invocations.rs`: it runs THIS script and asserts its printed byte count EQUALS the
  # Rust function's, over grids that exercise all three `samples_for_rate` branches — so a drifted
  # constant reds `just test` offline rather than surfacing on a paid box.
  bytes=$(( bytes + (FLOOR_WARMUP + samples) * 24 ))
done
bytes=$(( bytes + 65536 ))   # the slack term both ends' sizing carries (`LOG_CAPACITY_SLACK_BYTES`)
projected=$(( per_sweep * (RUNS + 1) ))
if [ "$projected" -gt "$SWEEP_BUDGET_SECS" ]; then
  echo "error: the projected sweep wall-clock is ${projected}s ($((RUNS + 1)) sweeps x ${per_sweep}s) but only ${SWEEP_BUDGET_SECS}s fit inside the ${BACKSTOP_SECS}s cloud-init self-destruct backstop. Raise the low anchors (cost grows as 50000/rate below ~1667/s), lower --n, or lower --runs — refusing BEFORE any paid resource exists" >&2
  exit 2
fi
echo ">> [0/8] wall-clock projection: ${per_sweep}s per sweep x $((RUNS + 1)) = ${projected}s (budget ${SWEEP_BUDGET_SECS}s)"

# ── FIND-N-4: the CROSS-PROCESS CAPACITY requirement, checked for $0 BEFORE any instance exists. ───────
# Box A refuses a short `--log-capacity` before measuring — but that refusal runs on a PAID box. The
# arithmetic needs only RATES/N/LOG_CAPACITY, all of which are known here, so rule 3b says the free check
# comes first: an operator who lowers --log-capacity (a 16 MiB region is exceeded by a 5-rate default-`--n`
# grid) or raises --n past ~4e6 currently passes BOTH the grid and wall-clock checks and only fails after
# two instances are running. Cost is cents rather than a campaign, which is why the executable oracle on
# box A stays as the authoritative one — this is the cheap pre-flight in front of it.
if [ "$CELL" != "tcp-floor" ] && [ "$bytes" -gt "$LOG_CAPACITY" ]; then
  echo "error: this sweep appends ${bytes} bytes but --log-capacity is ${LOG_CAPACITY}; box B's follower region would be too small and box A would refuse the sweep AFTER two paid instances exist. Pass --log-capacity ${bytes} (or larger), or lower --n / the rate grid" >&2
  exit 2
fi
[ "$CELL" = "tcp-floor" ] || echo ">> [0/8] capacity projection: sweep appends ${bytes} bytes; box B announces ${LOG_CAPACITY} (box A re-checks this against the ANNOUNCED value before measuring)"

# ★ --validate-only: EXIT HERE, before anything is built, written, or created. ★
#
# Every check above is free and local; everything below costs money (a cross-build, then EC2). An
# operator can therefore dry-run a campaign's arguments for $0, and — the reason it exists — the offline
# test suite can execute the REFUSALS above against the REAL script without ever reaching a cloud call.
# That is not a convenience: a test that exercises a "this is refused" arm must also exercise the
# CONTROL arm that is NOT refused, and without this exit the control arm launches a paid pair. It did,
# once, during this slice's fix round; this flag is the root-cause fix, not a caveat in a comment.
if [ "$VALIDATE_ONLY" = "1" ]; then
  echo ">> validate-only: arguments accepted (cell=$CELL arm=$ARM rates=$RATES runs=$RUNS n=$N); NOTHING built, NOTHING launched"
  exit 0
fi

# ---- guaranteed ORDERED teardown (armed BEFORE any temp file or cloud resource exists) ----
# Each id is filled the INSTANT its create-call returns (see the launch section), so a failure
# at ANY point tears down everything created so far — the partial-launch atomicity obligation.
RUN_ID="conclave-l4pair-$(date +%s)-$$"
KEY_NAME=""; KEY_FILE=""; KNOWN_HOSTS=""; SG_ID=""; CPG_NAME=""
A_ID=""; B_ID=""; LISTEN_OUT=""; ECHO_PID=""
# `A_DNS` is pre-declared HERE and not only at its assignment, because `pull_artifacts` (called from the
# EXIT trap) guards on it: under `set -u` an unbound expansion aborts the shell, and an aborted trap does
# not terminate the instances — a leak. A guard variable that can be unbound is not a guard.
A_DNS=""
# ★ EVIDENCE FIRST, TEARDOWN SECOND (FIND-N-7). ★ Pull everything box A produced, BEST-EFFORT, and make
# it safe to call twice. This is the generalisation of the FIND-N-5 "render, then refuse" fix from one
# gate to the whole class: EVERY failure between the sweep and the artifact pull used to terminate both
# instances with the transcripts still on box A — including a sweep in which no offered rate sustained,
# whose `RUN INVALID … drain=absolute_cap achieved_ops_per_sec=…` lines ARE the measured ceiling and are
# the single most valuable thing a beyond-ceiling pair can produce (§F3(iii) pre-registers that outcome;
# CLAUDE.md rule 6 forbids deleting a refutation). A pair costs real money and cannot be re-run for free.
#
# `|| true` is FORBIDDEN on an evidence-producing read (rule 8) but is CORRECT here: this is a RECOVERY
# path running while the box may already be dying, and a failed scp must not stop the remaining pulls or
# the teardown. Nothing downstream infers a fact from a missing file — the provenance block REFUSES when
# the transcripts it claims to read are absent.
ARTIFACTS_PULLED=0
pull_artifacts() {
  # Every guard is an explicit `if`, never a `cond && action` list: this function runs BOTH from the EXIT
  # trap (under `set +e`) and from the main path (under `set -e`), and a short-circuiting `&&` list whose
  # condition is false returns non-zero, which is a `set -e` hazard the trap context would have hidden.
  if [ -z "$A_DNS" ]; then return 0; fi              # nothing was ever launched
  if [ "$ARTIFACTS_PULLED" = 1 ]; then return 0; fi  # the main path already got them
  if ! mkdir -p "$OUT"; then return 0; fi
  local j
  for j in $(seq 1 "$RUNS"); do
    scp -q "${SSH_OPTS[@]}" -i "$KEY_FILE" "ec2-user@$A_DNS:/tmp/measure-$j.json" "$OUT/run-$j.json" || true
    scp -q "${SSH_OPTS[@]}" -i "$KEY_FILE" "ec2-user@$A_DNS:/tmp/measure-$j.log" "$OUT/run-$j.log" || true
  done
  # The WARMUP's stdout is evidence too: it is the FIRST thing box A runs, so on a pair that died early
  # it may be the ONLY transcript that exists. (Its measurement is discarded; its transcript is not.)
  scp -q "${SSH_OPTS[@]}" -i "$KEY_FILE" "ec2-user@$A_DNS:/tmp/warmup.log" "$OUT/warmup.log" || true
  if [ -n "$LISTEN_OUT" ] && [ -f "$LISTEN_OUT" ]; then cp "$LISTEN_OUT" "$OUT/peer-listen.txt" || true; fi
  ARTIFACTS_PULLED=1
  return 0
}

cleanup() {
  local code=$?
  set +e
  # Stop holding box B's re-accept loop open (the remote tcp-echo dies with the instance below,
  # but reap the local ssh so it does not linger).
  [ -n "$ECHO_PID" ] && kill "$ECHO_PID" 2>/dev/null

  # 0. ★ BEFORE terminating anything, RECOVER THE EVIDENCE. ★ On the happy path this is a no-op (the
  #    main flow already pulled and set the flag); on every failure between the sweep and step [7/8] it
  #    is the difference between a burnt pair with a transcript and a burnt pair with nothing.
  pull_artifacts
  if [ "$ARTIFACTS_PULLED" = 1 ] && [ "$code" != 0 ]; then
    echo ">> evidence recovered to $OUT/ before teardown (exit $code) — the pair burned, but its transcripts did not"
  fi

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
# ★ `ConnectTimeout` DOES NOT BOUND AN ESTABLISHED SESSION (FIND-16-1). ★ Per `ssh_config(5)` it applies
# to setting the connection up and to the initial handshake, NOT to data transfer; and
# `ServerAliveInterval` defaults to 0, i.e. the keepalives are never sent. So an `ssh`/`scp` that connects
# and then STALLS hangs until OS TCP keepalive — ~7200 s on both macOS and Linux.
#
# That became a teardown hazard the moment `pull_artifacts` moved AHEAD of `terminate-instances` (the
# FIND-N-7 evidence-recovery fix, which was right): `|| true` catches a scp that FAILS, never one that
# HANGS, so a wedged box A could hold the trap open — with `terminate-instances`, the control-plane call
# that would kill it instantly, sitting behind the stall. `shutdown -h +40` does not cover it either: a
# box wedged badly enough that an established stream neither delivers nor resets is wedged for its own
# `shutdown` too. Bounded consequence (no permanent leak — the trap resumes and reaps) but both instances
# can burn to the keepalive horizon and a sequential N=7xM=3 campaign stalls behind it.
#
# `ServerAliveInterval=15` + `ServerAliveCountMax=4` bound EVERY stalled session in one place — the trap's
# recovery scps, the main-path artifact pull, and `wait "$ECHO_PID"` on box B's control connection — at
# ~60 s, far inside the 600 s reserve the [0/8] projection already budgets. Pure OpenSSH client options:
# no privilege, no platform dependency, no new dependency (D11). This closes the asymmetry with the peer,
# which has been hardened since W8 (`conclave-follower`'s 120 s CONNECTION_IDLE_TIMEOUT names this same
# 2-hour horizon in its docstring); the launcher's own transport had no equivalent.
SSH_OPTS=(-o StrictHostKeyChecking=accept-new -o UserKnownHostsFile="$KNOWN_HOSTS" \
          -o BatchMode=yes -o ConnectTimeout=10 \
          -o ServerAliveInterval=15 -o ServerAliveCountMax=4 -o LogLevel=ERROR)

# Common tag block for every resource (`--tag-specifications 'ResourceType=<t>,Tags=[…]'`), so a
# MANUAL cleanup can find any orphan by project + run-id (no auto-reaper is built — see the header).
tags_for() { printf 'ResourceType=%s,Tags=[{Key=Name,Value=conclave-l4-pair},{Key=project,Value=conclave},{Key=run-id,Value=%s}]' "$1" "$RUN_ID"; }

# Per-cell binary wiring. Box A always runs `floor`; box B runs the cell's PEER; the session-repl cell
# additionally ships `conclave-node` to box A, because `floor --probe session` SPAWNS it (and it is that
# child, not floor, that dials box B and composes the LeaderNode).
case "$CELL" in
  tcp-floor)    PEER_BIN_NAME="tcp-echo";          A_EXTRA_BINS=() ;;
  repl-ack)     PEER_BIN_NAME="conclave-follower"; A_EXTRA_BINS=() ;;
  session-repl) PEER_BIN_NAME="conclave-follower"; A_EXTRA_BINS=("conclave-node") ;;
esac

echo ">> [1/8] cross-building static floor + $PEER_BIN_NAME ${A_EXTRA_BINS[*]:-} ($TARGET, cell $CELL)"
cargo zigbuild --release --target "$TARGET" -p conclave-bench --bin floor >/dev/null
cargo zigbuild --release --target "$TARGET" -p conclave-bench --bin "$PEER_BIN_NAME" >/dev/null
FLOOR_BIN="target/$TARGET/release/floor"
PEER_BIN="target/$TARGET/release/$PEER_BIN_NAME"
[ -f "$FLOOR_BIN" ] || { echo "build produced no floor binary" >&2; exit 1; }
[ -f "$PEER_BIN" ]  || { echo "build produced no $PEER_BIN_NAME binary" >&2; exit 1; }
for extra in ${A_EXTRA_BINS[@]+"${A_EXTRA_BINS[@]}"}; do
  cargo zigbuild --release --target "$TARGET" -p conclave-bench --bin "$extra" >/dev/null
  [ -f "target/$TARGET/release/$extra" ] || { echo "build produced no $extra binary" >&2; exit 1; }
done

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
scp -q "${SSH_OPTS[@]}" -i "$KEY_FILE" "$PEER_BIN" "ec2-user@$B_DNS:/home/ec2-user/$PEER_BIN_NAME"
for extra in ${A_EXTRA_BINS[@]+"${A_EXTRA_BINS[@]}"}; do
  scp -q "${SSH_OPTS[@]}" -i "$KEY_FILE" "target/$TARGET/release/$extra" "ec2-user@$A_DNS:/home/ec2-user/$extra"
done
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

echo ">> [6/8] running cell $CELL: box B $PEER_BIN_NAME serving $COUNT connection(s) + box A warmup + $RUNS measured"
KREL_NOTE="$ITYPE/AL2023 A[$A_KREL]/B[$B_KREL]/taskset$PIN"
ENVNOTE="$KREL_NOTE cell=$CELL arm=$ARM placement=$([ "$ARM" = same-az ] && echo "cpg:$CPG_NAME" || echo "az:$A_AZ+$B_AZ") A=$A_AZ B=$B_AZ"
# ★ THE WAIT REGIME MUST TRAVEL IN THE ARTIFACT, NOT ONLY IN provenance.txt (FIND-N-2). ★
# `provenance.txt` is written into the operator's --out directory and is NOT committed anywhere in this
# repo; what survives into `bench/baselines/*.json` is `--env-note`, VERBATIM (the committed
# `tcp-crossnode-rt.json`'s `provenance.environment` is exactly this string plus the reducer's
# annotations). Design rows 4b/7b make box B's regime load-bearing for READING the D4 delta — spin and
# backoff produce materially different curves — so a committed baseline that does not name it leaves a
# future reader unable to tell which one they are holding, and a re-record under the other regime would
# file a different measurement under a byte-identical env-note shape.
[ "$CELL" = "tcp-floor" ] || ENVNOTE="$ENVNOTE peer-idle=$PEER_IDLE"
LISTEN_OUT="$(mktemp -t conclave-pair-listen.XXXXXX)"

q_count="$(printf %q "$COUNT")"; q_baddr="$(printf %q "$B_PRIV:$PORT")"; q_at="$(printf %q "$ACCEPT_TIMEOUT_SECS")"
q_logcap="$(printf %q "$LOG_CAPACITY")"; q_pidle="$(printf %q "$PEER_IDLE")"
if [ "$CELL" = "tcp-floor" ]; then
  # ── Box B (tcp-floor): a re-accept loop of EXACTLY $COUNT `tcp-echo --listen` iterations, held open by
  # a BACKGROUND ssh so it runs WHILE box A drives its floor runs. `tcp-echo --listen` serves ONE
  # connection per PROCESS, so the loop is the shell's. Each iteration re-reads its own IMDS identity,
  # announces `LISTEN addr=` + `LISTEN identity …`, accepts ONE floor connection, echoes until EOF, exits,
  # and the loop rebinds for the next run (std TcpListener sets SO_REUSEADDR, and floor RETRIES a refused
  # connect for --listen-timeout, so the rebind gap is invisible). After $COUNT connections the loop exits
  # 0 — a self-terminating rendezvous the `wait` below reaps.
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
else
  # ── Box B (repl-ack / session-repl): ONE `conclave-follower` process whose OWN re-accept loop serves
  # EXACTLY --count connections, each with a FRESH FollowerNode (a fresh log, REPL_JOIN{0,0}). The loop is
  # in the binary rather than the shell because a follower is STATEFUL: it must be re-created per
  # connection, and doing that inside the process keeps the "exactly COUNT, then exit 0" contract in ONE
  # place — the same contract the `wait` below reaps. It announces its region capacity in its preamble, so
  # box A REFUSES the sweep before measuring if --log-capacity is short of what the sweep appends.
  ssh -T "${SSH_OPTS[@]}" -i "$KEY_FILE" "ec2-user@$B_DNS" \
    "bash -s -- $q_count $q_baddr $q_at $q_logcap $q_pidle" > "$LISTEN_OUT" 2>&1 <<'REMOTE_B_REPL' &
set -euo pipefail
count="$1"; addr="$2"; accept_timeout="$3"; logcap="$4"; peer_idle="$5"
chmod +x conclave-follower
cloud-init status --wait >/dev/null 2>&1 || true
./conclave-follower --listen "$addr" --count "$count" --log-capacity "$logcap" --accept-timeout "$accept_timeout" --idle "$peer_idle"
REMOTE_B_REPL
fi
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
case "$CELL" in
  tcp-floor)
    ssh -T "${SSH_OPTS[@]}" -i "$KEY_FILE" "ec2-user@$A_DNS" \
      "bash -s -- $q_peer $q_n $q_pin $q_env $q_run $q_runs $q_ct $q_rates" <<'REMOTE_A'
set -euo pipefail
peer="$1"; n="$2"; pin="$3"; envnote="$4"; run="$5"; runs="$6"; ct="$7"; rates="$8"
chmod +x floor
cloud-init status --wait >/dev/null 2>&1 || true
# Full discarded warmup sweep (same --rates + --n) — connects to the peer's FIRST re-accept iteration.
taskset -c "$pin" ./floor --probe tcp --peer "$peer" --listen-timeout "$ct" --rates "$rates" --out /tmp/warmup.json --n "$n" --env-note warmup --run warmup 2>&1 | tee /tmp/warmup.log
for j in $(seq 1 "$runs"); do
  taskset -c "$pin" ./floor --probe tcp --peer "$peer" --listen-timeout "$ct" --rates "$rates" --out "/tmp/measure-$j.json" --n "$n" --env-note "$envnote" --run "${run}-r$j"
done
REMOTE_A
    ;;
  repl-ack)
    # CELL 1 — the replication LEG. `floor --probe repl --peer` drives the DECOUPLED offer/poll_completions
    # rig (DEBT-16) against box B's FollowerNode: append -> stream -> splice/apply -> ack -> consume. `--rates`
    # is REQUIRED by the binary too (this layer has no committed grid; Commit B measures it).
    ssh -T "${SSH_OPTS[@]}" -i "$KEY_FILE" "ec2-user@$A_DNS" \
      "bash -s -- $q_peer $q_n $q_pin $q_env $q_run $q_runs $q_ct $q_rates" <<'REMOTE_A_REPL'
set -euo pipefail
peer="$1"; n="$2"; pin="$3"; envnote="$4"; run="$5"; runs="$6"; ct="$7"; rates="$8"
chmod +x floor
cloud-init status --wait >/dev/null 2>&1 || true
taskset -c "$pin" ./floor --probe repl --peer "$peer" --listen-timeout "$ct" --rates "$rates" --out /tmp/warmup.json --n "$n" --env-note warmup --run warmup 2>&1 | tee /tmp/warmup.log
for j in $(seq 1 "$runs"); do
  taskset -c "$pin" ./floor --probe repl --peer "$peer" --listen-timeout "$ct" --rates "$rates" --out "/tmp/measure-$j.json" --n "$n" --env-note "$envnote" --run "${run}-r$j" 2>&1 | tee "/tmp/measure-$j.log"
done
REMOTE_A_REPL
    ;;
  session-repl)
    # CELL 2 — the CLIENT EDGE re-gate, measured WITH replication actively streaming. `floor --probe
    # session` runs its DEFAULT spawn path (the loopback client edge the committed `session-tcp-rt`
    # baseline was recorded through — the honest D4 basis); `--follower-peer` is forwarded to the spawned
    # `conclave-node`, which dials box B, JOINs BEFORE it serves this client, composes a LeaderNode, and
    # exits NON-ZERO if the link died or the follower never acked. floor reaps that status, so a cell that
    # did not replicate cannot publish.
    ssh -T "${SSH_OPTS[@]}" -i "$KEY_FILE" "ec2-user@$A_DNS" \
      "bash -s -- $q_peer $q_n $q_pin $q_env $q_run $q_runs $q_ct $q_rates" <<'REMOTE_A_SESSION_REPL'
set -euo pipefail
peer="$1"; n="$2"; pin="$3"; envnote="$4"; run="$5"; runs="$6"; ct="$7"; rates="$8"
chmod +x floor conclave-node
cloud-init status --wait >/dev/null 2>&1 || true
taskset -c "$pin" ./floor --probe session --follower-peer "$peer" --listen-timeout "$ct" --rates "$rates" --out /tmp/warmup.json --n "$n" --env-note warmup --run warmup 2>&1 | tee /tmp/warmup.log
for j in $(seq 1 "$runs"); do
  taskset -c "$pin" ./floor --probe session --follower-peer "$peer" --listen-timeout "$ct" --rates "$rates" --out "/tmp/measure-$j.json" --n "$n" --env-note "$envnote" --run "${run}-r$j" 2>&1 | tee "/tmp/measure-$j.log"
done
REMOTE_A_SESSION_REPL
    ;;
esac

# Reap box B's re-accept loop. It should have served exactly $COUNT connections and exited 0; a
# non-zero status means the peer did not serve every run cleanly, so the measurement's integrity
# is in doubt — fail closed rather than publish it.
echo_status=0; wait "$ECHO_PID" || echo_status=$?; ECHO_PID=""

# ★ PULL BEFORE REFUSING (FIND-N-7 — render, then refuse, applied to the class). ★
# The box-B refusal below used to fire HERE, before the pull, which threw away a fully successful box-A
# campaign's transcripts because the PEER's exit status was non-zero. Evidence first: the artifacts are
# what a reviewer needs in order to judge whether the peer's status invalidates them.
#
# ★ BOX A's STDOUT IS EVIDENCE, so it is ARCHIVED (rule 8 / FF3: a fact needs a transcript). ★
# Box B's stdout has always been captured; box A's was only ever on the operator's terminal — and for the
# replication cells it carries two facts nothing else records: the D17 ceiling read-out (the `RUN INVALID
# … reason=Unsustainable achieved_ops_per_sec=` / `… drain=absolute_cap achieved_ops_per_sec=` lines,
# which ARE the pipelined ceiling this campaign exists to publish) and cell 2's relayed `REPL …` report
# (the RC8 positive control proving replication actually streamed). A number whose transcript lives in
# scrollback is not evidence.
# ── The DEFERRED-REFUSAL ledger (FIND-N-5, generalised at FIND-N-7 and FIND-12-2) ─────────────────────
#
# Every refusal from here to the close of the [8/8] provenance block RECORDS itself instead of exiting,
# and the script exits after the file is written. `prov_refuse` ACCUMULATES rather than overwrites: two
# simultaneous holes must both reach the operator, and a single-slot variable would report only the last.
# `AZ_CHECK`/`METRIC_CHECK` carry each cross-check's verdict INTO the provenance file, so a failed check
# is never rendered as "(OK)" — the file must state its own holes, not paper over them.
PROV_REFUSE=""
AZ_CHECK="OK"
METRIC_CHECK="OK"
# Two more verdicts that must reach the FILE and not only the exit message (FIND-14-1): box B's re-accept
# exit status is NOT recoverable once the instances are gone, and the per-run artifact presence is what a
# reader needs in order to interpret every other section. Both previously existed only inside
# `PROV_REFUSE`, which the exit message prints once and the durable evidence never saw.
PEER_EXIT_CHECK="OK"
ARTIFACT_CHECK="OK"
# Whether each pulled transcript is COMPLETE, judged by floor's own trailing `SUMMARY ` marker — distinct
# from ARTIFACT_CHECK, which only asks whether the file is non-empty (FIND-17-2: `-s` passes on a prefix).
TRANSCRIPT_CHECK="OK"
prov_refuse() {
  if [ -z "$PROV_REFUSE" ]; then
    PROV_REFUSE="$1"
  else
    PROV_REFUSE="$PROV_REFUSE
       and: $1"
  fi
}

echo ">> [7/8] pulling artifacts + AZ cross-check (ground truth vs announced vs derived label)"
pull_artifacts

# The pull is BEST-EFFORT so that a recovery from the trap cannot be stopped by one failed scp — which
# means the MAIN path must re-assert the strictness the old unconditional `scp` provided, by NAME. Without
# this, a missing `run-$j.json` would sail on to the metric cross-check below and be reported as "did not
# record the expected metric": fail-closed, but blaming the wrong thing.
missing=""
truncated=""
for j in $(seq 1 "$RUNS"); do
  if [ ! -s "$OUT/run-$j.json" ]; then
    missing="$missing run-$j.json"
    prov_refuse "run-$j.json is missing or empty in $OUT/ — box A did not produce the artifact for measured run $j, or it could not be pulled"
  fi
  if [ "$CELL" != "tcp-floor" ] && [ ! -s "$OUT/run-$j.log" ]; then
    missing="$missing run-$j.log"
    prov_refuse "run-$j.log is missing or empty in $OUT/ — the $CELL cell's stdout transcript IS its D17 ceiling read-out and (on cell 2) its RC8 positive control, so a run without one cannot be published"
  fi
  # ★ `-s` PASSES ON A PREFIX, and a prefix is the worst possible truncation here (FIND-17-2). ★
  # `RUN INVALID` lines accumulate as the sweep CLIMBS, so a truncated transcript systematically drops
  # the HIGHEST rates — the ceiling itself, which is the campaign's headline result. The provenance
  # block then renders either "every offered rate was sustained, so this run located no ceiling" (grep
  # exit 1) or, worse and less visibly, a PARTIAL ceiling list as if complete (grep exit 0). On
  # `session-repl` truncation is caught by accident because the `REPL …` report is the tail; on
  # `repl-ack` there is no completeness marker at all.
  #
  # `floor` already emits one: every swept probe converges on a `SUMMARY metric=… valid=… points=…`
  # line printed AFTER the per-rate `RUN …` lines (`bench/src/bin/floor.rs`). Its presence is therefore
  # a transcript-complete marker, and this check is free. Three-way on the exit status, never two-way:
  # 0 = complete, 1 = TRUNCATED, anything else = a read hole (rule 8 — a read error is not a verdict).
  #
  # It also catches truncation that happened ON BOX A (a killed sweep, a full disk), not only in
  # transfer. NOTE the transfer premise is UNVERIFIED here: that an interrupted `scp` leaves a partial
  # destination file was NOT authenticated on the dev host (no local `sshd`), so it is not asserted. The
  # probe that would settle it, on a host with `sshd`: `scp -o ServerAliveInterval=1 -o
  # ServerAliveCountMax=1 host:/path/to/100MB /tmp/dest` while blackholing the flow, then `ls -l
  # /tmp/dest` — a non-zero short size is the positive control.
  if [ "$CELL" != "tcp-floor" ] && [ -s "$OUT/run-$j.log" ]; then
    set +e; grep -q '^SUMMARY ' "$OUT/run-$j.log"; summary_status=$?; set -e
    case "$summary_status" in
      0) : ;;
      1) truncated="$truncated run-$j.log"
         prov_refuse "run-$j.log carries no 'SUMMARY ' line — floor prints it AFTER every per-rate RUN line, so the transcript is TRUNCATED and its D17 ceiling read-out is a PREFIX of the sweep (the highest rates, i.e. the ceiling itself, are the ones missing)" ;;
      *) truncated="$truncated run-$j.log(read-error-$summary_status)"
         prov_refuse "the completeness scan of run-$j.log FAILED (grep exit $summary_status) — a read ERROR is not a verdict on whether the transcript is complete" ;;
    esac
  fi
done
[ -z "$missing" ] || ARTIFACT_CHECK="REFUSED — missing or empty:$missing"
if [ -n "$truncated" ]; then
  TRANSCRIPT_CHECK="REFUSED — no 'SUMMARY ' completeness marker (truncated or unreadable):$truncated"
fi

# ★ EVERY refusal from here to the end of [8/8] is DEFERRED (FIND-12-2). ★ `A_KREL`/`B_KREL`,
# `A_ENA`/`B_ENA` and `A_SUBNET`/`B_SUBNET` were captured at [5/8] and exist ONLY in shell variables until
# the provenance block writes them — and kernel release and ENA moderation are NOT recoverable once the
# instances are gone. So an `exit` here destroys facts about a PAID pair that no re-run can recover, for
# the sake of a refusal that could just as well be recorded. This is the FIND-N-5 "render, then refuse"
# rule applied to the whole class rather than to one gate: each check records its verdict, the provenance
# block renders it HONESTLY (never "(OK)" for a check that failed), and the exit happens after the file is
# closed.
if [ "$echo_status" != 0 ]; then
  PEER_EXIT_CHECK="REFUSED — exited $echo_status (expected 0 after serving $COUNT connections)"
  prov_refuse "box B $PEER_BIN_NAME re-accept loop exited $echo_status — the peer did not serve all $COUNT runs cleanly"
fi

# The peer's ANNOUNCED AZ (from the peer's `LISTEN identity … az=<x>` stdout line) vs the control
# plane's ground truth — the backstop for the self-reported AZ half of the metric (sec FIND-L4.0A-3).
# `awk` in a `$( )` does not trip set -e; a missing line yields an empty ANNOUNCED_B and refuses. (The
# conclusion held under the previous comment, which said `grep` — the tool name did not.)
ANNOUNCED_B="$(awk '/LISTEN identity/ { for (i=1;i<=NF;i++) if ($i ~ /^az=/) { sub(/^az=/,"",$i); print $i; exit } }' "$LISTEN_OUT")"
if [ -z "$ANNOUNCED_B" ]; then
  AZ_CHECK="REFUSED — box B announced no venue identity (no 'LISTEN identity … az=' line), so the AZ cannot be cross-checked"
  prov_refuse "$AZ_CHECK"
elif [ "$ANNOUNCED_B" != "$B_AZ" ]; then
  AZ_CHECK="REFUSED — box B ANNOUNCED az=$ANNOUNCED_B but the control plane placed it in $B_AZ (RC8: a mislabelled venue)"
  prov_refuse "$AZ_CHECK"
fi

# The metric DERIVED from both ends' IMDS identity (`venue_metric`) must match what the ground-truth
# placement says this cell/arm should record — the strongest cross-check, and the third of the three
# independent guards that stop a mislabelled curve entering a baseline (the distinct metric NAMES and the
# differ's unconditional MetricMismatch are the other two).
# The DERIVED label each cell must have recorded for this arm. The replication cells are same-AZ only
# (refused above), so each has exactly ONE legal expectation — and a peer that lied about its AZ would
# make the derived label disagree with the launcher's independent control-plane observation.
case "$CELL" in
  tcp-floor)    if [ "$ARM" = "same-az" ]; then EXPECT_METRIC="tcp-crossnode-rt"; else EXPECT_METRIC="tcp-crossaz-rt"; fi ;;
  repl-ack)     EXPECT_METRIC="repl-ack-rt" ;;
  # ★ CHANGED AT L5.0: this cell's geometry is now COMMIT-GATED, so its id changed with it. ★
  # `conclave-node --follower-peer` composes a `LeaderNode`, which from L5.0 is a configured 2-member
  # cluster (k = (2>>1)+1 = 2), so the client edge waits for the follower's ack. The recorded
  # `session-tcp-repl-rt` bytes were measured under LEADER-LOCAL commit and are NOT reproducible by this
  # runner any more (ENVELOPE §1g note 6). The id is now DERIVED from the commit rule as well as the
  # venue (`probes::repl::CommitRule`), so re-running this arm produces `session-tcp-repl-quorum-rt` and
  # this cross-check REFUSES anything else — which is what stops a re-record from silently overwriting a
  # committed baseline with a different geometry under the same name (rule-8 field infidelity: the label
  # read must identify the THING, not just the path). Deliberately NOT `session-tcp-commit-rt` — that name
  # is reserved for L5.2's own cell against its own recomposed basis (design §4 "Forward").
  session-repl) EXPECT_METRIC="session-tcp-repl-quorum-rt" ;;
esac
for j in $(seq 1 "$RUNS"); do
  if ! grep -q "\"metric\": \"$EXPECT_METRIC\"" "$OUT/run-$j.json"; then
    METRIC_CHECK="REFUSED — run-$j.json did not record the expected metric $EXPECT_METRIC for the $ARM arm (or could not be read)"
    prov_refuse "$METRIC_CHECK — the driver-derived venue label disagrees with the ground-truth placement"
  fi
done

# ── W7's COMPENSATING CONTROL, decided BEFORE provenance is written (L41B-008, FIND-2-3). ─────────────
#
# The leader child DISCLOSES `drained=` and deliberately does NOT gate on it: a beyond-ceiling D17 BEND
# cell may legitimately still be draining when its deadline fires, and refusing that would DELETE THE
# REFUTATION the campaign exists to observe (rule 6). But `follower_durable > 0` — what the child does
# gate on — passes a run that acked ONE frame of two hundred thousand, so an undisclosed `drained=false`
# could be archived as a clean cell.
#
# The FACT (`drained: k of M`) was already durable; the DECISION was not — the ★ATTENTION★ block and the
# acknowledgement both went to stderr, so a later reader of $OUT/ could not tell "an operator accepted
# this residual" from "this pair predates the gate", and an operator with the variable exported in a
# profile got a permanently SILENT override. This repo's own doctrine, three blocks below: a number whose
# transcript lives in scrollback is not evidence. So the decision is computed HERE and RENDERED INTO
# provenance.txt, in both directions.
UNDRAINED_LINES=""
UNDRAINED_ACK="n/a (this cell has no leader child)"
UNDRAINED_REFUSE=0
if [ "$CELL" = "session-repl" ]; then
  # ★ THE PRODUCER'S STATUS MUST BE READ ALONE (FIND-N-1). ★ An earlier draft was
  # `grep -h '^REPL ' … | grep 'drained=false'` with `$?` under `set -o pipefail` — and pipefail reports
  # the RIGHTMOST non-zero status, so grep #1's exit 2 (a READ ERROR) was overwritten by grep #2's exit 1
  # (no match). MEASURED: grep #1 alone = 2, the pipeline = 1. The `case` then took the "no match" arm and
  # wrote "every measured run drained fully" into the DURABLE evidence file — the rule-8 fail-open again,
  # through a new mechanism, fifty lines from where the last one was fixed. So the read is split: the
  # producer's status is captured on its own, and the FILTER (which legitimately matches nothing) runs
  # only after that status has been judged.
  set +e; repl_lines="$(grep -h '^REPL ' "$OUT"/run-*.log)"; repl_scan_status=$?; set -e
  case "$repl_scan_status" in
    0|1) : ;;
    # DEFERRED (FIND-12-2): this sits ~25 lines above the UNDRAINED_REFUSE deferral, inside the same
    # block, and used to `exit` past it — destroying the kernel/ENA/subnet facts for the same reason its
    # sibling was deferred. `UNDRAINED_ACK` records the hole so the file cannot claim a drain state it
    # never read.
    *) UNDRAINED_ACK="UNKNOWN (refused) — the REPL-report scan FAILED (grep exit $repl_scan_status)"
       prov_refuse "the REPL-report scan FAILED (grep exit $repl_scan_status) over $OUT/run-*.log — refusing rather than assume every run drained" ;;
  esac
  UNDRAINED_LINES="$(printf '%s\n' "$repl_lines" | grep 'drained=false' || true)"
  # ★ THREE-WAY ON THE STATUS THAT PRODUCED THE LIST, never on the list's EMPTINESS (FIND-17-3). ★
  # `repl_scan_status` 1 means the scan matched NO `^REPL ` line AT ALL — which is precisely the
  # signature of the cell-2 failure the guard registry names: "a plausible curve that measured a plain
  # SessionNode with a dead link". `UNDRAINED_LINES` is then empty for the WRONG REASON, and the old
  # `-z` branch turned that absence into the positive claim "every measured run drained fully",
  # three lines below a `repl-report: REFUSED` and a `drained: UNKNOWN … a HOLE, not a zero`. Rule 5
  # (`absent != 0`) and rule 8, inside the block whose own comment says the file must state its holes.
  case "$repl_scan_status" in
    0) if [ -z "$UNDRAINED_LINES" ]; then
         UNDRAINED_ACK="NOT REQUIRED (every measured run drained fully)"
       fi ;;
    1) UNDRAINED_ACK="UNKNOWN (refused) — the REPL-report scan matched NO '^REPL ' line at all; an absent report is a HOLE, not 'every run drained'"
       prov_refuse "the REPL-report scan matched NO '^REPL ' line in any transcript — on cell 2 that report is the RC8 positive control proving replication actually streamed, so its total absence is the signature of a curve that measured a plain SessionNode with a dead link" ;;
    *) : ;; # the scan ERRORED; UNDRAINED_ACK already records that hole — never overwrite it with a claim
  esac
  if [ "$repl_scan_status" = 0 ] && [ -n "$UNDRAINED_LINES" ]; then
    echo "" >&2
    echo "★ ATTENTION — this cell-2 pair produced at least one run whose follower had NOT caught up when the child exited (drained=false):" >&2
    printf '%s\n' "$UNDRAINED_LINES" | sed 's/^/    /' >&2
    echo "  This is NOT automatically a defect: a beyond-ceiling run whose follower is still draining is the D17 BEND, and refusing it would delete the refutation (rule 6)." >&2
    echo "  It IS a fact that must travel with the number. Record it in the ENVELOPE entry beside this curve, and set CONCLAVE_ACK_UNDRAINED=1 to archive the pair." >&2
    if [ "${CONCLAVE_ACK_UNDRAINED:-0}" = "1" ]; then
      UNDRAINED_ACK="CONCLAVE_ACK_UNDRAINED=1 (operator override)"
      echo "  (acknowledged via CONCLAVE_ACK_UNDRAINED=1 — recorded in $OUT/provenance.txt)" >&2
    else
      # ★ RENDER, THEN REFUSE (FIND-N-5). ★ Exiting HERE would leave the run-*.json and run-*.log of the
      # one outcome this campaign exists to observe with NO provenance at all — instance ids, AMI,
      # subnets, kernel releases, ENA state and the AZ cross-check live nowhere else, so recovering them
      # would cost a SECOND PAID PAIR. It would also make pre-exporting CONCLAVE_ACK_UNDRAINED=1 the
      # rational operator response, i.e. exactly the silent override this gate exists to prevent. So the
      # refusal is DEFERRED past the provenance block: complete honest evidence, then a non-zero exit.
      UNDRAINED_ACK="NONE (refused)"
      UNDRAINED_REFUSE=1
      echo "error: refusing to publish an un-acknowledged drained=false cell-2 pair (see above); the full evidence set INCLUDING provenance is written to $OUT/ first, then this run exits non-zero. Re-run with CONCLAVE_ACK_UNDRAINED=1 once the residual is recorded" >&2
    fi
  fi
fi

echo ">> [8/8] writing provenance -> $OUT/provenance.txt"
{
  echo "# Conclave two-box pair provenance (L4.0 cross-node floor / L4.1b replication cells)"
  echo "run-id:        $RUN_ID"
  echo "run:           $RUN"
  echo "cell:          $CELL"
  echo "arm:           $ARM"
  echo "peer-binary:   $PEER_BIN_NAME"
  echo "log-capacity:  $LOG_CAPACITY (box B's announced follower region; box A refuses a short one before measuring)"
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
  # Rendered from the CHECKS' verdicts, never asserted: a failed cross-check that still printed "(OK)"
  # would be a false statement in the durable evidence file (FIND-12-2).
  if [ "$AZ_CHECK" = "OK" ]; then
    echo "az-cross-check: box B announced az=$ANNOUNCED_B == ground-truth $B_AZ (OK)"
  else
    echo "az-cross-check: $AZ_CHECK"
  fi
  if [ "$METRIC_CHECK" = "OK" ]; then
    echo "metric-cross-check: every run recorded the derived metric $EXPECT_METRIC (OK)"
  else
    echo "metric-cross-check: $METRIC_CHECK"
  fi
  # ★ Two verdicts that used to exist ONLY in the exit message (FIND-14-1). ★ Box B's exit status is the
  # peer's own account of whether it served every run cleanly, and it CANNOT be recovered after teardown;
  # the artifact roll-call is what tells a reader whether the sections below rest on a complete set. A
  # refusal that reaches the terminal and not the file is a fact that dies with the terminal.
  if [ "$PEER_EXIT_CHECK" = "OK" ]; then
    echo "peer-exit-status: box B $PEER_BIN_NAME served $COUNT connections and exited 0 (OK)"
  else
    echo "peer-exit-status: $PEER_EXIT_CHECK"
  fi
  if [ "$ARTIFACT_CHECK" = "OK" ]; then
    echo "artifacts: run-1..$RUNS present and non-empty (.json$([ "$CELL" != tcp-floor ] && echo ' + .log')) (OK)"
  else
    echo "artifacts: $ARTIFACT_CHECK"
  fi
  if [ "$CELL" != "tcp-floor" ]; then
    if [ "$TRANSCRIPT_CHECK" = "OK" ]; then
      echo "transcript-completeness: every run-*.log ends with floor's 'SUMMARY ' marker, so no D17 ceiling read-out below is a prefix (OK)"
    else
      echo "transcript-completeness: $TRANSCRIPT_CHECK"
    fi
  fi
  echo "ena-moderation A: $A_ENA"
  echo "ena-moderation B: $B_ENA"
  echo "peer-announced-identity (box B LISTEN identity line):"
  grep 'LISTEN identity' "$LISTEN_OUT" || echo "  (none captured)"
  if [ "$CELL" != "tcp-floor" ]; then
    echo "peer-idle:     $PEER_IDLE (box B's wait regime — a MEASUREMENT variable, passed explicitly)"
    # ★ RULE 8, applied to THIS block — and the second draft was STILL fail-open. ★
    #
    # Draft 1 read these with `grep … 2>/dev/null || echo "(every offered rate sustained)"` — both
    # forbidden patterns, with the fallback asserting a POSITIVE CLAIM from a silenced absence.
    # Draft 2 added an existence pre-check but kept `if grep …; then :; else <claim>; fi`, and THAT IS
    # STILL WRONG: grep exits **1 on no match and 2 on a read error**, and an `if/else` collapses both
    # into the else — so an unreadable or truncated transcript still rendered the campaign's headline
    # D17 result. The comment even claimed the read was "three-way and total" while the code was two-way:
    # a false rationale, which this repo treats as worse than no check at all.
    #
    # It is now genuinely three-way, ON THE EXIT STATUS: 0 = matched lines, 1 = a real MEASUREMENT (no
    # ceiling was located), anything else = a HOLE, and the run is REFUSED. `logs_present` still gates on
    # an explicit existence test rather than a swallowed exit code.
    # ★ NO `exit` INSIDE THIS REDIRECTION GROUP (FIND-N-7, third site). ★ The whole block writes to
    # `$OUT/provenance.txt`; exiting from inside it truncates the file mid-write, so the very refusal that
    # is meant to protect the reader destroys the document that would explain it. Each refusal now RECORDS
    # itself — in the file and in `PROV_REFUSE` — and the exit happens after the group closes, exactly as
    # the FIND-N-5 `UNDRAINED_REFUSE` deferral already does two sections below.
    if compgen -G "$OUT/run-*.log" >/dev/null; then logs_present=1; else logs_present=0; fi
    if [ "$logs_present" = 0 ]; then
      echo "rate-readout: REFUSED — this cell produced no $OUT/run-*.log transcripts, but this block claims to read them (rule 8: a null from a probe that never produced a positive is the probe's silence)"
      prov_refuse "cell $CELL produced no $OUT/run-*.log transcripts, but the provenance block claims to read them"
    else
      echo "rate-readout (the D17 ceiling: every non-sustained rate, with the rate it actually achieved):"
      set +e; readout="$(grep -h 'RUN INVALID' "$OUT"/run-*.log)"; readout_status=$?; set -e
      case "$readout_status" in
        0) printf '%s\n' "$readout" | sed 's/^/  /' ;;
        1) echo "  (no RUN INVALID line in any transcript — every offered rate was sustained, so this run located no ceiling)" ;;
        *) echo "  REFUSED — the rate-readout grep FAILED (exit $readout_status): a read ERROR is not a measurement"
           prov_refuse "the rate-readout grep FAILED (exit $readout_status) over $OUT/run-*.log — the D17 ceiling section is unbacked" ;;
      esac
    fi
    # Cell-AWARE, and non-claiming: only the session-repl cell HAS a leader child, so on that cell an
    # absent report is a DEFECT (the RC8 positive control is missing), while on repl-ack it is a
    # structural fact about the geometry. The old single fallback printed "cell 1 has no leader child"
    # on BOTH — a statement false of the very cell that produced it.
    if [ "$CELL" = "session-repl" ]; then
      echo "repl-report (cell 2's RC8 positive control — the leader child's own cursors):"
      set +e; repl_report="$(grep -h '^REPL ' "$OUT"/run-*.log)"; repl_status=$?; set -e
      case "$repl_status" in
        0) printf '%s\n' "$repl_report" | sed 's/^/  /' ;;
        *) echo "  REFUSED — no readable 'REPL …' exit report in any transcript (grep exit $repl_status)"
           prov_refuse "cell session-repl produced NO readable 'REPL …' exit report (grep exit $repl_status) — that report is the RC8 positive control proving replication actually streamed" ;;
      esac
      # Counted off a variable whose read status was judged — NOT off a fresh `grep … | grep -c …` inside
      # `$( )`, where pipefail masks the producer's status and `echo` then swallows whatever is left (the
      # FIND-N-1 hazard).
      #
      # ★ THE STATUS THAT IS GATED MUST BE THE STATUS THAT PRODUCED THE VALUE (FIND-15-2). ★ This block
      # holds TWO reads of the same transcripts: `repl_lines` (status `repl_scan_status`, taken before the
      # provenance block) and `repl_report` (status `repl_status`, taken just above). The gate read
      # `repl_status` while the count came from `repl_lines` — so a first read that failed HARD
      # (`grep` exits 2 on a read error and can emit partial matches before failing) while the second
      # succeeded would record the hole at `UNDRAINED_ACK` AND still print `drained: 0 of M`: a
      # measurement rendered into durable evidence from a read already judged a hole, rule 5's
      # `absent != 0`, in the line whose own comment claimed protection against exactly that. Third
      # instance of this shape in this block (FIND-N-1 at the pipefail seam, FIND-12-2 at the exit seam).
      # Fixed BOTH ways so neither read can drift back in: the count comes from `repl_report`, and the
      # gate requires BOTH statuses clean.
      if [ "$repl_status" = 0 ] && [ "$repl_scan_status" = 0 ]; then
        echo "drained: $(printf '%s\n' "$repl_report" | grep -c 'drained=true') of $RUNS measured run(s) had the follower fully caught up at exit"
        echo "undrained-acknowledgement: $UNDRAINED_ACK"
        # `UNDRAINED_LINES` is derived from `repl_lines`, so it is gated by the same conjunction — an
        # un-judged read must not render a "these are the undrained runs" list either.
        if [ -n "$UNDRAINED_LINES" ]; then
          echo "undrained-runs (the D17 BEND residual this acknowledgement covers):"
          printf '%s\n' "$UNDRAINED_LINES" | sed 's/^/  /'
        fi
      else
        echo "drained: UNKNOWN — a 'REPL …' read failed (report grep exit $repl_status, scan grep exit $repl_scan_status), so the follower's catch-up state is a HOLE, not a zero"
        echo "undrained-acknowledgement: $UNDRAINED_ACK"
      fi
    else
      echo "repl-report: n/a by construction — the $CELL cell drives no leader child (box A runs the rig directly)"
    fi
  fi
} > "$OUT/provenance.txt"

# ── The DEFERRED refusals: provenance is now COMPLETE and the file is CLOSED, so a cell can be refused
# without throwing away — or truncating — the evidence that documents it.
#
# `PROV_REFUSE` (FIND-N-7) carries the three refusals that used to `exit` from INSIDE the redirection
# group above. Each one already recorded itself in the file, so the operator gets a provenance document
# that NAMES its own hole, and then a non-zero exit.
if [ -n "$PROV_REFUSE" ]; then
  echo "error: this pair is REFUSED:" >&2
  echo "       $PROV_REFUSE" >&2
  # ★ ENUMERATE WHAT IS ACTUALLY THERE (FIND-14-1). ★ An earlier draft listed `run-*.log` among the
  # survivors even in the branch whose refusal reads "produced no run-*.log transcripts" — telling the
  # operator a file exists inside the message explaining that it does not. The recovered set is a FACT
  # about the filesystem, so it is READ rather than asserted.
  recovered=""
  for f in "$OUT"/run-*.json "$OUT"/run-*.log "$OUT"/warmup.log "$OUT"/peer-listen.txt "$OUT"/provenance.txt; do
    [ -s "$f" ] && recovered="$recovered $(basename "$f")"
  done
  [ -n "$recovered" ] || recovered=" (NOTHING — box A produced no readable artifact at all)"
  echo "Everything that survived this refusal was written FIRST and is in $OUT/:$recovered" >&2
  echo "provenance.txt carries every cross-check's verdict at its own section (venue/metric/peer-exit/artifacts/rate-readout) plus the facts that are NOT recoverable after teardown: kernel release, ENA moderation, subnet placement and box B's exit status. No second pair is needed to recover them." >&2
  exit 1
fi

# (FIND-N-5) the un-acknowledged drained=false refusal.
if [ "$UNDRAINED_REFUSE" = "1" ]; then
  echo "error: this cell-2 pair is REFUSED (un-acknowledged drained=false). The COMPLETE evidence set — run-*.json, run-*.log and provenance.txt with 'undrained-acknowledgement: NONE (refused)' — is in $OUT/; nothing was thrown away, and no second pair is needed to recover it." >&2
  exit 1
fi

echo ">> $RUNS measurement(s) + provenance written to $OUT/ (arm: $ARM, metric: $EXPECT_METRIC, run: $RUN-r1..-r$RUNS)"
