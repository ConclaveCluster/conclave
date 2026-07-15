# A file-based rendezvous across k8s manifests is a FOUR-WAY path match nothing offline checks (L3C-4 BUCKET 1, 2026-07-15)

When a subject binary AWAITS a file another pod WRITES, the wiring is correct only if FOUR
independently-editable things agree, and the Rust compiler checks NONE of them:
  1. the WRITER's output dir + naming — `l3c-hostfacts --facts-dir /facts` writes
     `<facts-dir>/<cell>.jsonl`, `cell = pod_name.strip_prefix("l3c-")` (hostfacts.rs:970).
  2. the WRITER's volume hostPath — collector `facts` vol = `/var/log/l3c-facts` (RW).
  3. the AWAITER's volume hostPath + mount — subject pods mount `/var/log/l3c-facts` at
     `/facts` readOnly, ON THE SWEEPER CONTAINER (pod-session: the `driver`, not the node).
  4. the AWAITER's awaited filename — `run-matrix.sh` renders `--await-observed
     /facts/<key>.jsonl` (+ `<key>-peer.jsonl` for two-pod), `key = <cell>-n<r>-r<run>`,
     and pods are named `l3c-<key>` / `l3c-<key>-peer` so the prefix-strip closes the loop.
The load-bearing check is WRITER-output-path == AWAITER-mount-source == same host dir, AND
the derived FILENAME matches on both ends (prefix-strip on the writer, `${key}` on the awaiter).
Here all four matched. But NO offline test binds them — the floor await tests use a LOCAL
fixture path, the manifest oracle doesn't cross-check hostPaths, so only the live FF5 smoke
(real collector → real /facts → real floor await, one node, before the paid matrix) proves it.
That smoke IS the guard (CLAUDE.md rule 3); its absence would be the finding, not its being the
only guard.

METHOD to verify a rendered-shell rendezvous: `IMAGE=x run-matrix.sh --render-manifests DIR`,
then (a) grep every SWEEPER floor line (has `--mark-window`) and assert it also has
`--await-observed` — zero misses; (b) count awaits per cell class: single-pod=1, two-pod=2;
(c) assert the NON-sweeper peer (tcp-echo) carries ZERO awaits. Cross-check the awaited path
against the collector's `--facts-dir` + its `facts` hostPath, and the filename against the
writer's naming rule. See sibling: manifests-are-an-unparsed-entry-point.
