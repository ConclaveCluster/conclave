# Contention-testing with background CPU spinners: they ORPHAN to PPID 1 and then fake an "Unsustainable" bench-probe failure in a LATER gate run

To prove a fix is flake-free under CPU contention (the L3.1b round-1 flake regime), the
useful technique is N busy-spin background jobs while the suite runs. TRAP: the agent
shell is **zsh**, and

    for i in $(seq 1 20); do (while :; do :; done) & done
    SPINNERS=$(jobs -p)   # <-- EMPTY in this non-interactive shell
    ...
    kill $SPINNERS        # <-- a NO-OP; the spinners survive the shell and reparent to PPID 1

They then show up as bare `/bin/zsh` processes with PPID 1 burning ~35% CPU each. The
next `just ci` run FAILED in `bench/tests/floor_log_probe.rs`
(`floor_log_backoff_idle_records_a_valid_log_apply_curve`) with
`RUN INVALID reason=Unsustainable achieved=294k` at every offered rate — a throughput-
sustainability guard tripping purely on CPU starvation, in a probe that imports NO code
I had touched. It reads exactly like a real regression in an unrelated layer.

RULES:
1. Capture the PIDs directly, never `jobs -p`:
   `for i in $(seq 1 20); do (while :; do :; done) & PIDS="$PIDS $!"; done` … `kill -9 $PIDS`
2. VERIFY they are gone before any gate run:
   `ps -Ao pid,ppid,pcpu,comm | awk '$2==1 && $4=="/bin/zsh" && $3>10'` must be empty.
   Reap with `… {print $1}' | xargs kill -9` (a newline-joined `$PIDS` in `kill` errors
   with "illegal pid"; `xargs` is the safe form).
3. A throughput/tail bench assertion that fails right after a contention experiment is
   an ENVIRONMENT artifact until proven otherwise: check `uptime` (the 1-min load average
   is an EMA and lags MINUTES), wait for it to decay, then re-run isolated. Do NOT spin
   in an `until` loop to wait — that IS the load. `until [ cond ]; do sleep 10; done`.
4. Never conclude "pre-existing flake" from a run whose box you loaded yourself.
