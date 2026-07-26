# ★ NEVER let `cargo test` invoke a paid launcher — the REFUSAL arm is safe, the CONTROL arm is what launches ★

I wrote a test asserting `measure-cloud-pair.sh` REFUSES a bad `--rates` grid. The refusal arms were
harmless: the script exits during argument validation. But every refusal test needs a **differential
control** — the arm that must be ACCEPTED, or the test proves only that the launcher rejects everything.
And the accepted arm of a launcher test is, by construction, *the whole campaign*: it cross-built, created
a key pair, a security group, a cluster placement group, and **two paid `c7g.xlarge` instances**, from a
plain `cargo test` run. `cargo test` buffers a test's output until it finishes, so the terminal showed
NOTHING while this happened; the 300 s timeout was the only signal, and I nearly read it as a slow build.

**The reflex that catches it:** before a test shells out to any script under `scripts/` or `deploy/`, ask
*"what does this script do if it does NOT refuse?"* — and if the answer costs money or touches a remote,
the script needs a validate-only exit BEFORE the test exists, not after.

**The root-cause fix (do this, not a caveat comment):**
- add `--validate-only` to the launcher: run every LOCAL check (shape, legality, grid intersection,
  projected wall-clock) then `exit 0` **before** the first build and the first cloud call;
- have the test helper append it UNCONDITIONALLY, so no arm can bypass it;
- add a guard test with two halves — (a) under the flag the script prints its acceptance line and NONE of
  the step markers that precede a build/cloud call, and (b) the script path appears at EXACTLY ONE code
  site in the test file (build the needle with `concat!` so the guard's own line does not self-match).
It is also a real operator feature: a `$0` dry-run of a campaign's arguments.

**When it has already happened, verify cleanup — do not assume the trap ran.** `pkill` (SIGTERM) does fire
the script's EXIT/INT/TERM trap, but I still found two RUNNING instances plus an SG, a CPG and a key pair.
Terminate, `aws ec2 wait instance-terminated`, then re-query all four resource classes by
`Name=tag:project,Values=conclave` and require EMPTY output. A `describe` that returns nothing after a
`delete` is the positive control; "the trap should have handled it" is the probe's silence (RC8).

Related: [[a-parallel-cloud-campaign-must-respect-the-account-vcpu-service-limit]],
[[never-leak-background-cpu-spinners-they-orphan-to-ppid-1-and-fake-a-bench-throughput-failure]].
