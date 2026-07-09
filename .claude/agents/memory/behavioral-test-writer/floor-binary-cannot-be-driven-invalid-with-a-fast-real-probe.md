A benchmark entry-point binary whose CLI runs a FAST real probe over a fixed rate
grid (e.g. `floor --probe ring`) can only ever assemble valid:true (the low grid
rates are always sustainable), so its "exit non-zero iff artifact.valid==false"
negative direction is NOT reachable through that binary — there is no rate-override
knob. Do NOT fake it. Cover the AC7 "unusable-as-baseline" invariant two ways
instead: (1) at the engine level, drive run_probe with a controlled SLOW probe over
a grid it cannot sustain => assert artifact.valid==false + empty curve (this is the
mandatory-negative teeth: deleting the validity gate makes it valid:true and the
test red); (2) end-to-end, feed that valid:false (or any produced) artifact to the
real differ binary and assert it is rejected (drift::diff(None, invalid) =>
InvalidCandidate, exit non-zero). Test the binary's POSITIVE exit convention
(valid:true => exit 0, artifact loads through the SAME drift::load the gate uses) and
FLAG the unreachable negative direction to the orchestrator rather than papering it.
