just 1.55.1 (this workspace's gate) has NO keyword arguments: `just RECIPE name=value`
binds the WHOLE token `name=value` to a positional parameter by ORDER — even when `name`
IS a declared recipe parameter. Verified against the real `measure-cloud` recipe (which
HAS a `probe` param): `just measure-cloud /tmp/x.json probe=udp` threaded `--probe
probe=udp` (the `probe=` prefix included), while positional `just measure-cloud
/tmp/x.json udp` threaded `--probe udp`. So the rust-low-latency-expert memory note's
conclusion ("named-arg override works when the name IS a declared parameter") is WRONG;
`name=value` overrides only work for TOP-LEVEL justfile VARIABLES placed BEFORE the recipe
name, never for recipe parameters. Consequence for a multi-probe baseline-recording recipe
(S0.2 FIND-1-1): make args POSITIONAL (`record-baseline probe="ring" out="...ring...json"`)
and cite `just record-baseline udp bench/baselines/udp-loopback-rt.json`, NOT the intuitive
`probe=udp out=...` (which threads `--probe probe=udp`). Pair it with a CLOBBER GUARD at
the top of the shebang body — map each probe to its baseline-path stem and refuse a
probe/out mismatch (`exit 2`) — so a typo'd `record-baseline probe=udp` fails LOUDLY
("unknown probe probe=udp") instead of silently re-measuring the wrong floor / writing a
garbage path / burning cloud spend. Verify with `just --dry-run` (checks substitution, not
execution) AND real runs of the FAIL cases (the guard is before mktemp/zigbuild, so a
guard-fail exits cleanly with no writes). When a finding prescribes a specific `just`
command syntax, TEST it against the installed just version first — citing a non-working
command in a docstring is itself a docstring-code divergence (FP10). Seen at S0.2 fix rd 2.
