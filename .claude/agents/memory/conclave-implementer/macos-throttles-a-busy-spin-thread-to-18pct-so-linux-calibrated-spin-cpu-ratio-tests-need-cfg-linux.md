# A spin-CPU-ratio of 0.18 on a "quiet" macOS box was a LEFTOVER-BURNER CONFOUND, not throttling — authenticate the LOAD before concluding

L3.C-4. The two D13 cadence witnesses (`cadence_backoff_burns_far_less_cpu_than_wall_while_spin_consumes_it_all`,
`cadence_probe_is_one_thread_with_no_child_and_no_client_traffic`) and `l3c_node_cli:306` assert a BUSY-SPIN duty
loop consumes `spin_cpu >= 0.5 * wall`. They appeared to fail at ratio **0.17–0.18 "even run alone on an idle
box,"** which looked exactly like macOS Apple-Silicon spin-thread demotion (QoS/App-Nap/efficiency-core) — and I
nearly `#[cfg(target_os="linux")]`-gated all of them on that theory. **THE THEORY WAS WRONG.**

★ THE REAL CAUSE: **66 leftover CPU-burner processes** — `( while : ; do : ; done ) &` subshells spawned by
earlier flake-harnesses (the 12/16-spinner load emulators), which **REPARENT TO launchd (pid 1) when their
parent script exits and keep spinning forever.** They accumulated over ~3 hours to hold the box at **load 315**.
My `ps | grep -E 'cargo|floor'` idle-check MISSED them entirely — a bare `while:` subshell is not `cargo`/`floor`,
so "0 procs, machine idle" was a false negative. Every "quiesced" measurement (the cadence 0.18, the floor-sweep
clips, the `l3c_floor_flags` positive-control clips) was actually under load 315.

DECISIVE: after `kill`ing all 66 (find them by ACCUMULATED CPU TIME + `PPID==1` zsh, NOT by name) and letting the
load decay to ~2.6, the full `just test` ran **3× green with the UN-GATED cadence tests passing every run**. So
macOS does NOT throttle a busy-spin thread on a genuinely idle box; the Linux container's 0.67 and a quiet macOS
box agree. No cfg-gate was needed anywhere — the whole "macOS throttling" detour was self-inflicted load.

**Rule (RC8 for the measurement ENVIRONMENT):** before believing ANY CPU-starvation / throttling / timing result,
AUTHENTICATE that the box is actually idle — read `uptime` load average AND `ps -axo pid,ppid,time,command` for
leftover high-CPU-TIME shells. **Flake-harness spinners reparent to launchd and outlive their parent script; a
`grep cargo|floor` ps filter does not see bare `while:` burners.** A CLUSTER of load-sensitive tests
(spin-CPU-ratio, sweep-sustain) failing at once is the canary: suspect the environment FIRST, and clean up your
own harnesses (put `kill $SPIN_PIDS` in a `trap`, not just at the end of a script that may never reach it). Only
after a verified-idle box still shows the failure is a venue/`cfg` conclusion legitimate. Related:
[[rc8-applies-to-your-own-investigation-shell-a-positive-control-before-any-null-or-identical-result]].
