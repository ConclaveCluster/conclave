# Pinning one privileged surface's supply chain obliges auditing EVERY sibling privileged manifest

When a slice hardens ONE privileged surface's image supply chain (e.g. digest-pins a Dockerfile's `FROM`s
because "this image runs privileged, it must not trust a mutable upstream tag"), that reasoning is a
**doctrine**, and a doctrine applied to one manifest but not its siblings is a WARNING-class inconsistency —
raise it even if the sibling is pre-existing and unchanged by the slice ("fix all found issues; no
pre-existing dismissals").

**Rank the surfaces by privilege and audit the MOST privileged hardest.** In L3.C-4 the slice digest-pinned
the *measurement image*'s FROMs (a subject that runs unprivileged, uid 10001, seccomp RuntimeDefault) but left
`deploy/l3c/gvisor-installer.yaml` — a `privileged: true` + `hostPID: true` DaemonSet whose initContainer
`nsenter --target 1`s into the host, writes `runsc` to the host `/usr/local/bin` as root, and restarts host
containerd — pulling **mutable tags** (`amazonlinux:2023`, `pause:3.9`) and fetching `runsc` from
`.../release/latest/` verified against a **same-origin** sha512. A node-provisioning installer that reaches pid 1
is the STRONGEST trust root in the whole deploy and the easiest to leave on a moving tag.

**Same-origin hash verification is TOFU, not integrity.** Fetching `binary` and `binary.sha512` from the same
URL catches transit corruption of one file vs its own hash; it does NOT catch substitution — a compromised or
mis-served origin serves a malicious binary AND a matching hash. Require the hash/signature from a DIFFERENT
trust root: a committed known-good sha512 obtained out-of-band, or the publisher's cosign signature. Pin the
release to a specific `<yyyymmdd>`, never `latest`.

**Why it is load-bearing for THIS project specifically:** the entire D16 gate model rests on "the host kernel /
host collector is authoritative and out-of-sandbox." The node's `runsc` and containerd config — the physical
root of that authority — are installed by that unpinned, unsigned chain. A compromised `runsc` could forge the
very sandbox behavior being characterized; root-on-node could tamper with the collector facts the gate treats
as ground truth. So an installer supply-chain gap is not generic hygiene here — it undermines the measurement's
authority root.

Ephemeral + single-tenant + destroyed-after-run bounds the blast radius (⇒ WARNING, not BLOCKER), but does not
excuse the inconsistency once the doctrine is in the repo. Related: [[create-new-o-excl-for-predictable-scratch-paths]].
